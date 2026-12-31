//! Prepared on the search worker. Only display strings are shortened or
//! sanitized. Opening a hit always uses its original path and zero-based row.
use crate::{Editor, appearance};
use forge_project::{Hit, LineMatch};
use gpui::SharedString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) struct SearchHit {
    pub path: PathBuf,
    pub position: LocalPosition,
    /// File name only (primary label in the result row).
    pub name: SharedString,
    /// Full parent directory relative to the project root, `/`-separated;
    /// empty for files at the root.
    pub dir: SharedString,
    pub full_path: SharedString,
    pub excerpt: Option<Excerpt>,
}

/// Sent with the open request, so changing the search list during disk I/O
/// cannot substitute another row or query for the one that was clicked.
#[derive(Clone)]
pub(crate) struct LocalPosition {
    row: usize,
    col: usize,
    matched: Option<LineMatch>,
}

impl LocalPosition {
    pub fn caret(row: usize, col: usize) -> Self {
        Self {
            row,
            col,
            matched: None,
        }
    }

    pub fn reveal(
        &self,
        editor: &mut Editor,
        grid: (u16, u16),
        prefs: &appearance::Options,
    ) -> bool {
        if let Some(matched) = &self.matched {
            if editor.doc.page().is_some() || self.row >= editor.doc.line_count() {
                return false;
            }
            let Some(range) = matched.checked_range(&editor.doc.line(self.row)) else {
                return false;
            };
            editor.doc.set_cursor(self.row, range.start);
            // A match can straddle two soft-wrapped rows in a reused tab.
            // Unwrapped reveal already accounts for both selection edges.
            if prefs.wrap {
                editor.reveal(grid, prefs);
            }
            editor.doc.extend_cursor(self.row, range.end);
        } else {
            editor.doc.set_cursor(self.row, self.col);
        }
        editor.reveal(grid, prefs);
        true
    }
}

pub(crate) struct Excerpt {
    pub line: SharedString,
    pub preview: SharedString,
    pub compact: SharedString,
    pub highlight: Option<Range<usize>>,
}

fn visible(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\t' => ' ',
            '\u{061c}'
            | '\u{200e}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => '�',
            c if c.is_control() => '�',
            c => c,
        })
        .collect()
}

impl SearchHit {
    pub(super) fn new(hit: Hit, root: &Path, query: &str) -> Self {
        let Hit {
            path,
            row,
            preview,
            matched,
        } = hit;
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let file = relative
            .file_name()
            .unwrap_or(relative.as_os_str())
            .to_string_lossy();
        let dir = relative
            .parent()
            .map(|parent| parent.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        Self {
            name: visible(&file).into(),
            dir: visible(&dir).into(),
            full_path: visible(&path.to_string_lossy()).into(),
            path,
            position: LocalPosition {
                row,
                col: 0,
                matched,
            },
            // An empty search enumerates files. Its row zero is not a match.
            excerpt: (!query.is_empty()).then(|| Excerpt::new(row, &preview, query)),
        }
    }
}

impl Excerpt {
    fn new(row: usize, preview: &str, query: &str) -> Self {
        // The search engine returns up to 180 characters. Keep the match
        // near the start of the narrow row and the whole excerpt in the tip.
        let mut compact = String::new();
        let highlight = preview.find(query).map(|start| {
            let before = preview[..start].trim_start();
            let left = before
                .grapheme_indices(true)
                .rev()
                .nth(5)
                .map_or(0, |(i, _)| i);
            if left > 0 {
                compact.push('…');
            }
            compact.push_str(&visible(&before[left..]));
            let first = compact.len();
            compact.push_str(&visible(query));
            let end = compact.len();
            compact.push_str(&visible(&preview[start + query.len()..]));
            first..end
        });
        let preview: SharedString = visible(preview).into();
        Self {
            line: format!("L{}", row + 1).into(),
            // A very long query may itself be clipped by the preview limit.
            compact: if highlight.is_some() {
                compact.into()
            } else {
                preview.clone()
            },
            preview,
            highlight,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Hit, Path, SearchHit};
    use crate::{Content, Document, Tab, appearance};
    use std::sync::atomic::AtomicBool;

    fn result(row: usize, text: &str, query: &str) -> SearchHit {
        let root = Path::new("project");
        let path = root.join("a_very_long_directory_name/kernel/src/main.c");
        SearchHit::new(
            Hit {
                path,
                row,
                preview: text.into(),
                matched: None,
            },
            root,
            query,
        )
    }

    #[test]
    fn same_file_rows_keep_distinct_lines_and_original_jump_targets() {
        let a = result(0, "ForgeTerm A", "ForgeTerm");
        let b = result(12344, "ForgeTerm B", "ForgeTerm");
        assert_eq!(a.name.as_str(), "main.c");
        assert_eq!(a.dir.as_str(), "a_very_long_directory_name/kernel/src");
        assert_eq!(a.path, b.path);
        assert_eq!(a.full_path.as_str(), a.path.to_string_lossy());
        assert_eq!((a.position.row, b.position.row), (0, 12344));
        let (a, b) = (a.excerpt.unwrap(), b.excerpt.unwrap());
        assert_eq!(a.line.as_str(), "L1");
        assert_eq!(b.line.as_str(), "L12345");
        assert_ne!(a.compact, b.compact);
    }

    #[test]
    fn compact_excerpt_retains_utf8_match_and_full_detail() {
        let text = "\t很长的代码前缀和变量e\u{301}\u{202e} 目标值\u{1b}!";
        let hit = result(9, text, "目标值").excerpt.unwrap();
        assert!(hit.compact.starts_with('…'));
        assert_eq!(&hit.compact.as_str()[hit.highlight.unwrap()], "目标值");
        assert_eq!(
            hit.preview.as_str(),
            " 很长的代码前缀和变量e\u{301}� 目标值�!"
        );
    }

    #[test]
    fn file_listing_and_clipped_queries_do_not_invent_matches() {
        assert!(result(0, "main.c", "").excerpt.is_none());
        let hit = result(1, "abcdef", "abcdefg").excerpt.unwrap();
        assert!(hit.highlight.is_none());
        assert_eq!(hit.compact, hit.preview);
    }

    #[test]
    fn real_project_jump_reveals_the_first_hit_in_a_new_or_scrolled_tab() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("README.md");
        let prefix = "中\t".repeat(90);
        let text = format!(
            "{}{}file://path and file://other",
            "line\r\n".repeat(18),
            prefix
        );
        std::fs::write(&path, text).unwrap();
        let mut hits =
            forge_project::search(root.path(), "file://", &AtomicBool::new(false)).unwrap();
        assert_eq!(hits.len(), 1);
        let hit = SearchHit::new(hits.remove(0), root.path(), "file://");
        forge_project::tree::check_file(root.path(), &hit.path).unwrap();
        let doc = Document::open(&hit.path).unwrap();
        let Content::Code(mut editor) = Tab::local_document(path, doc).content else {
            unreachable!()
        };
        let prefs = appearance::Options::default();
        let grid = (36, 6);
        let width = usize::from(grid.0) - crate::input::gutter(prefs.ty.numbers, grid.0);
        let start = prefix.chars().count();
        let cell = prefix.chars().fold(0, |x, ch| {
            x + crate::input::edit_width(ch, x, prefs.ty.tab_width)
        });
        for left in [0, cell + 10] {
            editor.left = left;
            assert!(hit.position.reveal(&mut editor, grid, &prefs));
            assert_eq!(editor.doc.selection(), Some(((18, start), (18, start + 7))));
            assert_eq!(editor.doc.selected_text().as_deref(), Some("file://"));
            assert!((editor.top..editor.top + 6).contains(&18));
            assert!(editor.left <= cell && cell + 7 < editor.left + width);
        }
        editor.doc.set_cursor(18, 0);
        editor.doc.insert("change ");
        let stamp = editor.doc.stamp();
        assert!(!hit.position.reveal(&mut editor, grid, &prefs));
        assert_eq!(editor.doc.stamp(), stamp);
        assert!(editor.doc.selection().is_none());
    }
}
