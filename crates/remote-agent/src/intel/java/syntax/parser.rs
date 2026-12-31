//! Shared parser state, scope stack, symbol emission, and balanced skipping helpers.

use super::lexer::{Lexer, Tok, TokKind};
use super::{JavaSymbol, JavaSymbolKind, MAX_SYMBOLS};

pub(super) struct Scope {
    pub(super) name: String,
    pub(super) in_enum_constants: bool,
}

pub(super) struct Parser<'a> {
    pub(super) lex: Lexer<'a>,
    pub(super) scopes: Vec<Scope>,
    pub(super) symbols: Vec<JavaSymbol>,
}

impl<'a> Parser<'a> {
    pub(super) fn new(source: &'a str, is_kotlin: bool) -> Self {
        Self {
            lex: Lexer::new(source, is_kotlin),
            scopes: Vec::new(),
            symbols: Vec::new(),
        }
    }

    pub(super) fn at_cap(&self) -> bool {
        self.symbols.len() >= MAX_SYMBOLS
    }

    fn current_container(&self) -> Option<String> {
        self.scopes.last().map(|s| s.name.clone())
    }

    pub(super) fn emit(&mut self, tok: Tok, kind: JavaSymbolKind, is_native: bool) {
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

    pub(super) fn emit_named(
        &mut self,
        name: &str,
        line: u32,
        col: u32,
        kind: JavaSymbolKind,
        is_native: bool,
    ) {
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

    pub(super) fn skip_balanced(&mut self, open: TokKind, close: TokKind) -> Option<Tok> {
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

    pub(super) fn skip_annotation(&mut self, is_kotlin: bool) {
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

    pub(super) fn skip_enum_constants(&mut self) {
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
}
