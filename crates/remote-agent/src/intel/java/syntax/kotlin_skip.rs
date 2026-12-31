//! Kotlin type, `where`-clause, directive, secondary member, and expression skippers for `Parser`.

use super::lexer::TokKind;
use super::parser::Parser;

impl<'a> Parser<'a> {
    pub(super) fn skip_kotlin_type(&mut self, mut last_line: u32) -> u32 {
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

    pub(super) fn skip_kotlin_where(&mut self, mut last_line: u32) -> u32 {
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

    pub(super) fn skip_kotlin_directive(&mut self, mut last_line: u32) {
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

    pub(super) fn skip_kotlin_secondary_member(&mut self, mut last_line: u32) {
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

    pub(super) fn skip_kotlin_expr(&mut self, mut last_line: u32) {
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
