//! Minimal C/C++ lexer and byte-scanning helpers for JNI bridge lookup.

#[derive(Clone, Copy, Debug)]
pub(super) struct StringLiteral {
    pub(super) start: usize,
    pub(super) end: usize,
    content_start: usize,
    content_end: usize,
}

impl StringLiteral {
    pub(super) fn content<'a>(&self, source: &'a str) -> &'a str {
        &source[self.content_start..self.content_end]
    }
}

pub(super) struct LexedCpp {
    /// Same byte length as `source`; comments and string/char literal bodies are
    /// replaced with ASCII spaces while preserving `\n`.
    pub(super) code: Vec<u8>,
    /// Byte ranges of double-quoted and raw string literals in `source`.
    pub(super) strings: Vec<StringLiteral>,
    /// Byte offset of the start of each 1-based line.
    line_starts: Vec<usize>,
}

impl LexedCpp {
    pub(super) fn new(source: &str) -> Self {
        let bytes = source.as_bytes();
        let len = bytes.len();
        let mut code = vec![b' '; len];
        let mut strings = Vec::new();
        let mut line_starts = vec![0usize];
        let mut i = 0usize;

        while i < len {
            let b = bytes[i];
            if b == b'\n' {
                code[i] = b'\n';
                line_starts.push(i + 1);
                i += 1;
                continue;
            }

            // Line comment: // ...
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }

            // Block comment: /* ... */
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                i += 2;
                while i < len {
                    if bytes[i] == b'\n' {
                        code[i] = b'\n';
                        line_starts.push(i + 1);
                        i += 1;
                        continue;
                    }
                    if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            }

            // C++11 raw string literal: R"delim(...)delim"
            if b == b'R'
                && i + 1 < len
                && bytes[i + 1] == b'"'
                && (i == 0 || !is_ident_byte(bytes[i - 1]))
                && let Some(open_paren) = bytes[i + 2..].iter().position(|&c| c == b'(')
            {
                let delim = &bytes[i + 2..i + 2 + open_paren];
                if !delim.contains(&b'\n') && !delim.contains(&b' ') && delim.len() <= 16 {
                    let start = i;
                    let content_start = i + 2 + open_paren + 1;
                    let mut j = content_start;
                    let mut found = None;
                    while j < len {
                        if bytes[j] == b'\n' {
                            code[j] = b'\n';
                            line_starts.push(j + 1);
                            j += 1;
                            continue;
                        }
                        if bytes[j] == b')'
                            && j + 1 + delim.len() < len
                            && &bytes[j + 1..j + 1 + delim.len()] == delim
                            && bytes[j + 1 + delim.len()] == b'"'
                        {
                            found = Some((j, j + 1 + delim.len() + 1));
                            break;
                        }
                        j += 1;
                    }
                    if let Some((content_end, end)) = found {
                        code[start] = b'R';
                        code[end - 1] = b'"';
                        strings.push(StringLiteral {
                            start,
                            end,
                            content_start,
                            content_end,
                        });
                        i = end;
                        continue;
                    }
                }
            }

            // Regular string literal: "..."
            if b == b'"' {
                let start = i;
                let content_start = i + 1;
                i += 1;
                let mut content_end = len;
                while i < len {
                    let c = bytes[i];
                    if c == b'\n' {
                        code[i] = b'\n';
                        line_starts.push(i + 1);
                        i += 1;
                        continue;
                    }
                    if c == b'\\' && i + 1 < len {
                        if bytes[i + 1] == b'\n' {
                            code[i + 1] = b'\n';
                            line_starts.push(i + 2);
                        }
                        i += 2;
                        continue;
                    }
                    if c == b'"' {
                        content_end = i;
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                code[start] = b'"';
                if content_end < len {
                    code[content_end] = b'"';
                }
                strings.push(StringLiteral {
                    start,
                    end: i,
                    content_start,
                    content_end,
                });
                continue;
            }

            // Char literal: '...'
            if b == b'\'' {
                let start = i;
                code[start] = b'\'';
                i += 1;
                while i < len {
                    let c = bytes[i];
                    if c == b'\n' {
                        code[i] = b'\n';
                        line_starts.push(i + 1);
                        i += 1;
                        break;
                    }
                    if c == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if c == b'\'' {
                        code[i] = b'\'';
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }

            code[i] = b;
            i += 1;
        }

        Self {
            code,
            strings,
            line_starts,
        }
    }

    pub(super) fn line_col(&self, source: &str, byte_offset: usize) -> (u32, u32) {
        let clamped = byte_offset.min(source.len());
        let line_idx = self.line_starts.partition_point(|&s| s <= clamped).saturating_sub(1);
        let line_start = self.line_starts[line_idx];
        let col = source
            .get(line_start..clamped)
            .map_or(1, |slice| slice.chars().count() as u32 + 1);
        (line_idx as u32 + 1, col)
    }

    pub(super) fn string_at_index(&self, idx: usize) -> Option<StringLiteral> {
        self.strings.get(idx).copied()
    }

    pub(super) fn find_string_starting_at(&self, pos: usize) -> Option<usize> {
        self.strings
            .binary_search_by_key(&pos, |s| s.start)
            .ok()
    }
}

pub(super) fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub(super) fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

pub(super) fn skip_ws_back(bytes: &[u8], mut i: usize) -> usize {
    while i > 0 && bytes[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    i
}

pub(super) fn find_bytes(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from + needle.len() > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|rel| from + rel)
}

pub(super) fn find_matching_delim(bytes: &[u8], open_pos: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_pos;
    while i < bytes.len() {
        let b = bytes[i];
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}
