//! Immutable syntax snapshots. The parser and its cursor are never retained by
//! the workspace. Only the most recently accepted tree needs to be kept alive.
mod color;
mod delta;

use crate::Document;
use ropey::Rope;
use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tree_sitter::{Language, ParseOptions, Parser, Tree};

#[derive(Clone)]
pub struct SyntaxInput {
    document: Arc<()>,
    text: Rope,
    revision: u64,
}

impl SyntaxInput {
    /// Materialize only on the worker that needs contiguous text (LSP or project search).
    pub fn into_text(self) -> String {
        self.text.to_string()
    }
}

impl Document {
    /// O(1) snapshot for a worker. Editing the source forks only affected pages.
    pub fn syntax_input(&self) -> Option<SyntaxInput> {
        if self.page.is_some() || self.state.text.len_bytes() > 1024 * 1024 {
            return None;
        }
        Some(SyntaxInput {
            document: self.syntax_id.clone(),
            text: self.state.text.clone(),
            revision: self.state.revision,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grammar {
    Rust,
    Css,
}

impl Grammar {
    fn for_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()? {
            ext if ext.eq_ignore_ascii_case("rs") => Some(Self::Rust),
            ext if ext.eq_ignore_ascii_case("css") => Some(Self::Css),
            _ => None,
        }
    }

    fn language(self) -> Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Css => tree_sitter_css::LANGUAGE.into(),
        }
    }
}

pub struct Syntax {
    input: SyntaxInput,
    grammar: Grammar,
    tree: Tree,
    incremental: bool,
}

impl Syntax {
    /// True only for incremental grammars. Line-local highlighters do not
    /// require a parser, background work, or a full document snapshot.
    pub fn supported(path: &Path) -> bool {
        Grammar::for_path(path).is_some()
    }

    pub fn revision(&self) -> u64 {
        self.input.revision
    }

    /// True when the parser was given an edited prior tree, not a claim about
    /// how many individual nodes the grammar was able to reuse.
    pub fn is_incremental(&self) -> bool {
        self.incremental
    }

    pub fn line(&self, row: usize) -> Vec<(String, u32)> {
        self.line_slice(row, 0..usize::MAX)
    }

    /// Zero-based Unicode scalar columns, half-open and clamped. Tabs are
    /// preserved. We only copy text in the visible range, not the complete line.
    pub fn line_slice(&self, row: usize, range: Range<usize>) -> Vec<(String, u32)> {
        let text = &self.input.text;
        let Some(line) = text.get_line(row) else {
            return Vec::new();
        };
        let mut width = line.len_chars();
        if width != 0 && line.char(width - 1) == '\n' {
            width -= 1;
            if width != 0 && line.char(width - 1) == '\r' {
                width -= 1;
            }
        }
        let end = range.end.min(width);
        if range.start >= end {
            return Vec::new();
        }
        let start_byte = text.line_to_byte(row) + line.char_to_byte(range.start);
        let fragment = line.slice(range.start..end).to_string();
        color::paint(&self.tree, start_byte, &fragment)
    }
}

/// Parse on a worker thread. Deriving one replacement from both snapshots
/// also supports undo, redo, and skipped intermediate revisions.
pub fn analyze(
    path: &Path,
    input: SyntaxInput,
    previous: Option<&Syntax>,
) -> Result<Syntax, String> {
    let grammar = Grammar::for_path(path).ok_or("仅支持 Rust 和 CSS 增量语法")?;
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.language())
        .map_err(|e| e.to_string())?;
    let prior = previous
        .filter(|prev| {
            prev.grammar == grammar && Arc::ptr_eq(&input.document, &prev.input.document)
        })
        .map(|prev| {
            let mut copy = prev.tree.clone();
            if let Some(edit) = delta::between(&prev.input.text, &input.text) {
                copy.edit(&edit);
            }
            copy
        });

    // Yield periodically on pathological inputs. This is a cooperative time
    // budget, not a hard deadline for a single external scanner invocation.
    let start = Instant::now();
    let mut budget = |_: &tree_sitter::ParseState| {
        if start.elapsed() > Duration::from_secs(2) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut budget);
    let tree = parser
        .parse_with_options(
            &mut |offset, _| delta::chunk(&input.text, offset),
            prior.as_ref(),
            Some(options),
        )
        .ok_or("语法分析超时或被中止")?;
    Ok(Syntax {
        input,
        grammar,
        tree,
        incremental: prior.is_some(),
    })
}

#[cfg(test)]
mod tests;
