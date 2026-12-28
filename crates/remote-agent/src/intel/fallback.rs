//! Fast, bounded C/C++ definition fallback when `compile_commands.json` and
//! ctags are unavailable or return no hits. Walks `#include` headers, paired
//! implementation `.cpp`/`.c` files, and local module sources strictly inside
//! the authorized project root without following symlinks.
use super::clang::canonical;
use crate::index::{Symbol, relative};
use forge_project::{binary_or_private, public_name};
use forge_remote::toolchain::printable;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const TIME_BUDGET: Duration = Duration::from_millis(1500);
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_HEADERS: usize = 96;
const MAX_MODULE_FILES: usize = 128;
const MAX_RESULTS: usize = 16;
const MAX_SIG_BYTES: usize = 256;

const AOSP_MARKERS: &[(&str, bool)] = &[
    ("system/libhidl/transport/include", true),
    ("system/core/include", true),
    ("frameworks/native/include", true),
    ("build/envsetup.sh", false),
];

const AOSP_INCLUDE_ROOTS: &[&str] = &[
    "system/libhidl/transport/include",
    "system/libhidl/base/include",
    "system/core/include",
    "system/core/libutils/include",
    "system/core/libcutils/include",
    "system/logging/liblog/include",
    "system/libbase/include",
    "system/libhwbinder/include",
    "frameworks/native/include",
    "frameworks/native/libs/binder/include",
    "frameworks/native/libs/binder/ndk/include_cpp",
    "frameworks/native/libs/binder/ndk/include_ndk",
    "frameworks/native/libs/binder/ndk/include_platform",
    "frameworks/native/libs/utils/include",
    "system/core/libsystem/include",
    "hardware/libhardware/include",
    "hardware/libhardware/modules/include",
    "hardware/interfaces",
    "bionic/libc/include",
];

struct Budget<'a> {
    deadline: Instant,
    cancel: &'a dyn Fn() -> bool,
}

impl<'a> Budget<'a> {
    fn new(cancel: &'a dyn Fn() -> bool) -> Self {
        Self {
            deadline: Instant::now() + TIME_BUDGET,
            cancel,
        }
    }

    fn expired(&self) -> bool {
        (self.cancel)() || Instant::now() >= self.deadline
    }
}

#[derive(Clone, Debug)]
struct Candidate {
    priority: u8,
    path: String,
    line: u32,
    signature: String,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn valid_symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes().all(is_ident_byte)
        && s.as_bytes().first().is_some_and(|b| !b.is_ascii_digit())
        && printable(s)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn safe_dir(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let norm = normalize_lexical(candidate);
    if !norm.starts_with(root) {
        return None;
    }
    let meta = fs::symlink_metadata(&norm).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let canon = canonical(&norm)?;
    (canon == norm && canon.starts_with(root) && canon.is_dir()).then_some(canon)
}

fn safe_file(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let norm = normalize_lexical(candidate);
    if !norm.starts_with(root) {
        return None;
    }
    let meta = fs::symlink_metadata(&norm).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let canon = canonical(&norm)?;
    (canon == norm && canon.starts_with(root) && canon.is_file()).then_some(canon)
}

fn relative_posix(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let raw = rel.to_str()?;
    let posix = raw.replace('\\', "/");
    relative(&posix).then_some(posix)
}

fn is_header_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "h" | "hpp" | "hh" | "hxx"
            )
        })
}

fn is_c_cpp_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "h" | "hpp" | "hh" | "hxx" | "c" | "cpp" | "cc" | "cxx"
            )
        })
}

fn skip_dir_name(name: &str) -> bool {
    name.is_empty()
        || name.starts_with('.')
        || name == "out"
        || name.starts_with("out_")
        || matches!(name, "prebuilts" | "build" | "node_modules")
        || !public_name(name)
}

fn read_source_file(root: &Path, path: &Path, budget: &Budget<'_>) -> Option<(PathBuf, String)> {
    if budget.expired() {
        return None;
    }
    let canon = safe_file(root, path)?;
    let mut options = File::options();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let fd = options.open(&canon).ok()?;
    let meta = fd.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let cap = meta.len().min(MAX_FILE_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    fd.take(MAX_FILE_BYTES).read_to_end(&mut buf).ok()?;
    if binary_or_private(&buf) {
        return None;
    }
    Some((canon, String::from_utf8_lossy(&buf).into_owned()))
}

fn locate_aosp_base(root: &Path, start_dir: &Path) -> (PathBuf, bool) {
    let mut cur = start_dir;
    while cur.starts_with(root) {
        let matched = AOSP_MARKERS.iter().any(|(marker, is_dir)| {
            let candidate = cur.join(marker);
            if *is_dir {
                safe_dir(root, &candidate).is_some()
            } else {
                safe_file(root, &candidate).is_some()
            }
        });
        if matched {
            return (cur.to_path_buf(), true);
        }
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    (root.to_path_buf(), false)
}

fn collect_include_roots(root: &Path, file_dir: &Path, aosp_base: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |candidate: PathBuf| {
        if let Some(valid) = safe_dir(root, &candidate)
            && seen.insert(valid.clone())
        {
            roots.push(valid);
        }
    };

    push(file_dir.to_path_buf());

    let mut cur = file_dir;
    for _ in 0..=4 {
        if !cur.starts_with(root) {
            break;
        }
        push(cur.join("include"));
        push(cur.join("inc"));
        push(cur.join("common"));
        if let Some(parent) = cur.parent()
            && parent.starts_with(root)
        {
            push(parent.join("include"));
        }
        if safe_file(root, &cur.join("Android.bp")).is_some()
            || safe_file(root, &cur.join("Android.mk")).is_some()
        {
            push(cur.to_path_buf());
        }
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }

    for rel in AOSP_INCLUDE_ROOTS {
        push(aosp_base.join(rel));
    }

    roots
}

fn extract_includes(text: &str) -> Vec<(String, bool)> {
    let mut includes = Vec::new();
    let mut in_block_comment = false;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        let mut active = String::new();

        while i < chars.len() {
            if in_block_comment {
                if chars.get(i) == Some(&'*') && chars.get(i + 1) == Some(&'/') {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if chars.get(i) == Some(&'/') && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if chars.get(i) == Some(&'/') && chars.get(i + 1) == Some(&'*') {
                in_block_comment = true;
                i += 2;
                continue;
            }
            if let Some(&ch) = chars.get(i) {
                active.push(ch);
            }
            i += 1;
        }

        let trimmed = active.trim_start();
        let Some(rest) = trimmed.strip_prefix('#') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix("include") else {
            continue;
        };
        if rest.as_bytes().first().is_some_and(|b| is_ident_byte(*b)) {
            continue;
        }
        let rest = rest.trim_start();
        let parsed = if let Some(inner) = rest.strip_prefix('<') {
            inner.split_once('>').map(|(p, _)| (p, true))
        } else if let Some(inner) = rest.strip_prefix('"') {
            inner.split_once('"').map(|(p, _)| (p, false))
        } else {
            None
        };
        if let Some((path, angled)) = parsed {
            let path = path.trim();
            if !path.is_empty()
                && path.len() <= 256
                && !path.contains(['\\', ':', '\0'])
                && printable(path)
            {
                includes.push((path.to_owned(), angled));
            }
        }
    }
    includes
}

fn resolve_include(
    root: &Path,
    from_dir: &Path,
    inc: &str,
    angled: bool,
    include_roots: &[PathBuf],
) -> Option<PathBuf> {
    if !angled && let Some(found) = safe_file(root, &from_dir.join(inc)) {
        return Some(found);
    }
    for inc_root in include_roots {
        if let Some(found) = safe_file(root, &inc_root.join(inc)) {
            return Some(found);
        }
    }
    if angled && let Some(found) = safe_file(root, &from_dir.join(inc)) {
        return Some(found);
    }
    None
}

const AOSP_ALT_IMPLS: &[(&str, &[&str])] = &[
    ("binder_manager", &["service_manager"]),
    ("binder_ibinder", &["ibinder"]),
    ("binder_parcel", &["parcel"]),
    ("binder_status", &["status"]),
    ("binder_stability", &["stability"]),
    ("binder_interface_utils", &["ibinder"]),
    ("binder_auto_utils", &["ibinder"]),
    ("logger", &["logger_write", "logger_name"]),
];

fn sibling_sources(root: &Path, header: &Path) -> Vec<PathBuf> {
    let Some(stem) = header.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let Some(hdr_dir) = header.parent() else {
        return Vec::new();
    };

    let mut dirs = Vec::new();
    if let Ok(rel) = header.strip_prefix(root) {
        let comps: Vec<_> = rel.components().collect();
        if let Some(inc_pos) = comps.iter().rposition(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some(
                    "include" | "include_platform" | "include_ndk" | "include_cpp" | "include_vndk"
                )
            )
        }) {
            let mut lib_root = root.to_path_buf();
            for c in comps.iter().take(inc_pos) {
                lib_root.push(c.as_os_str());
            }
            let mut sub_rel = PathBuf::new();
            if comps.len() > inc_pos + 2 {
                for c in &comps[inc_pos + 1..comps.len() - 1] {
                    sub_rel.push(c.as_os_str());
                }
            }
            dirs.push(lib_root.clone());
            dirs.push(lib_root.join("src"));
            if !sub_rel.as_os_str().is_empty() {
                dirs.push(lib_root.join(&sub_rel));
                dirs.push(lib_root.join("src").join(&sub_rel));
            }
        }
    }

    dirs.push(hdr_dir.to_path_buf());
    if let Some(parent) = hdr_dir.parent()
        && parent.starts_with(root)
    {
        dirs.push(parent.to_path_buf());
        dirs.push(parent.join("src"));
    }

    let mut stems = vec![stem];
    if let Some((_, alts)) = AOSP_ALT_IMPLS.iter().find(|(h, _)| *h == stem) {
        stems.extend_from_slice(alts);
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        for cand_stem in &stems {
            for ext in ["cpp", "cc", "c", "cxx"] {
                let cand = dir.join(format!("{cand_stem}.{ext}"));
                if let Some(valid) = safe_file(root, &cand)
                    && seen.insert(valid.clone())
                {
                    out.push(valid);
                }
            }
        }
    }
    out
}

fn sanitize_signature(raw_line: &str) -> String {
    let mut cleaned = String::with_capacity(raw_line.len().min(MAX_SIG_BYTES));
    for ch in raw_line.chars() {
        let ch = if ch == '\t' { ' ' } else { ch };
        if ch.is_control()
            || matches!(
                ch,
                '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
            )
        {
            continue;
        }
        cleaned.push(ch);
    }
    let trimmed = cleaned.trim();
    let end = trimmed.floor_char_boundary(MAX_SIG_BYTES);
    let out = trimmed[..end].trim_end().to_owned();
    if printable(&out) { out } else { String::new() }
}

fn strip_comments_and_strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block_comment = false;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let chars: Vec<char> = line.chars().collect();
        let mut buf = String::with_capacity(line.len());
        let mut i = 0usize;
        let mut in_quote: Option<char> = None;

        while i < chars.len() {
            if in_block_comment {
                if chars.get(i) == Some(&'*') && chars.get(i + 1) == Some(&'/') {
                    in_block_comment = false;
                    buf.push(' ');
                    buf.push(' ');
                    i += 2;
                } else {
                    buf.push(' ');
                    i += 1;
                }
                continue;
            }
            if let Some(q) = in_quote {
                if chars.get(i) == Some(&'\\') && i + 1 < chars.len() {
                    buf.push(' ');
                    buf.push(' ');
                    i += 2;
                } else if chars.get(i) == Some(&q) {
                    in_quote = None;
                    buf.push(q);
                    i += 1;
                } else {
                    buf.push(' ');
                    i += 1;
                }
                continue;
            }
            if chars.get(i) == Some(&'/') && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if chars.get(i) == Some(&'/') && chars.get(i + 1) == Some(&'*') {
                in_block_comment = true;
                buf.push(' ');
                buf.push(' ');
                i += 2;
                continue;
            }
            if let Some(&ch) = chars.get(i) {
                if ch == '"' || ch == '\'' {
                    in_quote = Some(ch);
                }
                buf.push(ch);
            }
            i += 1;
        }
        out.push(buf);
    }
    out
}

fn find_ident_positions(line: &str, symbol: &str) -> Vec<usize> {
    let mut positions = Vec::new();
    let bytes = line.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = line[offset..].find(symbol) {
        let pos = offset + rel;
        let end = pos + symbol.len();
        let left_ok = pos == 0 || bytes.get(pos - 1).is_none_or(|b| !is_ident_byte(*b));
        let right_ok = bytes.get(end).is_none_or(|b| !is_ident_byte(*b));
        if left_ok && right_ok {
            positions.push(pos);
        }
        offset = pos + symbol.len();
    }
    positions
}

fn first_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    let bytes = trimmed.as_bytes();
    let first = *bytes.first()?;
    if !is_ident_byte(first) || first.is_ascii_digit() {
        return None;
    }
    let end = bytes
        .iter()
        .position(|b| !is_ident_byte(*b))
        .unwrap_or(bytes.len());
    Some(&trimmed[..end])
}

fn last_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_end();
    let bytes = trimmed.as_bytes();
    let last = *bytes.last()?;
    if !is_ident_byte(last) {
        return None;
    }
    let start = bytes
        .iter()
        .rposition(|b| !is_ident_byte(*b))
        .map_or(0, |idx| idx + 1);
    let tok = &trimmed[start..];
    tok.as_bytes()
        .first()
        .is_some_and(|b| !b.is_ascii_digit())
        .then_some(tok)
}

fn is_control_or_log_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "for"
            | "while"
            | "switch"
            | "return"
            | "else"
            | "do"
            | "case"
            | "goto"
            | "delete"
            | "throw"
            | "catch"
            | "sizeof"
            | "typeof"
            | "decltype"
            | "assert"
            | "static_assert"
            | "co_return"
            | "co_await"
            | "co_yield"
            | "LOG"
            | "PLOG"
            | "SLOG"
            | "ALOG"
            | "CHECK"
            | "DCHECK"
    ) || word.starts_with("ALOG")
        || word.starts_with("EXPECT_")
        || word.starts_with("ASSERT_")
}

fn is_macro_def(line: &str, symbol: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix('#') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix("define") else {
        return false;
    };
    if !rest
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_whitespace())
    {
        return false;
    }
    first_ident(rest) == Some(symbol)
}

fn next_non_empty_code(code_lines: &[String], start_idx: usize, limit: usize) -> Option<&str> {
    let end = (start_idx + limit).min(code_lines.len());
    for line in &code_lines[start_idx..end] {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

fn prev_non_empty_code(code_lines: &[String], idx: usize, limit: usize) -> Option<&str> {
    let start = idx.saturating_sub(limit);
    for line in code_lines[start..idx].iter().rev() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

fn is_type_def(code_lines: &[String], idx: usize, symbol: &str) -> bool {
    let Some(line) = code_lines.get(idx) else {
        return false;
    };
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }

    // `using <sym> = ...`
    let stmt = trimmed
        .rsplit_once('{')
        .map_or(trimmed, |(_, rhs)| rhs)
        .trim();
    if let Some(rest) = stmt.strip_prefix("using")
        && rest
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_whitespace())
        && let Some(after_sym) = rest.trim_start().strip_prefix(symbol)
        && after_sym
            .as_bytes()
            .first()
            .is_none_or(|b| !is_ident_byte(*b))
        && after_sym.trim_start().starts_with('=')
    {
        return true;
    }

    // `typedef ... <sym>;` or `typedef ret (*<sym>)(...);`
    if let Some(rest) = trimmed.strip_prefix("typedef")
        && rest
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_whitespace())
        && let Some(body) = rest.strip_suffix(';')
    {
        let body = body.trim();
        let without_arr = body
            .strip_suffix(']')
            .and_then(|s| s.rsplit_once('['))
            .map_or(body, |(lhs, _)| lhs.trim_end());
        if last_ident(without_arr) == Some(symbol) {
            return true;
        }
        for pos in find_ident_positions(body, symbol) {
            let before = body[..pos].trim_end();
            let after = body[pos + symbol.len()..].trim_start();
            if before.ends_with("(*") && after.starts_with(')') {
                return true;
            }
        }
    }

    // Closing line of multi-line typedef: `} <sym>;`
    if let Some(rest) = trimmed.strip_prefix('}')
        && let Some(body) = rest.strip_suffix(';')
        && body
            .split(',')
            .any(|part| last_ident(part.trim()) == Some(symbol))
    {
        return true;
    }

    // `class|struct|enum|union|namespace <sym>`
    for pos in find_ident_positions(line, symbol) {
        let raw_before = &line[..pos];
        let seg = raw_before
            .rsplit_once(['{', ';'])
            .map_or(raw_before, |(_, rhs)| rhs)
            .trim();
        let after = line[pos + symbol.len()..].trim_start();
        let valid_after = if after.is_empty() {
            next_non_empty_code(code_lines, idx + 1, 2)
                .is_some_and(|next| next.starts_with(['{', ':']))
        } else if after.starts_with(['{', ':']) {
            true
        } else if let Some(after_final) = after.strip_prefix("final") {
            let after_final = after_final.trim_start();
            after_final.is_empty() || after_final.starts_with(['{', ':'])
        } else {
            false
        };
        if !valid_after {
            continue;
        }
        if has_type_keyword_before(seg) {
            return true;
        }
    }

    false
}

fn has_type_keyword_before(seg: &str) -> bool {
    if seg.is_empty() {
        return false;
    }
    let bytes = seg.as_bytes();
    let mut tokens: Vec<&str> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b'(' {
            let mut depth = 1usize;
            i += 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'(' {
                    depth += 1;
                } else if bytes[i] == b')' {
                    depth -= 1;
                }
                i += 1;
            }
            continue;
        }
        if is_ident_byte(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_ident_byte(bytes[i]) {
                i += 1;
            }
            tokens.push(&seg[start..i]);
            continue;
        }
        if bytes[i] == b':' && bytes.get(i + 1) == Some(&b':') {
            tokens.push("::");
            i += 2;
            continue;
        }
        // Unexpected punctuation (e.g. `=`, `*`, `&`, `,`) disqualifies type header.
        return false;
    }
    let Some(kw_idx) = tokens
        .iter()
        .rposition(|t| matches!(*t, "class" | "struct" | "enum" | "union" | "namespace"))
    else {
        return false;
    };
    let kw = tokens[kw_idx];
    let tail = &tokens[kw_idx + 1..];
    if kw == "namespace" {
        // Allow `namespace foo::bar` (qualified nested namespace)
        return tail.is_empty() || tail.last() == Some(&"::");
    }
    // Allow optional `class`/`struct` after `enum`, and up to 2 attribute/export tokens
    let mut rest = tail;
    if kw == "enum"
        && rest
            .first()
            .is_some_and(|t| matches!(*t, "class" | "struct"))
    {
        rest = &rest[1..];
    }
    rest.len() <= 2 && rest.iter().all(|t| *t != "::")
}

fn strip_scope_qualifier(before: &str) -> (&str, bool) {
    let mut s = before.trim_end();
    let mut had_scope = false;
    while let Some(prev) = s.strip_suffix("::") {
        had_scope = true;
        s = prev.trim_end();
        // Skip optional template arguments `<...>` on the qualifier.
        if s.ends_with('>') {
            let mut depth = 0usize;
            let mut cut = None;
            for (idx, ch) in s.char_indices().rev() {
                if ch == '>' {
                    depth += 1;
                } else if ch == '<' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        cut = Some(idx);
                        break;
                    }
                }
            }
            if let Some(idx) = cut {
                s = s[..idx].trim_end();
            } else {
                break;
            }
        }
        // Skip qualifier identifier.
        let bytes = s.as_bytes();
        let cut = bytes
            .iter()
            .rposition(|b| !is_ident_byte(*b))
            .map_or(0, |idx| idx + 1);
        s = s[..cut].trim_end();
    }
    (s, had_scope)
}

fn has_balanced_parens(s: &str) -> bool {
    let mut depth = 0i32;
    for ch in s.chars() {
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth < 0 {
                return false;
            }
        }
    }
    depth == 0
}

fn has_disallowed_top_level_ops(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'<' if paren == 0 => {
                if bytes.get(i + 1) == Some(&b'<') {
                    return true;
                }
                angle += 1;
            }
            b'>' if paren == 0 => {
                if angle == 0 && bytes.get(i + 1) == Some(&b'>') {
                    return true;
                }
                angle = angle.saturating_sub(1);
            }
            b'=' | b';' | b'?' | b',' if angle == 0 && paren == 0 => return true,
            b'&' if angle == 0 && paren == 0 && bytes.get(i + 1) == Some(&b'&') => return true,
            b'|' if angle == 0 && paren == 0 && bytes.get(i + 1) == Some(&b'|') => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

fn valid_return_prefix(prefix: &str) -> bool {
    let prefix = prefix.trim();
    if prefix.is_empty() || prefix.starts_with('#') {
        return false;
    }
    if let Some(first) = first_ident(prefix)
        && is_control_or_log_keyword(first)
    {
        return false;
    }
    if !has_balanced_parens(prefix) || has_disallowed_top_level_ops(prefix) {
        return false;
    }
    let Some(&last_b) = prefix.as_bytes().last() else {
        return false;
    };
    if !(is_ident_byte(last_b) || matches!(last_b, b'*' | b'&' | b'>')) {
        return false;
    }
    if let Some(last) = last_ident(prefix)
        && (is_control_or_log_keyword(last)
            || matches!(
                last,
                "new" | "and" | "or" | "not" | "xor" | "bitor" | "bitand"
            ))
    {
        return false;
    }
    true
}

fn looks_like_prev_return_type(prev: &str) -> bool {
    let prev = prev.trim();
    if prev.is_empty()
        || prev.starts_with('#')
        || prev.ends_with([';', '{', '}', ':', ','])
        || prev.starts_with("template")
    {
        return false;
    }
    valid_return_prefix(prev)
}

fn has_explicit_decl_qualifier(prefix: &str, prev: Option<&str>) -> bool {
    let combined = if !prefix.is_empty() {
        prefix
    } else {
        prev.unwrap_or_default()
    };
    if combined.contains(['*', '&', '<']) {
        return true;
    }
    let mut tokens = Vec::new();
    let bytes = combined.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if is_ident_byte(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_ident_byte(bytes[i]) {
                i += 1;
            }
            tokens.push(&combined[start..i]);
        } else {
            i += 1;
        }
    }
    tokens.iter().any(|tok| {
        matches!(
            *tok,
            "void"
                | "int"
                | "bool"
                | "char"
                | "short"
                | "long"
                | "unsigned"
                | "signed"
                | "float"
                | "double"
                | "size_t"
                | "ssize_t"
                | "status_t"
                | "int8_t"
                | "int16_t"
                | "int32_t"
                | "int64_t"
                | "uint8_t"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "extern"
                | "static"
                | "inline"
                | "virtual"
                | "const"
                | "constexpr"
                | "auto"
                | "sp"
                | "wp"
        )
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FuncEnd {
    Brace,
    Semicolon,
}

fn scan_after_params(
    code_lines: &[String],
    start_idx: usize,
    open_paren_offset: usize,
) -> Option<FuncEnd> {
    let mut paren_depth = 0usize;
    let mut saw_open = false;
    let mut after_close = false;
    let mut post_close_lines = 0usize;
    let max_idx = (start_idx + 8).min(code_lines.len());

    for (line_i, line) in code_lines.iter().enumerate().take(max_idx).skip(start_idx) {
        let slice = if line_i == start_idx {
            &line[open_paren_offset..]
        } else {
            line.as_str()
        };
        let bytes = slice.as_bytes();
        let mut i = 0usize;
        let mut had_non_ws = false;

        while i < bytes.len() {
            let b = bytes[i];
            if !b.is_ascii_whitespace() {
                had_non_ws = true;
            }
            if !after_close {
                match b {
                    b'(' => {
                        saw_open = true;
                        paren_depth += 1;
                    }
                    b')' => {
                        if !saw_open {
                            return None;
                        }
                        paren_depth = paren_depth.saturating_sub(1);
                        if paren_depth == 0 {
                            after_close = true;
                        }
                    }
                    b';' => return None,
                    _ => {}
                }
            } else {
                match b {
                    b'{' => return Some(FuncEnd::Brace),
                    b';' => return Some(FuncEnd::Semicolon),
                    b'.' | b'?' => return None,
                    b'&' if bytes.get(i + 1) == Some(&b'&') => return None,
                    b'|' if bytes.get(i + 1) == Some(&b'|') => return None,
                    b'=' if bytes.get(i + 1) == Some(&b'=') => return None,
                    b'!' if bytes.get(i + 1) == Some(&b'=') => return None,
                    _ => {}
                }
            }
            i += 1;
        }

        if after_close && had_non_ws {
            post_close_lines += 1;
            if post_close_lines >= 5 {
                break;
            }
        }
    }
    None
}

fn classify_func(code_lines: &[String], idx: usize, symbol: &str, is_header: bool) -> Option<u8> {
    let line = code_lines.get(idx)?;
    let line_trimmed = line.trim_start();
    if line_trimmed.starts_with('#') {
        return None;
    }

    let mut best: Option<u8> = None;
    for pos in find_ident_positions(line, symbol) {
        let after_sym = &line[pos + symbol.len()..];
        let ws_len = after_sym.len() - after_sym.trim_start().len();
        if !after_sym[ws_len..].starts_with('(') {
            continue;
        }
        let open_paren_offset = pos + symbol.len() + ws_len;

        let raw_before = &line[..pos];
        let seg = raw_before
            .rsplit_once('{')
            .map_or(raw_before, |(_, rhs)| rhs)
            .trim_start();
        let seg = seg
            .strip_prefix("public:")
            .or_else(|| seg.strip_prefix("private:"))
            .or_else(|| seg.strip_prefix("protected:"))
            .unwrap_or(seg)
            .trim();

        if let Some(first) = first_ident(seg)
            && is_control_or_log_keyword(first)
        {
            continue;
        }
        if seg.ends_with("->") || seg.ends_with('.') || seg.ends_with(')') {
            continue;
        }
        if !has_balanced_parens(seg) {
            continue;
        }

        let (seg_no_tilde, is_dtor) = match seg.strip_suffix('~') {
            Some(stripped) => (stripped.trim_end(), true),
            None => (seg, false),
        };
        let (prefix_before_qual, has_scope_qual) = strip_scope_qualifier(seg_no_tilde);
        if is_dtor
            && !has_scope_qual
            && !prefix_before_qual.is_empty()
            && prefix_before_qual != "virtual"
            && prefix_before_qual != "inline"
        {
            continue;
        }

        let prev_line = if prefix_before_qual.is_empty() {
            prev_non_empty_code(code_lines, idx, 2).filter(|p| looks_like_prev_return_type(p))
        } else {
            None
        };
        let has_ret_type = valid_return_prefix(prefix_before_qual) || prev_line.is_some();

        let Some(end) = scan_after_params(code_lines, idx, open_paren_offset) else {
            continue;
        };

        let prio = match end {
            FuncEnd::Brace => {
                if has_ret_type || has_scope_qual || is_dtor {
                    Some(1)
                } else {
                    None
                }
            }
            FuncEnd::Semicolon => {
                if has_ret_type
                    && (is_header || has_explicit_decl_qualifier(prefix_before_qual, prev_line))
                {
                    Some(3)
                } else {
                    None
                }
            }
        };
        if let Some(p) = prio {
            best = Some(best.map_or(p, |cur| cur.min(p)));
        }
    }
    best
}

fn scan_text_for_definitions(
    rel_path: &str,
    text: &str,
    symbol: &str,
    is_header: bool,
) -> Vec<Candidate> {
    if !text.contains(symbol) {
        return Vec::new();
    }
    let raw_lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let code_lines = strip_comments_and_strings(text);
    let mut hits = Vec::new();

    for (idx, code_line) in code_lines.iter().enumerate() {
        if !code_line.contains(symbol) {
            continue;
        }
        let mut best: Option<u8> = None;
        if is_macro_def(code_line, symbol) || is_type_def(&code_lines, idx, symbol) {
            best = Some(2);
        }
        if let Some(fp) = classify_func(&code_lines, idx, symbol, is_header) {
            best = Some(best.map_or(fp, |cur| cur.min(fp)));
        }
        if let Some(priority) = best
            && let Ok(line_no) = u32::try_from(idx + 1)
            && (1..=1_048_576).contains(&line_no)
        {
            hits.push(Candidate {
                priority,
                path: rel_path.to_owned(),
                line: line_no,
                signature: sanitize_signature(raw_lines.get(idx).copied().unwrap_or_default()),
            });
        }
    }
    hits
}

#[allow(clippy::too_many_arguments)]
fn scan_module_dirs(
    root: &Path,
    file_dir: &Path,
    aosp_base: &Path,
    found_aosp: bool,
    symbol: &str,
    visited: &mut HashSet<PathBuf>,
    candidates: &mut Vec<Candidate>,
    budget: &Budget<'_>,
) {
    let mut scan_roots = Vec::new();
    let mut cur = file_dir;
    for level in 0..=2 {
        if !cur.starts_with(root) {
            break;
        }
        if level > 0 && found_aosp && cur == aosp_base {
            break;
        }
        scan_roots.push(cur.to_path_buf());
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }

    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    let mut scanned_files = 0usize;

    for scan_root in scan_roots {
        if budget.expired() || scanned_files >= MAX_MODULE_FILES {
            break;
        }
        let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
        if visited_dirs.insert(scan_root.clone()) {
            queue.push_back((scan_root, 0));
        }

        while let Some((dir, depth)) = queue.pop_front() {
            if budget.expired() || scanned_files >= MAX_MODULE_FILES {
                return;
            }
            let Ok(read_dir) = fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<(String, PathBuf)> = read_dir
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().into_string().ok()?;
                    Some((name, e.path()))
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));

            for (name, entry_path) in entries {
                if budget.expired() || scanned_files >= MAX_MODULE_FILES {
                    return;
                }
                let Ok(meta) = fs::symlink_metadata(&entry_path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    if depth < 3
                        && !skip_dir_name(&name)
                        && let Some(canon_dir) = safe_dir(root, &entry_path)
                        && visited_dirs.insert(canon_dir.clone())
                    {
                        queue.push_back((canon_dir, depth + 1));
                    }
                } else if meta.is_file()
                    && !name.starts_with('.')
                    && public_name(&name)
                    && is_c_cpp_path(&entry_path)
                    && let Some(canon_file) = safe_file(root, &entry_path)
                    && visited.insert(canon_file.clone())
                {
                    scanned_files += 1;
                    if let Some((canon, content)) = read_source_file(root, &canon_file, budget)
                        && let Some(rel) = relative_posix(root, &canon)
                    {
                        let hits = scan_text_for_definitions(
                            &rel,
                            &content,
                            symbol,
                            is_header_path(&canon),
                        );
                        candidates.extend(hits);
                    }
                }
            }
        }
    }
}

/// Fast C/C++ definition fallback searching `#include` headers, paired
/// implementation `.cpp`/`.c` files, the current document, and nearby module
/// sources strictly within `root`.
pub(crate) fn find_definition(
    root: &Path,
    file: &Path,
    doc_text: &str,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Vec<Symbol> {
    if !valid_symbol(symbol) || cancel() {
        return Vec::new();
    }
    let budget = Budget::new(cancel);
    let Some(canon_root) = canonical(root) else {
        return Vec::new();
    };
    if !canon_root.is_dir() {
        return Vec::new();
    }

    // Rebase `file` onto `canon_root` when caller passed a non-canonical root.
    let rebased = file
        .strip_prefix(root)
        .ok()
        .map(|rel| canon_root.join(rel))
        .unwrap_or_else(|| file.to_path_buf());
    let norm_file = normalize_lexical(&rebased);
    let active_file = if let Ok(meta) = fs::symlink_metadata(&norm_file) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Vec::new();
        }
        let Some(canon) = canonical(&norm_file) else {
            return Vec::new();
        };
        if canon != norm_file || !canon.starts_with(&canon_root) {
            return Vec::new();
        }
        canon
    } else if norm_file.starts_with(&canon_root) {
        norm_file
    } else {
        return Vec::new();
    };

    let Some(file_dir) = active_file
        .parent()
        .and_then(|dir| safe_dir(&canon_root, dir))
    else {
        return Vec::new();
    };

    // Step 1: Locate `aosp_base` and build include search roots.
    let (aosp_base, found_aosp) = locate_aosp_base(&canon_root, &file_dir);
    let include_roots = collect_include_roots(&canon_root, &file_dir, &aosp_base);

    let mut visited: HashSet<PathBuf> = HashSet::new();
    visited.insert(active_file.clone());
    let mut candidates: Vec<Candidate> = Vec::new();

    // Scan current document text first (zero disk I/O).
    if let Some(rel) = relative_posix(&canon_root, &active_file) {
        candidates.extend(scan_text_for_definitions(
            &rel,
            doc_text,
            symbol,
            is_header_path(&active_file),
        ));
    }

    // Step 2: Follow `#include` header chain (depth 0 + 1-level indirect) and
    // auto-discover paired sibling `.cpp`/`.c` implementations for matched headers.
    let mut header_queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    let mut queued_headers: HashSet<PathBuf> = HashSet::new();
    for (inc, angled) in extract_includes(doc_text) {
        if budget.expired() {
            break;
        }
        if let Some(resolved) =
            resolve_include(&canon_root, &file_dir, &inc, angled, &include_roots)
            && queued_headers.insert(resolved.clone())
        {
            header_queue.push_back((resolved, 0));
        }
    }

    let mut headers_read = 0usize;
    while let Some((hdr_path, depth)) = header_queue.pop_front() {
        if budget.expired() || headers_read >= MAX_HEADERS {
            break;
        }
        if !visited.insert(hdr_path.clone()) {
            continue;
        }
        let Some((canon_hdr, content)) = read_source_file(&canon_root, &hdr_path, &budget) else {
            continue;
        };
        headers_read += 1;

        let hdr_hits = match relative_posix(&canon_root, &canon_hdr) {
            Some(rel) => {
                scan_text_for_definitions(&rel, &content, symbol, is_header_path(&canon_hdr))
            }
            None => Vec::new(),
        };

        if !hdr_hits.is_empty() {
            candidates.extend(hdr_hits);
            for sibling in sibling_sources(&canon_root, &canon_hdr) {
                if budget.expired() {
                    break;
                }
                if !visited.insert(sibling.clone()) {
                    continue;
                }
                if let Some((canon_src, src_text)) =
                    read_source_file(&canon_root, &sibling, &budget)
                    && let Some(rel) = relative_posix(&canon_root, &canon_src)
                {
                    candidates.extend(scan_text_for_definitions(&rel, &src_text, symbol, false));
                }
            }
        }

        if depth < 1
            && !budget.expired()
            && let Some(hdr_dir) = canon_hdr.parent()
        {
            for (inc, angled) in extract_includes(&content) {
                if budget.expired() {
                    break;
                }
                if let Some(resolved) =
                    resolve_include(&canon_root, hdr_dir, &inc, angled, &include_roots)
                    && queued_headers.insert(resolved.clone())
                {
                    header_queue.push_back((resolved, depth + 1));
                }
            }
        }
    }

    // Step 3: Scan current module directory (up to 2 levels up) if we have not
    // yet found a Priority 1 function implementation definition.
    let has_impl = candidates.iter().any(|c| c.priority == 1);
    if !has_impl && !budget.expired() {
        scan_module_dirs(
            &canon_root,
            &file_dir,
            &aosp_base,
            found_aosp,
            symbol,
            &mut visited,
            &mut candidates,
            &budget,
        );
    }

    // Step 4: Deduplicate by `(path, line)` keeping best priority, sort, cap.
    let mut dedup: HashMap<(String, u32), Candidate> = HashMap::new();
    for cand in candidates {
        let key = (cand.path.clone(), cand.line);
        match dedup.get_mut(&key) {
            Some(existing) if cand.priority < existing.priority => *existing = cand,
            Some(_) => {}
            None => {
                dedup.insert(key, cand);
            }
        }
    }

    let mut ranked: Vec<Candidate> = dedup.into_values().collect();
    ranked.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
    ranked.truncate(MAX_RESULTS);

    ranked
        .into_iter()
        .map(|c| Symbol {
            path: c.path,
            line: c.line,
            name: symbol.to_owned(),
            signature: c.signature,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Action, Document, Matches, Provider, ResultSet, valid_reply};

    #[test]
    fn aosp_hidl_header_and_sibling_cpp_rank_impl_first_and_ignore_calls() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("operation");
        let hdr_dir = root.join("alps/system/libhidl/transport/include/hidl");
        let src_dir = root.join("alps/system/libhidl/transport");
        let svc_dir = root.join("alps/vendor/mediatek/power/service/main");
        fs::create_dir_all(&hdr_dir).unwrap();
        fs::create_dir_all(&svc_dir).unwrap();

        let hdr_path = hdr_dir.join("HidlTransportSupport.h");
        fs::write(
            &hdr_path,
            "#pragma once\nnamespace android::hardware {\nvoid configureRpcThreadpool(size_t maxThreads, bool callerWillJoin);\nvoid joinRpcThreadpool();\n}\n",
        )
        .unwrap();

        let cpp_path = src_dir.join("HidlTransportSupport.cpp");
        fs::write(
            &cpp_path,
            "#include <hidl/HidlTransportSupport.h>\nnamespace android::hardware {\nvoid joinRpcThreadpool() {\n    // wait for threads\n}\n}\n",
        )
        .unwrap();

        let svc_text = concat!(
            "#include <hidl/HidlTransportSupport.h>\n",
            "using android::hardware::configureRpcThreadpool;\n",
            "using android::hardware::joinRpcThreadpool;\n",
            "int main() {\n",
            "    configureRpcThreadpool(1, true);\n",
            "    joinRpcThreadpool();\n",
            "    return 0;\n",
            "}\n",
        );
        let svc_path = svc_dir.join("service.cpp");
        fs::write(&svc_path, svc_text).unwrap();

        let hits = find_definition(&root, &svc_path, svc_text, "joinRpcThreadpool", &|| false);
        assert_eq!(hits.len(), 2, "unexpected hits: {hits:?}");
        assert_eq!(
            hits[0].path,
            "alps/system/libhidl/transport/HidlTransportSupport.cpp"
        );
        assert_eq!(hits[0].line, 3);
        assert_eq!(hits[0].name, "joinRpcThreadpool");
        assert!(hits[0].signature.contains("void joinRpcThreadpool()"));

        assert_eq!(
            hits[1].path,
            "alps/system/libhidl/transport/include/hidl/HidlTransportSupport.h"
        );
        assert_eq!(hits[1].line, 4);
        assert!(!hits.iter().any(|h| h.path.ends_with("service.cpp")));

        let action = Action::Definition {
            file: "alps/vendor/mediatek/power/service/main/service.cpp".into(),
            symbol: "joinRpcThreadpool".into(),
            doc: Some(Document {
                text: svc_text.into(),
                row: 5,
                col: 6,
            }),
        };
        let reply = ResultSet::Matches(Matches {
            source: Provider::Clangd,
            fallback: None,
            note: "已按头文件与模块源码定位（免 compile_commands.json）".into(),
            items: hits,
        });
        assert!(valid_reply(&action, &reply));
    }

    #[test]
    fn indirect_include_macros_types_and_comment_or_call_exclusions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("proj");
        let inc = root.join("include");
        let src = root.join("src");
        fs::create_dir_all(&inc).unwrap();
        fs::create_dir_all(&src).unwrap();

        fs::write(inc.join("top.h"), "#include \"defs.h\"\n").unwrap();
        fs::write(
            inc.join("defs.h"),
            concat!(
                "#define POWER_BOOST_MS 500\n",
                "class PowerEngine : public Base {\n};\n",
                "using PowerHandle = int;\n",
                "typedef unsigned int power_flags_t;\n",
            ),
        )
        .unwrap();

        let main_text = concat!(
            "#include \"top.h\"\n",
            "/*\n",
            "void fake_fn() {\n",
            "}\n",
            "*/\n",
            "// void fake_fn() {}\n",
            "int main() {\n",
            "    if (fake_fn()) {\n",
            "        ALOGE(\"bad %d\", fake_fn());\n",
            "        (void)fake_fn();\n",
            "        return fake_fn();\n",
            "    }\n",
            "    return POWER_BOOST_MS;\n",
            "}\n",
        );
        let main_path = src.join("main.cpp");
        fs::write(&main_path, main_text).unwrap();

        let macro_hits = find_definition(&root, &main_path, main_text, "POWER_BOOST_MS", &|| false);
        assert_eq!(macro_hits.len(), 1);
        assert_eq!(macro_hits[0].path, "include/defs.h");
        assert_eq!(macro_hits[0].line, 1);

        let class_hits = find_definition(&root, &main_path, main_text, "PowerEngine", &|| false);
        assert_eq!(class_hits.len(), 1);
        assert_eq!(class_hits[0].path, "include/defs.h");
        assert_eq!(class_hits[0].line, 2);

        let using_hits = find_definition(&root, &main_path, main_text, "PowerHandle", &|| false);
        assert_eq!(using_hits.len(), 1);
        assert_eq!(using_hits[0].line, 4);

        let typedef_hits =
            find_definition(&root, &main_path, main_text, "power_flags_t", &|| false);
        assert_eq!(typedef_hits.len(), 1);
        assert_eq!(typedef_hits[0].line, 5);

        let fake_hits = find_definition(&root, &main_path, main_text, "fake_fn", &|| false);
        assert!(
            fake_hits.is_empty(),
            "must ignore comments/calls: {fake_hits:?}"
        );
    }

    #[test]
    fn module_scan_finds_sibling_impl_and_skips_out_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let svc = root.join("vendor/power/service/main");
        let utils = root.join("vendor/power/service/utils");
        let out_dir = root.join("vendor/power/service/out_vnd");
        fs::create_dir_all(&svc).unwrap();
        fs::create_dir_all(&utils).unwrap();
        fs::create_dir_all(&out_dir).unwrap();

        fs::write(
            utils.join("power_impl.cpp"),
            "status_t\nPowerService::applyBoost(int32_t ms)\n{\n    return ms;\n}\n",
        )
        .unwrap();
        fs::write(
            out_dir.join("generated.cpp"),
            "status_t PowerService::applyBoost(int32_t ms) { return 0; }\n",
        )
        .unwrap();

        let text = "void run() {\n    svc->applyBoost(100);\n}\n";
        let file = svc.join("main.cpp");
        fs::write(&file, text).unwrap();

        let hits = find_definition(&root, &file, text, "applyBoost", &|| false);
        assert_eq!(hits.len(), 1, "unexpected hits: {hits:?}");
        assert_eq!(hits[0].path, "vendor/power/service/utils/power_impl.cpp");
        assert_eq!(hits[0].line, 2);

        // Respect cancellation immediately.
        assert!(find_definition(&root, &file, text, "applyBoost", &|| true).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn ignores_symlinks_escaping_root() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside.h");
        fs::write(&outside, "void secret_fn() {}\n").unwrap();

        let root = tmp.path().join("root");
        let inc = root.join("include");
        fs::create_dir_all(&inc).unwrap();
        symlink(&outside, inc.join("escape.h")).unwrap();

        let text = "#include \"escape.h\"\nint main() { secret_fn(); }\n";
        let file = root.join("main.cpp");
        fs::write(&file, text).unwrap();

        let hits = find_definition(&root, &file, text, "secret_fn", &|| false);
        assert!(hits.is_empty());
    }

    #[test]
    fn finds_aosp_ndk_platform_binder_api_and_alt_impl_with_macro_attributes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();

        let ndk_dir = root.join("frameworks/native/libs/binder/ndk");
        let inc_platform = ndk_dir.join("include_platform/android");
        let svc_dir = root.join("vendor/mediatek/power/service/main");
        fs::create_dir_all(&inc_platform).unwrap();
        fs::create_dir_all(&svc_dir).unwrap();

        fs::write(
            inc_platform.join("binder_manager.h"),
            "binder_status_t AServiceManager_addService(AIBinder* binder, const char* instance)\n    __INTRODUCED_IN(29)\n    __attribute__((warn_unused_result));\n",
        )
        .unwrap();
        fs::write(
            ndk_dir.join("service_manager.cpp"),
            "binder_status_t AServiceManager_addService(AIBinder* binder, const char* instance) {\n    return STATUS_OK;\n}\n",
        )
        .unwrap();
        // Ensure AOSP root detection triggers via `build/envsetup.sh`.
        fs::create_dir_all(root.join("build")).unwrap();
        fs::write(root.join("build/envsetup.sh"), "#!/bin/bash\n").unwrap();

        let text = "#include <android/binder_manager.h>\nint run() { return AServiceManager_addService(nullptr, \"x\"); }\n";
        let file = svc_dir.join("service.cpp");
        fs::write(&file, text).unwrap();

        let hits = find_definition(&root, &file, text, "AServiceManager_addService", &|| false);
        assert!(hits.len() >= 2, "expected impl + decl, got: {hits:?}");
        assert_eq!(
            hits[0].path,
            "frameworks/native/libs/binder/ndk/service_manager.cpp"
        );
        assert_eq!(hits[0].line, 1);
        assert_eq!(
            hits[1].path,
            "frameworks/native/libs/binder/ndk/include_platform/android/binder_manager.h"
        );
        assert_eq!(hits[1].line, 1);
    }
}
