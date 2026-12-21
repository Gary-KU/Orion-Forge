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
#[derive(Clone, Copy)]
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
    pub fn next(self, doc: &Document, row: Row) -> Option<Row> {
        if row.last {
            (row.line + 1 < doc.line_count()).then(|| self.row(doc, row.line + 1, 0, 0))
        } else {
            Some(self.row(doc, row.line, row.end, row.next_column))
        }
    }
    pub fn visible<'a>(self, ed: &'a Editor, count: usize) -> impl Iterator<Item = Row> + 'a {
        let first = (count > 0 && ed.top < ed.doc.line_count())
            .then(|| self.row(&ed.doc, ed.top, ed.wrap_start, ed.wrap_column));
        std::iter::successors(first, move |r| self.next(&ed.doc, *r)).take(count)
    }
    fn before(self, doc: &Document, row: Row) -> Option<Row> {
        if row.start > 0 {
            Some(self.containing(doc, row.line, row.start - 1))
        } else {
            row.line
                .checked_sub(1)
                .map(|line| self.containing(doc, line, usize::MAX))
        }
    }
    pub fn scroll(self, ed: &mut Editor, lines: i32) {
        let mut row = self.row(&ed.doc, ed.top, ed.wrap_start, ed.wrap_column);
        for _ in 0..lines.unsigned_abs().min(256) {
            let next = if lines > 0 {
                self.before(&ed.doc, row)
            } else {
                self.next(&ed.doc, row)
            };
            let Some(next) = next else { break };
            row = next;
        }
        (ed.top, ed.wrap_start, ed.wrap_column) = (row.line, row.start, row.column);
    }
    pub fn reveal(self, ed: &mut Editor, height: usize) {
        let (line, col) = ed.doc.cursor();
        ed.left = 0;
        ed.top = ed.top.min(line);
        let first = self.containing(&ed.doc, ed.top, ed.wrap_start);
        (ed.wrap_start, ed.wrap_column) = (first.start, first.column);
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
        assert_eq!(w.before(&doc, b), Some(a));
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
        assert_eq!(w.before(&doc, c), Some(b));
        assert_eq!(w.next(&doc, c).unwrap().column, 0);
        let narrow = Wrap { width: 1, tab: 8 };
        let oversized = narrow.row(&doc, 1, 0, 0);
        assert_eq!((oversized.end, oversized.next_column), (2, 2));
        assert!(narrow.next(&doc, oversized).unwrap().last);
    }
}
