//! Byte-level lexical state machine for code folding detection.
use super::{FoldKind, lang::ScanLang, scanner::Scanner};

#[derive(Clone, Copy)]
pub(super) enum LexMode {
    Code,
    LineComment,
    BlockComment {
        start: usize,
        depth: usize,
    },
    Str {
        quote: u8,
    },
    TripleStr {
        quote: u8,
    },
    RawStrOpen {
        hashes: usize,
    },
    RawStr {
        hashes: usize,
        closing: Option<usize>,
    },
}

fn rust_char_literal_starts(rest: &[u8]) -> bool {
    match rest.first().copied() {
        Some(b'\\') => true,
        Some(b'\n' | b'\r' | b'\'') | None => false,
        Some(first) => {
            let char_len = if first < 0x80 {
                1
            } else if first & 0xE0 == 0xC0 {
                2
            } else if first & 0xF0 == 0xE0 {
                3
            } else if first & 0xF8 == 0xF0 {
                4
            } else {
                return false;
            };
            rest.get(char_len) == Some(&b'\'') && std::str::from_utf8(&rest[..char_len]).is_ok()
        }
    }
}

impl Scanner {
    pub(super) fn step_byte(&mut self, b: u8, prev: u8, rest: &[u8]) {
        let next = rest.first().copied();
        match self.mode {
            LexMode::LineComment => {
                // Keep scanning only to detect trailing line splice on `\n`.
            }
            LexMode::BlockComment { start, depth } => {
                if prev == b'*' && b == b'/' {
                    self.pending_byte = 0;
                    if depth <= 1 {
                        self.mode = LexMode::Code;
                        if self.line > start {
                            self.emit(start, self.line, FoldKind::Comment);
                        }
                    } else {
                        self.mode = LexMode::BlockComment {
                            start,
                            depth: depth - 1,
                        };
                    }
                } else if self.lang.nested_block_comments() && prev == b'/' && b == b'*' {
                    self.pending_byte = 0;
                    self.mode = LexMode::BlockComment {
                        start,
                        depth: depth.saturating_add(1).min(self.opts.max_depth),
                    };
                }
            }
            LexMode::Str { quote } => {
                if self.escape {
                    self.escape = false;
                } else if b == b'\\' {
                    self.escape = true;
                } else if b == quote {
                    self.mode = LexMode::Code;
                }
            }
            LexMode::TripleStr { quote } => {
                if self.escape {
                    self.escape = false;
                    self.quote_run = 0;
                } else if b == b'\\' {
                    self.escape = true;
                    self.quote_run = 0;
                } else if b == quote {
                    self.quote_run += 1;
                    if self.quote_run >= 3 {
                        self.quote_run = 0;
                        self.mode = LexMode::Code;
                    }
                } else {
                    self.quote_run = 0;
                }
            }
            LexMode::RawStrOpen { hashes } => {
                if b == b'#' {
                    self.mode = LexMode::RawStrOpen {
                        hashes: hashes.saturating_add(1),
                    };
                } else if b == b'"' {
                    self.mode = LexMode::RawStr {
                        hashes,
                        closing: None,
                    };
                } else {
                    self.mode = LexMode::Code;
                    self.step_byte(b, prev, rest);
                }
            }
            LexMode::RawStr { hashes, closing } => {
                if hashes == 0 {
                    if b == b'"' {
                        self.mode = LexMode::Code;
                    }
                } else if b == b'"' {
                    self.mode = LexMode::RawStr {
                        hashes,
                        closing: Some(0),
                    };
                } else if let Some(seen) = closing {
                    if b == b'#' {
                        let next_seen = seen + 1;
                        if next_seen >= hashes {
                            self.mode = LexMode::Code;
                        } else {
                            self.mode = LexMode::RawStr {
                                hashes,
                                closing: Some(next_seen),
                            };
                        }
                    } else {
                        self.mode = LexMode::RawStr {
                            hashes,
                            closing: None,
                        };
                    }
                }
            }
            LexMode::Code => {
                // Line / block comments
                if self.lang.has_line_slash_comments() && prev == b'/' && b == b'/' {
                    self.pending_byte = 0;
                    self.mode = LexMode::LineComment;
                    return;
                }
                if self.lang.has_c_comments() && prev == b'/' && b == b'*' {
                    self.pending_byte = 0;
                    self.mode = LexMode::BlockComment {
                        start: self.line,
                        depth: 1,
                    };
                    return;
                }
                if self.lang.has_hash_comments() && b == b'#' {
                    self.mode = LexMode::LineComment;
                    return;
                }
                // Rust raw strings: `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`.
                if self.lang == ScanLang::Rust
                    && b == b'r'
                    && (self.ident_len == 0 || (self.ident_len == 1 && matches!(prev, b'b' | b'c')))
                    && matches!(next, Some(b'#' | b'"') | None)
                {
                    self.mode = LexMode::RawStrOpen { hashes: 0 };
                    return;
                }
                // Strings & chars
                if b == b'"' || b == b'\'' {
                    if self.lang == ScanLang::Cpp && b == b'\'' && prev.is_ascii_alphanumeric() {
                        return;
                    }
                    // Distinguish Rust char literals (`'{'`, `'\''`, `'中'`) from lifetimes (`'a`).
                    if self.lang == ScanLang::Rust && b == b'\'' && !rust_char_literal_starts(rest)
                    {
                        return;
                    }
                    if self.lang == ScanLang::Python && prev == b && next == Some(b) {
                        self.mode = LexMode::TripleStr { quote: b };
                        self.quote_run = 0;
                        self.pending_byte = 0;
                        return;
                    }
                    if !(self.lang == ScanLang::HashLine && b == b'\'') {
                        self.mode = LexMode::Str { quote: b };
                        self.escape = false;
                        return;
                    }
                }
                // Skip bracket tracking inside literal `#if 0` branches.
                if self.pp_stack.last().is_some_and(|f| f.in_zero) {
                    return;
                }
                // Brackets
                if matches!(b, b'{' | b'[' | b'(') {
                    if self.brackets.len() < self.opts.max_depth {
                        self.brackets.push((b, self.line));
                    }
                } else if matches!(b, b'}' | b']' | b')') {
                    self.close_bracket(b);
                }
            }
        }
    }
}
