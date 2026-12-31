//! Comment, character literal, string literal, and Kotlin template skipping for `Lexer`.

use super::lexer::Lexer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StrMode {
    Normal,
    Raw,
}

struct StrFrame {
    mode: StrMode,
    /// Number of nested `{` braces opened inside a Kotlin `${...}` template expression.
    brace_depth: usize,
}

impl<'a> Lexer<'a> {
    pub(super) fn skip_line_comment(&mut self) {
        self.pos += 2;
        self.col = self.col.saturating_add(2);
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'\n' {
                break;
            }
            self.bump_char();
        }
    }

    pub(super) fn skip_block_comment(&mut self) {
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

    pub(super) fn skip_char_literal(&mut self) {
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

    pub(super) fn skip_triple_quoted_java(&mut self) {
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

    pub(super) fn skip_normal_string_java(&mut self) {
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
    pub(super) fn skip_kotlin_string(&mut self, initial_mode: StrMode) {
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
}
