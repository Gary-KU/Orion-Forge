//! Lightweight, line-local lexers. The active palette resolves the token colors.
//! The rendering contract is lossless: joining all spans restores the input.
mod fallback;
pub use fallback::highlight_for_path;

pub(super) const TEXT: u32 = 0xd7dfeb;
pub(super) const KEYWORD: u32 = 0xd4a0ff;
pub(super) const STORAGE: u32 = 0x569cd6;
pub(super) const TYPE: u32 = 0x66d8cb;
pub(super) const MACRO: u32 = 0x4fc1ff;
pub(super) const FUNCTION: u32 = 0x83c5ff;
pub(super) const FIELD: u32 = 0x9cdcfe;
pub(super) const STRING: u32 = 0xaad994;
pub(super) const NUMBER: u32 = 0xf3bb87;
pub const COMMENT: u32 = 0x8298ad;

fn word_color(word: &str, tail: &str) -> u32 {
    match word {
        "as" | "async" | "await" | "break" | "const" | "continue" | "crate" | "dyn" | "else"
        | "enum" | "extern" | "fn" | "for" | "if" | "impl" | "in" | "let" | "loop" | "match"
        | "mod" | "move" | "mut" | "pub" | "ref" | "return" | "self" | "static" | "struct"
        | "super" | "trait" | "type" | "unsafe" | "use" | "where" | "while" | "and" | "assert"
        | "class" | "def" | "del" | "elif" | "except" | "finally" | "from" | "global"
        | "import" | "is" | "lambda" | "nonlocal" | "not" | "or" | "pass" | "raise" | "try"
        | "with" | "yield" | "auto" | "case" | "catch" | "constexpr" | "default" | "delete"
        | "do" | "friend" | "inline" | "namespace" | "new" | "noexcept" | "operator"
        | "override" | "private" | "protected" | "public" | "sizeof" | "switch" | "template"
        | "this" | "throw" | "typedef" | "typename" | "union" | "using" | "virtual"
        | "volatile" => KEYWORD,
        "bool" | "char" | "double" | "float" | "int" | "long" | "short" | "signed" | "unsigned"
        | "void" | "str" | "usize" | "isize" | "i8" | "i16" | "i32" | "i64" | "i128" | "u8"
        | "u16" | "u32" | "u64" | "u128" | "f32" | "f64" => TYPE,
        "true" | "false" | "True" | "False" | "None" | "nullptr" | "NULL" => NUMBER,
        _ if tail.trim_start().starts_with(['(', '!']) => FUNCTION,
        _ if word.starts_with(char::is_uppercase) => TYPE,
        _ => TEXT,
    }
}

fn quoted_len(input: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in input.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return i + 1;
        }
    }
    input.len()
}

fn token(input: &str, first: char) -> (usize, u32) {
    if input.starts_with("//") {
        return (input.len(), COMMENT);
    }
    if let Some(rest) = input.strip_prefix("/*") {
        return (rest.find("*/").map_or(input.len(), |i| i + 4), COMMENT);
    }
    if let Some(rest) = input.strip_prefix('#') {
        let n = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        return match &rest[..n] {
            "include" | "define" | "ifdef" | "ifndef" | "if" | "else" | "elif" | "endif"
            | "undef" | "pragma" | "error" => (1 + n, KEYWORD),
            "" if rest.starts_with('[') || rest.starts_with("![") => (1, KEYWORD),
            _ => (input.len(), COMMENT),
        };
    }
    if matches!(first, '\'' | '"') {
        return (quoted_len(input, first), STRING);
    }
    if first.is_ascii_digit() {
        let n = input
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(input.len());
        if input[n..].starts_with('.')
            && input.as_bytes().get(n + 1).is_some_and(u8::is_ascii_digit)
        {
            let tail = &input[n + 1..];
            let decimal = tail
                .find(|c: char| !c.is_ascii_digit() && c != '_')
                .unwrap_or(tail.len());
            return (n + 1 + decimal, NUMBER);
        }
        return (n, NUMBER);
    }
    if first == '_' || first.is_alphabetic() {
        let n = input
            .find(|c: char| c != '_' && !c.is_alphanumeric())
            .unwrap_or(input.len());
        return (n, word_color(&input[..n], &input[n..]));
    }
    (first.len_utf8(), TEXT)
}

pub fn highlight(line: &str) -> Vec<(String, u32)> {
    lex(line, token)
}

fn lex(mut line: &str, mut next: impl FnMut(&str, char) -> (usize, u32)) -> Vec<(String, u32)> {
    let mut runs: Vec<(String, u32)> = Vec::new();
    while let Some(first) = line.chars().next() {
        let (len, color) = next(line, first);
        debug_assert!(len > 0 && line.is_char_boundary(len));
        let (text, rest) = line.split_at(len);
        match runs.last_mut() {
            Some((existing, previous)) if *previous == color => existing.push_str(text),
            _ => runs.push((text.to_owned(), color)),
        }
        line = rest;
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstructs_unicode_input_and_coalesces_neighbors() {
        for line in [
            "",
            "  let π = 2.5; // 🦀",
            "#include <iostream>",
            "def 测试(a): # note",
            "x /* comment */ + 4",
        ] {
            let runs = highlight(line);
            assert_eq!(
                runs.iter().map(|(s, _)| s.as_str()).collect::<String>(),
                line
            );
            assert!(runs.windows(2).all(|pair| pair[0].1 != pair[1].1));
        }
    }

    #[test]
    fn comments_inside_strings_are_not_comments() {
        let runs = highlight(r##"fn f() { let url = "x\"//y#"; } // done"##);
        assert_eq!(runs[0], ("fn".to_owned(), KEYWORD));
        assert_eq!(runs[2], ("f".to_owned(), FUNCTION));
        assert!(runs.contains(&(r##""x\"//y#""##.to_owned(), STRING)));
        assert_eq!(runs.last().unwrap(), &("// done".to_owned(), COMMENT));
        assert_eq!(highlight("# comment")[0].1, COMMENT);
        assert_eq!(highlight("#include <string>")[0].1, KEYWORD);
    }
}
