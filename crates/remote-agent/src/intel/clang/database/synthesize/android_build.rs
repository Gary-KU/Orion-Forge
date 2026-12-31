use super::super::{MAX_BUILD_FILE_BYTES, canonical};
use std::{fs::File, io::Read, path::Path};

#[derive(Debug)]
enum BpToken {
    Ident(String),
    Str(String),
    Colon,
    LBracket,
    RBracket,
    Plus,
    Other,
}

fn lex_android_bp(src: &str) -> Vec<BpToken> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'"' {
            i += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let Some(ch) = src[i + 1..].chars().next() else {
                        break;
                    };
                    match ch {
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        _ => {
                            s.push('\\');
                            s.push(ch);
                        }
                    }
                    i += 1 + ch.len_utf8();
                } else {
                    let Some(ch) = src[i..].chars().next() else {
                        break;
                    };
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            tokens.push(BpToken::Str(s));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(BpToken::Ident(src[start..i].to_owned()));
            continue;
        }
        match b {
            b':' => tokens.push(BpToken::Colon),
            b'[' => tokens.push(BpToken::LBracket),
            b']' => tokens.push(BpToken::RBracket),
            b'+' => tokens.push(BpToken::Plus),
            _ => tokens.push(BpToken::Other),
        }
        let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    tokens
}

pub(super) fn parse_android_bp(
    src: &str,
    lang: &str,
    local_includes: &mut Vec<String>,
    root_includes: &mut Vec<String>,
    raw_flags: &mut Vec<String>,
) {
    let tokens = lex_android_bp(src);
    let mut i = 0;
    while i < tokens.len() {
        let BpToken::Ident(key) = &tokens[i] else {
            i += 1;
            continue;
        };
        if !matches!(tokens.get(i + 1), Some(BpToken::Colon)) {
            i += 1;
            continue;
        }
        let target: Option<&mut Vec<String>> = match key.as_str() {
            "local_include_dirs" | "export_include_dirs" => Some(local_includes),
            "include_dirs" => Some(root_includes),
            "cflags" => Some(raw_flags),
            "cppflags" if lang != "c" => Some(raw_flags),
            "conlyflags" if lang == "c" => Some(raw_flags),
            _ => None,
        };
        let Some(target) = target else {
            i += 2;
            continue;
        };
        i += 2;
        while matches!(tokens.get(i), Some(BpToken::LBracket)) {
            i += 1;
            let mut depth = 1usize;
            while i < tokens.len() && depth > 0 {
                match &tokens[i] {
                    BpToken::LBracket => depth += 1,
                    BpToken::RBracket => depth -= 1,
                    BpToken::Str(s) if depth == 1 => target.push(s.clone()),
                    _ => {}
                }
                i += 1;
            }
            if matches!(tokens.get(i), Some(BpToken::Plus)) {
                i += 1;
            } else {
                break;
            }
        }
    }
}

fn strip_mk_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_mk_assignment(line: &str) -> Option<(&str, &str)> {
    let eq = line.find('=')?;
    let lhs_end = if eq > 0 && matches!(line.as_bytes()[eq - 1], b':' | b'+' | b'?') {
        eq - 1
    } else {
        eq
    };
    Some((&line[..lhs_end], &line[eq + 1..]))
}

pub(super) fn parse_android_mk(
    src: &str,
    mk_dir: &Path,
    root: &Path,
    lang: &str,
    local_includes: &mut Vec<String>,
    root_includes: &mut Vec<String>,
    raw_flags: &mut Vec<String>,
) {
    let Some(mk_dir_str) = mk_dir.to_str() else {
        return;
    };
    let Some(root_str) = root.to_str() else {
        return;
    };
    let mut logical_lines = Vec::new();
    let mut current = String::new();
    for raw_line in src.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(stripped) = line.strip_suffix('\\') {
            current.push_str(stripped);
            current.push(' ');
        } else {
            current.push_str(line);
            logical_lines.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        logical_lines.push(current);
    }

    for line in logical_lines {
        let trimmed = strip_mk_comment(&line).trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((lhs, rhs)) = split_mk_assignment(trimmed) else {
            continue;
        };
        let key = lhs.trim();
        let val = rhs.trim();
        if val.is_empty() {
            continue;
        }
        match key {
            "LOCAL_C_INCLUDES" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                for tok in tokens {
                    if let Some(rel) = tok
                        .strip_prefix("$(TOP)/")
                        .or_else(|| tok.strip_prefix("${TOP}/"))
                    {
                        if !rel.contains("$(") && !rel.contains("${") {
                            root_includes.push(rel.to_owned());
                        }
                        continue;
                    }
                    if tok == "$(TOP)" || tok == "${TOP}" {
                        root_includes.push(".".to_owned());
                        continue;
                    }
                    let expanded = tok
                        .replace("$(LOCAL_PATH)", mk_dir_str)
                        .replace("${LOCAL_PATH}", mk_dir_str)
                        .replace("$(TOP)", root_str)
                        .replace("${TOP}", root_str);
                    if expanded.contains("$(") || expanded.contains("${") {
                        continue;
                    }
                    if tok.contains("LOCAL_PATH") {
                        local_includes.push(expanded);
                    } else if tok.contains("TOP") {
                        root_includes.push(expanded);
                    } else {
                        root_includes.push(expanded.clone());
                        local_includes.push(expanded);
                    }
                }
            }
            "LOCAL_CFLAGS" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            "LOCAL_CPPFLAGS" if lang != "c" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            "LOCAL_CONLYFLAGS" if lang == "c" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            _ => {}
        }
    }
}

pub(super) fn read_build_file(root: &Path, path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let canon = canonical(path)?;
    if canon != path || !canon.starts_with(root) {
        return None;
    }
    let file = File::open(&canon).ok()?;
    let cap = meta.len().min(MAX_BUILD_FILE_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    file.take(MAX_BUILD_FILE_BYTES).read_to_end(&mut buf).ok()?;
    if forge_project::binary_or_private(&buf) {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}
