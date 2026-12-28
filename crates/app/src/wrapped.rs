//! Compute visual rows only for the visible portion of a Rope. A wrap is
//! expressed in character offsets and never becomes part of the file.
use super::*;
use crate::input::{edit_width, gutter};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// Cell coordinates in the unsplit line, not scalar offsets. Carry both
    /// through the viewport so a long prefix is not rescanned for each row.
    pub column: usize,
    pub next_column: usize,
    pub last: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wrap {
    width: usize,
    tab: usize,
}

impl Wrap {
    pub fn new(grid: (u16, u16), ty: appearance::Typography) -> Self {
        Self {
            width: usize::from(grid.0)
                .saturating_sub(gutter(ty.numbers, grid.0))
                .max(1),
            tab: ty.tab_width,
        }
    }
    fn row(self, doc: &Document, line: usize, start: usize, column: usize) -> Row {
        let mut x = column;
        let mut end = start;
        let mut split = None;
        for c in doc.line_chars_from(line, start) {
            let w = edit_width(c, x, self.tab);
            // A single glyph or tab can be wider than a narrow pane. Still
            // consume it and any combining marks so forward scroll progresses.
            if w > 0 && x > column && x + w > column + self.width {
                let (end, next_column) = split.unwrap_or((end, x));
                return Row {
                    line,
                    start,
                    end,
                    column,
                    next_column,
                    last: false,
                };
            }
            x += w;
            end += 1;
            if c.is_whitespace() || (w == 0 && split == Some((end - 1, x))) {
                split = Some((end, x));
            }
        }
        Row {
            line,
            start,
            end,
            column,
            next_column: x,
            last: true,
        }
    }
    fn containing(self, doc: &Document, line: usize, col: usize) -> Row {
        let mut row = self.row(doc, line, 0, 0);
        while !row.last && row.end <= col {
            row = self.row(doc, line, row.end, row.next_column);
        }
        row
    }
    #[cfg(test)]
    pub fn next(self, doc: &Document, row: Row) -> Option<Row> {
        if row.last {
            (row.line + 1 < doc.line_count()).then(|| self.row(doc, row.line + 1, 0, 0))
        } else {
            Some(self.row(doc, row.line, row.end, row.next_column))
        }
    }
    pub fn visible<'a>(self, ed: &'a Editor, count: usize) -> impl Iterator<Item = Row> + 'a {
        let line_count = ed.doc.line_count();
        let start = if ed.folding.state.is_empty() {
            (ed.top < line_count).then_some(ed.top)
        } else {
            ed.folding.state.snap_forward(ed.top, line_count)
        };
        let first = (count > 0)
            .then_some(start)
            .flatten()
            .map(|line| {
                let (s, c) = if line == ed.top {
                    (ed.wrap_start, ed.wrap_column)
                } else {
                    (0, 0)
                };
                self.row(&ed.doc, line, s, c)
            });
        std::iter::successors(first, move |r| {
            if r.last {
                let next_line = if ed.folding.state.is_empty() {
                    (r.line + 1 < line_count).then_some(r.line + 1)
                } else {
                    ed.folding.state.next_visible(r.line, line_count)
                }?;
                Some(self.row(&ed.doc, next_line, 0, 0))
            } else {
                Some(self.row(&ed.doc, r.line, r.end, r.next_column))
            }
        })
        .take(count)
    }
    fn next_visible_row(
        self,
        doc: &Document,
        folds: &forge_editor::folding::FoldState,
        row: Row,
    ) -> Option<Row> {
        if row.last {
            let line_count = doc.line_count();
            let next_line = if folds.is_empty() {
                (row.line + 1 < line_count).then_some(row.line + 1)
            } else {
                folds.next_visible(row.line, line_count)
            }?;
            Some(self.row(doc, next_line, 0, 0))
        } else {
            Some(self.row(doc, row.line, row.end, row.next_column))
        }
    }
    fn before_visible_row(
        self,
        doc: &Document,
        folds: &forge_editor::folding::FoldState,
        row: Row,
    ) -> Option<Row> {
        if row.start > 0 {
            Some(self.containing(doc, row.line, row.start - 1))
        } else {
            let prev_line = if folds.is_empty() {
                row.line.checked_sub(1)
            } else {
                folds.prev_visible(row.line)
            }?;
            Some(self.containing(doc, prev_line, usize::MAX))
        }
    }
    fn normalize_top(self, ed: &mut Editor) {
        let line_count = ed.doc.line_count();
        if line_count == 0 {
            (ed.top, ed.wrap_start, ed.wrap_column) = (0, 0, 0);
            return;
        }
        let clamped = ed.top.min(line_count - 1);
        let safe = if ed.folding.state.is_empty() {
            clamped
        } else {
            ed.folding.state.snap_backward(clamped)
        };
        if safe != ed.top {
            (ed.top, ed.wrap_start, ed.wrap_column) = (safe, 0, 0);
        } else {
            let first = self.containing(&ed.doc, ed.top, ed.wrap_start);
            (ed.wrap_start, ed.wrap_column) = (first.start, first.column);
        }
    }
    /// Keep a full viewport at EOF while respecting collapsed folds.
    pub fn clamp_eof_folded(self, ed: &mut Editor, height: usize) {
        let height = height.max(1);
        self.normalize_top(ed);
        let line_count = ed.doc.line_count();
        let top_vis = if ed.folding.state.is_empty() {
            ed.top
        } else {
            ed.folding.state.doc_to_visual(ed.top).unwrap_or(0)
        };
        let vis_total = if ed.folding.state.is_empty() {
            line_count
        } else {
            ed.folding.state.visible_lines(line_count)
        };
        if (top_vis > 0 || ed.wrap_start > 0) && vis_total.saturating_sub(top_vis) < height {
            let missing = height.saturating_sub(self.visible(ed, height).count());
            if missing > 0 {
                self.scroll(ed, missing as i32);
            }
        }
    }
    /// Keep a full viewport at EOF. Usually the visible line count proves
    /// there is enough room. Near EOF inspect only this page plus the step.
    pub fn scroll_view(
        self,
        ed: &mut Editor,
        height: usize,
        lines: i32,
    ) -> forge_terminal::ScrollState {
        let height = height.max(1);
        self.normalize_top(ed);
        let down = lines.clamp(-256, 0).unsigned_abs() as usize;
        let probe = height + down + 1;
        let line_count = ed.doc.line_count();
        let cur_vis = if ed.folding.state.is_empty() {
            ed.top
        } else {
            ed.folding.state.doc_to_visual(ed.top).unwrap_or(0)
        };
        let vis_total = if ed.folding.state.is_empty() {
            line_count
        } else {
            ed.folding.state.visible_lines(line_count)
        };
        let below = if vis_total.saturating_sub(cur_vis) >= probe {
            down + 1
        } else {
            self.visible(ed, probe).count().saturating_sub(height)
        };
        let before = (ed.top, ed.wrap_start);
        let delta = lines.max(-(below as i32));
        if delta != 0 {
            self.scroll(ed, delta);
        }
        let moved = before != (ed.top, ed.wrap_start);
        let after_vis = if ed.folding.state.is_empty() {
            ed.top
        } else {
            ed.folding.state.doc_to_visual(ed.top).unwrap_or(0)
        };
        forge_terminal::ScrollState {
            moved,
            can_up: after_vis != 0 || ed.wrap_start != 0,
            can_down: below > down || (moved && delta > 0),
        }
    }

    // The thumb uses logical lines plus a fractional position inside a
    // wrapped line. No file-wide layout/index is needed to jump or resize.
    pub fn position(doc: &Document, line: usize, start: usize) -> f64 {
        if start == 0 {
            return line as f64;
        }
        line as f64 + start as f64 / doc.width(line).max(1) as f64
    }

    pub fn position_folded(
        doc: &Document,
        folds: &forge_editor::folding::FoldState,
        line: usize,
        start: usize,
    ) -> f64 {
        if folds.is_empty() {
            return Self::position(doc, line, start);
        }
        let safe = folds.snap_backward(line);
        let vis = folds.doc_to_visual(safe).unwrap_or(0) as f64;
        if safe != line || start == 0 {
            vis
        } else {
            vis + start as f64 / doc.width(safe).max(1) as f64
        }
    }

    #[cfg(test)]
    pub fn last_page(self, doc: &Document, height: usize) -> f64 {
        self.last_page_folded(doc, &forge_editor::folding::FoldState::new(), height)
    }

    pub fn last_page_folded(
        self,
        doc: &Document,
        folds: &forge_editor::folding::FoldState,
        height: usize,
    ) -> f64 {
        let height = height.max(1);
        let line_count = doc.line_count();
        let vis_total = if folds.is_empty() {
            line_count
        } else {
            folds.visible_lines(line_count)
        };
        let start_vis = vis_total.saturating_sub(height);
        let start_line = if folds.is_empty() {
            start_vis
        } else {
            folds.visual_to_doc(start_vis, line_count).unwrap_or(0)
        };
        let mut tail = std::collections::VecDeque::with_capacity(height);
        let mut row = self.row(doc, start_line, 0, 0);
        loop {
            if tail.len() == height {
                tail.pop_front();
            }
            tail.push_back((row.line, row.start));
            let Some(next) = self.next_visible_row(doc, folds, row) else {
                break;
            };
            row = next;
        }
        let (line, start) = tail[0];
        Self::position_folded(doc, folds, line, start)
    }

    pub fn seek_folded(self, ed: &mut Editor, position: f64) {
        let line_count = ed.doc.line_count();
        if line_count == 0 {
            (ed.top, ed.wrap_start, ed.wrap_column) = (0, 0, 0);
            return;
        }
        let vis_total = if ed.folding.state.is_empty() {
            line_count
        } else {
            ed.folding.state.visible_lines(line_count)
        };
        let vis = (position.max(0.) as usize).min(vis_total.saturating_sub(1));
        let line = if ed.folding.state.is_empty() {
            vis
        } else {
            ed.folding.state.visual_to_doc(vis, line_count).unwrap_or(0)
        };
        let col = (position.max(0.).fract() * ed.doc.width(line) as f64).round() as usize;
        let row = self.containing(&ed.doc, line, col);
        (ed.top, ed.wrap_start, ed.wrap_column) = (line, row.start, row.column);
    }

    pub fn scroll(self, ed: &mut Editor, lines: i32) {
        self.normalize_top(ed);
        let mut row = self.row(&ed.doc, ed.top, ed.wrap_start, ed.wrap_column);
        for _ in 0..lines.unsigned_abs().min(256) {
            let next = if lines > 0 {
                self.before_visible_row(&ed.doc, &ed.folding.state, row)
            } else {
                self.next_visible_row(&ed.doc, &ed.folding.state, row)
            };
            let Some(next) = next else { break };
            row = next;
        }
        (ed.top, ed.wrap_start, ed.wrap_column) = (row.line, row.start, row.column);
    }
    pub fn reveal(self, ed: &mut Editor, height: usize) {
        let (line, col) = ed.doc.cursor();
        ed.left = 0;
        if ed.top > line {
            ed.top = line;
            ed.wrap_start = 0;
            ed.wrap_column = 0;
        }
        self.clamp_eof_folded(ed, height);
        if self
            .visible(ed, height)
            .any(|r| r.line == line && r.start <= col && (col < r.end || r.last))
        {
            return;
        }
        let target = self.containing(&ed.doc, line, col);
        let down = (target.line, target.start) > (ed.top, ed.wrap_start);
        (ed.top, ed.wrap_start, ed.wrap_column) = (line, target.start, target.column);
        if down {
            self.scroll(ed, height.saturating_sub(1) as i32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Wrap;
    use forge_editor::Document;
    #[test]
    fn wrapping_preserves_words_tabs_and_wide_text() {
        let doc = Document::from_remote("abc 中文xy\n\tAB\n").unwrap();
        let w = Wrap { width: 6, tab: 4 };
        let a = w.row(&doc, 0, 0, 0);
        assert_eq!(a.end, 4);
        let b = w.next(&doc, a).unwrap();
        assert!(b.last);
        assert_eq!(b.end, 8);
        assert_eq!(w.containing(&doc, 0, 4), b);
        let empty_folds = forge_editor::folding::FoldState::new();
        assert_eq!(w.before_visible_row(&doc, &empty_folds, b), Some(a));
        assert_eq!(w.next(&doc, b).unwrap().end, 3);
        let narrow = Wrap { width: 1, tab: 8 };
        assert_eq!(narrow.row(&doc, 1, 0, 0).end, 1);
    }

    #[test]
    fn continuation_tab_stops_use_logical_cells_and_word_split_rolls_back_both_offsets() {
        let doc = Document::from_remote("a 中e\u{301}\tX\r\n中\u{301}A").unwrap();
        let w = Wrap { width: 5, tab: 4 };
        let a = w.row(&doc, 0, 0, 0);
        assert_eq!((a.end, a.next_column), (2, 2));
        let b = w.next(&doc, a).unwrap();
        assert_eq!((b.start, b.end, b.column, b.next_column), (2, 5, 2, 5));
        let c = w.next(&doc, b).unwrap();
        assert_eq!((c.start, c.end, c.column, c.next_column), (5, 7, 5, 9));
        let empty_folds = forge_editor::folding::FoldState::new();
        assert_eq!(w.before_visible_row(&doc, &empty_folds, c), Some(b));
        assert_eq!(w.next(&doc, c).unwrap().column, 0);
        let narrow = Wrap { width: 1, tab: 8 };
        let oversized = narrow.row(&doc, 1, 0, 0);
        assert_eq!((oversized.end, oversized.next_column), (2, 2));
        assert!(narrow.next(&doc, oversized).unwrap().last);
    }

    #[test]
    fn wrapped_wheel_stops_at_the_last_full_visual_page() {
        use super::{Content, RemoteFile, Tab};
        let tab = Tab::from_remote(
            RemoteFile {
                host: "fixture".into(),
                path: "./demo.txt".into(),
            },
            "one\ntwo\n三四五六七八九十".into(),
        )
        .unwrap();
        let Content::Code(mut ed) = tab.content else {
            panic!()
        };
        let w = Wrap { width: 4, tab: 4 };
        let last = w.last_page(&ed.doc, 3);
        assert_eq!(last, 2.25);
        w.seek_folded(&mut ed, last);
        assert_eq!((ed.top, ed.wrap_start, ed.wrap_column), (2, 2, 4));
        assert_eq!(w.visible(&ed, 4).count(), 3);
        w.seek_folded(&mut ed, 0.);
        assert_eq!(w.last_page(&ed.doc, 10), 0.);
        let end = w.scroll_view(&mut ed, 3, -99);
        assert!(end.moved && end.can_up && !end.can_down);
        assert_eq!((ed.top, ed.wrap_start, ed.wrap_column), (2, 2, 4));
        for _ in 0..32 {
            let still = w.scroll_view(&mut ed, 3, -3);
            assert!(!still.moved && !still.can_down && still.can_up);
            assert_eq!(w.visible(&ed, 4).count(), 3);
        }
        assert!(w.scroll_view(&mut ed, 3, 1).can_down);
        let start = w.scroll_view(&mut ed, 3, 99);
        assert!(start.moved && !start.can_up && start.can_down);
        assert_eq!((ed.top, ed.wrap_start), (0, 0));
        assert_eq!(
            w.scroll_view(&mut ed, 10, -3),
            forge_terminal::ScrollState::default()
        );
        ed.doc.set_cursor(2, 8);
        w.reveal(&mut ed, 3);
        assert_eq!((ed.top, ed.wrap_start), (2, 2));
        w.reveal(&mut ed, 5);
        assert_eq!((ed.top, ed.wrap_start), (1, 0));
        assert!(!w.scroll_view(&mut ed, 5, -3).moved);
        let wider = Wrap { width: 8, tab: 4 };
        wider.reveal(&mut ed, 5);
        assert_eq!((ed.top, ed.wrap_start), (0, 0));
        assert!(!wider.scroll_view(&mut ed, 5, -3).moved);
    }
}
