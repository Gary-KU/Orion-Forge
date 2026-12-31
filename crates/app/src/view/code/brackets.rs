//! Lightweight rainbow bracket nesting tracker for visible code rows.
use crate::theme::Palette;
use forge_editor::Document;

/// Check whether a single quote `'` begins a character literal (escaped such as
/// `'\n'`, `'\''`, `'\u{1f600}'`, or a single UTF-8 scalar immediately followed by
/// a closing `'`). Lifetimes like `'a`, `'static`, and `'_` return `false`.
fn is_char_literal_start(mut rest: impl Iterator<Item = char>) -> bool {
    match rest.next() {
        Some('\\') => {
            if rest.next().is_none() {
                return false;
            }
            for ch in rest.take(12) {
                if ch == '\'' {
                    return true;
                }
                if ch.is_whitespace() {
                    return false;
                }
            }
            false
        }
        Some(ch) if ch != '\'' && ch != '\n' && ch != '\r' => matches!(rest.next(), Some('\'')),
        _ => false,
    }
}

#[derive(Default, Clone, Copy)]
struct BracketLineState {
    in_str: Option<char>,
    line_comment: bool,
    escape: bool,
    prev: char,
}

impl BracketLineState {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn step(
        &mut self,
        c: char,
        in_comment_token: bool,
        doc: &Document,
        line: usize,
        next_col: usize,
        depth: &mut usize,
    ) -> Option<usize> {
        let mut color_depth = None;
        if !self.line_comment {
            if in_comment_token {
                if self.in_str.is_none() && c == '/' && self.prev == '/' {
                    self.line_comment = true;
                }
                self.prev = match c {
                    '*' => '*',
                    '/' if self.prev != '*' => '/',
                    _ => '\0',
                };
                return None;
            }
            if let Some(q) = self.in_str {
                if self.escape {
                    self.escape = false;
                } else if c == '\\' {
                    self.escape = true;
                } else if c == q {
                    self.in_str = None;
                }
            } else if c == '/' && self.prev == '/' {
                self.line_comment = true;
            } else if c == '"' {
                self.in_str = Some('"');
            } else if c == '\'' {
                if is_char_literal_start(doc.line_chars_from(line, next_col)) {
                    self.in_str = Some('\'');
                }
            } else {
                match c {
                    '{' | '(' | '[' => {
                        color_depth = Some(*depth);
                        *depth = depth.saturating_add(1);
                    }
                    '}' | ')' | ']' => {
                        *depth = depth.saturating_sub(1);
                        color_depth = Some(*depth);
                    }
                    _ => {}
                }
            }
        }
        self.prev = c;
        color_depth
    }
}

fn scan_line_brackets(
    doc: &Document,
    line: usize,
    limit: usize,
    depth: &mut usize,
    state: &mut BracketLineState,
) {
    for (i, c) in doc.line_chars(line).take(limit).enumerate() {
        state.step(c, false, doc, line, i + 1, depth);
        if state.line_comment {
            break;
        }
    }
}

/// Bounded lookback computing bracket nesting depth just before `target_line`.
pub(super) fn bracket_depth_before(doc: &Document, target_line: usize) -> usize {
    let start = target_line.saturating_sub(240);
    let mut depth = 0usize;
    for line in start..target_line {
        let mut state = BracketLineState::default();
        scan_line_brackets(doc, line, usize::MAX, &mut depth, &mut state);
    }
    depth
}

pub(super) struct BracketTracker {
    palette: Option<[u32; 3]>,
    depth: usize,
    line: usize,
    col: usize,
    state: BracketLineState,
}

impl BracketTracker {
    pub(super) fn new(enabled: bool, skin: Palette) -> Self {
        Self {
            palette: enabled.then(|| skin.brackets()),
            depth: 0,
            line: usize::MAX,
            col: 0,
            state: BracketLineState::default(),
        }
    }

    pub(super) fn prepare_row(&mut self, doc: &Document, line: usize, start: usize) {
        if self.palette.is_none() {
            return;
        }
        if line != self.line {
            // Keep depth aligned across wrapped lines or scrolled jumps.
            self.depth = bracket_depth_before(doc, line);
            self.line = line;
            self.col = 0;
            self.state.reset();
        }
        if start > self.col && self.col == 0 {
            scan_line_brackets(doc, line, start, &mut self.depth, &mut self.state);
        }
    }

    pub(super) fn tint(
        &mut self,
        c: char,
        in_comment: bool,
        doc: &Document,
        line: usize,
        next_col: usize,
    ) -> Option<u32> {
        self.palette.and_then(|palette| {
            self.state
                .step(c, in_comment, doc, line, next_col, &mut self.depth)
                .map(|d| palette[d % 3])
        })
    }

    pub(super) fn finish_row(&mut self, line: usize, end: usize, last: bool, wrap: bool) {
        if self.palette.is_none() {
            return;
        }
        if last {
            self.line = line + 1;
            self.col = 0;
            self.state.reset();
        } else if !wrap {
            self.line = usize::MAX;
            self.col = 0;
            self.state.reset();
        } else {
            self.col = end;
        }
    }
}
