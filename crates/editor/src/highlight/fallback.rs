//! Stateless fallback for visible line fragments. No parsing across lines:
//! block comments, here-documents and fences only affect their own line.
use super::{
    COMMENT, FIELD, FUNCTION, KEYWORD, MACRO, NUMBER, STORAGE, STRING, TEXT, TYPE, highlight, lex,
    quoted_len,
};
use std::path::Path;

mod linux;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    C,
    Cpp,
    DeviceTree,
    Make,
    Kconfig,
    Defconfig,
    Python,
    Shell,
    Json,
    Toml,
    Yaml,
    Markdown,
}

impl Mode {
    fn detect(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let stem = name.split('.').next()?;
        if stem.eq_ignore_ascii_case("Makefile")
            || stem.eq_ignore_ascii_case("GNUmakefile")
            || stem.eq_ignore_ascii_case("Kbuild")
        {
            return Some(Self::Make);
        }
        if stem.eq_ignore_ascii_case("Kconfig") {
            return Some(Self::Kconfig);
        }
        if name.eq_ignore_ascii_case(".config")
            || name
                .rsplit('_')
                .next()
                .is_some_and(|tail| tail.eq_ignore_ascii_case("defconfig"))
        {
            return Some(Self::Defconfig);
        }
        if matches!(
            name,
            ".bashrc" | ".bash_profile" | ".bash_login" | ".profile" | ".zshrc" | ".zprofile"
        ) {
            return Some(Self::Shell);
        }
        let ext = path.extension()?.to_str()?;
        let is = |set: &[&str]| set.iter().any(|s| ext.eq_ignore_ascii_case(s));
        Some(
            if ext == "C"
                || is(&[
                    "cpp", "cxx", "cc", "c++", "hpp", "hxx", "hh", "h++", "ipp", "inl", "ino",
                ])
            {
                Self::Cpp
            } else if is(&["c", "h"]) {
                Self::C
            } else if is(&["dts", "dtsi", "dtso"]) {
                Self::DeviceTree
            } else if is(&["mk"]) {
                Self::Make
            } else if is(&["py", "pyi", "pyw"]) {
                Self::Python
            } else if is(&["sh", "bash", "zsh", "ksh"]) {
                Self::Shell
            } else if is(&["json", "jsonl", "ndjson"]) {
                Self::Json
            } else if is(&["toml"]) {
                Self::Toml
            } else if is(&["yaml", "yml"]) {
                Self::Yaml
            } else if is(&["md", "markdown", "mdown", "mdx"]) {
                Self::Markdown
            } else {
                return None;
            },
        )
    }
}

/// Color a visible fragment without expanding tabs or dropping any characters.
/// This is also safe to use while a Rust or CSS syntax snapshot is pending.
pub fn highlight_for_path(path: &Path, line: &str) -> Vec<(String, u32)> {
    let Some(mode) = Mode::detect(path) else {
        return highlight(line);
    };
    let start = line.trim_start().len();
    let mut double_quoted = false;
    lex(line, |s, c| {
        if matches!(mode, Mode::Shell | Mode::Make) {
            if c == '$' {
                return expansion(s, mode == Mode::Make);
            }
            if double_quoted || c == '"' {
                return quoted_part(s, &mut double_quoted);
            }
        }
        if c.is_whitespace() {
            return (span(s, char::is_whitespace), TEXT);
        }
        let before = &line[..line.len() - s.len()];
        let leading = s.len() == start;
        match mode {
            Mode::C | Mode::Cpp | Mode::Python | Mode::DeviceTree => {
                code(mode, before, leading, s, c)
            }
            Mode::Make => linux::make(leading, s, c),
            Mode::Kconfig | Mode::Defconfig => linux::config(mode, s, c),
            Mode::Shell => shell(before, s, c),
            Mode::Json | Mode::Toml | Mode::Yaml => data(mode, before, leading, s, c),
            Mode::Markdown => markdown(leading, s, c),
        }
    })
}

fn span(s: &str, accept: impl Fn(char) -> bool) -> usize {
    s.find(|c| !accept(c)).unwrap_or(s.len())
}

fn name(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

// Decimal fractions, exponents and base-prefixed integer literals.
fn number(s: &str) -> usize {
    let value = s.strip_prefix(['-', '+']).unwrap_or(s);
    let sign = s.len() - value.len();
    if value.starts_with('0')
        && value
            .as_bytes()
            .get(1)
            .is_some_and(|c| matches!(c, b'x' | b'X' | b'b' | b'B' | b'o' | b'O'))
    {
        return sign + 2 + span(&value[2..], |c| c.is_ascii_hexdigit() || c == '_');
    }
    let digits = |c: char| c.is_ascii_digit() || c == '_';
    let mut n = sign + span(value, digits);
    if s[n..].starts_with('.') && s.as_bytes().get(n + 1).is_some_and(u8::is_ascii_digit) {
        n += 1 + span(&s[n + 1..], digits);
    }
    if let Some(exp) = s[n..].strip_prefix(['e', 'E']) {
        let tail = exp.strip_prefix(['-', '+']).unwrap_or(exp);
        if tail.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            n = s.len() - tail.len() + span(tail, digits);
        }
    }
    n
}

fn code(mode: Mode, before: &str, leading: bool, s: &str, c: char) -> (usize, u32) {
    let python = mode == Mode::Python;
    if python {
        if c == '#' {
            return (s.len(), COMMENT);
        }
        if leading && c == '@' {
            return (1 + span(&s[1..], |ch| name(ch) || ch == '.'), FUNCTION);
        }
        if s.starts_with("\"\"\"") || s.starts_with("'''") {
            return (s[3..].find(&s[..3]).map_or(s.len(), |i| i + 6), STRING);
        }
    } else {
        if s.starts_with("//") {
            return (s.len(), COMMENT);
        }
        if let Some(rest) = s.strip_prefix("/*") {
            return (rest.find("*/").map_or(s.len(), |i| i + 4), COMMENT);
        }
        // Color likely continuation lines of Linux kernel multi-line /* ... */ comments
        // without miscoloring pointer dereference assignments like `*ptr = 1;`.
        if leading
            && (s.starts_with("*/")
                || s == "*"
                || (s.starts_with("* ") && !s.contains('=') && !s.trim_end().ends_with(';')))
        {
            return (s.len(), COMMENT);
        }
        if leading && c == '#' {
            let rest = s[1..].trim_start();
            let end = span(rest, name);
            // Device-tree properties such as #address-cells are not CPP directives.
            if mode != Mode::DeviceTree
                || matches!(
                    &rest[..end],
                    "include"
                        | "define"
                        | "if"
                        | "else"
                        | "elif"
                        | "endif"
                        | "ifdef"
                        | "ifndef"
                        | "undef"
                        | "pragma"
                        | "error"
                        | "warning"
                )
            {
                return (s.len() - rest.len() + end, KEYWORD);
            }
        }
        if c == '<' && matches!(directive(before), Some("include" | "include_next")) {
            return (s.find('>').map_or(s.len(), |i| i + 1), STRING);
        }
    }
    if matches!(c, '"' | '\'') {
        return (quoted_len(s, c), STRING);
    }
    if mode == Mode::DeviceTree {
        return linux::device_tree(s, c);
    }
    if c.is_ascii_digit() {
        let mut n = number(s);
        if !python {
            n += span(&s[n..], |c| matches!(c, 'l' | 'L' | 'u' | 'U' | 'f' | 'F'));
        }
        return (n, NUMBER);
    }
    if !name(c) {
        return (c.len_utf8(), TEXT);
    }
    let n = span(s, name);
    let (word, rest) = s.split_at(n);
    let tone = if python {
        match word {
            "and" | "as" | "assert" | "async" | "await" | "break" | "case" | "class"
            | "continue" | "def" | "del" | "elif" | "else" | "except" | "finally" | "for"
            | "from" | "global" | "if" | "import" | "in" | "is" | "lambda" | "match"
            | "nonlocal" | "not" | "or" | "pass" | "raise" | "return" | "try" | "while"
            | "with" | "yield" => KEYWORD,
            "None" | "True" | "False" => NUMBER,
            "int" | "float" | "bool" | "str" | "bytes" | "tuple" | "dict" | "list" | "set"
            | "self" | "cls" => TYPE,
            "f" | "r" | "b" | "u" | "fr" | "rf" | "br" | "rb" if rest.starts_with(['"', '\'']) => {
                STRING
            }
            _ => identifier(word, rest),
        }
    } else {
        match word {
            "break" | "case" | "continue" | "default" | "do" | "else" | "for" | "goto" | "if"
            | "return" | "switch" | "while" => KEYWORD,
            "auto" | "const" | "enum" | "extern" | "inline" | "register" | "restrict"
            | "sizeof" | "static" | "struct" | "typedef" | "union" | "volatile" | "_Atomic"
            | "defined" | "__init" | "__exit" | "__always_inline" | "__attribute__" => STORAGE,
            "alignas" | "alignof" | "catch" | "class" | "concept" | "constexpr" | "consteval"
            | "constinit" | "co_await" | "co_return" | "co_yield" | "delete" | "explicit"
            | "final" | "friend" | "mutable" | "namespace" | "new" | "noexcept" | "operator"
            | "override" | "private" | "protected" | "public" | "requires" | "template"
            | "this" | "throw" | "try" | "typename" | "using" | "virtual"
                if mode == Mode::Cpp =>
            {
                KEYWORD
            }
            "true" | "false" | "NULL" | "nullptr" => NUMBER,
            "bool" | "char" | "double" | "float" | "int" | "long" | "short" | "signed"
            | "unsigned" | "void" | "_Bool" | "u8" | "u16" | "u32" | "u64" | "s8" | "s16"
            | "s32" | "s64" | "__iomem" | "__user" | "__be16" | "__be32" | "__be64" | "__le16"
            | "__le32" | "__le64" | "__u8" | "__u16" | "__u32" | "__u64" | "__s8" | "__s16"
            | "__s32" | "__s64" => TYPE,
            _ if matches!(
                directive(before),
                Some("define" | "undef" | "ifdef" | "ifndef")
            ) =>
            {
                MACRO
            }
            _ if word.ends_with("_t") || rest.starts_with("::") => TYPE,
            _ if {
                let tail = before.trim_end();
                (tail.ends_with("->") || tail.ends_with('.')) && !rest.trim_start().starts_with('(')
            } =>
            {
                FIELD
            }
            _ => identifier(word, rest),
        }
    };
    (n, tone)
}

fn directive(before: &str) -> Option<&str> {
    before.trim_start().strip_prefix('#').map(str::trim)
}

fn identifier(word: &str, tail: &str) -> u32 {
    if tail.trim_start().starts_with('(') {
        FUNCTION
    } else if word.len() >= 2
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && word.as_bytes()[0].is_ascii_uppercase()
    {
        MACRO
    } else if word.starts_with(char::is_uppercase) {
        TYPE
    } else {
        TEXT
    }
}

/// A double-quoted shell or make argument can contain several variable
/// references. Resume the quote after each one, keeping escaped dollars literal.
fn quoted_part(s: &str, open: &mut bool) -> (usize, u32) {
    let skip = usize::from(!*open);
    *open = true;
    let mut escaped = false;
    for (i, c) in s.char_indices().skip(skip) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            *open = false;
            return (i + 1, STRING);
        } else if c == '$' {
            return (i, STRING);
        }
    }
    (s.len(), STRING)
}

/// Bound incomplete references to this fragment. Count nesting without
/// recursion, including $(call ..., $(VAR)) and shell parameter defaults.
fn expansion(s: &str, make: bool) -> (usize, u32) {
    let rest = &s[1..];
    let Some(first) = rest.chars().next() else {
        return (1, TYPE);
    };
    if matches!(first, '(' | '{') {
        let close = if first == '(' { ')' } else { '}' };
        let mut depth = 0usize;
        let mut escaped = false;
        for (i, ch) in rest.char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == first {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth == 0 {
                    return (i + 2, TYPE);
                }
            }
        }
        return (s.len(), TYPE);
    }
    if make || first.is_ascii_digit() || matches!(first, '#' | '?' | '@' | '*' | '$' | '!' | '-') {
        return (1 + first.len_utf8(), TYPE);
    }
    (1 + span(rest, name), TYPE)
}

fn shell(before: &str, s: &str, c: char) -> (usize, u32) {
    if c == '#'
        && (before.is_empty()
            || before.ends_with(char::is_whitespace)
            || before.ends_with([';', '|', '&', '(']))
    {
        return (s.len(), COMMENT);
    }
    match c {
        '\'' => (s[1..].find('\'').map_or(s.len(), |n| n + 2), STRING),
        '`' => (quoted_len(s, c), STRING),
        '\\' => (1 + s[1..].chars().next().map_or(0, char::len_utf8), STRING),
        c if c.is_ascii_digit() => (number(s), NUMBER),
        c if name(c) => {
            let n = span(s, name);
            let color = match &s[..n] {
                _ if s[n..].starts_with('=') => TYPE,
                "if" | "then" | "elif" | "else" | "fi" | "for" | "in" | "do" | "done" | "while"
                | "until" | "case" | "esac" | "function" | "local" | "export" | "declare"
                | "readonly" | "return" | "break" | "continue" | "exit" => KEYWORD,
                "true" | "false" => NUMBER,
                "printf" | "echo" | "read" | "cd" | "source" | "exec" | "test" | "set"
                | "unset" | "shift" => FUNCTION,
                _ if before.trim_end().is_empty()
                    || before.trim_end().ends_with([';', '|', '&', '('])
                    || s[n..].starts_with("()") =>
                {
                    FUNCTION
                }
                _ => TEXT,
            };
            (n, color)
        }
        _ => (c.len_utf8(), TEXT),
    }
}

fn table_header(s: &str) -> Option<usize> {
    let double = s.starts_with("[[");
    let mut quote = None;
    let mut escaped = false;
    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if quote == Some('"') && ch == '\\' {
            escaped = true;
        } else if quote == Some(ch) {
            quote = None;
        } else if quote.is_none() {
            match ch {
                '"' | '\'' => quote = Some(ch),
                ']' if !double => return Some(i + 1),
                ']' if s[i..].starts_with("]]") => return Some(i + 2),
                '#' => return None,
                _ => {}
            }
        }
    }
    None
}

fn data(mode: Mode, before: &str, leading: bool, s: &str, c: char) -> (usize, u32) {
    let toml = mode == Mode::Toml;
    let yaml = mode == Mode::Yaml;
    if toml
        && leading
        && c == '['
        && let Some(end) = table_header(s)
    {
        return (end, TYPE);
    }
    if c == '#' && (toml || yaml && (leading || before.ends_with(char::is_whitespace))) {
        return (s.len(), COMMENT);
    }
    if yaml {
        if leading && (s.starts_with("---") || s.starts_with("...")) {
            return (3, KEYWORD);
        }
        if matches!(c, '&' | '*' | '!') {
            return (1 + span(&s[1..], |c| name(c) || c == '-'), TYPE);
        }
        if c == '-' && s[1..].starts_with(char::is_whitespace) || matches!(c, '|' | '>') {
            return (1, KEYWORD);
        }
    }
    if c == '"' || (c == '\'' && mode != Mode::Json) {
        let n = if toml && c == '\'' {
            s[1..].find('\'').map_or(s.len(), |n| n + 2)
        } else {
            quoted_len(s, c)
        };
        let key = s[n..]
            .trim_start()
            .starts_with(if toml { '=' } else { ':' });
        return (n, if key { FUNCTION } else { STRING });
    }
    if c.is_ascii_digit()
        || matches!(c, '-' | '+') && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
    {
        return (number(s), NUMBER);
    }
    if name(c) {
        let n = span(s, |c| name(c) || ((toml || yaml) && matches!(c, '-' | '.')));
        let tail = s[n..].trim_start();
        let color = match &s[..n] {
            _ if toml && tail.starts_with('=') => FUNCTION,
            _ if yaml
                && tail
                    .strip_prefix(':')
                    .is_some_and(|t| t.is_empty() || t.starts_with(char::is_whitespace)) =>
            {
                FUNCTION
            }
            "true" | "false" => NUMBER,
            "null" if !toml => NUMBER,
            "True" | "False" | "yes" | "no" | "on" | "off" | "Null" | "NULL" if yaml => NUMBER,
            "nan" | "inf" if toml => NUMBER,
            _ => TEXT,
        };
        return (n, color);
    }
    (c.len_utf8(), TEXT)
}

fn markdown(leading: bool, s: &str, c: char) -> (usize, u32) {
    if leading {
        if s.starts_with("```") || s.starts_with("~~~") {
            return (s.len(), TYPE);
        }
        if c == '#' {
            let hashes = span(s, |ch| ch == '#');
            if hashes <= 6 && (s.len() == hashes || s[hashes..].starts_with(char::is_whitespace)) {
                return (s.len(), KEYWORD);
            }
        }
        if c == '>' || matches!(c, '*' | '-' | '+') && s[1..].starts_with(char::is_whitespace) {
            return (1, KEYWORD);
        }
        if c.is_ascii_digit() {
            let len = span(s, |ch| ch.is_ascii_digit());
            if s[len..].starts_with(['.', ')']) && s[len + 1..].starts_with(char::is_whitespace) {
                return (len + 1, KEYWORD);
            }
        }
    }
    if let Some(rest) = s.strip_prefix("<!--") {
        return (rest.find("-->").map_or(s.len(), |i| i + 7), COMMENT);
    }
    if let Some(rest) = s.strip_prefix('[')
        && let Some(end) = rest.find(['[', ']'])
        && rest[end..].starts_with("](")
        && let Some(close) = rest[end + 2..].find(['[', ')'])
        && rest.as_bytes()[end + 2 + close] == b')'
    {
        return (end + 4 + close, FUNCTION);
    }
    if c == '\\' {
        return (1 + s[1..].chars().next().map_or(0, char::len_utf8), TEXT);
    }
    if matches!(c, '`' | '*' | '_') {
        let n = span(s, |ch| ch == c);
        if let Some(end) = s[n..].find(&s[..n]) {
            return (end + n * 2, if c == '`' { STRING } else { KEYWORD });
        }
        return (n, TEXT);
    }
    (c.len_utf8(), TEXT)
}

#[cfg(test)]
mod tests;
