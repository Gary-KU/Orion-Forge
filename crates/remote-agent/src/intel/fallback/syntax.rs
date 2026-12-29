use super::*;

pub(super) fn sanitize_signature(raw_line: &str) -> String {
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

pub(super) fn strip_comments_and_strings(text: &str) -> Vec<String> {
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

pub(super) fn is_macro_def(line: &str, symbol: &str) -> bool {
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

pub(super) fn is_type_def(code_lines: &[String], idx: usize, symbol: &str) -> bool {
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

pub(super) fn classify_func(
    code_lines: &[String],
    idx: usize,
    symbol: &str,
    is_header: bool,
) -> Option<u8> {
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
