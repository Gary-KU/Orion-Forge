//! Java/Kotlin supertype clause parsing and bounded inheritance chain resolution.

use super::io::{MAX_SUPERTYPE_DEPTH, MAX_SUPERTYPE_READS, push_symbol, read_safe_text};
use super::lex::{is_java_ident_byte, strip_comments_and_strings};
use crate::index::{Matches, Provider};
use crate::intel::java::{fallback, imports};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_DIRECT_SUPERTYPES: usize = 8;

fn clean_supertype_token(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some((before_by, _)) = s.split_once(" by ") {
        s = before_by.trim();
    }
    // Drop Kotlin constructor args `( ... )` and generic args `< ... >`.
    let cutoff = s.find(['(', '<']).unwrap_or(s.len());
    let name = s[..cutoff].trim().trim_end_matches('?').trim();
    if name.is_empty()
        || matches!(name, "Any" | "Object" | "Enum" | "Record" | "Throwable")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.'))
    {
        return None;
    }
    let starts_ok = name
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_' || *b == b'$');
    starts_ok.then(|| name.to_owned())
}

fn split_top_level_commas(list: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut start = 0usize;
    for (idx, ch) in list.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            ',' if angle == 0 && paren == 0 => {
                parts.push(&list[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts
}

fn extract_header_end(text: &str) -> &str {
    // Stop at body open `{` (not inside `(...)` or `<...>`) or Kotlin `where `.
    let mut angle = 0usize;
    let mut paren = 0usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '{' if angle == 0 && paren == 0 => return &text[..idx],
            _ => {}
        }
    }
    text
}

fn push_supertype(out: &mut Vec<String>, raw: &str) {
    if out.len() >= MAX_DIRECT_SUPERTYPES {
        return;
    }
    if let Some(name) = clean_supertype_token(raw)
        && !out.contains(&name)
    {
        out.push(name);
    }
}

/// Extract direct superclass and interface names from Java (`extends`/`implements`)
/// or Kotlin (`: Super(), Iface`) type declarations.
pub(in super::super) fn extract_supertypes(source: &str, is_kotlin: bool) -> Vec<String> {
    let cleaned = strip_comments_and_strings(source);
    let mut out = Vec::new();
    for kw in ["class ", "interface ", "object "] {
        let mut search_from = 0;
        while let Some(pos) = cleaned[search_from..].find(kw) {
            let abs = search_from + pos;
            search_from = abs + kw.len();
            if abs > 0 && cleaned.as_bytes()[abs - 1].is_ascii_alphanumeric() {
                continue;
            }
            let header = extract_header_end(&cleaned[search_from..]);
            if is_kotlin {
                // Find the top-level `:` separating class header from supertypes.
                let mut angle = 0usize;
                let mut paren = 0usize;
                let mut colon = None;
                for (idx, ch) in header.char_indices() {
                    match ch {
                        '<' => angle += 1,
                        '>' => angle = angle.saturating_sub(1),
                        '(' => paren += 1,
                        ')' => paren = paren.saturating_sub(1),
                        ':' if angle == 0 && paren == 0 => {
                            colon = Some(idx);
                            break;
                        }
                        _ => {}
                    }
                }
                if let Some(c) = colon {
                    let list = header[c + 1..]
                        .split(" where ")
                        .next()
                        .unwrap_or_default();
                    for item in split_top_level_commas(list) {
                        push_supertype(&mut out, item);
                    }
                }
            } else {
                for clause in ["extends ", "implements "] {
                    let mut cpos = 0;
                    while let Some(found) = header[cpos..].find(clause) {
                        let start = cpos + found + clause.len();
                        let tail = &header[start..];
                        let end = tail
                            .find("implements ")
                            .or_else(|| tail.find("permits "))
                            .unwrap_or(tail.len());
                        for item in split_top_level_commas(&tail[..end]) {
                            push_supertype(&mut out, item);
                        }
                        cpos = start + end;
                    }
                }
            }
            if out.len() >= MAX_DIRECT_SUPERTYPES {
                return out;
            }
        }
    }
    out
}

/// Extract supertypes declared on enclosing scopes around `row` (0-based),
/// ordered **innermost-first** so anonymous classes (`new Handler() { ... }`),
/// Kotlin object expressions (`object : Runnable { ... }`), and nested classes
/// take priority over the outer top-level class.
pub(in super::super) fn extract_enclosing_supertypes(
    source: &str,
    row: usize,
    is_kotlin: bool,
) -> Vec<String> {
    let cleaned = strip_comments_and_strings(source);
    let mut cursor_byte = 0usize;
    for (idx, line) in cleaned.split('\n').enumerate() {
        if idx >= row {
            break;
        }
        cursor_byte = (cursor_byte + line.len() + 1).min(cleaned.len());
    }
    while cursor_byte < cleaned.len() && !cleaned.is_char_boundary(cursor_byte) {
        cursor_byte += 1;
    }

    let bytes = cleaned.as_bytes();
    let mut stack: Vec<Vec<String>> = Vec::new();
    let mut stmt_start = 0usize;
    for (idx, &b) in bytes[..cursor_byte].iter().enumerate() {
        match b {
            b';' | b'}' => {
                if b == b'}' {
                    stack.pop();
                }
                stmt_start = idx + 1;
            }
            b'{' => {
                let header = cleaned[stmt_start..idx].trim();
                let mut scope_supers = Vec::new();
                // 1. Java anonymous class: `... = new Handler() {` or `foo(new Runnable() {`
                if !is_kotlin && let Some(new_pos) = header.rfind("new ") {
                    let ok_left =
                        new_pos == 0 || !is_java_ident_byte(header.as_bytes()[new_pos - 1]);
                    if ok_left {
                        let tail = header[new_pos + 4..].trim_start();
                        let end = tail.find(['(', '<']).unwrap_or(tail.len());
                        let cand = tail[..end].trim();
                        if !cand.is_empty()
                            && tail[end..].contains('(')
                            && let Some(name) = clean_supertype_token(cand)
                        {
                            scope_supers.push(name);
                        }
                    }
                }
                // 2. Kotlin object expression: `object : Foo(), Bar {`
                if is_kotlin
                    && let Some(obj_pos) = header.rfind("object")
                    && header[obj_pos + 6..].trim_start().starts_with(':')
                {
                    let after_colon = header[obj_pos + 6..]
                        .trim_start()
                        .trim_start_matches(':')
                        .split(" where ")
                        .next()
                        .unwrap_or_default();
                    for item in split_top_level_commas(after_colon) {
                        push_supertype(&mut scope_supers, item);
                    }
                }
                // 3. Named class/interface/object header directly opening this `{`.
                if scope_supers.is_empty()
                    && (header.contains("class ")
                        || header.contains("interface ")
                        || header.contains("object "))
                {
                    scope_supers = extract_supertypes(&format!("{header}{{"), is_kotlin);
                }
                stack.push(scope_supers);
                stmt_start = idx + 1;
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    for scope in stack.into_iter().rev() {
        for sup in scope {
            if out.len() >= MAX_DIRECT_SUPERTYPES {
                return out;
            }
            if !out.contains(&sup) {
                out.push(sup);
            }
        }
    }
    out
}

pub(super) fn try_supertype_chain(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    try_supertype_chain_at(
        root,
        (file_path, text, is_kotlin),
        parsed,
        source_roots,
        symbol,
        None,
        cancel,
    )
}

pub(super) fn try_supertype_chain_at(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    symbol: &str,
    cursor_row: Option<usize>,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    let mut visited = HashSet::new();
    if let Ok(canon) = fs::canonicalize(file_path) {
        visited.insert(canon);
    }
    let mut queue = VecDeque::new();
    let mut seeded = HashSet::new();
    if let Some(row) = cursor_row {
        for sup in extract_enclosing_supertypes(text, row, is_kotlin) {
            if seeded.insert(sup.clone()) {
                queue.push_back((1usize, sup, parsed.clone()));
            }
        }
    }
    for sup in extract_supertypes(text, is_kotlin) {
        if seeded.insert(sup.clone()) {
            queue.push_back((1usize, sup, parsed.clone()));
        }
    }
    let mut reads = 0usize;
    while let Some((depth, sup, owner_imports)) = queue.pop_front() {
        if cancel() || reads >= MAX_SUPERTYPE_READS {
            return None;
        }
        let rel_paths = imports::candidate_relative_paths(&sup, &owner_imports);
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
                            note: format!("Java/Kotlin 父类/接口链定位（{sup}，免 JDT LS）"),
                            items,
                        });
                    }
                }
                if depth < MAX_SUPERTYPE_DEPTH {
                    let next_kt = cand.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("kt") || e.eq_ignore_ascii_case("kts")
                    });
                    let next_imports = imports::parse_imports(&src);
                    for next_sup in extract_supertypes(&src, next_kt) {
                        queue.push_back((depth + 1, next_sup, next_imports.clone()));
                    }
                }
            }
        }
    }
    None
}
