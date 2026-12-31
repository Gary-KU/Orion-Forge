//! Direct `Java_<pkg>_<Class>_<method>` JNI mangled export matching.

use std::path::Path;

use super::{
    JniCppHit, JniMatchForm,
    lexer::{LexedCpp, find_bytes, find_matching_delim, is_ident_byte, skip_ws, skip_ws_back},
};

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

pub(super) fn find_mangled_exports(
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
