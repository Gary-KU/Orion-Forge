//! Token definitions and core lexer for Java and Kotlin source text.

use super::literals::StrMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TokKind {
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
pub(super) struct Tok {
    pub(super) kind: TokKind,
    start: usize,
    end: usize,
    pub(super) line: u32,
    pub(super) col: u32,
    pub(super) end_line: u32,
}

pub(super) struct Lexer<'a> {
    src: &'a str,
    pub(super) bytes: &'a [u8],
    pub(super) is_kotlin: bool,
    pub(super) pos: usize,
    pub(super) line: u32,
    pub(super) col: u32,
    peeked: Option<Tok>,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(src: &'a str, is_kotlin: bool) -> Self {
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

    pub(super) fn slice(&self, tok: Tok) -> &'a str {
        let s = &self.src[tok.start..tok.end];
        if tok.kind == TokKind::BacktickIdent {
            s.strip_prefix('`')
                .and_then(|rest| rest.strip_suffix('`'))
                .unwrap_or(s)
        } else {
            s
        }
    }

    pub(super) fn peek(&mut self) -> Option<Tok> {
        if self.peeked.is_none() {
            self.peeked = self.lex_next();
        }
        self.peeked
    }

    pub(super) fn next_tok(&mut self) -> Option<Tok> {
        if let Some(t) = self.peeked.take() {
            Some(t)
        } else {
            self.lex_next()
        }
    }

    pub(super) fn bump_char(&mut self) -> Option<char> {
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

    pub(super) fn starts_with(&self, needle: &[u8]) -> bool {
        self.bytes[self.pos..].starts_with(needle)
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
