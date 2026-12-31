//! Streaming UTF-8 folding range scanner (brackets, preprocessor, and indentation).
use super::{
    FoldKind, FoldOptions, FoldRange, IndentPolicy,
    lang::{ScanLang, is_zero_condition, matching_closer, parse_pp_directive},
    lexer::LexMode,
};
use std::cmp::Reverse;

#[derive(Clone, Copy)]
pub(super) struct PpFrame {
    branch_start: usize,
    entry_depth: usize,
    pub(super) in_zero: bool,
}

pub(super) struct Scanner {
    pub(super) lang: ScanLang,
    pub(super) opts: FoldOptions,
    ranges: Vec<FoldRange>,
    pub(super) brackets: Vec<(u8, usize)>,
    line_entry_bracket_depth: usize,
    pub(super) pp_stack: Vec<PpFrame>,
    define_depth: Option<usize>,
    pub(super) mode: LexMode,
    pub(super) line: usize,
    line_buf: Vec<u8>,
    at_line_start: bool,
    line_indent: usize,
    line_has_code: bool,
    line_suppressed: bool,
    line_prev_non_cr: u8,
    pub(super) pending_byte: u8,
    pub(super) ident_len: u8,
    pub(super) escape: bool,
    pub(super) quote_run: u8,
    brace_blocks: usize,
    brace_covered: usize,
    non_blank_lines: usize,
    // Packed indent metrics: (indent & 0x3fff) | (blank << 14) | (suppressed << 15)
    indents: Vec<u16>,
    truncated: bool,
}

impl Scanner {
    pub(super) fn new(lang: ScanLang, opts: FoldOptions) -> Self {
        Self {
            lang,
            opts,
            ranges: Vec::new(),
            brackets: Vec::new(),
            line_entry_bracket_depth: 0,
            pp_stack: Vec::new(),
            define_depth: None,
            mode: LexMode::Code,
            line: 0,
            line_buf: Vec::with_capacity(128),
            at_line_start: true,
            line_indent: 0,
            line_has_code: false,
            line_suppressed: false,
            line_prev_non_cr: 0,
            pending_byte: 0,
            ident_len: 0,
            escape: false,
            quote_run: 0,
            brace_blocks: 0,
            brace_covered: 0,
            non_blank_lines: 0,
            indents: if opts.indent == IndentPolicy::Never {
                Vec::new()
            } else {
                Vec::with_capacity(256)
            },
            truncated: false,
        }
    }

    pub(super) fn emit(&mut self, start: usize, end: usize, kind: FoldKind) {
        if end > start && self.ranges.len() < self.opts.max_ranges.saturating_mul(2) {
            self.ranges.push(FoldRange { start, end, kind });
        }
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) -> bool {
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            i += 1;
            if b == b'\n' {
                self.finish_line();
                self.line += 1;
                if self.line >= self.opts.max_lines {
                    self.truncated = true;
                    return true;
                }
                continue;
            }
            if b == b'\r' {
                continue;
            }
            if self.at_line_start {
                if b == b' ' {
                    self.line_indent = self.line_indent.saturating_add(1);
                } else if b == b'\t' {
                    let tab = self.opts.tab_width.max(1);
                    self.line_indent = ((self.line_indent / tab) + 1) * tab;
                } else {
                    self.at_line_start = false;
                    self.line_has_code = true;
                    if matches!(
                        self.mode,
                        LexMode::BlockComment { .. }
                            | LexMode::TripleStr { .. }
                            | LexMode::RawStr { .. }
                    ) {
                        self.line_suppressed = true;
                    }
                }
            }
            if self.lang.has_preprocessor() && self.line_buf.len() < 160 {
                self.line_buf.push(b);
            }
            let prev = self.pending_byte;
            self.pending_byte = b;
            let rest = &bytes[i..];
            self.step_byte(b, prev, rest);
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.ident_len = self.ident_len.saturating_add(1);
            } else {
                self.ident_len = 0;
            }
            self.line_prev_non_cr = b;
        }
        false
    }

    pub(super) fn close_bracket(&mut self, closer: u8) {
        if let Some(&(open, open_line)) = self.brackets.last()
            && matching_closer(open) == closer
        {
            self.brackets.pop();
            self.record_bracket_fold(open, open_line);
            return;
        }
        // Bounded recovery for stray unmatched brackets inside kernel macros.
        let search_floor = self.brackets.len().saturating_sub(16);
        for idx in (search_floor..self.brackets.len()).rev() {
            if matching_closer(self.brackets[idx].0) == closer {
                let (open, open_line) = self.brackets[idx];
                self.brackets.truncate(idx);
                self.record_bracket_fold(open, open_line);
                break;
            }
        }
    }

    fn record_bracket_fold(&mut self, open: u8, open_line: usize) {
        if self.line >= open_line + 2 {
            let end = self.line - 1;
            self.emit(open_line, end, FoldKind::Block);
            if open == b'{' {
                self.brace_blocks += 1;
                self.brace_covered += end - open_line;
            }
        }
    }

    pub(super) fn finish_line(&mut self) {
        let spliced = self.line_prev_non_cr == b'\\';
        // Handle C/C++ preprocessor directives at end of line.
        if self.lang.has_preprocessor()
            && !self.line_suppressed
            && !self.line_buf.is_empty()
            && let Some((kw, rest)) = parse_pp_directive(&self.line_buf)
        {
            match kw {
                b"if" | b"ifdef" | b"ifndef" => {
                    let parent_zero = self.pp_stack.last().is_some_and(|f| f.in_zero);
                    let in_zero = parent_zero || (kw == b"if" && is_zero_condition(rest));
                    if self.pp_stack.len() < self.opts.max_depth {
                        self.pp_stack.push(PpFrame {
                            branch_start: self.line,
                            entry_depth: self.line_entry_bracket_depth,
                            in_zero,
                        });
                    }
                }
                b"elif" | b"elifdef" | b"elifndef" | b"else" => {
                    let parent_zero =
                        self.pp_stack.len() >= 2 && self.pp_stack[self.pp_stack.len() - 2].in_zero;
                    let next_zero = parent_zero || (kw == b"elif" && is_zero_condition(rest));
                    let emit_range = self.pp_stack.last().and_then(|frame| {
                        (self.line >= frame.branch_start + 2)
                            .then_some((frame.branch_start, self.line - 1))
                    });
                    if let Some((s, e)) = emit_range {
                        self.emit(s, e, FoldKind::Preprocessor);
                    }
                    if let Some(frame) = self.pp_stack.last_mut() {
                        if self.brackets.len() > frame.entry_depth {
                            self.brackets.truncate(frame.entry_depth);
                        }
                        frame.branch_start = self.line;
                        frame.in_zero = next_zero;
                    }
                }
                b"endif" => {
                    if let Some(frame) = self.pp_stack.pop()
                        && self.line >= frame.branch_start + 2
                    {
                        self.emit(frame.branch_start, self.line - 1, FoldKind::Preprocessor);
                    }
                }
                b"define" if self.define_depth.is_none() => {
                    // Revert unbalanced braces introduced inside multi-line macros.
                    self.define_depth = Some(self.line_entry_bracket_depth);
                }
                _ => {}
            }
        }
        if let Some(depth) = self.define_depth
            && !spliced
        {
            if self.brackets.len() != depth {
                self.brackets.truncate(depth);
            }
            self.define_depth = None;
        }
        // Reset single-line modes on newline unless line-spliced.
        match self.mode {
            LexMode::LineComment if !(spliced && self.lang.has_preprocessor()) => {
                self.mode = LexMode::Code;
            }
            LexMode::Str { .. } if !spliced => {
                self.mode = LexMode::Code;
                self.escape = false;
            }
            LexMode::RawStrOpen { .. } => {
                self.mode = LexMode::Code;
            }
            LexMode::RawStr {
                hashes,
                closing: Some(_),
            } => {
                self.mode = LexMode::RawStr {
                    hashes,
                    closing: None,
                };
            }
            _ => {}
        }
        if self.line_has_code {
            self.non_blank_lines += 1;
        }
        if self.opts.indent != IndentPolicy::Never {
            let ind = self.line_indent.min(0x3fff) as u16;
            let blank = u16::from(!self.line_has_code) << 14;
            let sup = u16::from(self.line_suppressed) << 15;
            self.indents.push(ind | blank | sup);
        }
        self.line_buf.clear();
        self.at_line_start = true;
        self.line_indent = 0;
        self.line_has_code = false;
        self.line_suppressed = false;
        self.line_prev_non_cr = 0;
        self.pending_byte = 0;
        self.ident_len = 0;
        self.line_entry_bracket_depth = self.brackets.len();
    }

    fn compute_indent_folds(&mut self) {
        let indents = std::mem::take(&mut self.indents);
        let mut stack: Vec<(u16, usize)> = Vec::new();
        let mut last_non_blank = 0usize;
        for (row, packed) in indents.into_iter().enumerate() {
            let ind = packed & 0x3fff;
            let blank = (packed & (1 << 14)) != 0;
            let suppressed = (packed & (1 << 15)) != 0;
            if blank || suppressed {
                continue;
            }
            while let Some(&(top_ind, top_start)) = stack.last() {
                if top_ind >= ind {
                    stack.pop();
                    if last_non_blank > top_start {
                        self.emit(top_start, last_non_blank, FoldKind::Indent);
                    }
                } else {
                    break;
                }
            }
            if stack.len() < self.opts.max_depth {
                stack.push((ind, row));
            }
            last_non_blank = row;
        }
        while let Some((_, top_start)) = stack.pop() {
            if last_non_blank > top_start {
                self.emit(top_start, last_non_blank, FoldKind::Indent);
            }
        }
    }

    pub(super) fn finalize(mut self) -> Vec<FoldRange> {
        let run_indent = match self.opts.indent {
            IndentPolicy::Always => true,
            IndentPolicy::Never => false,
            IndentPolicy::WhenNoDominantBraces => {
                self.brace_blocks == 0
                    || self.brace_covered.saturating_mul(4) < self.non_blank_lines
            }
        };
        if run_indent {
            self.compute_indent_folds();
        }
        let mut ranges = self.ranges;
        ranges.sort_unstable_by_key(|r| (r.start, Reverse(r.end), Reverse(r.kind.priority())));
        ranges.dedup_by_key(|r| r.start);
        ranges
    }
}
