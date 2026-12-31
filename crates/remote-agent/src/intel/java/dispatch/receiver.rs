//! Receiver identifier extraction, local/field type inference, and member lookup.

use super::aosp::try_aosp_service_or_aidl;
use super::io::{MAX_SUPERTYPE_READS, push_symbol, read_safe_text};
use super::lex::{
    clean_declared_type_token, extract_kotlin_annotated_type, extract_type_before_ident,
    is_java_ident_byte, is_java_ident_start, is_non_type_keyword, strip_comments_and_strings,
};
use super::nested::find_nested_type_member;
use super::supertypes::{try_supertype_chain, try_supertype_chain_at};
use crate::index::{Matches, Provider};
use crate::intel::java::{fallback, imports};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_RECEIVER_TYPE_CANDIDATES: usize = 4;

/// Extract the receiver identifier immediately preceding `.` or Kotlin `?.`
/// for the identifier containing `byte_col`.
pub(in super::super) fn extract_receiver_at(line: &str, byte_col: usize) -> Option<&str> {
    let bytes = line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = byte_col.min(bytes.len());
    if start == bytes.len() || !is_java_ident_byte(bytes[start]) {
        if start > 0 && is_java_ident_byte(bytes[start - 1]) {
            start -= 1;
        } else {
            return None;
        }
    }
    while start > 0 && is_java_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut i = start;
    while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    if i == 0 || bytes[i - 1] != b'.' {
        return None;
    }
    i -= 1;
    // Allow Kotlin safe-call `?.`.
    if i > 0 && bytes[i - 1] == b'?' {
        i -= 1;
    }
    while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    let recv_end = i;
    while i > 0 && is_java_ident_byte(bytes[i - 1]) {
        i -= 1;
    }
    if i == recv_end || !is_java_ident_start(bytes[i]) {
        return None;
    }
    line.get(i..recv_end)
}

fn extract_initializer_type(after_eq: &str) -> Option<String> {
    let mut s = after_eq.trim_start();
    if let Some(rest) = s.strip_prefix("new ") {
        s = rest.trim_start();
    }
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '.') {
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let tok = &s[..end];
    let tail = s[end..].trim_start();
    // Require constructor call `(` or generic constructor `<...>` so plain
    // variable copies (`val a = b`) don't look like types.
    if !tail.starts_with('(') && !tail.starts_with('<') {
        return None;
    }
    let last = tok.rsplit('.').next().unwrap_or(tok);
    if !last.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) {
        return None;
    }
    clean_declared_type_token(tok)
}

/// Infer candidate declared type names for `receiver` inside `source`,
/// prioritizing declarations closest before `cursor_row` (0-based).
pub(in super::super) fn infer_receiver_types(
    source: &str,
    receiver: &str,
    cursor_row: usize,
    is_kotlin: bool,
) -> Vec<String> {
    if receiver.is_empty() || is_non_type_keyword(receiver) {
        return Vec::new();
    }
    let cleaned = strip_comments_and_strings(source);
    let mut hits: Vec<(bool, usize, String)> = Vec::new();

    for (line_idx, line) in cleaned.split('\n').enumerate() {
        let bytes = line.as_bytes();
        let recv = receiver.as_bytes();
        let mut from = 0usize;
        while from + recv.len() <= bytes.len() {
            let Some(rel) = bytes[from..].windows(recv.len()).position(|w| w == recv) else {
                break;
            };
            let pos = from + rel;
            let end = pos + recv.len();
            from = pos + 1;

            let left_ok = pos == 0 || !is_java_ident_byte(bytes[pos - 1]);
            let right_ok = end == bytes.len() || !is_java_ident_byte(bytes[end]);
            if !left_ok || !right_ok {
                continue;
            }
            // Skip member accesses (`this.view`, `obj.view`).
            let mut prev_ws = pos;
            while prev_ws > 0 && matches!(bytes[prev_ws - 1], b' ' | b'\t') {
                prev_ws -= 1;
            }
            if prev_ws > 0 && bytes[prev_ws - 1] == b'.' {
                continue;
            }

            let mut next_ws = end;
            while next_ws < bytes.len() && matches!(bytes[next_ws], b' ' | b'\t') {
                next_ws += 1;
            }
            let next_byte = bytes.get(next_ws).copied();

            // Skip method declarations (`View view(...)`) and calls (`view.foo()`).
            if matches!(next_byte, Some(b'(' | b'.' | b'?')) {
                continue;
            }

            let mut found_type: Option<String> = None;

            // Kotlin typed declaration: `view: View`, `val painting: Painting? = null`.
            if is_kotlin
                && next_byte == Some(b':')
                && bytes.get(next_ws + 1).copied() != Some(b':')
                && let Some(after) = line.get(next_ws + 1..)
            {
                found_type = extract_kotlin_annotated_type(after);
            }

            // Java typed declaration: `View view`, `private Painting painting = null;`,
            // `for (View v : children)`, `catch (IOException e)`.
            if found_type.is_none()
                && matches!(next_byte, None | Some(b'=' | b';' | b',' | b')' | b':'))
            {
                found_type = extract_type_before_ident(line, pos);
            }

            // Java `var x = new Foo(...)` / Kotlin `val x = Foo(...)`.
            if found_type.is_none()
                && next_byte == Some(b'=')
                && bytes.get(next_ws + 1).copied() != Some(b'=')
                && let Some(after) = line.get(next_ws + 1..)
                && let Some(init_ty) = extract_initializer_type(after)
            {
                // Require `var`/`val` right before receiver so plain reassignments
                // (`view = new Button()`) still work as a lower-confidence fallback.
                let prefix = line[..pos].trim_end();
                let has_var_kw = prefix.ends_with("var") || prefix.ends_with("val");
                if has_var_kw || found_type.is_none() {
                    found_type = Some(init_ty);
                }
            }

            if let Some(ty) = found_type {
                let before_or_at = line_idx <= cursor_row;
                let dist = cursor_row.abs_diff(line_idx);
                hits.push((before_or_at, dist, ty));
            }
        }
    }

    // Declarations at/before cursor beat declarations after cursor; closer wins.
    hits.sort_by_key(|(before, dist, _)| (!*before, *dist));
    let mut out = Vec::new();
    for (_, _, ty) in hits {
        if out.len() >= MAX_RECEIVER_TYPE_CANDIDATES {
            break;
        }
        if !out.contains(&ty) {
            out.push(ty);
        }
    }
    out
}

pub(super) fn try_receiver_member(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    (receiver, symbol, row): (&str, &str, usize),
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if receiver == "this" || cancel() {
        return None;
    }
    if receiver == "super" {
        return try_supertype_chain_at(
            root,
            (file_path, text, is_kotlin),
            parsed,
            source_roots,
            symbol,
            Some(row),
            cancel,
        );
    }

    let mut type_candidates = infer_receiver_types(text, receiver, row, is_kotlin);
    if type_candidates.is_empty()
        && receiver
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_uppercase)
    {
        type_candidates.push(receiver.to_owned());
    }
    if type_candidates.is_empty() {
        return None;
    }

    let mut visited = HashSet::new();
    let mut reads = 0usize;
    for type_name in type_candidates {
        if cancel() || reads >= MAX_SUPERTYPE_READS {
            return None;
        }
        // Check same-file nested type (`OnUidImportanceListener mListener; mListener.onUidImportance()`).
        if let Some(line) = find_nested_type_member(text, &type_name, symbol, file_path) {
            let mut items = Vec::new();
            push_symbol(&mut items, root, file_path, line, symbol, text);
            if !items.is_empty() {
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note: format!(
                        "Java/Kotlin 嵌套类型成员定位（{type_name}.{symbol}，免 JDT LS）"
                    ),
                    items,
                });
            }
        }
        let rel_paths = imports::candidate_relative_paths(&type_name, parsed);
        for base in source_roots {
            for rel in &rel_paths {
                if cancel() || reads >= MAX_SUPERTYPE_READS {
                    return None;
                }
                let cand = base.join(rel);
                if !cand.starts_with(root) || !cand.is_file() {
                    continue;
                }
                let Ok(canon) = fs::canonicalize(&cand) else {
                    continue;
                };
                if !visited.insert(canon) {
                    continue;
                }
                reads += 1;
                let Some(src) = read_safe_text(root, &cand) else {
                    continue;
                };
                if let Some(hit) = fallback::find_same_file_match(&src, symbol, &cand) {
                    let mut items = Vec::new();
                    push_symbol(&mut items, root, &cand, hit.line, symbol, &src);
                    if !items.is_empty() {
                        return Some(Matches {
                            source: Provider::Jdtls,
                            fallback: None,
                            note: format!(
                                "Java/Kotlin 成员方法定位（{type_name}.{symbol}，免 JDT LS）"
                            ),
                            items,
                        });
                    }
                }
                let target_kt = cand.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("kt") || e.eq_ignore_ascii_case("kts")
                });
                let target_imports = imports::parse_imports(&src);
                if let Some(mut inherited) = try_supertype_chain(
                    root,
                    (&cand, &src, target_kt),
                    &target_imports,
                    source_roots,
                    symbol,
                    cancel,
                ) {
                    inherited.note = format!(
                        "Java/Kotlin 成员方法定位（{type_name} → {}）",
                        inherited
                            .note
                            .trim_start_matches("Java/Kotlin 父类/接口链定位（")
                            .trim_end_matches('）')
                    );
                    return Some(inherited);
                }
            }
        }
        // Cross-layer AOSP Manager -> Service / `.aidl` resolution.
        if let Some(svc_res) = try_aosp_service_or_aidl(
            root,
            file_path,
            source_roots,
            parsed,
            &type_name,
            symbol,
            cancel,
        ) {
            return Some(svc_res);
        }
    }
    None
}
