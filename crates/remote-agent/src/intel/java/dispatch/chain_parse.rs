//! Multi-line fluent receiver-chain parsing and method return-type extraction.

use super::lex::{
    MAX_SIG_LOOKAHEAD_LINES, extract_kotlin_annotated_type, extract_type_before_ident,
    has_java_method_terminator, is_java_ident_byte, is_java_ident_start, is_non_type_keyword,
    strip_comments_and_strings,
};

const MAX_CHAIN_CALLS: usize = 6;
const MAX_CHAIN_SCAN_BYTES: usize = 8 * 1024;
const MAX_CHAIN_SCAN_LINES: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) struct ReceiverChain {
    pub(in super::super) base: String,
    pub(in super::super) calls: Vec<String>,
}

fn ident_start_in_line(line: &str, byte_col: usize) -> Option<usize> {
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
    Some(start)
}

fn skip_ws_back(bytes: &[u8], mut i: usize) -> usize {
    while i > 0 && bytes[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    i
}

fn consume_dot_back(bytes: &[u8], i: usize) -> Option<usize> {
    let i = skip_ws_back(bytes, i);
    if i == 0 || bytes[i - 1] != b'.' {
        return None;
    }
    let mut i = i - 1;
    // Allow Kotlin safe-call `?.`.
    if i > 0 && bytes[i - 1] == b'?' {
        i -= 1;
    }
    Some(i)
}

fn skip_balanced_parens_back(bytes: &[u8], mut i: usize) -> Option<usize> {
    if i == 0 || bytes[i - 1] != b')' {
        return None;
    }
    let mut depth = 0usize;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn read_ident_back(s: &str, i: usize) -> Option<(usize, &str)> {
    let bytes = s.as_bytes();
    let end = i;
    let mut start = i;
    while start > 0 && is_java_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start == end || !is_java_ident_start(bytes[start]) {
        return None;
    }
    s.get(start..end).map(|tok| (start, tok))
}

/// Extract a fluent/chained receiver path immediately preceding `.` or `?.`
/// across lines, comments, and balanced `(...)` call arguments.
pub(in super::super) fn extract_receiver_chain(
    text: &str,
    row: usize,
    byte_col: usize,
) -> Option<ReceiverChain> {
    let mut line_start = 0usize;
    let mut target_line = "";
    for (idx, line) in text.split('\n').enumerate() {
        if idx == row {
            target_line = line.trim_end_matches('\r');
            break;
        }
        line_start += line.len() + 1;
    }
    let ident_start = ident_start_in_line(target_line, byte_col)?;
    let target_start = (line_start + ident_start).min(text.len());
    if !text.is_char_boundary(target_start) {
        return None;
    }

    let mut window_start = target_start.saturating_sub(MAX_CHAIN_SCAN_BYTES);
    while window_start < target_start && !text.is_char_boundary(window_start) {
        window_start += 1;
    }
    // Snap forward to a line boundary when possible so leading `//` comments
    // are not truncated mid-line.
    if window_start > 0
        && text.as_bytes().get(window_start - 1) != Some(&b'\n')
        && let Some(nl) = text[window_start..target_start].find('\n')
        && window_start + nl < line_start
    {
        window_start += nl + 1;
    }
    // Also limit lookback line count.
    let window_text = &text[window_start..target_start];
    let mut nl_count = 0usize;
    let mut line_cut = 0usize;
    for (idx, b) in window_text.bytes().enumerate().rev() {
        if b == b'\n' {
            nl_count += 1;
            if nl_count > MAX_CHAIN_SCAN_LINES {
                line_cut = idx + 1;
                break;
            }
        }
    }
    let cleaned = strip_comments_and_strings(&window_text[line_cut..]);
    let bytes = cleaned.as_bytes();
    let mut i = consume_dot_back(bytes, bytes.len())?;

    let mut calls_rev = Vec::new();
    let base: String;
    loop {
        i = skip_ws_back(bytes, i);
        if i == 0 {
            return None;
        }
        if bytes[i - 1] == b')' {
            let open_paren = skip_balanced_parens_back(bytes, i)?;
            let before_paren = skip_ws_back(bytes, open_paren);
            let (id_start, name) = read_ident_back(&cleaned, before_paren)?;
            if is_non_type_keyword(name) {
                return None;
            }
            let before_id = skip_ws_back(bytes, id_start);
            if let Some(prev_dot) = consume_dot_back(bytes, before_id) {
                if calls_rev.len() >= MAX_CHAIN_CALLS {
                    return None;
                }
                calls_rev.push(name.to_owned());
                i = prev_dot;
                continue;
            }
            // Handle `new TypeName().method()`.
            if let Some((_, prev_kw)) = read_ident_back(&cleaned, before_id)
                && prev_kw == "new"
            {
                base = name.to_owned();
                break;
            }
            // Implicit `this.firstCall().secondCall()`.
            if calls_rev.len() >= MAX_CHAIN_CALLS {
                return None;
            }
            calls_rev.push(name.to_owned());
            base = "this".to_owned();
            break;
        }
        let (id_start, name) = read_ident_back(&cleaned, i)?;
        let before_id = skip_ws_back(bytes, id_start);
        // Reject chained field access (`a.b.c()`) so a field is not treated as a method.
        if consume_dot_back(bytes, before_id).is_some() {
            return None;
        }
        if is_non_type_keyword(name) && !matches!(name, "this" | "super") {
            return None;
        }
        base = name.to_owned();
        break;
    }

    calls_rev.reverse();
    Some(ReceiverChain {
        base,
        calls: calls_rev,
    })
}

fn prev_non_empty_line_str<'a>(lines: &[&'a str], idx: usize) -> Option<&'a str> {
    let mut cur = idx;
    for _ in 0..2 {
        if cur == 0 {
            return None;
        }
        cur -= 1;
        let trimmed = lines[cur].trim_end();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

fn extract_kotlin_return_type(
    lines: &[&str],
    start_idx: usize,
    open_paren: usize,
) -> Option<String> {
    let mut depth = 0usize;
    let mut closed = false;
    let last_idx = (start_idx + MAX_SIG_LOOKAHEAD_LINES).min(lines.len());
    for (line_idx, line) in lines.iter().enumerate().take(last_idx).skip(start_idx) {
        let bytes = line.as_bytes();
        let mut i = if line_idx == start_idx { open_paren } else { 0 };
        while i < bytes.len() {
            let b = bytes[i];
            if !closed {
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            closed = true;
                        }
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if b == b':' && bytes.get(i + 1).copied() != Some(b':') {
                return line.get(i + 1..).and_then(extract_kotlin_annotated_type);
            }
            return None;
        }
    }
    None
}

/// Extract the declared return type name of `method` from a Java or Kotlin source file.
pub(in super::super) fn extract_method_return_type(
    source: &str,
    method: &str,
    is_kotlin: bool,
) -> Option<String> {
    if method.is_empty() || is_non_type_keyword(method) {
        return None;
    }
    let cleaned = strip_comments_and_strings(source);
    let lines: Vec<&str> = cleaned.split('\n').collect();
    let needle = method.as_bytes();

    for (line_idx, line) in lines.iter().enumerate() {
        let bytes = line.as_bytes();
        let mut from = 0usize;
        while from + needle.len() <= bytes.len() {
            let Some(rel) = bytes[from..].windows(needle.len()).position(|w| w == needle) else {
                break;
            };
            let pos = from + rel;
            let end = pos + needle.len();
            from = pos + 1;

            let left_ok = pos == 0 || !is_java_ident_byte(bytes[pos - 1]);
            let right_ok = end == bytes.len() || !is_java_ident_byte(bytes[end]);
            if !left_ok || !right_ok {
                continue;
            }

            let mut after = end;
            while after < bytes.len() && matches!(bytes[after], b' ' | b'\t') {
                after += 1;
            }
            if bytes.get(after).copied() != Some(b'(') {
                continue;
            }

            let prefix = line[..pos].trim_end();
            if is_kotlin {
                let is_fun = prefix
                    .rsplit(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '$')))
                    .find(|tok| !tok.is_empty())
                    == Some("fun")
                    || (prefix.ends_with('.') && prefix.contains("fun "));
                if is_fun
                    && let Some(ret) = extract_kotlin_return_type(&lines, line_idx, after)
                {
                    return Some(ret);
                }
                continue;
            }

            if prefix.ends_with('.') || prefix.ends_with("::") {
                continue;
            }
            if !has_java_method_terminator(&lines, line_idx, after) {
                continue;
            }
            let ret_ty = if prefix.is_empty() {
                prev_non_empty_line_str(&lines, line_idx)
                    .and_then(|prev| extract_type_before_ident(prev, prev.len()))
            } else {
                extract_type_before_ident(line, pos)
            };
            if let Some(ty) = ret_ty {
                return Some(ty);
            }
        }
    }
    None
}
