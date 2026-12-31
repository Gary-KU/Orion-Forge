//! Bounded, VS Code-style code folding range detection and collapsed-line state.
//!
//! Scans `Rope::chunks()` directly as UTF-8 bytes without per-line allocations:
//! - Matched `{...}`, `[...]`, `(...)` multi-line blocks (`offSide` closing line visible)
//! - Multi-line `/* ... */` comments (nested in Rust)
//! - C/C++/DTS `#if`/`#ifdef`/`#ifndef`/`#elif`/`#else`/`#endif` blocks
//! - Indentation-based blocks for Python, YAML, Kconfig, Makefile, and plain text
//!
//! Never mutates `Document::stamp()` or buffer text.
mod lang;
mod lexer;
mod scanner;
mod state;

pub use state::FoldState;

use crate::{Document, SyntaxInput, edit::indent_for_path};
use lang::ScanLang;
use ropey::Rope;
use scanner::Scanner;
use std::{cmp::Reverse, path::Path};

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
mod tests;
