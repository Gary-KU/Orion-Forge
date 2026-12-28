//! Bounded, VS Code-style code folding range detection and collapsed-line state.
//!
//! Scans `Rope::chunks()` directly as UTF-8 bytes without per-line allocations:
//! - Matched `{...}`, `[...]`, `(...)` multi-line blocks (`offSide` closing line visible)
//! - Multi-line `/* ... */` comments (nested in Rust)
//! - C/C++/DTS `#if`/`#ifdef`/`#ifndef`/`#elif`/`#else`/`#endif` blocks
//! - Indentation-based blocks for Python, YAML, Kconfig, Makefile, and plain text
//!
//! Never mutates `Document::stamp()` or buffer text.
use crate::{Document, SyntaxInput, edit::indent_for_path};
use ropey::Rope;
use std::{cmp::Reverse, collections::BTreeMap, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FoldKind {
    Block,
    Comment,
    Preprocessor,
    Indent,
}

impl FoldKind {
    fn priority(self) -> u8 {
        match self {
            Self::Preprocessor => 3,
            Self::Block => 2,
            Self::Comment => 1,
            Self::Indent => 0,
        }
    }
}

/// VS Code folding range: `start` is the visible header line; collapsing hides
/// lines `(start + 1)..=end` inclusive (`start < end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRange {
    pub start: usize,
    pub end: usize,
    pub kind: FoldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentPolicy {
    Never,
    WhenNoDominantBraces,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldOptions {
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_depth: usize,
    pub max_ranges: usize,
    pub tab_width: usize,
    pub indent: IndentPolicy,
}

impl Default for FoldOptions {
    fn default() -> Self {
        Self {
            max_bytes: 2 * 1024 * 1024,
            max_lines: 65_536,
            max_depth: 256,
            max_ranges: 32_768,
            tab_width: 8,
            indent: IndentPolicy::WhenNoDominantBraces,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanLang {
    C,
    Cpp,
    Rust,
    Css,
    Js,
    Json,
    Python,
    HashLine,
    Plain,
}

impl ScanLang {
    fn detect(path: &Path) -> Self {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(name.as_str(), "makefile" | "gnumakefile" | "kbuild") || ext == "mk" {
            return Self::HashLine;
        }
        if name == "kconfig" || name.starts_with("kconfig.") || name.ends_with("_defconfig") {
            return Self::HashLine;
        }
        match ext.as_str() {
            "c" | "h" | "dts" | "dtsi" | "ld" | "lds" => Self::C,
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "inl" => Self::Cpp,
            "rs" => Self::Rust,
            "css" | "scss" | "less" => Self::Css,
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "java" | "kt" | "kts" | "go" | "bp" => {
                Self::Js
            }
            "json" => Self::Json,
            "py" | "pyi" => Self::Python,
            "yml" | "yaml" | "toml" | "sh" | "bash" | "zsh" | "ini" | "cfg" | "conf" => {
                Self::HashLine
            }
            _ => Self::Plain,
        }
    }

    fn has_c_comments(self) -> bool {
        matches!(
            self,
            Self::C | Self::Cpp | Self::Rust | Self::Css | Self::Js | Self::Plain
        )
    }

    fn has_line_slash_comments(self) -> bool {
        matches!(self, Self::C | Self::Cpp | Self::Rust | Self::Js)
    }

    fn has_hash_comments(self) -> bool {
        matches!(self, Self::Python | Self::HashLine)
    }

    fn has_preprocessor(self) -> bool {
        matches!(self, Self::C | Self::Cpp)
    }

    fn nested_block_comments(self) -> bool {
        self == Self::Rust
    }
}

impl FoldOptions {
    pub fn for_path(path: &Path) -> Self {
        let lang = ScanLang::detect(path);
        let tab_width = indent_for_path(path).map_or(8, |(w, _)| w.max(1));
        let indent = match lang {
            ScanLang::Python | ScanLang::HashLine => IndentPolicy::Always,
            ScanLang::C | ScanLang::Cpp | ScanLang::Rust | ScanLang::Css | ScanLang::Json => {
                IndentPolicy::Never
            }
            ScanLang::Js | ScanLang::Plain => IndentPolicy::WhenNoDominantBraces,
        };
        Self {
            tab_width,
            indent,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoldReport {
    /// Sorted by `start` ascending, strictly unique `start`.
    pub ranges: Vec<FoldRange>,
    pub truncated: bool,
    pub revision: u64,
}

impl FoldReport {
    pub fn find(&self, start_line: usize) -> Option<FoldRange> {
        self.ranges
            .binary_search_by_key(&start_line, |r| r.start)
            .ok()
            .map(|i| self.ranges[i])
    }

    pub fn is_foldable(&self, start_line: usize) -> bool {
        self.find(start_line).is_some()
    }

    /// Deepest folding range enclosing `line` (`start <= line <= end`).
    pub fn enclosing(&self, line: usize) -> Option<FoldRange> {
        self.ranges
            .iter()
            .copied()
            .filter(|r| r.start <= line && line <= r.end)
            .max_by_key(|r| (r.start, Reverse(r.end)))
    }

    /// Deepest uncollapsed folding range enclosing `line` (`start <= line <= end`).
    pub fn enclosing_uncollapsed(&self, line: usize, state: &FoldState) -> Option<FoldRange> {
        self.ranges
            .iter()
            .copied()
            .filter(|r| r.start <= line && line <= r.end && !state.is_collapsed(r.start))
            .max_by_key(|r| (r.start, Reverse(r.end)))
    }

    /// All folding ranges strictly nested inside `parent` (`parent.start < r.start && r.end <= parent.end`).
    pub fn nested_in(&self, parent: FoldRange) -> Vec<FoldRange> {
        self.ranges
            .iter()
            .copied()
            .filter(|r| r.start > parent.start && r.end <= parent.end)
            .collect()
    }
}

#[derive(Clone, Copy)]
struct PpFrame {
    branch_start: usize,
    entry_depth: usize,
    in_zero: bool,
}

#[derive(Clone, Copy)]
enum LexMode {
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

fn matching_closer(open: u8) -> u8 {
    match open {
        b'{' => b'}',
        b'[' => b']',
        b'(' => b')',
        _ => 0,
    }
}

fn is_zero_condition(cond: &[u8]) -> bool {
    let mut s = cond;
    if let Some(idx) = s.windows(2).position(|w| w == b"//") {
        s = &s[..idx];
    }
    while let Some(start) = s.windows(2).position(|w| w == b"/*") {
        if let Some(rel_end) = s[start + 2..].windows(2).position(|w| w == b"*/") {
            let after = start + 2 + rel_end + 2;
            let trimmed = s[..start].trim_ascii();
            let rest = s[after..].trim_ascii();
            if !trimmed.is_empty() && rest.is_empty() {
                s = trimmed;
                continue;
            }
            if trimmed.is_empty() {
                s = rest;
                continue;
            }
            return false;
        } else {
            s = &s[..start];
            break;
        }
    }
    let trimmed = s.trim_ascii();
    let inner = trimmed
        .strip_prefix(b"(")
        .and_then(|s| s.strip_suffix(b")"))
        .map(<[u8]>::trim_ascii)
        .unwrap_or(trimmed);
    inner == b"0"
}

fn parse_pp_directive(line_bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let trimmed = line_bytes.trim_ascii_start();
    let rest = trimmed.strip_prefix(b"#")?.trim_ascii_start();
    let kw_len = rest.iter().take_while(|b| b.is_ascii_alphabetic()).count();
    if kw_len == 0 {
        return None;
    }
    Some((&rest[..kw_len], &rest[kw_len..]))
}

pub fn detect_for_rope(text: &Rope, path: &Path, revision: u64, opts: FoldOptions) -> FoldReport {
    let mut scanner = Scanner::new(ScanLang::detect(path), opts);
    let mut bytes_seen = 0usize;
    let mut truncated = false;
    for chunk in text.chunks() {
        let remaining = opts.max_bytes.saturating_sub(bytes_seen);
        if remaining == 0 {
            truncated = true;
            break;
        }
        let slice = if chunk.len() > remaining {
            truncated = true;
            &chunk.as_bytes()[..remaining]
        } else {
            chunk.as_bytes()
        };
        bytes_seen += slice.len();
        if scanner.feed(slice) {
            truncated = true;
            break;
        }
    }
    if !truncated {
        scanner.finish_line();
    }
    let mut ranges = scanner.finalize();
    if ranges.len() > opts.max_ranges {
        ranges.truncate(opts.max_ranges);
        truncated = true;
    }
    FoldReport {
        ranges,
        truncated,
        revision,
    }
}

pub fn detect_for_input(input: &SyntaxInput, path: &Path, opts: FoldOptions) -> FoldReport {
    let rope = Rope::from_str(&input.clone().into_text());
    detect_for_rope(&rope, path, 0, opts)
}

struct Scanner {
    lang: ScanLang,
    opts: FoldOptions,
    ranges: Vec<FoldRange>,
    brackets: Vec<(u8, usize)>,
    line_entry_bracket_depth: usize,
    pp_stack: Vec<PpFrame>,
    define_depth: Option<usize>,
    mode: LexMode,
    line: usize,
    line_buf: Vec<u8>,
    at_line_start: bool,
    line_indent: usize,
    line_has_code: bool,
    line_suppressed: bool,
    line_prev_non_cr: u8,
    pending_byte: u8,
    ident_len: u8,
    escape: bool,
    quote_run: u8,
    brace_blocks: usize,
    brace_covered: usize,
    non_blank_lines: usize,
    // Packed indent metrics: (indent & 0x3fff) | (blank << 14) | (suppressed << 15)
    indents: Vec<u16>,
    truncated: bool,
}

impl Scanner {
    fn new(lang: ScanLang, opts: FoldOptions) -> Self {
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

    fn emit(&mut self, start: usize, end: usize, kind: FoldKind) {
        if end > start && self.ranges.len() < self.opts.max_ranges.saturating_mul(2) {
            self.ranges.push(FoldRange { start, end, kind });
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> bool {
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

    fn step_byte(&mut self, b: u8, prev: u8, rest: &[u8]) {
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

    fn close_bracket(&mut self, closer: u8) {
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

    fn finish_line(&mut self) {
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

    fn finalize(mut self) -> Vec<FoldRange> {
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

/// Active collapsed folds and derived O(log M) line visibility index.
#[derive(Debug, Clone, Default)]
pub struct FoldState {
    collapsed: BTreeMap<usize, usize>,
    hidden_spans: Vec<(usize, usize)>,
    prefix_hidden: Vec<usize>,
    revision: u64,
    fold_rev: u64,
}

impl FoldState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.collapsed.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Monotonic counter incremented whenever `collapsed` actually changes.
    /// Safe to use as a cache key for minimap/scrollbar without touching `Document::stamp()`.
    pub fn fold_rev(&self) -> u64 {
        self.fold_rev
    }

    fn bump_rev(&mut self) {
        self.fold_rev = self.fold_rev.wrapping_add(1);
    }

    pub fn is_collapsed(&self, header_line: usize) -> bool {
        self.collapsed.contains_key(&header_line)
    }

    pub fn hidden_count(&self, header_line: usize) -> usize {
        self.collapsed
            .get(&header_line)
            .map_or(0, |&end| end.saturating_sub(header_line))
    }

    fn rebuild_spans(&mut self) {
        self.hidden_spans.clear();
        self.prefix_hidden.clear();
        let mut total = 0usize;
        for (&start, &end) in &self.collapsed {
            let h_start = start.saturating_add(1);
            if h_start > end {
                continue;
            }
            if let Some(last) = self.hidden_spans.last_mut()
                && h_start <= last.1.saturating_add(1)
            {
                if end > last.1 {
                    total += end - last.1;
                    last.1 = end;
                    *self.prefix_hidden.last_mut().expect("non-empty") = total;
                }
            } else {
                total += end - h_start + 1;
                self.hidden_spans.push((h_start, end));
                self.prefix_hidden.push(total);
            }
        }
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        if line == 0 || self.hidden_spans.is_empty() {
            return false;
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s <= line);
        idx > 0 && line <= self.hidden_spans[idx - 1].1
    }

    pub fn visible_lines(&self, line_count: usize) -> usize {
        if line_count == 0 {
            return 0;
        }
        let hidden = self.hidden_before(line_count);
        line_count.saturating_sub(hidden)
    }

    pub fn hidden_before(&self, line: usize) -> usize {
        if self.hidden_spans.is_empty() || line == 0 {
            return 0;
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s < line);
        if idx == 0 {
            return 0;
        }
        let (s, e) = self.hidden_spans[idx - 1];
        let prev = if idx >= 2 {
            self.prefix_hidden[idx - 2]
        } else {
            0
        };
        let end = e.min(line - 1);
        prev + end.saturating_sub(s) + 1
    }

    pub fn doc_to_visual(&self, line: usize) -> Option<usize> {
        (!self.is_hidden(line)).then(|| line.saturating_sub(self.hidden_before(line)))
    }

    pub fn visual_to_doc(&self, visual_row: usize, line_count: usize) -> Option<usize> {
        if visual_row >= self.visible_lines(line_count) {
            return None;
        }
        if self.hidden_spans.is_empty() {
            return Some(visual_row);
        }
        let mut lo = 0usize;
        let mut hi = self.hidden_spans.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            let prev = if mid > 0 {
                self.prefix_hidden[mid - 1]
            } else {
                0
            };
            let first_hidden_vis = self.hidden_spans[mid].0 - prev;
            if first_hidden_vis <= visual_row {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let hidden = if lo > 0 {
            self.prefix_hidden[lo - 1]
        } else {
            0
        };
        let doc = visual_row + hidden;
        (doc < line_count).then_some(doc)
    }

    pub fn next_visible(&self, line: usize, line_count: usize) -> Option<usize> {
        self.snap_forward(line.saturating_add(1), line_count)
    }

    pub fn prev_visible(&self, line: usize) -> Option<usize> {
        if line == 0 {
            return None;
        }
        Some(self.snap_backward(line - 1))
    }

    pub fn snap_forward(&self, line: usize, line_count: usize) -> Option<usize> {
        if line >= line_count {
            return None;
        }
        if !self.is_hidden(line) {
            return Some(line);
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s <= line);
        let after = self.hidden_spans[idx - 1].1.saturating_add(1);
        (after < line_count).then_some(after)
    }

    pub fn snap_backward(&self, line: usize) -> usize {
        if !self.is_hidden(line) {
            return line;
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s <= line);
        self.hidden_spans[idx - 1].0.saturating_sub(1)
    }

    pub fn fold(&mut self, range: FoldRange) -> bool {
        if range.end <= range.start {
            return false;
        }
        let changed = self.collapsed.insert(range.start, range.end) != Some(range.end);
        if changed {
            self.bump_rev();
            self.rebuild_spans();
        }
        changed
    }

    pub fn unfold(&mut self, start_line: usize) -> bool {
        let removed = self.collapsed.remove(&start_line).is_some();
        if removed {
            self.bump_rev();
            self.rebuild_spans();
        }
        removed
    }

    pub fn toggle(&mut self, line: usize, ranges: &[FoldRange]) -> bool {
        if self.collapsed.contains_key(&line) {
            self.unfold(line)
        } else if let Ok(i) = ranges.binary_search_by_key(&line, |r| r.start) {
            self.fold(ranges[i])
        } else {
            false
        }
    }

    pub fn toggle_recursive(&mut self, line: usize, report: &FoldReport) -> bool {
        let Some(parent) = report.find(line) else {
            return false;
        };
        let nested = report.nested_in(parent);
        let mut changed = false;
        if self.collapsed.contains_key(&line) {
            changed |= self.collapsed.remove(&line).is_some();
            for r in nested {
                changed |= self.collapsed.remove(&r.start).is_some();
            }
        } else {
            changed |= self.collapsed.insert(parent.start, parent.end) != Some(parent.end);
            for r in nested {
                changed |= self.collapsed.insert(r.start, r.end) != Some(r.end);
            }
        }
        if changed {
            self.bump_rev();
            self.rebuild_spans();
        }
        changed
    }

    pub fn unfold_enclosing(&mut self, line: usize) -> bool {
        if !self.is_hidden(line) {
            return false;
        }
        let to_remove: Vec<usize> = self
            .collapsed
            .range(..line)
            .filter_map(|(&s, &e)| (e >= line).then_some(s))
            .collect();
        if to_remove.is_empty() {
            return false;
        }
        for s in to_remove {
            self.collapsed.remove(&s);
        }
        self.bump_rev();
        self.rebuild_spans();
        true
    }

    pub fn fold_all(&mut self, ranges: &[FoldRange], revision: u64) {
        let before = self.collapsed.clone();
        self.collapsed.clear();
        for r in ranges {
            if r.end > r.start {
                self.collapsed.insert(r.start, r.end);
            }
        }
        self.revision = revision;
        if self.collapsed != before {
            self.bump_rev();
            self.rebuild_spans();
        }
    }

    pub fn unfold_all(&mut self) {
        if !self.collapsed.is_empty() {
            self.collapsed.clear();
            self.hidden_spans.clear();
            self.prefix_hidden.clear();
            self.bump_rev();
        }
    }

    pub fn reconcile(&mut self, fresh: &[FoldRange], line_count: usize, revision: u64) {
        if self.collapsed.is_empty() {
            self.revision = revision;
            return;
        }
        let mut next = BTreeMap::new();
        for &start in self.collapsed.keys() {
            if let Ok(idx) = fresh.binary_search_by_key(&start, |r| r.start) {
                let r = fresh[idx];
                if r.end > r.start && r.end < line_count {
                    next.insert(r.start, r.end);
                }
            }
        }
        let changed = next != self.collapsed;
        self.collapsed = next;
        self.revision = revision;
        if changed {
            self.bump_rev();
            self.rebuild_spans();
        }
    }
}

impl Document {
    /// Bounded folding range detection for the active buffer.
    pub fn folding_ranges(&self, path: &Path) -> FoldReport {
        self.folding_ranges_with(path, FoldOptions::for_path(path))
    }

    pub fn folding_ranges_with(&self, path: &Path, opts: FoldOptions) -> FoldReport {
        if self.page.is_some() {
            return FoldReport {
                ranges: Vec::new(),
                truncated: true,
                revision: self.stamp().0,
            };
        }
        detect_for_rope(&self.state.text, path, self.stamp().0, opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_c_braces_comments_and_preprocessor_ignoring_strings() {
        let src = "\
/* header\n\
 * comment\n\
 */\n\
#ifdef CONFIG_FOO\n\
int foo(int a) {\n\
    const char *s = \"{\";\n\
    if (a) {\n\
        return 1;\n\
    }\n\
    return 0;\n\
}\n\
#else\n\
int bar(void) {\n\
    return 2;\n\
}\n\
#endif\n";
        let report = detect_for_rope(
            &Rope::from_str(src),
            Path::new("drv.c"),
            1,
            FoldOptions::for_path(Path::new("drv.c")),
        );
        assert_eq!(
            report.find(0),
            Some(FoldRange {
                start: 0,
                end: 2,
                kind: FoldKind::Comment
            })
        );
        assert_eq!(
            report.find(3),
            Some(FoldRange {
                start: 3,
                end: 10,
                kind: FoldKind::Preprocessor
            })
        );
        assert_eq!(
            report.find(4),
            Some(FoldRange {
                start: 4,
                end: 9,
                kind: FoldKind::Block
            })
        );
        assert_eq!(
            report.find(6),
            Some(FoldRange {
                start: 6,
                end: 7,
                kind: FoldKind::Block
            })
        );
        assert_eq!(
            report.find(11),
            Some(FoldRange {
                start: 11,
                end: 14,
                kind: FoldKind::Preprocessor
            })
        );
        assert_eq!(
            report.find(12),
            Some(FoldRange {
                start: 12,
                end: 13,
                kind: FoldKind::Block
            })
        );
    }

    #[test]
    fn python_indentation_and_fold_state_mapping() {
        let src = concat!(
            "def alpha():\n",
            "    x = 1\n",
            "    if x:\n",
            "        return 2\n",
            "\n",
            "def beta():\n",
            "    return 3\n",
        );
        let report = detect_for_rope(
            &Rope::from_str(src),
            Path::new("test.py"),
            1,
            FoldOptions::for_path(Path::new("test.py")),
        );
        assert_eq!(
            report.find(0),
            Some(FoldRange {
                start: 0,
                end: 3,
                kind: FoldKind::Indent
            })
        );
        assert_eq!(
            report.find(2),
            Some(FoldRange {
                start: 2,
                end: 3,
                kind: FoldKind::Indent
            })
        );
        assert_eq!(
            report.find(5),
            Some(FoldRange {
                start: 5,
                end: 6,
                kind: FoldKind::Indent
            })
        );

        let mut state = FoldState::new();
        assert!(state.toggle(0, &report.ranges));
        assert!(state.is_hidden(1) && state.is_hidden(3) && !state.is_hidden(4));
        assert_eq!(state.visible_lines(7), 4);
        assert_eq!(state.visual_to_doc(0, 7), Some(0));
        assert_eq!(state.visual_to_doc(1, 7), Some(4));
        assert_eq!(state.visual_to_doc(2, 7), Some(5));
        assert_eq!(state.next_visible(0, 7), Some(4));
        assert_eq!(state.prev_visible(4), Some(0));
        assert!(state.unfold_enclosing(2));
        assert!(!state.is_hidden(2));
        assert_eq!(state.visible_lines(7), 7);
    }

    #[test]
    fn guards_if_zero_and_multiline_macros() {
        let src = "\
#define BEGIN do {\n\
    int a = 0;\n\
#if 0\n\
void broken( {\n\
#endif\n\
int ok(void) {\n\
    return 1;\n\
}\n";
        let report = detect_for_rope(
            &Rope::from_str(src),
            Path::new("m.c"),
            1,
            FoldOptions::for_path(Path::new("m.c")),
        );
        assert_eq!(
            report.find(2),
            Some(FoldRange {
                start: 2,
                end: 3,
                kind: FoldKind::Preprocessor
            })
        );
        assert_eq!(
            report.find(5),
            Some(FoldRange {
                start: 5,
                end: 6,
                kind: FoldKind::Block
            })
        );
    }

    #[test]
    fn handles_one_line_blocks_and_reconciles_edits() {
        let src = "void f(void) {}\nvoid g(void) {\n    return;\n}\n";
        let report = detect_for_rope(
            &Rope::from_str(src),
            Path::new("x.c"),
            1,
            FoldOptions::for_path(Path::new("x.c")),
        );
        assert!(report.find(0).is_none());
        assert_eq!(
            report.find(1),
            Some(FoldRange {
                start: 1,
                end: 2,
                kind: FoldKind::Block
            })
        );
        let mut state = FoldState::new();
        state.fold_all(&report.ranges, 1);
        assert!(state.is_collapsed(1));
        state.reconcile(&[], 4, 2);
        assert!(state.is_empty());
    }

    #[test]
    fn nested_if_zero_comment_define_and_fold_rev() {
        let src = concat!(
            "#if 0 /* disabled */\n",
            "#ifdef INNER\n",
            "void stray(void) {\n",
            "#endif\n",
            "#endif\n",
            "#define BEGIN do { \\\n",
            "    int _x = 0;\n",
            "void real_fn(void) {\n",
            "    int a = 1;\n",
            "    int b = 2;\n",
            "}\n",
        );
        let report = detect_for_rope(
            &Rope::from_str(src),
            Path::new("drv.c"),
            1,
            FoldOptions::for_path(Path::new("drv.c")),
        );
        assert_eq!(
            report.find(7),
            Some(FoldRange {
                start: 7,
                end: 9,
                kind: FoldKind::Block
            })
        );
        assert!(report.find(2).is_none());
        let mut state = FoldState::new();
        let r0 = state.fold_rev();
        assert!(!state.unfold(99));
        assert_eq!(state.fold_rev(), r0);
        assert!(state.fold(report.find(7).unwrap()));
        let r1 = state.fold_rev();
        assert!(r1 > r0);
        assert!(!state.fold(report.find(7).unwrap()));
        assert_eq!(state.fold_rev(), r1);
        assert!(state.unfold(7));
        assert!(state.fold_rev() > r1);
    }

    #[test]
    fn rust_char_literals_lifetimes_and_raw_strings_preserve_folds() {
        let src = concat!(
            "fn parse<'a>(s: &'a str) -> bool {\n",
            "    let open = '{';\n",
            "    let close = '}';\n",
            "    let esc = '\\'';\n",
            "    let uni = '\\u{7b}';\n",
            "    let cjk = '中';\n",
            "    let raw1 = r#\"{\"#;\n",
            "    let raw2 = r##\"}\"##;\n",
            "    let raw3 = br#\"\n",
            "        fn fake() {\n",
            "    \"#;\n",
            "    if s.contains(open) && s.contains(close) {\n",
            "        let _ = (esc, uni, cjk, raw1, raw2, raw3);\n",
            "        return true;\n",
            "    }\n",
            "    false\n",
            "}\n",
        );
        let path = Path::new("parser.rs");
        let report = detect_for_rope(&Rope::from_str(src), path, 1, FoldOptions::for_path(path));
        assert_eq!(
            report.find(0),
            Some(FoldRange {
                start: 0,
                end: 15,
                kind: FoldKind::Block,
            })
        );
        assert_eq!(
            report.find(11),
            Some(FoldRange {
                start: 11,
                end: 13,
                kind: FoldKind::Block,
            })
        );
        assert!(report.find(1).is_none());
        assert!(report.find(9).is_none());
    }
}
