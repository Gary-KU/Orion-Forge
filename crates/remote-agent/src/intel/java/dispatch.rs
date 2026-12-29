//! Live F12 coordinator for zero-build Java/Kotlin navigation, AIDL/HIDL
//! source-first resolution, and bidirectional JNI Java <-> C/C++ jumps.
//!
//! Every emitted `Symbol` is strictly confined within `root`, uses a visible
//! relative POSIX path, 1-based line numbers, and a bounded printable signature.

use super::{aidl, cpp_to_jni, fallback, imports, jni_to_cpp, roots, syntax};
use crate::index::{Matches, Provider};
use crate::tags::Symbol;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;
const MAX_HITS: usize = 20;
const MAX_JNI_FILES: usize = 128;
const MAX_SUPERTYPE_DEPTH: usize = 3;
const MAX_SUPERTYPE_READS: usize = 24;
const MAX_DIRECT_SUPERTYPES: usize = 8;
const MAX_RECEIVER_TYPE_CANDIDATES: usize = 4;
const MAX_REVERSE_JNI_FILES: usize = 48;
const REVERSE_JNI_SKIP_DIRS: &[&str] = &["out", ".git", "prebuilts", "node_modules"];

fn is_java_or_kotlin(file: &str) -> bool {
    matches!(
        file.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("java" | "kt" | "kts")
    )
}

fn is_cpp_like(file: &str) -> bool {
    matches!(
        file.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("c" | "cc" | "cpp" | "cxx" | "h" | "hpp")
    )
}

fn rel_posix(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let s = rel.to_str()?;
    #[cfg(windows)]
    let normalized = s.replace('\\', "/");
    #[cfg(not(windows))]
    let normalized = s.to_owned();
    if !crate::visible_path(&normalized)
        || normalized.contains(['\\', ':'])
        || normalized.chars().any(crate::forbidden)
        || !normalized
            .split('/')
            .all(|part| part.trim() == part && forge_project::public_name(part))
    {
        return None;
    }
    Some(normalized)
}

fn read_safe_text(root: &Path, path: &Path) -> Option<String> {
    if !path.starts_with(root) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_READ_BYTES {
        return None;
    }
    let canon = fs::canonicalize(path).ok()?;
    let root_canon = fs::canonicalize(root).ok()?;
    if !canon.starts_with(&root_canon) {
        return None;
    }
    let text = fs::read_to_string(&canon).ok()?;
    (!forge_project::binary_or_private(text.as_bytes())).then_some(text)
}

fn snippet_at(text: &str, line_1based: u32) -> String {
    let idx = line_1based.saturating_sub(1) as usize;
    let raw = text
        .split('\n')
        .nth(idx)
        .unwrap_or_default()
        .trim_end_matches('\r')
        .trim();
    let cleaned = raw
        .chars()
        .take(126)
        .collect::<String>()
        .replace('\t', " ");
    if forge_remote::toolchain::printable(&cleaned) {
        cleaned
    } else {
        String::new()
    }
}

fn push_symbol(
    out: &mut Vec<Symbol>,
    root: &Path,
    path: &Path,
    line_1based: u32,
    name: &str,
    text: &str,
) {
    if out.len() >= MAX_HITS || line_1based == 0 {
        return;
    }
    let Some(rel) = rel_posix(root, path) else {
        return;
    };
    if out.iter().any(|s| s.path == rel && s.line == line_1based) {
        return;
    }
    out.push(Symbol {
        path: rel,
        line: line_1based,
        name: name.chars().take(256).collect(),
        signature: snippet_at(text, line_1based),
    });
}

fn nearby_jni_dirs(root: &Path, java_file: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_if = |p: PathBuf| {
        if p.starts_with(root) && p.is_dir() && !dirs.contains(&p) {
            dirs.push(p);
        }
    };
    if let Some(parent) = java_file.parent() {
        let mut cur = Some(parent);
        for _ in 0..5 {
            let Some(dir) = cur else { break };
            if !dir.starts_with(root) {
                break;
            }
            push_if(dir.join("jni"));
            if dir.join("Android.bp").is_file() || dir.join("Android.mk").is_file() {
                push_if(dir.to_path_buf());
                break;
            }
            cur = dir.parent();
        }
    }
    push_if(root.join("frameworks/base/core/jni"));
    push_if(root.join("frameworks/base/services/core/jni"));
    dirs
}

fn java_import_lines(parsed: &imports::JavaImports) -> Vec<String> {
    let mut lines = Vec::new();
    for s in &parsed.single {
        lines.push(format!("import {s};"));
    }
    for s in &parsed.statics {
        lines.push(format!("import static {s};"));
    }
    for (fqn, _) in &parsed.aliases {
        lines.push(format!("import {fqn};"));
    }
    lines
}

fn try_aidl_or_hidl(
    root: &Path,
    file_path: &Path,
    parsed: &imports::JavaImports,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    let import_list = java_import_lines(parsed);
    let iref = aidl::parse_interface_ref(symbol, &import_list)?;
    let rel_paths = aidl::candidate_interface_paths(&iref);
    if rel_paths.is_empty() {
        return None;
    }
    let source_roots = roots::candidate_source_roots(file_path, root);
    let mut items = Vec::new();
    for base in &source_roots {
        for rel in &rel_paths {
            if cancel() {
                return None;
            }
            let cand = base.join(rel);
            if aidl::is_generated_stub_path(&cand) {
                continue;
            }
            let Some(src) = read_safe_text(root, &cand) else {
                continue;
            };
            if let Some((line, _col)) =
                aidl::find_declaration_in_interface(&src, &iref.name, iref.member.as_deref())
            {
                let label = iref.member.as_deref().unwrap_or(&iref.name);
                push_symbol(&mut items, root, &cand, line, label, &src);
            }
        }
    }
    (!items.is_empty()).then(|| Matches {
        source: Provider::Jdtls,
        fallback: None,
        note: match iref.kind {
            aidl::InterfaceKind::Aidl => "AIDL 接口源码穿透（跳过 out/ 生成桩）".into(),
            aidl::InterfaceKind::Hidl => "HIDL 接口源码穿透（跳过 out/ 生成桩）".into(),
        },
        items,
    })
}

fn try_jni_java_to_cpp(
    root: &Path,
    file_path: &Path,
    text: &str,
    is_kotlin: bool,
    parsed: &imports::JavaImports,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    let decl = syntax::find_declaration(text, symbol, is_kotlin)?;
    if !decl.is_native {
        return None;
    }
    let class_name = decl
        .container
        .as_deref()
        .or_else(|| file_path.file_stem().and_then(|s| s.to_str()))?;
    let mangled = jni_to_cpp::jni_symbol_names(parsed.package.as_deref(), class_name, symbol);
    if mangled.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    for dir in nearby_jni_dirs(root, file_path) {
        if cancel() || items.len() >= MAX_HITS {
            break;
        }
        let hits = jni_to_cpp::scan_jni_dir(&dir, &mangled, symbol, MAX_JNI_FILES, cancel);
        for hit in hits {
            if let Some(src) = read_safe_text(root, &hit.path) {
                push_symbol(&mut items, root, &hit.path, hit.line, symbol, &src);
            }
        }
    }
    (!items.is_empty()).then(|| Matches {
        source: Provider::Jdtls,
        fallback: None,
        note: "JNI 跨层跳转 → C/C++ 实现".into(),
        items,
    })
}

fn strip_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() && bytes[i] != quote {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            out.push(' ');
            continue;
        }
        let ch = source[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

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
pub(super) fn extract_supertypes(source: &str, is_kotlin: bool) -> Vec<String> {
    let cleaned = strip_comments_and_strings(source);
    let mut out = Vec::new();
    for kw in ["class ", "interface ", "object "] {
        let mut search_from = 0;
        while let Some(pos) = cleaned[search_from..].find(kw) {
            let abs = search_from + pos;
            search_from = abs + kw.len();
            if abs > 0
                && cleaned.as_bytes()[abs - 1]
                    .is_ascii_alphanumeric()
            {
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

fn try_supertype_chain(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    use std::collections::{HashSet, VecDeque};
    let mut visited = HashSet::new();
    if let Ok(canon) = fs::canonicalize(file_path) {
        visited.insert(canon);
    }
    let mut queue = VecDeque::new();
    for sup in extract_supertypes(text, is_kotlin) {
        queue.push_back((1usize, sup, parsed.clone()));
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

fn is_java_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

fn is_java_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

fn is_non_type_keyword(word: &str) -> bool {
    matches!(
        word,
        "abstract"
            | "as"
            | "assert"
            | "boolean"
            | "break"
            | "by"
            | "byte"
            | "case"
            | "catch"
            | "char"
            | "class"
            | "const"
            | "continue"
            | "default"
            | "do"
            | "double"
            | "else"
            | "enum"
            | "extends"
            | "false"
            | "final"
            | "finally"
            | "float"
            | "for"
            | "fun"
            | "goto"
            | "if"
            | "implements"
            | "import"
            | "in"
            | "instanceof"
            | "int"
            | "interface"
            | "is"
            | "lateinit"
            | "long"
            | "native"
            | "new"
            | "null"
            | "object"
            | "open"
            | "override"
            | "package"
            | "private"
            | "protected"
            | "public"
            | "record"
            | "return"
            | "sealed"
            | "short"
            | "static"
            | "strictfp"
            | "super"
            | "switch"
            | "synchronized"
            | "this"
            | "throw"
            | "throws"
            | "transient"
            | "true"
            | "try"
            | "val"
            | "var"
            | "void"
            | "volatile"
            | "when"
            | "while"
            | "yield"
    )
}

/// Extract the receiver identifier immediately preceding `.` or Kotlin `?.`
/// for the identifier containing `byte_col`.
pub(super) fn extract_receiver_at(line: &str, byte_col: usize) -> Option<&str> {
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

fn clean_declared_type_token(raw: &str) -> Option<String> {
    let cutoff = raw.find(['<', '[', '?']).unwrap_or(raw.len());
    let name = raw[..cutoff].trim();
    if name.is_empty()
        || is_non_type_keyword(name)
        || matches!(name, "Any" | "Object")
        || !name
            .bytes()
            .all(|b| is_java_ident_byte(b) || b == b'.')
    {
        return None;
    }
    let last = name.rsplit('.').next().unwrap_or(name);
    if last.is_empty() || is_non_type_keyword(last) || !is_java_ident_start(last.as_bytes()[0]) {
        return None;
    }
    Some(name.to_owned())
}

fn extract_type_before_ident(line: &str, ident_start: usize) -> Option<String> {
    let bytes = line.as_bytes();
    let mut i = ident_start;
    while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    // Skip trailing array brackets `[]` and varargs `...`.
    loop {
        if i >= 3 && &bytes[i - 3..i] == b"..." {
            i -= 3;
        } else if i >= 2 && bytes[i - 2] == b'[' && bytes[i - 1] == b']' {
            i -= 2;
        } else {
            break;
        }
        while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
            i -= 1;
        }
    }
    // Skip balanced generic arguments `<...>` (and Kotlin nullable `?`).
    if i > 0 && bytes[i - 1] == b'?' {
        i -= 1;
    }
    if i > 0 && bytes[i - 1] == b'>' {
        let mut depth = 0usize;
        while i > 0 {
            i -= 1;
            match bytes[i] {
                b'>' => depth += 1,
                b'<' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 {
            return None;
        }
        while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
            i -= 1;
        }
    }
    let type_end = i;
    while i > 0 && (is_java_ident_byte(bytes[i - 1]) || bytes[i - 1] == b'.') {
        i -= 1;
    }
    if i == type_end {
        return None;
    }
    let raw = line.get(i..type_end)?;
    if raw == "var" || raw == "val" {
        return None;
    }
    // Reject member chains where `raw` is preceded by `.` or looks like `return foo`.
    clean_declared_type_token(raw)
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

fn extract_kotlin_annotated_type(after_colon: &str) -> Option<String> {
    let s = after_colon.trim_start();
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
    clean_declared_type_token(&s[..end])
}

/// Infer candidate declared type names for `receiver` inside `source`,
/// prioritizing declarations closest before `cursor_row` (0-based).
pub(super) fn infer_receiver_types(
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
            let Some(rel) = bytes[from..]
                .windows(recv.len())
                .position(|w| w == recv)
            else {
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
                && matches!(
                    next_byte,
                    None | Some(b'=' | b';' | b',' | b')' | b':')
                )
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

fn try_receiver_member(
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
        return try_supertype_chain(
            root,
            (file_path, text, is_kotlin),
            parsed,
            source_roots,
            symbol,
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
    }
    None
}

fn try_java_file(
    root: &Path,
    file: &str,
    text: &str,
    row: usize,
    col: usize,
    fallback_symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() {
        return None;
    }
    let file_path = root.join(file);
    let is_kotlin = file
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("kt") || ext.eq_ignore_ascii_case("kts"));
    let line_str = text
        .split('\n')
        .nth(row)
        .unwrap_or_default()
        .trim_end_matches('\r');
    let byte_col = line_str
        .char_indices()
        .nth(col)
        .map_or(line_str.len(), |(i, _)| i);
    let symbol = fallback::extract_identifier_at(line_str, byte_col)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_symbol);
    if symbol.is_empty() {
        return None;
    }
    let parsed = imports::parse_imports(text);

    // 1. JNI Java -> C/C++ bridge when cursor is on a native/external method.
    if let Some(jni_res) =
        try_jni_java_to_cpp(root, &file_path, text, is_kotlin, &parsed, symbol, cancel)
    {
        return Some(jni_res);
    }

    // 2. AIDL / HIDL source-first penetration (prefer `.aidl`/`.hal` over generated stubs).
    let aidl_sym = if fallback_symbol.contains('.') {
        fallback_symbol
    } else {
        symbol
    };
    if let Some(aidl_res) = try_aidl_or_hidl(root, &file_path, &parsed, aidl_sym, cancel) {
        return Some(aidl_res);
    }

    let source_roots = roots::candidate_source_roots(&file_path, root);

    // 3. Receiver member resolution (`view.setSelected()`, `painting.clear()`, `super.foo()`, `View.bar()`).
    if let Some(receiver) = extract_receiver_at(line_str, byte_col)
        && let Some(recv_res) = try_receiver_member(
            root,
            (&file_path, text, is_kotlin),
            &parsed,
            &source_roots,
            (receiver, symbol, row),
            cancel,
        )
    {
        return Some(recv_res);
    }

    // 4. Instant same-file declaration lookup.
    if let Some(hit) = fallback::find_same_file_match(text, symbol, &file_path) {
        let mut items = Vec::new();
        push_symbol(&mut items, root, &file_path, hit.line, symbol, text);
        if !items.is_empty() {
            return Some(Matches {
                source: Provider::Jdtls,
                fallback: None,
                note: "Java/Kotlin 当前文件快速定位（免 JDT LS）".into(),
                items,
            });
        }
    }

    // 5. Cross-file import / package / AOSP root lookup (bounded 64 file reads).
    let rel_paths = imports::candidate_relative_paths(symbol, &parsed);
    if !rel_paths.is_empty() && !source_roots.is_empty() {
        let hits = fallback::resolve_via_candidates(
            symbol,
            &rel_paths,
            &source_roots,
            |p| read_safe_text(root, p),
            cancel,
        );
        let mut items = Vec::new();
        for hit in hits {
            if let Some(src) = read_safe_text(root, &hit.path) {
                push_symbol(&mut items, root, &hit.path, hit.line, symbol, &src);
            }
        }
        if !items.is_empty() {
            return Some(Matches {
                source: Provider::Jdtls,
                fallback: None,
                note: "Java/Kotlin 快速定位（import/包路径，免 JDT LS）".into(),
                items,
            });
        }
    }

    // 5. Bounded superclass / interface chain fallback (e.g. Kotlin `: Drawable()` -> `invalidateSelf`).
    if !source_roots.is_empty()
        && let Some(super_res) = try_supertype_chain(
            root,
            (&file_path, text, is_kotlin),
            &parsed,
            &source_roots,
            symbol,
            cancel,
        )
    {
        return Some(super_res);
    }
    None
}

fn is_java_or_kt_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("java") || ext.eq_ignore_ascii_case("kt"))
}

fn scan_native_method_in_roots(
    root: &Path,
    source_roots: &[PathBuf],
    method: &str,
    max_files: usize,
    cancel: &dyn Fn() -> bool,
    items: &mut Vec<Symbol>,
) {
    let Ok(root_canon) = fs::canonicalize(root) else {
        return;
    };
    let mut visited_dirs = HashSet::new();
    let mut visited_files = HashSet::new();
    let mut queue = VecDeque::new();
    let mut scanned = 0usize;

    for base in source_roots {
        if cancel() {
            return;
        }
        if !base.starts_with(root) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(base) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        if let Ok(canon) = fs::canonicalize(base)
            && canon.starts_with(&root_canon)
            && visited_dirs.insert(canon)
        {
            queue.push_back(base.clone());
        }
    }

    while let Some(dir) = queue.pop_front() {
        if cancel() || scanned >= max_files || items.len() >= MAX_HITS {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            if cancel() || scanned >= max_files || items.len() >= MAX_HITS {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                let skip = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| REVERSE_JNI_SKIP_DIRS.contains(&name));
                if !skip
                    && path.starts_with(root)
                    && let Ok(canon) = fs::canonicalize(&path)
                    && canon.starts_with(&root_canon)
                    && visited_dirs.insert(canon)
                {
                    queue.push_back(path);
                }
                continue;
            }
            if !ft.is_file() || !is_java_or_kt_path(&path) || !path.starts_with(root) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_READ_BYTES {
                continue;
            }
            let Ok(canon) = fs::canonicalize(&path) else {
                continue;
            };
            if !canon.starts_with(&root_canon) || !visited_files.insert(canon) {
                continue;
            }
            scanned += 1;
            let Some(src) = read_safe_text(root, &path) else {
                continue;
            };
            if !src.contains(method) {
                continue;
            }
            if let Some((line_0, _col)) = cpp_to_jni::find_java_native_method(&src, method) {
                push_symbol(items, root, &path, line_0.saturating_add(1), method, &src);
            }
        }
    }
}

fn try_cpp_reverse_jni(
    root: &Path,
    file: &str,
    text: &str,
    row: usize,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() {
        return None;
    }
    let file_path = root.join(file);
    let line_str = text
        .split('\n')
        .nth(row)
        .unwrap_or_default()
        .trim_end_matches('\r');
    let source_roots = roots::candidate_source_roots(&file_path, root);
    let mut items = Vec::new();
    if let Some(target) = cpp_to_jni::parse_jni_export(symbol) {
        for base in &source_roots {
            for rel in &target.relative_paths {
                if cancel() || items.len() >= MAX_HITS {
                    break;
                }
                let cand = base.join(rel);
                let Some(src) = read_safe_text(root, &cand) else {
                    continue;
                };
                if let Some((line_0, _col)) =
                    cpp_to_jni::find_java_native_method(&src, &target.method)
                {
                    push_symbol(
                        &mut items,
                        root,
                        &cand,
                        line_0.saturating_add(1),
                        &target.method,
                        &src,
                    );
                }
            }
        }
    }
    if items.is_empty()
        && let Some(method) = cpp_to_jni::parse_native_method_entry(line_str)
    {
        scan_native_method_in_roots(
            root,
            &source_roots,
            &method,
            MAX_REVERSE_JNI_FILES,
            cancel,
            &mut items,
        );
    }
    if cancel() {
        return None;
    }
    (!items.is_empty()).then(|| Matches {
        source: Provider::Clangd,
        fallback: None,
        note: "JNI 反向跳转 → Java/Kotlin native 声明".into(),
        items,
    })
}

/// Entry point wired into `crates/remote-agent/src/index.rs` for live F12 calls.
pub(crate) fn try_fast_navigate(
    root: &Path,
    file: &str,
    text: &str,
    row: usize,
    col: usize,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if is_java_or_kotlin(file) {
        try_java_file(root, file, text, row, col, symbol, cancel)
    } else if is_cpp_like(file) {
        try_cpp_reverse_jni(root, file, text, row, symbol, cancel)
    } else {
        None
    }
}
