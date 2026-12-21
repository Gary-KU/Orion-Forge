//! Single-line rules for the Linux build tree. Offsets are byte lengths in
//! the original fragment. No macro expansion, includes, or filesystem reads.
use super::{
    COMMENT, FUNCTION, KEYWORD, Mode, NUMBER, STRING, TEXT, TYPE, name, number, quoted_len, span,
};

pub(super) fn device_tree(s: &str, c: char) -> (usize, u32) {
    if let Some(rest) = s.strip_prefix('&') {
        let n = if rest.starts_with('{') {
            rest.find('}').map_or(rest.len(), |i| i + 1)
        } else {
            span(rest, name)
        };
        return (1 + n, TYPE);
    }
    if c == '/' {
        for directive in [
            "/dts-v1/",
            "/plugin/",
            "/include/",
            "/bits/",
            "/memreserve/",
            "/delete-node/",
            "/delete-property/",
            "/omit-if-no-ref/",
        ] {
            if s.starts_with(directive) {
                return (directive.len(), KEYWORD);
            }
        }
        return (1, FUNCTION);
    }
    if name(c) || matches!(c, '#' | '-' | '.') {
        let n = span(s, |ch| {
            name(ch) || matches!(ch, '#' | '-' | '.' | ',' | '+' | '@')
        });
        let (word, tail) = s.split_at(n);
        let tail = tail.trim_start();
        if tail.starts_with('{') || word.contains('@') {
            return (n, FUNCTION);
        }
        if tail.starts_with(':') {
            return (n, TYPE);
        }
        if c.is_ascii_digit() || c == '-' && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
            return (number(s), NUMBER);
        }
        if tail.starts_with(['=', ';']) || c == '#' {
            return (n, KEYWORD);
        }
        if c.is_ascii_uppercase() {
            return (n, TYPE);
        }
        return (n, TEXT);
    }
    (c.len_utf8(), TEXT)
}

pub(super) fn make(leading: bool, s: &str, c: char) -> (usize, u32) {
    match c {
        '#' => return (s.len(), COMMENT),
        '\'' => return (quoted_len(s, c), STRING),
        '\\' => return (1 + s[1..].chars().next().map_or(0, char::len_utf8), TEXT),
        _ => {}
    }
    let n = span(s, |ch| name(ch) || matches!(ch, '-' | '.' | '/' | '%'));
    if n == 0 {
        return (c.len_utf8(), TEXT);
    }
    let (word, tail) = s.split_at(n);
    let tail = tail.trim_start();
    let color = match word {
        "include" | "-include" | "sinclude" | "ifeq" | "ifneq" | "ifdef" | "ifndef" | "else"
        | "endif" | "define" | "endef" | "export" | "unexport" | "override" | "undefine"
        | "private" | "vpath"
            if leading =>
        {
            KEYWORD
        }
        _ if ["=", ":=", "::=", ":::=", "+=", "?=", "!="]
            .into_iter()
            .any(|op| tail.starts_with(op)) =>
        {
            TYPE
        }
        _ if tail.starts_with(':') => FUNCTION,
        _ if c.is_ascii_digit() => NUMBER,
        _ => TEXT,
    };
    (n, color)
}

pub(super) fn config(mode: Mode, s: &str, c: char) -> (usize, u32) {
    if c == '#' {
        return (s.len(), COMMENT);
    }
    if matches!(c, '"' | '\'') {
        return (quoted_len(s, c), STRING);
    }
    if c.is_ascii_digit() || c == '-' && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
        return (number(s), NUMBER);
    }
    if s.starts_with("---help---") {
        return (10, KEYWORD);
    }
    if !name(c) {
        return (c.len_utf8(), TEXT);
    }
    let n = span(s, name);
    let word = &s[..n];
    let color = match word {
        "y" | "m" | "n" => NUMBER,
        _ if word.starts_with("CONFIG_") => TYPE,
        _ if mode == Mode::Defconfig => TEXT,
        "config" | "menuconfig" | "choice" | "endchoice" | "mainmenu" | "menu" | "endmenu"
        | "comment" | "source" | "rsource" | "osource" | "orsource" | "if" | "endif" | "prompt"
        | "default" | "def_bool" | "def_tristate" | "depends" | "on" | "select" | "imply"
        | "range" | "visible" | "option" | "optional" | "modules" | "help" => KEYWORD,
        "bool" | "tristate" | "hex" | "int" | "string" => TYPE,
        _ if c.is_ascii_uppercase() => TYPE,
        _ => TEXT,
    };
    (n, color)
}
