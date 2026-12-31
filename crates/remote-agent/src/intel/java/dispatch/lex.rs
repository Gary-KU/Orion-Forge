//! Lexical helpers for comment/string stripping, Java/Kotlin identifiers, and type tokens.

pub(super) const MAX_SIG_LOOKAHEAD_LINES: usize = 8;

pub(super) fn strip_comments_and_strings(source: &str) -> String {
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

pub(super) fn is_java_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

pub(super) fn is_java_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

pub(super) fn is_non_type_keyword(word: &str) -> bool {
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

pub(super) fn clean_declared_type_token(raw: &str) -> Option<String> {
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

pub(super) fn extract_type_before_ident(line: &str, ident_start: usize) -> Option<String> {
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

pub(super) fn extract_kotlin_annotated_type(after_colon: &str) -> Option<String> {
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

pub(super) fn has_java_method_terminator(
    lines: &[&str],
    start_idx: usize,
    open_paren: usize,
) -> bool {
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
            if matches!(b, b'{' | b';') {
                return true;
            }
            let tail = &bytes[i..];
            return (tail.starts_with(b"throws")
                && tail.get(6).is_none_or(|c| !is_java_ident_byte(*c)))
                || (tail.starts_with(b"default")
                    && tail.get(7).is_none_or(|c| !is_java_ident_byte(*c)));
        }
    }
    false
}
