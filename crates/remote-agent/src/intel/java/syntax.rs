//! Standalone, zero-regex symbol declaration scanner for Java (`.java`) and Kotlin (`.kt`).
//!
//! Positions are 0-based `line` and 0-based UTF-16 code unit offset `col` (saturating at `u32::MAX`).

/// Kind of symbol declaration detected in a Java or Kotlin source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaSymbolKind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
    Object,
    Method,
    NativeMethod,
    Field,
}

/// A symbol declaration discovered by [`scan_symbols`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaSymbol {
    pub name: String,
    pub kind: JavaSymbolKind,
    /// 0-based line index.
    pub line: u32,
    /// 0-based UTF-16 code unit offset from the start of `line`.
    pub col: u32,
    /// Immediate enclosing type/object name, if any.
    pub container: Option<String>,
    /// `true` for Java `native` methods and Kotlin `external` functions/properties.
    pub is_native: bool,
}

/// Maximum number of symbols collected from a single source file.
pub const MAX_SYMBOLS: usize = 2048;

/// Scan Java or Kotlin source text for symbol declarations, capped at [`MAX_SYMBOLS`].
pub fn scan_symbols(source: &str, is_kotlin: bool) -> Vec<JavaSymbol> {
    let mut parser = Parser::new(source, is_kotlin);
    if is_kotlin {
        parser.parse_kotlin();
    } else {
        parser.parse_java();
    }
    parser.symbols
}

/// Find the best-matching declaration for `name`, preferring types over native methods,
/// native methods over regular methods, and methods over fields.
/// Ties break by earliest declaration in the file.
pub fn find_declaration(source: &str, name: &str, is_kotlin: bool) -> Option<JavaSymbol> {
    if name.is_empty() {
        return None;
    }
    let mut best: Option<(u8, JavaSymbol)> = None;
    for sym in scan_symbols(source, is_kotlin) {
        if sym.name != name {
            continue;
        }
        let prio = declaration_priority(sym.kind);
        if best.as_ref().is_none_or(|(best_prio, _)| prio > *best_prio) {
            best = Some((prio, sym));
            if prio == 3 {
                // Highest possible priority; earliest type declaration wins.
                break;
            }
        }
    }
    best.map(|(_, sym)| sym)
}

fn declaration_priority(kind: JavaSymbolKind) -> u8 {
    match kind {
        JavaSymbolKind::Class
        | JavaSymbolKind::Interface
        | JavaSymbolKind::Enum
        | JavaSymbolKind::Record
        | JavaSymbolKind::Annotation
        | JavaSymbolKind::Object => 3,
        JavaSymbolKind::NativeMethod => 2,
        JavaSymbolKind::Method => 1,
        JavaSymbolKind::Field => 0,
    }
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokKind {
    Ident,
    BacktickIdent,
    Number,
    Literal,
    At,
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LAngle,
    RAngle,
    Semi,
    Comma,
    Eq,
    Colon,
    Dot,
    Question,
    Arrow,
    Minus,
    Other,
}

#[derive(Clone, Copy, Debug)]
struct Tok {
    kind: TokKind,
    start: usize,
    end: usize,
    line: u32,
    col: u32,
    end_line: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StrMode {
    Normal,
    Raw,
}

struct StrFrame {
    mode: StrMode,
    /// Number of nested `{` braces opened inside a Kotlin `${...}` template expression.
    brace_depth: usize,
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    is_kotlin: bool,
    pos: usize,
    line: u32,
    col: u32,
    peeked: Option<Tok>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, is_kotlin: bool) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            is_kotlin,
            pos: 0,
            line: 0,
            col: 0,
            peeked: None,
        }
    }

    fn slice(&self, tok: Tok) -> &'a str {
        let s = &self.src[tok.start..tok.end];
        if tok.kind == TokKind::BacktickIdent {
            s.strip_prefix('`')
                .and_then(|rest| rest.strip_suffix('`'))
                .unwrap_or(s)
        } else {
            s
        }
    }

    fn peek(&mut self) -> Option<Tok> {
        if self.peeked.is_none() {
            self.peeked = self.lex_next();
        }
        self.peeked
    }

    fn next_tok(&mut self) -> Option<Tok> {
        if let Some(t) = self.peeked.take() {
            Some(t)
        } else {
            self.lex_next()
        }
    }

    fn bump_char(&mut self) -> Option<char> {
        let ch = self.src[self.pos..].chars().next()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line = self.line.saturating_add(1);
            self.col = 0;
        } else if ch != '\r' {
            self.col = self.col.saturating_add(ch.len_utf16() as u32);
        }
        Some(ch)
    }

    fn starts_with(&self, needle: &[u8]) -> bool {
        self.bytes[self.pos..].starts_with(needle)
    }

    fn skip_line_comment(&mut self) {
        self.pos += 2;
        self.col = self.col.saturating_add(2);
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'\n' {
                break;
            }
            self.bump_char();
        }
    }

    fn skip_block_comment(&mut self) {
        self.pos += 2;
        self.col = self.col.saturating_add(2);
        let mut depth: usize = 1;
        while self.pos < self.bytes.len() && depth > 0 {
            if self.is_kotlin && self.starts_with(b"/*") {
                self.pos += 2;
                self.col = self.col.saturating_add(2);
                depth += 1;
            } else if self.starts_with(b"*/") {
                self.pos += 2;
                self.col = self.col.saturating_add(2);
                depth -= 1;
            } else {
                self.bump_char();
            }
        }
    }

    fn skip_char_literal(&mut self) {
        // Opening quote
        self.bump_char();
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'\\' {
                self.bump_char();
                if self.bytes.get(self.pos).copied() != Some(b'\n') {
                    self.bump_char();
                }
            } else if b == b'\'' {
                self.bump_char();
                break;
            } else if b == b'\n' {
                break;
            } else {
                self.bump_char();
            }
        }
    }

    fn skip_triple_quoted_java(&mut self) {
        // Opening `"""`
        self.pos += 3;
        self.col = self.col.saturating_add(3);
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'\\' {
                self.bump_char();
                if self.pos < self.bytes.len() {
                    self.bump_char();
                }
            } else if self.starts_with(b"\"\"\"") {
                self.pos += 3;
                self.col = self.col.saturating_add(3);
                break;
            } else {
                self.bump_char();
            }
        }
    }

    fn skip_normal_string_java(&mut self) {
        // Opening `"`
        self.bump_char();
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'\\' {
                self.bump_char();
                if self.bytes.get(self.pos).copied() != Some(b'\n') {
                    self.bump_char();
                }
            } else if b == b'"' {
                self.bump_char();
                break;
            } else if b == b'\n' {
                break;
            } else {
                self.bump_char();
            }
        }
    }

    /// Skip a Kotlin `"..."` or `"""..."""` string literal, handling nested `${...}` templates.
    fn skip_kotlin_string(&mut self, initial_mode: StrMode) {
        let mut stack = vec![StrFrame {
            mode: initial_mode,
            brace_depth: 0,
        }];
        match initial_mode {
            StrMode::Normal => {
                self.pos += 1;
                self.col = self.col.saturating_add(1);
            }
            StrMode::Raw => {
                self.pos += 3;
                self.col = self.col.saturating_add(3);
            }
        }

        while let Some(frame) = stack.last_mut() {
            if self.pos >= self.bytes.len() {
                break;
            }
            if frame.brace_depth > 0 {
                // Inside a `${ ... }` template expression.
                if self.starts_with(b"//") {
                    self.skip_line_comment();
                } else if self.starts_with(b"/*") {
                    self.skip_block_comment();
                } else if self.starts_with(b"\"\"\"") {
                    self.pos += 3;
                    self.col = self.col.saturating_add(3);
                    stack.push(StrFrame {
                        mode: StrMode::Raw,
                        brace_depth: 0,
                    });
                } else {
                    match self.bytes[self.pos] {
                        b'"' => {
                            self.pos += 1;
                            self.col = self.col.saturating_add(1);
                            stack.push(StrFrame {
                                mode: StrMode::Normal,
                                brace_depth: 0,
                            });
                        }
                        b'\'' => self.skip_char_literal(),
                        b'{' => {
                            frame.brace_depth += 1;
                            self.bump_char();
                        }
                        b'}' => {
                            frame.brace_depth -= 1;
                            self.bump_char();
                        }
                        _ => {
                            self.bump_char();
                        }
                    }
                }
                continue;
            }

            // Inside string literal text (outside `${...}`).
            match frame.mode {
                StrMode::Normal => {
                    let b = self.bytes[self.pos];
                    if b == b'\\' {
                        self.bump_char();
                        if self.bytes.get(self.pos).copied() != Some(b'\n') {
                            self.bump_char();
                        }
                    } else if self.starts_with(b"${") {
                        self.pos += 2;
                        self.col = self.col.saturating_add(2);
                        frame.brace_depth = 1;
                    } else if b == b'"' {
                        self.bump_char();
                        stack.pop();
                    } else if b == b'\n' {
                        // Recover cleanly from unclosed normal string.
                        stack.pop();
                    } else {
                        self.bump_char();
                    }
                }
                StrMode::Raw => {
                    if self.starts_with(b"${") {
                        self.pos += 2;
                        self.col = self.col.saturating_add(2);
                        frame.brace_depth = 1;
                    } else if self.starts_with(b"\"\"\"") {
                        // In Kotlin raw strings, backslashes do NOT escape quotes.
                        // A run of N >= 3 quotes closes at the final 3 quotes.
                        while self.bytes.get(self.pos) == Some(&b'"') {
                            self.bump_char();
                        }
                        stack.pop();
                    } else {
                        self.bump_char();
                    }
                }
            }
        }
    }

    fn lex_next(&mut self) -> Option<Tok> {
        loop {
            let b = *self.bytes.get(self.pos)?;
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c') {
                self.bump_char();
                continue;
            }
            if b == b'/' {
                if self.starts_with(b"//") {
                    self.skip_line_comment();
                    continue;
                }
                if self.starts_with(b"/*") {
                    self.skip_block_comment();
                    continue;
                }
            }
            break;
        }

        let start = self.pos;
        let line = self.line;
        let col = self.col;
        let b = self.bytes[self.pos];

        if b == b'"' {
            if self.starts_with(b"\"\"\"") {
                if self.is_kotlin {
                    self.skip_kotlin_string(StrMode::Raw);
                } else {
                    self.skip_triple_quoted_java();
                }
            } else if self.is_kotlin {
                self.skip_kotlin_string(StrMode::Normal);
            } else {
                self.skip_normal_string_java();
            }
            return Some(Tok {
                kind: TokKind::Literal,
                start,
                end: self.pos,
                line,
                col,
                end_line: self.line,
            });
        }
        if b == b'\'' {
            self.skip_char_literal();
            return Some(Tok {
                kind: TokKind::Literal,
                start,
                end: self.pos,
                line,
                col,
                end_line: self.line,
            });
        }

        // Kotlin backtick-escaped identifier: `my fun name`
        if self.is_kotlin && b == b'`' {
            self.bump_char();
            while let Some(&nb) = self.bytes.get(self.pos) {
                if nb == b'`' {
                    self.bump_char();
                    break;
                }
                if nb == b'\n' {
                    break;
                }
                self.bump_char();
            }
            return Some(Tok {
                kind: TokKind::BacktickIdent,
                start,
                end: self.pos,
                line,
                col,
                end_line: self.line,
            });
        }

        // Single/double-character punctuation.
        let simple = match b {
            b'@' => Some(TokKind::At),
            b'{' => Some(TokKind::LBrace),
            b'}' => Some(TokKind::RBrace),
            b'(' => Some(TokKind::LParen),
            b')' => Some(TokKind::RParen),
            b'[' => Some(TokKind::LBracket),
            b']' => Some(TokKind::RBracket),
            b'<' => Some(TokKind::LAngle),
            b'>' => Some(TokKind::RAngle),
            b';' => Some(TokKind::Semi),
            b',' => Some(TokKind::Comma),
            b'=' => Some(TokKind::Eq),
            b':' => Some(TokKind::Colon),
            b'.' => Some(TokKind::Dot),
            b'?' => Some(TokKind::Question),
            _ => None,
        };
        if let Some(kind) = simple {
            self.pos += 1;
            self.col = self.col.saturating_add(1);
            return Some(Tok {
                kind,
                start,
                end: self.pos,
                line,
                col,
                end_line: self.line,
            });
        }

        if b == b'-' {
            if self.starts_with(b"->") {
                self.pos += 2;
                self.col = self.col.saturating_add(2);
                return Some(Tok {
                    kind: TokKind::Arrow,
                    start,
                    end: self.pos,
                    line,
                    col,
                    end_line: self.line,
                });
            }
            self.pos += 1;
            self.col = self.col.saturating_add(1);
            return Some(Tok {
                kind: TokKind::Minus,
                start,
                end: self.pos,
                line,
                col,
                end_line: self.line,
            });
        }

        if b.is_ascii_digit() {
            self.bump_char();
            while let Some(&nb) = self.bytes.get(self.pos) {
                if nb.is_ascii_alphanumeric() || nb == b'_' {
                    self.bump_char();
                } else {
                    break;
                }
            }
            return Some(Tok {
                kind: TokKind::Number,
                start,
                end: self.pos,
                line,
                col,
                end_line: self.line,
            });
        }

        let ch = self.src[self.pos..].chars().next()?;
        if is_ident_start(ch) {
            self.bump_char();
            while let Some(nch) = self.src[self.pos..].chars().next() {
                if is_ident_part(nch) {
                    self.bump_char();
                } else {
                    break;
                }
            }
            return Some(Tok {
                kind: TokKind::Ident,
                start,
                end: self.pos,
                line,
                col,
                end_line: self.line,
            });
        }

        self.bump_char();
        Some(Tok {
            kind: TokKind::Other,
            start,
            end: self.pos,
            line,
            col,
            end_line: self.line,
        })
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == '$' || (!ch.is_ascii() && ch.is_alphabetic())
}

fn is_ident_part(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || ch == '_'
        || ch == '$'
        || (!ch.is_ascii() && ch.is_alphanumeric())
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Scope {
    name: String,
    in_enum_constants: bool,
}

struct Parser<'a> {
    lex: Lexer<'a>,
    scopes: Vec<Scope>,
    symbols: Vec<JavaSymbol>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str, is_kotlin: bool) -> Self {
        Self {
            lex: Lexer::new(source, is_kotlin),
            scopes: Vec::new(),
            symbols: Vec::new(),
        }
    }

    fn at_cap(&self) -> bool {
        self.symbols.len() >= MAX_SYMBOLS
    }

    fn current_container(&self) -> Option<String> {
        self.scopes.last().map(|s| s.name.clone())
    }

    fn emit(&mut self, tok: Tok, kind: JavaSymbolKind, is_native: bool) {
        if self.at_cap() {
            return;
        }
        let name = self.lex.slice(tok).to_owned();
        if name.is_empty() {
            return;
        }
        self.symbols.push(JavaSymbol {
            name,
            kind,
            line: tok.line,
            col: tok.col,
            container: self.current_container(),
            is_native,
        });
    }

    fn emit_named(&mut self, name: &str, line: u32, col: u32, kind: JavaSymbolKind, is_native: bool) {
        if self.at_cap() || name.is_empty() {
            return;
        }
        self.symbols.push(JavaSymbol {
            name: name.to_owned(),
            kind,
            line,
            col,
            container: self.current_container(),
            is_native,
        });
    }

    fn skip_balanced(&mut self, open: TokKind, close: TokKind) -> Option<Tok> {
        let mut depth: usize = 0;
        let mut last = None;
        while let Some(tok) = self.lex.next_tok() {
            last = Some(tok);
            if tok.kind == open {
                depth += 1;
            } else if tok.kind == close {
                if depth <= 1 {
                    return last;
                }
                depth -= 1;
            }
        }
        last
    }

    fn skip_annotation(&mut self, is_kotlin: bool) {
        // Caller already consumed `@`.
        let Some(first) = self.lex.next_tok() else {
            return;
        };
        if !matches!(first.kind, TokKind::Ident | TokKind::BacktickIdent) {
            return;
        }
        // Kotlin use-site targets: @file:Suppress(...), @get:JvmName("...")
        if is_kotlin && self.lex.peek().is_some_and(|t| t.kind == TokKind::Colon) {
            self.lex.next_tok();
            if self
                .lex
                .peek()
                .is_some_and(|t| matches!(t.kind, TokKind::Ident | TokKind::BacktickIdent))
            {
                self.lex.next_tok();
            }
        }
        // Qualified annotation name: @pkg.Sub.Anno
        while self.lex.peek().is_some_and(|t| t.kind == TokKind::Dot) {
            self.lex.next_tok();
            if self
                .lex
                .peek()
                .is_some_and(|t| matches!(t.kind, TokKind::Ident | TokKind::BacktickIdent))
            {
                self.lex.next_tok();
            } else {
                break;
            }
        }
        if is_kotlin && self.lex.peek().is_some_and(|t| t.kind == TokKind::LAngle) {
            self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
        }
        if self.lex.peek().is_some_and(|t| t.kind == TokKind::LParen) {
            self.skip_balanced(TokKind::LParen, TokKind::RParen);
        }
    }

    // -----------------------------------------------------------------------
    // Java
    // -----------------------------------------------------------------------

    fn parse_java(&mut self) {
        while !self.at_cap() {
            let Some(tok) = self.lex.peek() else {
                break;
            };
            if tok.kind == TokKind::RBrace {
                self.lex.next_tok();
                self.scopes.pop();
                continue;
            }
            if tok.kind == TokKind::Semi {
                self.lex.next_tok();
                if let Some(scope) = self.scopes.last_mut() {
                    scope.in_enum_constants = false;
                }
                continue;
            }
            if self.scopes.last().is_some_and(|s| s.in_enum_constants) {
                self.skip_enum_constants();
                continue;
            }
            self.parse_java_declaration();
        }
    }

    fn skip_enum_constants(&mut self) {
        let mut paren_depth: usize = 0;
        let mut bracket_depth: usize = 0;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LParen => {
                    paren_depth += 1;
                    self.lex.next_tok();
                }
                TokKind::RParen => {
                    paren_depth = paren_depth.saturating_sub(1);
                    self.lex.next_tok();
                }
                TokKind::LBracket => {
                    bracket_depth += 1;
                    self.lex.next_tok();
                }
                TokKind::RBracket => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    self.lex.next_tok();
                }
                TokKind::LBrace if paren_depth == 0 && bracket_depth == 0 => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                }
                TokKind::Semi if paren_depth == 0 && bracket_depth == 0 => {
                    self.lex.next_tok();
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.in_enum_constants = false;
                    }
                    return;
                }
                TokKind::RBrace if paren_depth == 0 && bracket_depth == 0 => {
                    // Leave `}` for outer loop to pop the enum scope.
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn parse_java_declaration(&mut self) {
        let mut has_native = false;
        // Consume leading modifiers and annotations.
        loop {
            let Some(tok) = self.lex.peek() else {
                return;
            };
            match tok.kind {
                TokKind::At => {
                    self.lex.next_tok();
                    if self
                        .lex
                        .peek()
                        .is_some_and(|t| t.kind == TokKind::Ident && self.lex.slice(t) == "interface")
                    {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Annotation);
                        return;
                    }
                    self.skip_annotation(false);
                }
                TokKind::Ident => {
                    let word = self.lex.slice(tok);
                    if word == "native" {
                        has_native = true;
                        self.lex.next_tok();
                    } else if word == "non" {
                        self.lex.next_tok();
                        if self.lex.peek().is_some_and(|t| t.kind == TokKind::Minus) {
                            self.lex.next_tok();
                            if self.lex.peek().is_some_and(|t| {
                                t.kind == TokKind::Ident && self.lex.slice(t) == "sealed"
                            }) {
                                self.lex.next_tok();
                                continue;
                            }
                        }
                        // Not `non-sealed`; treat as start of member header starting with `non`.
                        self.parse_java_member_after_first(Some(tok), has_native);
                        return;
                    } else if is_java_modifier(word) {
                        self.lex.next_tok();
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }

        let Some(tok) = self.lex.peek() else {
            return;
        };
        match tok.kind {
            TokKind::LBrace => {
                // Static or instance initializer block.
                self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
            }
            TokKind::RBrace | TokKind::Semi => {
                // Handled by outer loop.
            }
            TokKind::Ident => {
                match self.lex.slice(tok) {
                    "class" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Class);
                    }
                    "interface" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Interface);
                    }
                    "enum" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Enum);
                    }
                    "record" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Record);
                    }
                    "package" | "import" => {
                        self.skip_until_semi_or_brace();
                    }
                    "module" => {
                        self.skip_java_module();
                    }
                    kw if is_control_or_skip_keyword(kw) => {
                        self.skip_java_statement();
                    }
                    _ => {
                        self.parse_java_member_after_first(None, has_native);
                    }
                }
            }
            TokKind::LAngle => {
                // Generic method or constructor: `<T extends Foo> T bar(...)`.
                self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                self.parse_java_member_after_first(None, has_native);
            }
            TokKind::LParen => {
                // e.g. `synchronized (lock) { ... }` or malformed paren block.
                self.skip_balanced(TokKind::LParen, TokKind::RParen);
                if self.lex.peek().is_some_and(|t| t.kind == TokKind::LBrace) {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                }
            }
            _ => {
                self.lex.next_tok();
            }
        }
    }

    fn parse_java_type_decl(&mut self, kind: JavaSymbolKind) {
        let Some(name_tok) = self.lex.next_tok() else {
            return;
        };
        if name_tok.kind != TokKind::Ident {
            return;
        }
        let name = self.lex.slice(name_tok).to_owned();
        if is_control_or_skip_keyword(&name) {
            return;
        }
        self.emit(name_tok, kind, false);

        // Skip type parameters, record header, extends/implements/permits until `{` or `;`.
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.lex.next_tok();
                    self.scopes.push(Scope {
                        name,
                        in_enum_constants: kind == JavaSymbolKind::Enum,
                    });
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::LAngle => {
                    self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                }
                TokKind::LParen => {
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn parse_java_member_after_first(&mut self, first: Option<Tok>, has_native: bool) {
        let mut last_ident: Option<Tok> = first;
        let mut ident_count: usize = usize::from(first.is_some());

        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Ident => {
                    self.lex.next_tok();
                    last_ident = Some(tok);
                    ident_count += 1;
                }
                TokKind::LAngle => {
                    self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                TokKind::Dot | TokKind::Question | TokKind::Other => {
                    self.lex.next_tok();
                }
                TokKind::LParen => {
                    // Method or constructor declaration.
                    if let Some(name_tok) = last_ident {
                        let name = self.lex.slice(name_tok);
                        if !is_control_or_skip_keyword(name) && !is_java_primitive_type(name) {
                            let kind = if has_native {
                                JavaSymbolKind::NativeMethod
                            } else {
                                JavaSymbolKind::Method
                            };
                            self.emit(name_tok, kind, has_native);
                        }
                    }
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                    self.skip_java_method_tail();
                    return;
                }
                TokKind::Eq | TokKind::Semi | TokKind::Comma => {
                    // Field declaration (requires at least a type and a name).
                    if ident_count >= 2
                        && let Some(name_tok) = last_ident
                    {
                        let name = self.lex.slice(name_tok);
                        if !is_control_or_skip_keyword(name) && !is_java_primitive_type(name) {
                            self.emit(name_tok, JavaSymbolKind::Field, has_native);
                        }
                    }
                    self.skip_java_field_rest(has_native);
                    return;
                }
                TokKind::LBrace => {
                    // Compact record constructor (`public Point { ... }`) or malformed block.
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_method_tail(&mut self) {
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::LParen => {
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                TokKind::LAngle => {
                    self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_field_rest(&mut self, has_native: bool) {
        loop {
            let Some(tok) = self.lex.peek() else {
                return;
            };
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::Eq => {
                    self.lex.next_tok();
                    self.skip_java_expr_until_comma_or_semi();
                }
                TokKind::Comma => {
                    self.lex.next_tok();
                    // Additional declarator in the same field declaration: `int a = 1, b = 2;`
                    if let Some(next) = self.lex.peek()
                        && next.kind == TokKind::Ident
                    {
                        self.lex.next_tok();
                        let name = self.lex.slice(next);
                        if !is_control_or_skip_keyword(name) && !is_java_primitive_type(name) {
                            self.emit(next, JavaSymbolKind::Field, has_native);
                        }
                    }
                    while self.lex.peek().is_some_and(|t| t.kind == TokKind::LBracket) {
                        self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                    }
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_expr_until_comma_or_semi(&mut self) {
        let mut paren_depth: usize = 0;
        let mut bracket_depth: usize = 0;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LParen => {
                    paren_depth += 1;
                    self.lex.next_tok();
                }
                TokKind::RParen => {
                    paren_depth = paren_depth.saturating_sub(1);
                    self.lex.next_tok();
                }
                TokKind::LBracket => {
                    bracket_depth += 1;
                    self.lex.next_tok();
                }
                TokKind::RBracket => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    self.lex.next_tok();
                }
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                }
                TokKind::Comma | TokKind::Semi if paren_depth == 0 && bracket_depth == 0 => {
                    return;
                }
                TokKind::RBrace if paren_depth == 0 && bracket_depth == 0 => {
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_module(&mut self) {
        self.lex.next_tok();
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_statement(&mut self) {
        self.lex.next_tok();
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::LParen => {
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_until_semi_or_brace(&mut self) {
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Kotlin
    // -----------------------------------------------------------------------

    fn parse_kotlin(&mut self) {
        while !self.at_cap() {
            let Some(tok) = self.lex.peek() else {
                break;
            };
            if tok.kind == TokKind::RBrace {
                self.lex.next_tok();
                self.scopes.pop();
                continue;
            }
            if tok.kind == TokKind::Semi {
                self.lex.next_tok();
                if let Some(scope) = self.scopes.last_mut() {
                    scope.in_enum_constants = false;
                }
                continue;
            }
            if self.scopes.last().is_some_and(|s| s.in_enum_constants) {
                self.skip_enum_constants();
                continue;
            }
            self.parse_kotlin_declaration();
        }
    }

    fn parse_kotlin_declaration(&mut self) {
        let mut has_external = false;
        let mut has_companion = false;
        let mut has_enum = false;
        let mut has_annotation = false;

        loop {
            let Some(tok) = self.lex.peek() else {
                return;
            };
            match tok.kind {
                TokKind::At => {
                    self.lex.next_tok();
                    self.skip_annotation(true);
                }
                TokKind::Ident => {
                    let word = self.lex.slice(tok);
                    match word {
                        "external" => {
                            has_external = true;
                            self.lex.next_tok();
                        }
                        "companion" => {
                            has_companion = true;
                            self.lex.next_tok();
                        }
                        "enum" => {
                            has_enum = true;
                            self.lex.next_tok();
                        }
                        "annotation" => {
                            has_annotation = true;
                            self.lex.next_tok();
                        }
                        _ if is_kotlin_modifier(word) => {
                            self.lex.next_tok();
                        }
                        _ => break,
                    }
                }
                _ => break,
            }
        }

        let Some(tok) = self.lex.peek() else {
            return;
        };
        match tok.kind {
            TokKind::Ident => match self.lex.slice(tok) {
                "class" => {
                    self.lex.next_tok();
                    let kind = if has_annotation {
                        JavaSymbolKind::Annotation
                    } else if has_enum {
                        JavaSymbolKind::Enum
                    } else {
                        JavaSymbolKind::Class
                    };
                    self.parse_kotlin_type_decl(kind, false);
                }
                "interface" => {
                    self.lex.next_tok();
                    self.parse_kotlin_type_decl(JavaSymbolKind::Interface, false);
                }
                "object" => {
                    self.lex.next_tok();
                    self.parse_kotlin_type_decl(JavaSymbolKind::Object, has_companion);
                }
                "fun" => {
                    let fun_tok = tok;
                    self.lex.next_tok();
                    if self
                        .lex
                        .peek()
                        .is_some_and(|t| t.kind == TokKind::Ident && self.lex.slice(t) == "interface")
                    {
                        self.lex.next_tok();
                        self.parse_kotlin_type_decl(JavaSymbolKind::Interface, false);
                    } else {
                        self.parse_kotlin_fun(fun_tok, has_external);
                    }
                }
                "val" | "var" => {
                    let kw_tok = tok;
                    self.lex.next_tok();
                    self.parse_kotlin_property(kw_tok, has_external);
                }
                "package" | "import" => {
                    let kw_line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_directive(kw_line);
                }
                "typealias" => {
                    let kw_line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_expr(kw_line);
                }
                "constructor" | "init" | "get" | "set" => {
                    let kw_line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_secondary_member(kw_line);
                }
                _ => {
                    let line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_expr(line);
                }
            },
            TokKind::LBrace => {
                self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
            }
            TokKind::RBrace | TokKind::Semi => {}
            _ => {
                self.lex.next_tok();
            }
        }
    }

    fn parse_kotlin_type_decl(&mut self, kind: JavaSymbolKind, is_companion: bool) {
        let mut last_line;
        let name = if let Some(tok) = self.lex.peek()
            && matches!(tok.kind, TokKind::Ident | TokKind::BacktickIdent)
        {
            self.lex.next_tok();
            last_line = tok.end_line;
            let raw = self.lex.slice(tok);
            self.emit(tok, kind, false);
            raw.to_owned()
        } else if is_companion {
            let tok = self.lex.peek();
            let line = tok.map_or(self.lex.line, |t| t.line);
            let col = tok.map_or(self.lex.col, |t| t.col);
            last_line = line;
            self.emit_named("Companion", line, col, JavaSymbolKind::Object, false);
            "Companion".to_owned()
        } else {
            // Anonymous `object : Super { ... }`: skip its body if present without emitting a symbol.
            last_line = self.lex.line;
            while let Some(tok) = self.lex.peek() {
                match tok.kind {
                    TokKind::LBrace => {
                        self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                        return;
                    }
                    TokKind::Semi | TokKind::RBrace => return,
                    _ if tok.line > last_line && !is_kotlin_header_continuation(tok, &self.lex) => {
                        return;
                    }
                    _ => {
                        last_line = tok.end_line;
                        self.lex.next_tok();
                    }
                }
            }
            return;
        };

        // Skip type header (`<...>`, modifiers + primary constructor `(...)`, `: Supertypes`, `where ...`).
        // Push scope only if the declaration actually has a `{` body.
        let mut expect_continuation = false;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.lex.next_tok();
                    self.scopes.push(Scope {
                        name,
                        in_enum_constants: kind == JavaSymbolKind::Enum,
                    });
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::LAngle => {
                    if let Some(end) = self.skip_balanced(TokKind::LAngle, TokKind::RAngle) {
                        last_line = end.end_line;
                    }
                    expect_continuation = false;
                }
                TokKind::LParen => {
                    if let Some(end) = self.skip_balanced(TokKind::LParen, TokKind::RParen) {
                        last_line = end.end_line;
                    }
                    expect_continuation = false;
                }
                TokKind::LBracket => {
                    if let Some(end) = self.skip_balanced(TokKind::LBracket, TokKind::RBracket) {
                        last_line = end.end_line;
                    }
                    expect_continuation = false;
                }
                TokKind::Colon | TokKind::Comma | TokKind::Dot => {
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    expect_continuation = true;
                }
                TokKind::Ident
                    if matches!(self.lex.slice(tok), "where" | "by" | "constructor") =>
                {
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    expect_continuation = true;
                }
                TokKind::At => {
                    if tok.line > last_line && !expect_continuation {
                        return;
                    }
                    self.lex.next_tok();
                    self.skip_annotation(true);
                    last_line = self.lex.line;
                }
                _ => {
                    if tok.line > last_line && !expect_continuation {
                        return;
                    }
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    expect_continuation = false;
                }
            }
        }
    }

    fn parse_kotlin_fun(&mut self, fun_tok: Tok, has_external: bool) {
        let mut last_line = fun_tok.end_line;
        // Optional generic type parameters: `fun <T> foo(...)`
        if self.lex.peek().is_some_and(|t| t.kind == TokKind::LAngle)
            && let Some(end) = self.skip_balanced(TokKind::LAngle, TokKind::RAngle)
        {
            last_line = end.end_line;
        }

        // Read optional receiver type chain ending at the function name: `fun String.toSlug()`
        let mut name_tok: Option<Tok> = None;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Ident | TokKind::BacktickIdent => {
                    last_line = tok.end_line;
                    name_tok = Some(tok);
                    self.lex.next_tok();
                }
                TokKind::LAngle => {
                    if let Some(end) = self.skip_balanced(TokKind::LAngle, TokKind::RAngle) {
                        last_line = end.end_line;
                    }
                }
                TokKind::Dot | TokKind::Question => {
                    last_line = tok.end_line;
                    self.lex.next_tok();
                }
                TokKind::LParen => {
                    break;
                }
                _ => break,
            }
        }

        if let Some(nt) = name_tok {
            let name = self.lex.slice(nt);
            if !is_control_or_skip_keyword(name) {
                let kind = if has_external {
                    JavaSymbolKind::NativeMethod
                } else {
                    JavaSymbolKind::Method
                };
                self.emit(nt, kind, has_external);
            }
        }

        // Parameter list
        if self.lex.peek().is_some_and(|t| t.kind == TokKind::LParen)
            && let Some(end) = self.skip_balanced(TokKind::LParen, TokKind::RParen)
        {
            last_line = end.end_line;
        }

        // Optional return type `: RetType`
        if self.lex.peek().is_some_and(|t| t.kind == TokKind::Colon) {
            self.lex.next_tok();
            last_line = self.skip_kotlin_type(last_line);
        }

        // Optional `where` clause
        if self
            .lex
            .peek()
            .is_some_and(|t| t.kind == TokKind::Ident && self.lex.slice(t) == "where")
        {
            self.lex.next_tok();
            last_line = self.skip_kotlin_where(last_line);
        }

        // Optional body `{ ... }` or single-expression `= ...`
        if let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                }
                TokKind::Eq => {
                    let eq_line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_expr(eq_line);
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                }
                _ => {
                    let _ = last_line;
                }
            }
        }
    }

    fn parse_kotlin_property(&mut self, kw_tok: Tok, has_external: bool) {
        let mut last_line = kw_tok.end_line;

        // Skip destructuring declarations: `val (a, b) = pair`
        if self.lex.peek().is_some_and(|t| t.kind == TokKind::LParen) {
            if let Some(end) = self.skip_balanced(TokKind::LParen, TokKind::RParen) {
                last_line = end.end_line;
            }
            self.skip_kotlin_expr(last_line);
            return;
        }

        // Optional receiver type chain: `val String.firstChar: Char`
        let mut name_tok: Option<Tok> = None;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Ident | TokKind::BacktickIdent => {
                    // Only consume a second identifier if preceded by `.` (receiver chain).
                    if name_tok.is_some() {
                        break;
                    }
                    last_line = tok.end_line;
                    name_tok = Some(tok);
                    self.lex.next_tok();
                    if self
                        .lex
                        .peek()
                        .is_some_and(|t| matches!(t.kind, TokKind::Dot | TokKind::Question | TokKind::LAngle))
                    {
                        while let Some(nt) = self.lex.peek() {
                            match nt.kind {
                                TokKind::LAngle => {
                                    if let Some(end) =
                                        self.skip_balanced(TokKind::LAngle, TokKind::RAngle)
                                    {
                                        last_line = end.end_line;
                                    }
                                }
                                TokKind::Question => {
                                    last_line = nt.end_line;
                                    self.lex.next_tok();
                                }
                                TokKind::Dot => {
                                    last_line = nt.end_line;
                                    self.lex.next_tok();
                                    name_tok = None;
                                    break;
                                }
                                _ => break,
                            }
                        }
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }

        if let Some(nt) = name_tok {
            let name = self.lex.slice(nt);
            if !is_control_or_skip_keyword(name) {
                self.emit(nt, JavaSymbolKind::Field, has_external);
            }
        }

        // Optional type annotation `: Type`
        if self.lex.peek().is_some_and(|t| t.kind == TokKind::Colon) {
            self.lex.next_tok();
            last_line = self.skip_kotlin_type(last_line);
        }

        // Optional initializer `= expr` or delegate `by expr`
        if let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Eq => {
                    let eq_line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_expr(eq_line);
                }
                TokKind::Ident if self.lex.slice(tok) == "by" => {
                    let by_line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_expr(by_line);
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                }
                _ => {
                    let _ = last_line;
                }
            }
        }
    }

    fn skip_kotlin_type(&mut self, mut last_line: u32) -> u32 {
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Ident | TokKind::BacktickIdent => {
                    if tok.line > last_line {
                        break;
                    }
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    if self.lex.peek().is_some_and(|t| t.kind == TokKind::LAngle)
                        && let Some(end) = self.skip_balanced(TokKind::LAngle, TokKind::RAngle)
                    {
                        last_line = end.end_line;
                    }
                    while self.lex.peek().is_some_and(|t| t.kind == TokKind::Question) {
                        if let Some(q) = self.lex.next_tok() {
                            last_line = q.end_line;
                        }
                    }
                    if self.lex.peek().is_some_and(|t| t.kind == TokKind::Dot) {
                        if let Some(d) = self.lex.next_tok() {
                            last_line = d.end_line;
                        }
                        continue;
                    }
                }
                TokKind::LParen => {
                    if tok.line > last_line {
                        break;
                    }
                    if let Some(end) = self.skip_balanced(TokKind::LParen, TokKind::RParen) {
                        last_line = end.end_line;
                    }
                }
                TokKind::Question => {
                    if tok.line > last_line {
                        break;
                    }
                    last_line = tok.end_line;
                    self.lex.next_tok();
                }
                _ => break,
            }
            if self.lex.peek().is_some_and(|t| t.kind == TokKind::Arrow) {
                if let Some(a) = self.lex.next_tok() {
                    last_line = a.end_line;
                }
                continue;
            }
            break;
        }
        last_line
    }

    fn skip_kotlin_where(&mut self, mut last_line: u32) -> u32 {
        let mut expect_cont = true;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace | TokKind::Eq | TokKind::Semi | TokKind::RBrace => break,
                TokKind::LAngle => {
                    if let Some(end) = self.skip_balanced(TokKind::LAngle, TokKind::RAngle) {
                        last_line = end.end_line;
                    }
                    expect_cont = false;
                }
                TokKind::Colon | TokKind::Comma | TokKind::Dot => {
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    expect_cont = true;
                }
                _ => {
                    if tok.line > last_line && !expect_cont {
                        break;
                    }
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    expect_cont = false;
                }
            }
        }
        last_line
    }

    fn skip_kotlin_directive(&mut self, mut last_line: u32) {
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => return,
                _ if tok.line > last_line => return,
                _ => {
                    last_line = tok.end_line;
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_kotlin_secondary_member(&mut self, mut last_line: u32) {
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LParen => {
                    if let Some(end) = self.skip_balanced(TokKind::LParen, TokKind::RParen) {
                        last_line = end.end_line;
                    }
                }
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::Eq => {
                    let eq_line = tok.end_line;
                    self.lex.next_tok();
                    self.skip_kotlin_expr(eq_line);
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => return,
                _ if tok.line > last_line => return,
                _ => {
                    last_line = tok.end_line;
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_kotlin_expr(&mut self, mut last_line: u32) {
        let mut prev_continues = true;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => return,
                TokKind::LParen => {
                    if tok.line > last_line && !prev_continues {
                        return;
                    }
                    if let Some(end) = self.skip_balanced(TokKind::LParen, TokKind::RParen) {
                        last_line = end.end_line;
                    }
                    prev_continues = false;
                }
                TokKind::LBracket => {
                    if tok.line > last_line && !prev_continues {
                        return;
                    }
                    if let Some(end) = self.skip_balanced(TokKind::LBracket, TokKind::RBracket) {
                        last_line = end.end_line;
                    }
                    prev_continues = false;
                }
                TokKind::LBrace => {
                    if let Some(end) = self.skip_balanced(TokKind::LBrace, TokKind::RBrace) {
                        last_line = end.end_line;
                    }
                    prev_continues = false;
                }
                TokKind::Dot
                | TokKind::Comma
                | TokKind::Eq
                | TokKind::Colon
                | TokKind::Arrow
                | TokKind::Minus
                | TokKind::Question
                | TokKind::Other => {
                    if tok.line > last_line
                        && !prev_continues
                        && !matches!(tok.kind, TokKind::Dot | TokKind::Question)
                    {
                        return;
                    }
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    prev_continues = !matches!(tok.kind, TokKind::Question);
                }
                _ => {
                    if tok.line > last_line && !prev_continues {
                        return;
                    }
                    last_line = tok.end_line;
                    self.lex.next_tok();
                    prev_continues = false;
                }
            }
        }
    }
}

fn is_kotlin_header_continuation(tok: Tok, lex: &Lexer<'_>) -> bool {
    matches!(
        tok.kind,
        TokKind::Colon | TokKind::Comma | TokKind::Dot | TokKind::LAngle | TokKind::LParen
    ) || (tok.kind == TokKind::Ident && matches!(lex.slice(tok), "where" | "by"))
}

fn is_java_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "protected"
            | "private"
            | "static"
            | "final"
            | "abstract"
            | "native"
            | "synchronized"
            | "volatile"
            | "transient"
            | "strictfp"
            | "default"
            | "sealed"
    )
}

fn is_kotlin_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "protected"
            | "private"
            | "internal"
            | "open"
            | "final"
            | "abstract"
            | "sealed"
            | "data"
            | "value"
            | "inline"
            | "noinline"
            | "crossinline"
            | "reified"
            | "override"
            | "lateinit"
            | "const"
            | "expect"
            | "actual"
            | "external"
            | "tailrec"
            | "operator"
            | "infix"
            | "suspend"
            | "inner"
            | "annotation"
            | "vararg"
            | "companion"
            | "enum"
    )
}

fn is_control_or_skip_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "case"
            | "default"
            | "try"
            | "catch"
            | "finally"
            | "throw"
            | "throws"
            | "return"
            | "break"
            | "continue"
            | "new"
            | "assert"
            | "synchronized"
            | "instanceof"
            | "yield"
            | "when"
            | "super"
            | "this"
            | "extends"
            | "implements"
            | "permits"
            | "package"
            | "import"
            | "module"
            | "class"
            | "interface"
            | "enum"
            | "record"
            | "object"
            | "fun"
            | "val"
            | "var"
            | "true"
            | "false"
            | "null"
            | "goto"
            | "const"
    )
}

fn is_java_primitive_type(word: &str) -> bool {
    matches!(
        word,
        "void" | "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names_and_kinds(src: &str, is_kotlin: bool) -> Vec<(String, JavaSymbolKind, Option<String>, bool)> {
        scan_symbols(src, is_kotlin)
            .into_iter()
            .map(|s| (s.name, s.kind, s.container, s.is_native))
            .collect()
    }

    #[test]
    fn java_types_methods_native_and_fields() {
        let src = r#"
package com.example;

import java.util.List;

@SuppressWarnings("unchecked")
public class NativeBridge {
    private static final String TAG = "Bridge";
    int a = 1, b = 2;

    public NativeBridge() {}

    public static native void init(String path);
    private native <T> T invoke(String name, Object... args) throws Exception;
    public native byte[] readBytes(long handle, int len);

    public void run(int count) {
        if (count > 0) {
            for (int i = 0; i < count; i++) {
                while (false) {}
            }
        }
        switch (count) {
            case 1: return;
        }
        try {
            Object x = new Object();
        } catch (Exception e) {
            return;
        }
    }

    public interface Callback {
        void onDone(int code);
    }

    public enum Status {
        OK(0),
        ERR(1) {
            public String label() { return "error"; }
        };
        private final int code;
        Status(int code) { this.code = code; }
        public int code() { return code; }
    }

    public record Point(int x, int y) {
        public int sum() { return x + y; }
    }

    public @interface Marker {
        String value() default "";
    }
}
"#;
        let syms = names_and_kinds(src, false);
        assert!(syms.contains(&("NativeBridge".into(), JavaSymbolKind::Class, None, false)));
        assert!(syms.contains(&("TAG".into(), JavaSymbolKind::Field, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("a".into(), JavaSymbolKind::Field, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("b".into(), JavaSymbolKind::Field, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("init".into(), JavaSymbolKind::NativeMethod, Some("NativeBridge".into()), true)));
        assert!(syms.contains(&("invoke".into(), JavaSymbolKind::NativeMethod, Some("NativeBridge".into()), true)));
        assert!(syms.contains(&("readBytes".into(), JavaSymbolKind::NativeMethod, Some("NativeBridge".into()), true)));
        assert!(syms.contains(&("run".into(), JavaSymbolKind::Method, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("Callback".into(), JavaSymbolKind::Interface, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("onDone".into(), JavaSymbolKind::Method, Some("Callback".into()), false)));
        assert!(syms.contains(&("Status".into(), JavaSymbolKind::Enum, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("code".into(), JavaSymbolKind::Field, Some("Status".into()), false)));
        assert!(syms.contains(&("code".into(), JavaSymbolKind::Method, Some("Status".into()), false)));
        assert!(syms.contains(&("Point".into(), JavaSymbolKind::Record, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("sum".into(), JavaSymbolKind::Method, Some("Point".into()), false)));
        assert!(syms.contains(&("Marker".into(), JavaSymbolKind::Annotation, Some("NativeBridge".into()), false)));
        assert!(syms.contains(&("value".into(), JavaSymbolKind::Method, Some("Marker".into()), false)));

        // Ensure control-flow keywords and enum constants are never emitted.
        for forbidden in ["if", "for", "while", "switch", "catch", "return", "new", "OK", "ERR"] {
            assert!(!syms.iter().any(|(n, _, _, _)| n == forbidden), "unexpected symbol {forbidden}");
        }
    }

    #[test]
    fn java_skips_comments_strings_chars_and_text_blocks() {
        let src = r#"
class Real {
    // class FakeLine {}
    /* class FakeBlock {}
       native void fakeNative(); */
    String s = "class FakeStr {} public void fakeMethod() {}";
    char c = '{';
    char q = '\'';
    String tb = """
        he said \"\"\"hi\"\"\"
        class FakeTextBlock {}
        public native void fakeTbNative();
        """;
    public void after() {}
}
"#;
        let syms = names_and_kinds(src, false);
        assert!(syms.contains(&("Real".into(), JavaSymbolKind::Class, None, false)));
        assert!(syms.contains(&("after".into(), JavaSymbolKind::Method, Some("Real".into()), false)));
        for fake in ["FakeLine", "FakeBlock", "fakeNative", "FakeStr", "fakeMethod", "FakeTextBlock", "fakeTbNative"] {
            assert!(!syms.iter().any(|(n, _, _, _)| n == fake), "should skip {fake}");
        }
    }

    #[test]
    fn java_line_and_utf16_col_positions() {
        let src = "class Café {\n    public native void run();\n}\n";
        let syms = scan_symbols(src, false);
        let cls = syms.iter().find(|s| s.name == "Café").expect("class Café");
        assert_eq!(cls.line, 0);
        assert_eq!(cls.col, 6);
        let run = syms.iter().find(|s| s.name == "run").expect("method run");
        assert_eq!(run.line, 1);
        assert_eq!(run.col, 23);
        assert_eq!(run.kind, JavaSymbolKind::NativeMethod);
        assert!(run.is_native);

        // Supplementary plane character (2 UTF-16 code units) before declaration token.
        let src_emoji = "/* 😀 */ class Emoji {}\n";
        let sym = find_declaration(src_emoji, "Emoji", false).expect("Emoji");
        assert_eq!(sym.line, 0);
        // "/* " (3) + "😀" (2) + " */ class " (10) = 15
        assert_eq!(sym.col, 15);
    }

    #[test]
    fn kotlin_types_objects_companion_and_external_fun() {
        let src = r#"
package com.example

import kotlin.math.abs

/* outer /* nested */ still comment
class FakeNested {}
*/

@file:Suppress("unused")

enum class Mode(val code: Int) {
    FAST(1),
    SAFE(2);

    fun isFast(): Boolean = this == FAST
}

annotation class Tag(val name: String)

fun interface Predicate {
    fun test(x: Int): Boolean
}

object Engine {
    const val VERSION = 1
    external fun nativeStart(threads: Int): Int
}

data class User(val id: Long, val name: String)

class Worker(name: String) {
    private lateinit var label: String
    val rawPath = """C:\temp\"""
    val templated = "hello ${"world".uppercase()}!"
    val lazyData: String by lazy {
        "computed"
    }

    companion object {
        @JvmStatic
        external fun nativeCreate(name: String): Long
    }

    fun <T : Comparable<T>> List<T>.pickFirst(): T? {
        return firstOrNull()
    }

    fun `my test`() {
        if (true) {
            val local = 42
        }
    }
}

external fun topLevelNative(x: Int): Int
fun topLevelHelper(): String = "ok"
"#;
        let syms = names_and_kinds(src, true);
        assert!(syms.contains(&("Mode".into(), JavaSymbolKind::Enum, None, false)));
        assert!(syms.contains(&("isFast".into(), JavaSymbolKind::Method, Some("Mode".into()), false)));
        assert!(syms.contains(&("Tag".into(), JavaSymbolKind::Annotation, None, false)));
        assert!(syms.contains(&("Predicate".into(), JavaSymbolKind::Interface, None, false)));
        assert!(syms.contains(&("test".into(), JavaSymbolKind::Method, Some("Predicate".into()), false)));
        assert!(syms.contains(&("Engine".into(), JavaSymbolKind::Object, None, false)));
        assert!(syms.contains(&("VERSION".into(), JavaSymbolKind::Field, Some("Engine".into()), false)));
        assert!(syms.contains(&("nativeStart".into(), JavaSymbolKind::NativeMethod, Some("Engine".into()), true)));
        assert!(syms.contains(&("User".into(), JavaSymbolKind::Class, None, false)));
        assert!(syms.contains(&("Worker".into(), JavaSymbolKind::Class, None, false)));
        assert!(syms.contains(&("label".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
        assert!(syms.contains(&("rawPath".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
        assert!(syms.contains(&("templated".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
        assert!(syms.contains(&("lazyData".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
        assert!(syms.contains(&("Companion".into(), JavaSymbolKind::Object, Some("Worker".into()), false)));
        assert!(syms.contains(&("nativeCreate".into(), JavaSymbolKind::NativeMethod, Some("Companion".into()), true)));
        assert!(syms.contains(&("pickFirst".into(), JavaSymbolKind::Method, Some("Worker".into()), false)));
        assert!(syms.contains(&("my test".into(), JavaSymbolKind::Method, Some("Worker".into()), false)));
        assert!(syms.contains(&("topLevelNative".into(), JavaSymbolKind::NativeMethod, None, true)));
        assert!(syms.contains(&("topLevelHelper".into(), JavaSymbolKind::Method, None, false)));

        for forbidden in ["FakeNested", "FAST", "SAFE", "local", "if", "return"] {
            assert!(!syms.iter().any(|(n, _, _, _)| n == forbidden), "unexpected symbol {forbidden}");
        }
    }

    #[test]
    fn find_declaration_prefers_types_then_native_then_method_then_field() {
        let java_src = r#"
class Foo {
    int Foo;
    public native void bar();
    int bar;
    int baz;
    void baz() {}
    int onlyField;
}
"#;
        assert_eq!(find_declaration(java_src, "Foo", false).unwrap().kind, JavaSymbolKind::Class);
        let bar = find_declaration(java_src, "bar", false).unwrap();
        assert_eq!(bar.kind, JavaSymbolKind::NativeMethod);
        assert!(bar.is_native);
        assert_eq!(find_declaration(java_src, "baz", false).unwrap().kind, JavaSymbolKind::Method);
        assert_eq!(find_declaration(java_src, "onlyField", false).unwrap().kind, JavaSymbolKind::Field);
        assert!(find_declaration(java_src, "missing", false).is_none());
        assert!(find_declaration(java_src, "", false).is_none());
    }

    #[test]
    fn respects_max_symbols_cap() {
        let mut src = String::from("class Big {\n");
        for i in 0..(MAX_SYMBOLS + 200) {
            src.push_str(&format!("    int f{i};\n"));
        }
        src.push_str("}\n");
        let syms = scan_symbols(&src, false);
        assert_eq!(syms.len(), MAX_SYMBOLS);
    }

    #[test]
    fn handles_java_crlf_and_kotlin_named_companion() {
        let java_crlf = "class Crlf {\r\n    public native void go();\r\n}\r\n";
        let go = find_declaration(java_crlf, "go", false).unwrap();
        assert_eq!(go.line, 1);
        assert_eq!(go.col, 23);
        assert!(go.is_native);

        let kt = "class Holder {\n    companion object Factory {\n        external fun make(): Holder\n    }\n}\n";
        let syms = names_and_kinds(kt, true);
        assert!(syms.contains(&("Factory".into(), JavaSymbolKind::Object, Some("Holder".into()), false)));
        assert!(syms.contains(&("make".into(), JavaSymbolKind::NativeMethod, Some("Factory".into()), true)));
    }

    #[test]
    fn kotlin_expression_and_literal_boundaries() {
        let kt = r#"
class LitBounds {
    val first = "one"
    val second = "two"
    val ch = 'x'
    val raw = """
        line1
        class FakeInRaw {}
        """
    fun exprFun(): String = "ok"
    fun nextFun() {}
    val concat = "a" +
        "b"
    fun afterConcat() {}
}
"#;
        let syms = names_and_kinds(kt, true);
        for expected in [
            ("first", JavaSymbolKind::Field),
            ("second", JavaSymbolKind::Field),
            ("ch", JavaSymbolKind::Field),
            ("raw", JavaSymbolKind::Field),
            ("exprFun", JavaSymbolKind::Method),
            ("nextFun", JavaSymbolKind::Method),
            ("concat", JavaSymbolKind::Field),
            ("afterConcat", JavaSymbolKind::Method),
        ] {
            assert!(
                syms.contains(&(expected.0.into(), expected.1, Some("LitBounds".into()), false)),
                "missing {expected:?} in {syms:?}"
            );
        }
        assert!(!syms.iter().any(|(n, _, _, _)| n == "FakeInRaw"));
    }
}
