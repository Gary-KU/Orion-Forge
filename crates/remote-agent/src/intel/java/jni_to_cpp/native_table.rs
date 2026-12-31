//! Dynamic `JNINativeMethod` table and macro entry matching.

use std::path::Path;

use super::{
    JniCppHit, JniMatchForm,
    lexer::{LexedCpp, find_bytes, find_matching_delim, is_ident_byte, skip_ws, skip_ws_back},
};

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

pub(super) fn find_brace_native_method_entries(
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

pub(super) fn find_make_jni_native_method_entries(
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

pub(super) fn find_native_method_macro_entries(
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
