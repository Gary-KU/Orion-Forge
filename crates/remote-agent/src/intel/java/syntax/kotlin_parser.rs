//! Kotlin declaration, type, function, and property parsing for `Parser`.

use super::JavaSymbolKind;
use super::keywords::{is_control_or_skip_keyword, is_kotlin_modifier};
use super::lexer::{Lexer, Tok, TokKind};
use super::parser::{Parser, Scope};

impl<'a> Parser<'a> {
    pub(super) fn parse_kotlin(&mut self) {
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
}

fn is_kotlin_header_continuation(tok: Tok, lex: &Lexer<'_>) -> bool {
    matches!(
        tok.kind,
        TokKind::Colon | TokKind::Comma | TokKind::Dot | TokKind::LAngle | TokKind::LParen
    ) || (tok.kind == TokKind::Ident && matches!(lex.slice(tok), "where" | "by"))
}
