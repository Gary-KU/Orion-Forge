//! JNI Java → C/C++ bridge lookup helpers.
//!
//! Computes JNI mangled export names from Java package/class/method components
//! and scans C/C++ sources for both direct `Java_...` function definitions and
//! `JNINativeMethod` dynamic registration table entries.

use std::{
    ffi::OsStr,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const SKIP_DIRS: &[&str] = &[
    "out",
    "out_sys",
    "out_vnd",
    "out_hal",
    "out_krn",
    ".git",
    ".repo",
    "prebuilts",
    "node_modules",
    "build",
];
const CPP_EXTENSIONS: &[&str] = &["c", "cc", "cpp", "cxx", "h", "hpp"];

const MAKE_JNI_MACROS: &[&str] = &[
    "MAKE_JNI_NATIVE_METHOD",
    "MAKE_JNI_FAST_NATIVE_METHOD",
    "MAKE_JNI_CRITICAL_NATIVE_METHOD",
];

const NATIVE_METHOD_MACROS: &[&str] = &[
    "NATIVE_METHOD",
    "FAST_NATIVE_METHOD",
    "CRITICAL_NATIVE_METHOD",
    "OVERLOADED_NATIVE_METHOD",
    "OVERLOADED_FAST_NATIVE_METHOD",
    "OVERLOADED_CRITICAL_NATIVE_METHOD",
];

/// A C/C++ source location matching a JNI native method binding.
///
/// `line` and `col` are 1-based (UTF-8 character column).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JniCppHit {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub matched_form: JniMatchForm,
}

/// How the JNI binding was expressed in C/C++ source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JniMatchForm {
    /// Direct exported symbol such as `Java_com_example_Foo_bar(...)`.
    MangledExport,
    /// Dynamic registration entry such as `{ "bar", "()V", (void*)bar }`,
    /// `MAKE_JNI_NATIVE_METHOD(...)`, or `NATIVE_METHOD(Class, bar, sig)`.
    NativeMethodTable,
}

/// Escape a single JNI name segment according to the JNI specification:
/// - ASCII alphanumeric characters are kept verbatim.
/// - `_` → `_1`
/// - `;` → `_2`
/// - `[` → `_3`
/// - All other characters (including `$` and non-ASCII Unicode scalars) are
///   encoded as `_0xxxx` using lowercase 4-digit hex UTF-16 code units.
pub fn jni_escape(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    let mut utf16 = [0u16; 2];
    for ch in segment.chars() {
        match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' => out.push(ch),
            '_' => out.push_str("_1"),
            ';' => out.push_str("_2"),
            '[' => out.push_str("_3"),
            other => {
                for unit in other.encode_utf16(&mut utf16) {
                    let _ = write!(out, "_0{unit:04x}");
                }
            }
        }
    }
    out
}

/// Produce candidate JNI mangled export names `Java_<pkg>_<Class>_<method>`.
///
/// When `class_name` contains nested class separators (`.` or `/`), both the
/// standard `$`-escaped form (`Outer_00024Inner`) and the `_`-joined form
/// (`Outer_Inner`) are returned.
pub fn jni_symbol_names(package: Option<&str>, class_name: &str, method: &str) -> Vec<String> {
    let class_parts: Vec<&str> = class_name
        .trim()
        .split(['.', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    if class_parts.is_empty() || method.is_empty() {
        return Vec::new();
    }

    let pkg_prefix = package
        .map(|p| {
            p.trim()
                .split(['.', '/'])
                .filter(|s| !s.is_empty())
                .map(jni_escape)
                .collect::<Vec<_>>()
                .join("_")
        })
        .filter(|s| !s.is_empty());

    let escaped_method = jni_escape(method);
    let mut class_variants = Vec::with_capacity(2);
    if class_parts.len() > 1 {
        class_variants.push(jni_escape(&class_parts.join("$")));
        class_variants.push(
            class_parts
                .iter()
                .map(|s| jni_escape(s))
                .collect::<Vec<_>>()
                .join("_"),
        );
    } else {
        class_variants.push(jni_escape(class_parts[0]));
    }

    let mut out = Vec::with_capacity(class_variants.len());
    for cls in class_variants {
        let name = match &pkg_prefix {
            Some(pkg) => format!("Java_{pkg}_{cls}_{escaped_method}"),
            None => format!("Java_{cls}_{escaped_method}"),
        };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Search a C/C++ source string for direct `Java_...` function definitions and
/// `JNINativeMethod` registration table entries.
pub fn search_cpp_source(
    source: &str,
    path: &Path,
    mangled_names: &[String],
    method: &str,
) -> Vec<JniCppHit> {
    if source.is_empty() || (mangled_names.is_empty() && method.is_empty()) {
        return Vec::new();
    }

    let lexed = LexedCpp::new(source);
    let mut hits = Vec::new();

    if !mangled_names.is_empty() {
        find_mangled_exports(source, &lexed, path, mangled_names, &mut hits);
    }

    if !method.is_empty() {
        find_brace_native_method_entries(source, &lexed, path, method, &mut hits);
        find_make_jni_native_method_entries(source, &lexed, path, method, &mut hits);
        find_native_method_macro_entries(source, &lexed, path, method, &mut hits);
    }

    hits.sort_by_key(|h| {
        (
            h.line,
            h.col,
            match h.matched_form {
                JniMatchForm::MangledExport => 0u8,
                JniMatchForm::NativeMethodTable => 1u8,
            },
        )
    });
    hits.dedup_by(|a, b| a.line == b.line && a.col == b.col && a.matched_form == b.matched_form);
    hits
}

/// Recursively scan `dir` for C/C++ files matching `mangled_names` or `method`.
///
/// Only files with extensions `.c`, `.cc`, `.cpp`, `.cxx`, `.h`, `.hpp` are
/// read. Directories named `out`, `.git`, `prebuilts`, and `node_modules` are
/// skipped. Symlinks are not followed. Traversal stops once `max_files` source
/// files have been scanned or `cancelled()` returns `true`.
pub fn scan_jni_dir(
    dir: &Path,
    mangled_names: &[String],
    method: &str,
    max_files: usize,
    cancelled: impl Fn() -> bool,
) -> Vec<JniCppHit> {
    if max_files == 0 || (mangled_names.is_empty() && method.is_empty()) || cancelled() {
        return Vec::new();
    }

    let mut stack = vec![dir.to_path_buf()];
    let mut hits = Vec::new();
    let mut scanned = 0usize;

    while let Some(current) = stack.pop() {
        if cancelled() || scanned >= max_files {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&current) else {
            continue;
        };

        let mut entries: Vec<(OsStrBuf, PathBuf, fs::FileType)> = Vec::new();
        for entry in read_dir.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            entries.push((entry.file_name(), entry.path(), ft));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        // Push subdirectories in reverse order so the stack pops them in sorted order.
        let mut subdirs = Vec::new();
        for (name, path, ft) in entries {
            if cancelled() || scanned >= max_files {
                return hits;
            }
            if ft.is_dir() {
                if !is_skipped_dir(name.as_os_str()) {
                    subdirs.push(path);
                }
            } else if ft.is_file() && is_cpp_source_file(&path) {
                let Ok(meta) = fs::metadata(&path) else {
                    continue;
                };
                if meta.len() > MAX_FILE_BYTES {
                    continue;
                }
                scanned += 1;
                if let Ok(source) = fs::read_to_string(&path) {
                    hits.extend(search_cpp_source(&source, &path, mangled_names, method));
                }
            }
        }
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }

    hits
}

type OsStrBuf = std::ffi::OsString;

fn is_skipped_dir(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|s| SKIP_DIRS.contains(&s))
}

fn is_cpp_source_file(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| CPP_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

#[derive(Clone, Copy, Debug)]
struct StringLiteral {
    start: usize,
    end: usize,
    content_start: usize,
    content_end: usize,
}

impl StringLiteral {
    fn content<'a>(&self, source: &'a str) -> &'a str {
        &source[self.content_start..self.content_end]
    }
}

struct LexedCpp {
    /// Same byte length as `source`; comments and string/char literal bodies are
    /// replaced with ASCII spaces while preserving `\n`.
    code: Vec<u8>,
    /// Byte ranges of double-quoted and raw string literals in `source`.
    strings: Vec<StringLiteral>,
    /// Byte offset of the start of each 1-based line.
    line_starts: Vec<usize>,
}

impl LexedCpp {
    fn new(source: &str) -> Self {
        let bytes = source.as_bytes();
        let len = bytes.len();
        let mut code = vec![b' '; len];
        let mut strings = Vec::new();
        let mut line_starts = vec![0usize];
        let mut i = 0usize;

        while i < len {
            let b = bytes[i];
            if b == b'\n' {
                code[i] = b'\n';
                line_starts.push(i + 1);
                i += 1;
                continue;
            }

            // Line comment: // ...
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }

            // Block comment: /* ... */
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                i += 2;
                while i < len {
                    if bytes[i] == b'\n' {
                        code[i] = b'\n';
                        line_starts.push(i + 1);
                        i += 1;
                        continue;
                    }
                    if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            }

            // C++11 raw string literal: R"delim(...)delim"
            if b == b'R'
                && i + 1 < len
                && bytes[i + 1] == b'"'
                && (i == 0 || !is_ident_byte(bytes[i - 1]))
                && let Some(open_paren) = bytes[i + 2..].iter().position(|&c| c == b'(')
            {
                let delim = &bytes[i + 2..i + 2 + open_paren];
                if !delim.contains(&b'\n') && !delim.contains(&b' ') && delim.len() <= 16 {
                    let start = i;
                    let content_start = i + 2 + open_paren + 1;
                    let mut j = content_start;
                    let mut found = None;
                    while j < len {
                        if bytes[j] == b'\n' {
                            code[j] = b'\n';
                            line_starts.push(j + 1);
                            j += 1;
                            continue;
                        }
                        if bytes[j] == b')'
                            && j + 1 + delim.len() < len
                            && &bytes[j + 1..j + 1 + delim.len()] == delim
                            && bytes[j + 1 + delim.len()] == b'"'
                        {
                            found = Some((j, j + 1 + delim.len() + 1));
                            break;
                        }
                        j += 1;
                    }
                    if let Some((content_end, end)) = found {
                        code[start] = b'R';
                        code[end - 1] = b'"';
                        strings.push(StringLiteral {
                            start,
                            end,
                            content_start,
                            content_end,
                        });
                        i = end;
                        continue;
                    }
                }
            }

            // Regular string literal: "..."
            if b == b'"' {
                let start = i;
                let content_start = i + 1;
                i += 1;
                let mut content_end = len;
                while i < len {
                    let c = bytes[i];
                    if c == b'\n' {
                        code[i] = b'\n';
                        line_starts.push(i + 1);
                        i += 1;
                        continue;
                    }
                    if c == b'\\' && i + 1 < len {
                        if bytes[i + 1] == b'\n' {
                            code[i + 1] = b'\n';
                            line_starts.push(i + 2);
                        }
                        i += 2;
                        continue;
                    }
                    if c == b'"' {
                        content_end = i;
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                code[start] = b'"';
                if content_end < len {
                    code[content_end] = b'"';
                }
                strings.push(StringLiteral {
                    start,
                    end: i,
                    content_start,
                    content_end,
                });
                continue;
            }

            // Char literal: '...'
            if b == b'\'' {
                let start = i;
                code[start] = b'\'';
                i += 1;
                while i < len {
                    let c = bytes[i];
                    if c == b'\n' {
                        code[i] = b'\n';
                        line_starts.push(i + 1);
                        i += 1;
                        break;
                    }
                    if c == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if c == b'\'' {
                        code[i] = b'\'';
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }

            code[i] = b;
            i += 1;
        }

        Self {
            code,
            strings,
            line_starts,
        }
    }

    fn line_col(&self, source: &str, byte_offset: usize) -> (u32, u32) {
        let clamped = byte_offset.min(source.len());
        let line_idx = self.line_starts.partition_point(|&s| s <= clamped).saturating_sub(1);
        let line_start = self.line_starts[line_idx];
        let col = source
            .get(line_start..clamped)
            .map_or(1, |slice| slice.chars().count() as u32 + 1);
        (line_idx as u32 + 1, col)
    }

    fn string_at_index(&self, idx: usize) -> Option<StringLiteral> {
        self.strings.get(idx).copied()
    }

    fn find_string_starting_at(&self, pos: usize) -> Option<usize> {
        self.strings
            .binary_search_by_key(&pos, |s| s.start)
            .ok()
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn skip_ws_back(bytes: &[u8], mut i: usize) -> usize {
    while i > 0 && bytes[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    i
}

fn find_bytes(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from + needle.len() > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|rel| from + rel)
}

fn find_matching_delim(bytes: &[u8], open_pos: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_pos;
    while i < bytes.len() {
        let b = bytes[i];
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn skip_trailing_qualifiers(bytes: &[u8], mut i: usize) -> usize {
    loop {
        i = skip_ws(bytes, i);
        if i >= bytes.len() {
            return i;
        }
        if bytes[i] == b'[' && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            if let Some(end) = find_bytes(bytes, b"]]", i + 2) {
                i = end + 2;
                continue;
            }
            return i;
        }
        let start = i;
        while i < bytes.len() && is_ident_byte(bytes[i]) {
            i += 1;
        }
        if i == start {
            return i;
        }
        let word = &bytes[start..i];
        match word {
            b"const" | b"volatile" | b"override" | b"final" | b"throw" | b"noexcept"
            | b"__attribute__" => {
                let next = skip_ws(bytes, i);
                if next < bytes.len() && bytes[next] == b'(' {
                    if let Some(close) = find_matching_delim(bytes, next, b'(', b')') {
                        i = close + 1;
                    } else {
                        return i;
                    }
                }
            }
            _ => return start,
        }
    }
}

fn looks_like_declaration_prefix(prefix: &[u8]) -> bool {
    let end = skip_ws_back(prefix, prefix.len());
    if end == 0 {
        return false;
    }
    let last = prefix[end - 1];
    if matches!(last, b'*' | b'&' | b'>') {
        return true;
    }
    if !is_ident_byte(last) {
        return false;
    }
    let mut start = end;
    while start > 0 && is_ident_byte(prefix[start - 1]) {
        start -= 1;
    }
    let prev = &prefix[start..end];
    !matches!(prev, b"return" | b"case" | b"co_return" | b"goto" | b"throw" | b"new" | b"delete")
}

fn find_mangled_exports(
    source: &str,
    lexed: &LexedCpp,
    path: &Path,
    mangled_names: &[String],
    hits: &mut Vec<JniCppHit>,
) {
    let code = &lexed.code;
    for name in mangled_names {
        if name.is_empty() {
            continue;
        }
        let needle = name.as_bytes();
        let mut from = 0usize;
        while let Some(pos) = find_bytes(code, needle, from) {
            from = pos + needle.len();
            if pos > 0 && is_ident_byte(code[pos - 1]) {
                continue;
            }
            let mut end = pos + needle.len();
            // Handle JNI overloaded signature suffix: Java_pkg_Cls_method__<encodedSig>
            if code[end..].starts_with(b"__") {
                let sig_start = end + 2;
                let mut sig_end = sig_start;
                while sig_end < code.len() && is_ident_byte(code[sig_end]) {
                    sig_end += 1;
                }
                if sig_end == sig_start {
                    continue;
                }
                end = sig_end;
            } else if end < code.len() && is_ident_byte(code[end]) {
                continue;
            }

            let open_paren = skip_ws(code, end);
            if open_paren >= code.len() || code[open_paren] != b'(' {
                continue;
            }

            let matched = if let Some(close_paren) = find_matching_delim(code, open_paren, b'(', b')')
            {
                let after = skip_trailing_qualifiers(code, close_paren + 1);
                if after < code.len() && code[after] == b'{' {
                    true
                } else {
                    (after >= code.len() || code[after] == b';')
                        && looks_like_declaration_prefix(&code[..pos])
                }
            } else {
                // Truncated parameter list at EOF; accept if prefixed by a declaration token.
                looks_like_declaration_prefix(&code[..pos])
            };

            if matched {
                let (line, col) = lexed.line_col(source, pos);
                hits.push(JniCppHit {
                    path: path.to_path_buf(),
                    line,
                    col,
                    matched_form: JniMatchForm::MangledExport,
                });
            }
        }
    }
}

/// Read one or more adjacent string literals starting at `pos` (after whitespace),
/// returning the concatenated content and the byte position right after the last literal.
fn read_adjacent_strings(source: &str, lexed: &LexedCpp, mut pos: usize) -> Option<(String, usize)> {
    let mut combined = String::new();
    let mut found_any = false;
    loop {
        pos = skip_ws(lexed.code.as_slice(), pos);
        let Some(idx) = lexed.find_string_starting_at(pos) else {
            break;
        };
        let lit = lexed.string_at_index(idx)?;
        combined.push_str(lit.content(source));
        pos = lit.end;
        found_any = true;
    }
    found_any.then_some((combined, pos))
}

fn is_jni_signature(sig: &str) -> bool {
    sig.starts_with('(') && sig.contains(')')
}

fn match_designated_field_before(code: &[u8], pos: usize, field: &[u8]) -> Option<usize> {
    let eq = skip_ws_back(code, pos);
    if eq == 0 || code[eq - 1] != b'=' {
        return None;
    }
    let name_end = skip_ws_back(code, eq - 1);
    if name_end < field.len() + 1 {
        return None;
    }
    let name_start = name_end - field.len();
    if &code[name_start..name_end] == field && code[name_start - 1] == b'.' {
        Some(skip_ws_back(code, name_start - 1))
    } else {
        None
    }
}

fn skip_optional_designated_field(code: &[u8], pos: usize, field: &[u8]) -> usize {
    let cur = skip_ws(code, pos);
    if cur < code.len()
        && code[cur] == b'.'
        && code[cur + 1..].starts_with(field)
    {
        let after_name = skip_ws(code, cur + 1 + field.len());
        if after_name < code.len() && code[after_name] == b'=' {
            return skip_ws(code, after_name + 1);
        }
    }
    cur
}

fn find_brace_native_method_entries(
    source: &str,
    lexed: &LexedCpp,
    path: &Path,
    method: &str,
    hits: &mut Vec<JniCppHit>,
) {
    let code = &lexed.code;
    for lit in &lexed.strings {
        if lit.content(source) != method {
            continue;
        }
        // Preceded by `{` or `{ .name =`
        let before = skip_ws_back(code, lit.start);
        let brace_pos = if before > 0 && code[before - 1] == b'{' {
            before - 1
        } else if let Some(b) = match_designated_field_before(code, lit.start, b"name")
            && b > 0
            && code[b - 1] == b'{'
        {
            b - 1
        } else {
            continue;
        };

        let Some(close_brace) = find_matching_delim(code, brace_pos, b'{', b'}') else {
            continue;
        };

        // Expect `,` then JNI signature string literal(s) (optionally `.signature =`).
        let comma1 = skip_ws(code, lit.end);
        if comma1 >= close_brace || code[comma1] != b',' {
            continue;
        }
        let sig_pos = skip_optional_designated_field(code, comma1 + 1, b"signature");
        let Some((sig, after_sig)) = read_adjacent_strings(source, lexed, sig_pos) else {
            continue;
        };
        if !is_jni_signature(&sig) {
            continue;
        }

        // Expect `,` then a non-empty function pointer expression before `}`.
        let comma2 = skip_ws(code, after_sig);
        if comma2 >= close_brace || code[comma2] != b',' {
            continue;
        }
        let fn_start = skip_ws(code, comma2 + 1);
        if fn_start >= close_brace {
            continue;
        }

        let (line, col) = lexed.line_col(source, lit.start);
        hits.push(JniCppHit {
            path: path.to_path_buf(),
            line,
            col,
            matched_form: JniMatchForm::NativeMethodTable,
        });
    }
}

fn is_preprocessor_define_line(code: &[u8], pos: usize) -> bool {
    let mut line_start = pos;
    while line_start > 0 && code[line_start - 1] != b'\n' {
        line_start -= 1;
    }
    let after_ws = skip_ws(code, line_start);
    if after_ws >= code.len() || code[after_ws] != b'#' {
        return false;
    }
    let dir_start = skip_ws(code, after_ws + 1);
    code[dir_start..].starts_with(b"define")
}

fn find_make_jni_native_method_entries(
    source: &str,
    lexed: &LexedCpp,
    path: &Path,
    method: &str,
    hits: &mut Vec<JniCppHit>,
) {
    let code = &lexed.code;
    for macro_name in MAKE_JNI_MACROS {
        let needle = macro_name.as_bytes();
        let mut from = 0usize;
        while let Some(pos) = find_bytes(code, needle, from) {
            from = pos + needle.len();
            if pos > 0 && is_ident_byte(code[pos - 1]) {
                continue;
            }
            if is_preprocessor_define_line(code, pos) {
                continue;
            }
            let end = pos + needle.len();
            if end < code.len() && is_ident_byte(code[end]) {
                continue;
            }
            let open_paren = skip_ws(code, end);
            if open_paren >= code.len() || code[open_paren] != b'(' {
                continue;
            }
            let Some(close_paren) = find_matching_delim(code, open_paren, b'(', b')') else {
                continue;
            };

            let arg1_pos = skip_ws(code, open_paren + 1);
            let Some(idx) = lexed.find_string_starting_at(arg1_pos) else {
                continue;
            };
            let Some(lit) = lexed.string_at_index(idx) else {
                continue;
            };
            if lit.content(source) != method {
                continue;
            }

            let comma1 = skip_ws(code, lit.end);
            if comma1 >= close_paren || code[comma1] != b',' {
                continue;
            }
            let Some(comma2) = find_top_level_comma(code, comma1 + 1, close_paren) else {
                continue;
            };
            let fn_start = skip_ws(code, comma2 + 1);
            if fn_start >= close_paren {
                continue;
            }

            let (line, col) = lexed.line_col(source, lit.start);
            hits.push(JniCppHit {
                path: path.to_path_buf(),
                line,
                col,
                matched_form: JniMatchForm::NativeMethodTable,
            });
        }
    }
}

fn find_top_level_comma(code: &[u8], start: usize, end: usize) -> Option<usize> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < end {
        match code[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b',' if paren == 0 && bracket == 0 && brace == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_native_method_macro_entries(
    source: &str,
    lexed: &LexedCpp,
    path: &Path,
    method: &str,
    hits: &mut Vec<JniCppHit>,
) {
    let code = &lexed.code;
    for macro_name in NATIVE_METHOD_MACROS {
        let needle = macro_name.as_bytes();
        let mut from = 0usize;
        while let Some(pos) = find_bytes(code, needle, from) {
            from = pos + needle.len();
            if pos > 0 && is_ident_byte(code[pos - 1]) {
                continue;
            }
            if is_preprocessor_define_line(code, pos) {
                continue;
            }
            let end = pos + needle.len();
            if end < code.len() && is_ident_byte(code[end]) {
                continue;
            }
            let open_paren = skip_ws(code, end);
            if open_paren >= code.len() || code[open_paren] != b'(' {
                continue;
            }
            let Some(close_paren) = find_matching_delim(code, open_paren, b'(', b')') else {
                continue;
            };

            // Arg 1: class name
            let Some(comma1) = find_top_level_comma(code, open_paren + 1, close_paren) else {
                continue;
            };
            if skip_ws(code, open_paren + 1) >= comma1 {
                continue;
            }

            // Arg 2: method name (identifier or string literal)
            let arg2_start = skip_ws(code, comma1 + 1);
            let Some(comma2) = find_top_level_comma(code, arg2_start, close_paren) else {
                continue;
            };
            let arg2_end = skip_ws_back(code, comma2);
            if arg2_start >= arg2_end {
                continue;
            }

            let matched = if let Some(idx) = lexed.find_string_starting_at(arg2_start)
                && let Some(lit) = lexed.string_at_index(idx)
                && lit.end == arg2_end
            {
                lit.content(source) == method
            } else {
                &code[arg2_start..arg2_end] == method.as_bytes()
            };
            if !matched {
                continue;
            }

            // Arg 3: signature must be non-empty.
            let sig_start = skip_ws(code, comma2 + 1);
            if sig_start >= close_paren {
                continue;
            }

            let (line, col) = lexed.line_col(source, arg2_start);
            hits.push(JniCppHit {
                path: path.to_path_buf(),
                line,
                col,
                matched_form: JniMatchForm::NativeMethodTable,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "jni_to_cpp_test_{}_{}_{}",
                std::process::id(),
                label,
                id
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn jni_escape_handles_spec_sequences_and_utf16() {
        assert_eq!(jni_escape("plain123"), "plain123");
        assert_eq!(jni_escape("a_b"), "a_1b");
        assert_eq!(jni_escape("Ljava/lang/String;"), "Ljava_0002flang_0002fString_2");
        assert_eq!(jni_escape("[I"), "_3I");
        assert_eq!(jni_escape("Outer$Inner"), "Outer_00024Inner");
        // BMP non-ASCII: é (U+00E9) and 中 (U+4E2D)
        assert_eq!(jni_escape("café"), "caf_000e9");
        assert_eq!(jni_escape("中"), "_04e2d");
        // Supplementary plane char (UTF-16 surrogate pair): U+1F600 -> D83D DE00
        assert_eq!(jni_escape("😀"), "_0d83d_0de00");
        // Lowercase hex check
        assert_eq!(jni_escape("A_B;C[D$E"), "A_1B_2C_3D_00024E");
    }

    #[test]
    fn jni_symbol_names_formats_packages_nested_classes_and_edge_cases() {
        assert_eq!(
            jni_symbol_names(Some("com.example.app"), "MainActivity", "native_init"),
            vec!["Java_com_example_app_MainActivity_native_1init"]
        );
        assert_eq!(
            jni_symbol_names(Some("com/example/app"), "Foo", "bar"),
            vec!["Java_com_example_app_Foo_bar"]
        );
        assert_eq!(
            jni_symbol_names(None, "Foo", "bar"),
            vec!["Java_Foo_bar"]
        );
        assert_eq!(
            jni_symbol_names(Some(""), "Foo", "bar"),
            vec!["Java_Foo_bar"]
        );
        assert_eq!(
            jni_symbol_names(Some("com.example"), "Outer.Inner", "compute"),
            vec![
                "Java_com_example_Outer_00024Inner_compute",
                "Java_com_example_Outer_Inner_compute",
            ]
        );
        assert_eq!(
            jni_symbol_names(Some("com.example"), "Outer.Mid.Inner", "run"),
            vec![
                "Java_com_example_Outer_00024Mid_00024Inner_run",
                "Java_com_example_Outer_Mid_Inner_run",
            ]
        );
        assert_eq!(
            jni_symbol_names(Some("com.example"), "Outer$Inner", "run"),
            vec!["Java_com_example_Outer_00024Inner_run"]
        );
        assert_eq!(
            jni_symbol_names(Some("com.my_pkg"), "Foo_Bar", "do_work"),
            vec!["Java_com_my_1pkg_Foo_1Bar_do_1work"]
        );
        assert!(jni_symbol_names(Some("com.example"), "", "bar").is_empty());
        assert!(jni_symbol_names(Some("com.example"), "Foo", "").is_empty());
    }

    #[test]
    fn search_cpp_source_finds_mangled_exports_and_skips_comments_and_strings() {
        let src = r#"// JNIEXPORT void JNICALL Java_com_example_Foo_bar(JNIEnv*, jobject) {}
/*
 * Java_com_example_Foo_bar(JNIEnv* env, jobject thiz) {}
 */
const char* kLog = "Java_com_example_Foo_bar(env, obj)";
const char* kRaw = R"tag(Java_com_example_Foo_bar(env, obj))tag";
void my_Java_com_example_Foo_bar(JNIEnv* env) {}
void Java_com_example_Foo_barExtra(JNIEnv* env) {}
void Java_com_example_Foo_bar_1extra(JNIEnv* env) {}
void caller(JNIEnv* env, jobject obj) {
    return Java_com_example_Foo_bar(env, obj);
}
extern "C" JNIEXPORT jint JNICALL
Java_com_example_Foo_bar(JNIEnv* env, jobject thiz) {
    return 42;
}
extern "C" JNIEXPORT void JNICALL Java_com_example_Foo_bar__Ljava_lang_String_2(JNIEnv* env, jobject thiz, jstring s) {}
extern "C" JNIEXPORT void JNICALL Java_com_example_Foo_bar(JNIEnv* env, jobject thiz);
"#;
        let names = jni_symbol_names(Some("com.example"), "Foo", "bar");
        let hits = search_cpp_source(src, Path::new("foo.cpp"), &names, "bar");
        assert_eq!(
            hits,
            vec![
                JniCppHit {
                    path: PathBuf::from("foo.cpp"),
                    line: 14,
                    col: 1,
                    matched_form: JniMatchForm::MangledExport,
                },
                JniCppHit {
                    path: PathBuf::from("foo.cpp"),
                    line: 17,
                    col: 35,
                    matched_form: JniMatchForm::MangledExport,
                },
                JniCppHit {
                    path: PathBuf::from("foo.cpp"),
                    line: 18,
                    col: 35,
                    matched_form: JniMatchForm::MangledExport,
                },
            ]
        );
    }

    #[test]
    fn search_cpp_source_finds_nested_class_exports() {
        let src = "JNIEXPORT void JNICALL Java_com_example_Outer_00024Inner_ping(JNIEnv* env, jclass cls) {}\n";
        let names = jni_symbol_names(Some("com.example"), "Outer.Inner", "ping");
        let hits = search_cpp_source(src, Path::new("inner.c"), &names, "ping");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 1);
        assert_eq!(hits[0].col, 24);
        assert_eq!(hits[0].matched_form, JniMatchForm::MangledExport);
    }

    #[test]
    fn search_cpp_source_finds_brace_native_method_table_entries() {
        let src = r#"
// { "nativeDoWork", "(I)V", (void*)nativeDoWork },
const char* msg = "{ \"nativeDoWork\", \"(I)V\", (void*)nativeDoWork }";
static const JNINativeMethod kNonMatch[] = {
    { "nativeDoWork", "not_a_sig", (void*)bad },
    { "nativeDoWork", "()V" },
};
static const JNINativeMethod gMethods[] = {
    { "nativeDoWork", "(ILjava/lang/String;)Z", (void*)nativeDoWork },
    {
        "nativeDoWork",
        "(" "Ljava/lang/String;" ")V",
        reinterpret_cast<void*>(nativeDoWorkStr)
    },
    { .name = "nativeDoWork", .signature = "()V", .fnPtr = (void*)nativeDoWorkZero },
};
"#;
        let hits = search_cpp_source(src, Path::new("reg.cpp"), &[], "nativeDoWork");
        assert_eq!(
            hits,
            vec![
                JniCppHit {
                    path: PathBuf::from("reg.cpp"),
                    line: 9,
                    col: 7,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
                JniCppHit {
                    path: PathBuf::from("reg.cpp"),
                    line: 11,
                    col: 9,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
                JniCppHit {
                    path: PathBuf::from("reg.cpp"),
                    line: 15,
                    col: 15,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
            ]
        );
    }

    #[test]
    fn search_cpp_source_finds_make_jni_and_native_method_macros() {
        let src = r#"#define NATIVE_METHOD(cls, name, sig) { #name, sig, (void*)cls##_##name }
// NATIVE_METHOD(Foo, bar, "()V"),
// MAKE_JNI_NATIVE_METHOD("bar", "()V", Foo_bar),
static const JNINativeMethod gMethods[] = {
    MAKE_JNI_NATIVE_METHOD("bar", "(I)V", Foo_bar),
    NATIVE_METHOD(Foo, bar, "()V"),
    FAST_NATIVE_METHOD(Foo, bar, "(I)I"),
    OVERLOADED_NATIVE_METHOD(Foo, bar, "(J)V", Foo_bar_J),
    NATIVE_METHOD(Foo, barBaz, "()V"),
    NATIVE_METHOD(Foo, "bar", "()Z"),
};
"#;
        let hits = search_cpp_source(src, Path::new("macros.cpp"), &[], "bar");
        assert_eq!(
            hits,
            vec![
                JniCppHit {
                    path: PathBuf::from("macros.cpp"),
                    line: 5,
                    col: 28,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
                JniCppHit {
                    path: PathBuf::from("macros.cpp"),
                    line: 6,
                    col: 24,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
                JniCppHit {
                    path: PathBuf::from("macros.cpp"),
                    line: 7,
                    col: 29,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
                JniCppHit {
                    path: PathBuf::from("macros.cpp"),
                    line: 8,
                    col: 35,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
                JniCppHit {
                    path: PathBuf::from("macros.cpp"),
                    line: 10,
                    col: 24,
                    matched_form: JniMatchForm::NativeMethodTable,
                },
            ]
        );
    }

    #[test]
    fn search_cpp_source_handles_unicode_columns_and_crlf() {
        let src = "/* 中文注释 */\r\n/* 前缀 */ extern \"C\" void Java_com_example_Foo_bar(JNIEnv* e) {}\r\n";
        let names = jni_symbol_names(Some("com.example"), "Foo", "bar");
        let hits = search_cpp_source(src, Path::new("u.cpp"), &names, "bar");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
        // "/* 前缀 */ extern \"C\" void " is 25 Unicode chars -> col 26
        assert_eq!(hits[0].col, 26);
    }

    #[test]
    fn search_cpp_source_handles_char_literals_with_quotes() {
        let src = "char q = '\"';\nJNIEXPORT void JNICALL Java_com_example_Foo_bar(JNIEnv* e) {}\n";
        let names = jni_symbol_names(Some("com.example"), "Foo", "bar");
        let hits = search_cpp_source(src, Path::new("q.c"), &names, "bar");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
    }

    #[test]
    fn scan_jni_dir_filters_extensions_and_skipped_dirs() {
        let tmp = TempDir::new("filter");
        let root = tmp.path();

        for d in ["src", "inc", "out", ".git", "prebuilts", "node_modules"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let mangled = jni_symbol_names(Some("com.example"), "Demo", "run");
        let def = "JNIEXPORT void JNICALL Java_com_example_Demo_run(JNIEnv* env, jobject obj) {}\n";
        let table = "static JNINativeMethod m[] = { { \"run\", \"()V\", (void*)runImpl } };\n";

        // Matching extensions
        fs::write(root.join("src/a.c"), def).unwrap();
        fs::write(root.join("src/b.cc"), def).unwrap();
        fs::write(root.join("src/c.cpp"), table).unwrap();
        fs::write(root.join("src/d.cxx"), def).unwrap();
        fs::write(root.join("inc/e.h"), def).unwrap();
        fs::write(root.join("inc/f.hpp"), def).unwrap();

        // Ignored extensions
        fs::write(root.join("src/ignore.java"), def).unwrap();
        fs::write(root.join("src/ignore.txt"), def).unwrap();
        fs::write(root.join("src/ignore.rs"), def).unwrap();

        // Skipped directories
        for d in ["out", ".git", "prebuilts", "node_modules"] {
            fs::write(root.join(d).join("skip.cpp"), def).unwrap();
        }

        let hits = scan_jni_dir(root, &mangled, "run", 100, || false);
        let mut files: Vec<&str> = hits
            .iter()
            .map(|h| h.path.file_name().unwrap().to_str().unwrap())
            .collect();
        files.sort();
        assert_eq!(files, vec!["a.c", "b.cc", "c.cpp", "d.cxx", "e.h", "f.hpp"]);
        assert!(hits.iter().any(|h| h.matched_form == JniMatchForm::MangledExport));
        assert!(hits.iter().any(|h| h.matched_form == JniMatchForm::NativeMethodTable));
    }

    #[test]
    fn scan_jni_dir_respects_max_files_and_cancellation() {
        let tmp = TempDir::new("limits");
        let root = tmp.path();
        fs::create_dir_all(root.join("sub")).unwrap();
        let mangled = jni_symbol_names(Some("com.example"), "Demo", "run");
        let def = "JNIEXPORT void JNICALL Java_com_example_Demo_run(JNIEnv* env, jobject obj) {}\n";
        for i in 0..5 {
            fs::write(root.join("sub").join(format!("f{i}.cpp")), def).unwrap();
        }

        let capped = scan_jni_dir(root, &mangled, "run", 2, || false);
        assert_eq!(capped.len(), 2);

        let zero = scan_jni_dir(root, &mangled, "run", 0, || false);
        assert!(zero.is_empty());

        let canceled = scan_jni_dir(root, &mangled, "run", 100, || true);
        assert!(canceled.is_empty());
    }
}
