//! Translate visual cells and mouse gestures to Document's scalar coordinates.
use super::*;

/// Column is measured in cells from the *physical* line start. A horizontal
/// clip or a soft wrap must not move the next tab stop.
pub(crate) fn edit_width(ch: char, column: usize, tab: usize) -> usize {
    if ch == '\t' {
        forge_editor::tab_advance(column, tab)
    } else {
        cell_width(ch)
    }
}

pub(crate) fn edit_columns(doc: &Document, row: usize, col: usize, tab: usize) -> usize {
    doc.line_chars(row)
        .take(col)
        .fold(0, |x, ch| x + edit_width(ch, x, tab))
}

pub(crate) fn gutter(numbers: bool, width: u16) -> usize {
    if numbers && width > 9 { 9 } else { 0 }
}

impl Editor {
    /// Returns `(top_visual_row, total_visible_lines)` using the current fold state.
    pub(crate) fn top_visual(&self) -> (usize, usize) {
        let total = self.doc.line_count();
        if self.folding.state.is_empty() {
            (self.top.min(total.saturating_sub(1)), total)
        } else {
            let cur = self
                .folding
                .state
                .snap_backward(self.top.min(total.saturating_sub(1)));
            let vis_top = self.folding.state.doc_to_visual(cur).unwrap_or(0);
            let vis_total = self.folding.state.visible_lines(total);
            (vis_top, vis_total)
        }
    }

    /// Snap `self.top` out of hidden spans and clamp so the viewport stays full at EOF.
    pub(crate) fn clamp_top(&mut self, grid: (u16, u16), prefs: &appearance::Options) {
        let height = usize::from(grid.1).max(1);
        if prefs.wrap {
            let ty = self.typography(prefs.ty);
            wrapped::Wrap::new(grid, ty).clamp_eof_folded(self, height);
            return;
        }
        let line_count = self.doc.line_count();
        let (top_vis, vis_total) = self.top_visual();
        let max_vis = vis_total.saturating_sub(height);
        let next_vis = top_vis.min(max_vis);
        self.top = if self.folding.state.is_empty() {
            next_vis
        } else {
            self.folding
                .state
                .visual_to_doc(next_vis, line_count)
                .unwrap_or(0)
        };
        self.wrap_start = 0;
        self.wrap_column = 0;
    }

    pub fn reveal(&mut self, grid: (u16, u16), prefs: &appearance::Options) {
        self.sync_folds();
        let (row, col) = self.doc.cursor();
        // Auto-unfold any collapsed region hiding the caret or secondary carets (F12 / Find / Goto / Debug / Ctrl+D).
        self.folding.state.unfold_enclosing(row);
        if !self.folding.state.is_empty() {
            for (s, e) in self.doc.secondary_selections() {
                self.folding.state.unfold_enclosing(s.0);
                self.folding.state.unfold_enclosing(e.0);
            }
        }
        let ty = self.typography(prefs.ty);
        if prefs.wrap {
            return wrapped::Wrap::new(grid, ty).reveal(self, grid.1.into());
        }
        self.wrap_start = 0;
        self.wrap_column = 0;
        let x = edit_columns(&self.doc, row, col, ty.tab_width);
        let width = usize::from(grid.0)
            .saturating_sub(gutter(ty.numbers, grid.0))
            .max(1);
        let height = usize::from(grid.1);
        let line_count = self.doc.line_count();
        if self.folding.state.is_empty() {
            self.top = self
                .top
                .min(row)
                .max((row + 1).saturating_sub(height))
                .min(line_count.saturating_sub(height));
        } else {
            let cur_top = self.folding.state.snap_backward(self.top);
            let top_vis = self.folding.state.doc_to_visual(cur_top).unwrap_or(0);
            let row_vis = self.folding.state.doc_to_visual(row).unwrap_or(0);
            let max_vis = self
                .folding
                .state
                .visible_lines(line_count)
                .saturating_sub(height);
            let next_vis = top_vis
                .min(row_vis)
                .max((row_vis + 1).saturating_sub(height))
                .min(max_vis);
            self.top = self
                .folding
                .state
                .visual_to_doc(next_vis, line_count)
                .unwrap_or(0);
        }
        self.left = self.left.min(x).max((x + 1).saturating_sub(width));
        // The caret is just past a search match. Keeping only that cell in
        // view can leave every selected glyph clipped off the left edge.
        if self.left > 0
            && let Some(((start_row, start_col), end)) = self.doc.selection()
            && start_row == row
            && end == (row, col)
        {
            let start = edit_columns(&self.doc, row, start_col, ty.tab_width);
            if start < self.left {
                self.left = start
                    .saturating_sub((width / 5).min(10))
                    .max((x + 1).saturating_sub(width));
            }
        }
    }

    pub(super) fn hit(
        &self,
        y: usize,
        x: f32,
        prefs: &appearance::Options,
        grid: (u16, u16),
        word: bool,
    ) -> Pos {
        let ty = self.typography(prefs.ty);
        let cells = (x - gutter(ty.numbers, grid.0) as f32).max(0.);
        if prefs.wrap {
            let w = wrapped::Wrap::new(grid, ty);
            if let Some(r) = w.visible(self, y.saturating_add(1)).last() {
                return (
                    r.line,
                    r.start
                        + offset(
                            self.doc
                                .line_chars_from(r.line, r.start)
                                .take(r.end - r.start),
                            r.column,
                            cells,
                            ty.tab_width,
                            word,
                        ),
                );
            }
        }
        let line_count = self.doc.line_count();
        let row = if self.folding.state.is_empty() {
            self.top.saturating_add(y).min(line_count - 1)
        } else {
            let mut cur = self
                .folding
                .state
                .snap_forward(self.top, line_count)
                .unwrap_or(line_count - 1);
            for _ in 0..y {
                let Some(next) = self.folding.state.next_visible(cur, line_count) else {
                    break;
                };
                cur = next;
            }
            cur
        };
        (
            row,
            offset(
                self.doc.line_chars(row),
                0,
                cells + self.left as f32,
                ty.tab_width,
                word,
            ),
        )
    }
}

type Pos = (usize, usize);

// A caret snaps to the nearest edge. A double click belongs to the whole
// character under the pointer, including the right half of its last cell.
fn offset(
    chars: impl Iterator<Item = char>,
    origin: usize,
    cells: f32,
    tab: usize,
    word: bool,
) -> usize {
    let mut x = 0;
    let mut col = 0;
    for ch in chars {
        let width = edit_width(ch, origin + x, tab);
        let threshold = if word {
            width as f32
        } else {
            width as f32 * 0.5
        };
        if width > 0 && cells < x as f32 + threshold {
            break;
        }
        x += width;
        col += 1;
    }
    col
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Scalar,
    Word,
    Line,
}

impl Unit {
    pub(super) fn at(clicks: usize, gutter: bool) -> Self {
        match clicks {
            _ if gutter || clicks >= 3 => Self::Line,
            2 => Self::Word,
            _ => Self::Scalar,
        }
    }

    fn select(self, doc: &mut Document, (row, col): Pos) {
        match self {
            Self::Scalar => doc.set_cursor(row, col),
            Self::Word => doc.select_word(row, col),
            Self::Line => doc.select_line(row),
        }
    }
}

pub(crate) struct EditDrag {
    unit: Unit,
    start: (Pos, Pos),
    last: Pos,
}

impl EditDrag {
    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self {
            unit: Unit::Scalar,
            start: ((0, 0), (0, 0)),
            last: (0, 0),
        }
    }

    pub(super) fn start(doc: &mut Document, pos: Pos, unit: Unit, shift: bool) -> Self {
        if shift && unit == Unit::Scalar {
            doc.extend_cursor(pos.0, pos.1);
        } else {
            unit.select(doc, pos);
        }
        Self {
            unit,
            start: doc.selection().unwrap_or((pos, pos)),
            last: pos,
        }
    }

    pub(super) fn word(&self) -> bool {
        self.unit == Unit::Word
    }

    pub(super) fn update(&mut self, doc: &mut Document, pos: Pos) -> bool {
        if pos == self.last {
            return false;
        }
        self.last = pos;
        if self.unit == Unit::Scalar {
            doc.extend_cursor(pos.0, pos.1);
        } else {
            // Keep the entire initial word/line selected when dragging backwards
            // across the anchor. The document owns all word and CRLF boundaries.
            self.unit.select(doc, pos);
            let (lo, hi) = doc.selection().unwrap_or((pos, pos));
            let (anchor, head) = if lo < self.start.0 {
                (self.start.1, lo)
            } else {
                (self.start.0, hi.max(self.start.1))
            };
            doc.set_cursor(anchor.0, anchor.1);
            doc.extend_cursor(head.0, head.1);
        }
        true
    }
}

pub(super) fn edit_key(
    doc: &mut Document,
    key: &str,
    shift: bool,
    page: i32,
    tab: usize,
    spaces: bool,
) -> bool {
    let step = match key {
        "left" => Some((-1, 0)),
        "right" => Some((1, 0)),
        "up" => Some((0, -1)),
        "down" => Some((0, 1)),
        "pageup" => Some((0, -page)),
        "pagedown" => Some((0, page)),
        _ => None,
    };
    if let Some((dx, dy)) = step {
        if shift {
            doc.extend_by(dx, dy);
        } else {
            doc.move_by(dx, dy);
        }
        return true;
    }
    match key {
        "home" | "end" => {
            let row = doc.cursor().0;
            let col = if key == "home" { 0 } else { usize::MAX };
            if shift {
                doc.extend_cursor(row, col);
            } else {
                doc.set_cursor(row, col);
            }
        }
        "escape" => doc.clear_selection(),
        "backspace" => doc.backspace(),
        "delete" => doc.delete(),
        "enter" => doc.newline(),
        "tab" => doc.indent(shift, tab, spaces),
        _ => return false,
    }
    true
}

impl Workspace {
    pub(crate) fn copy_code(&mut self, cut: bool, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(ed),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        if cut && ed.doc.page().is_some() {
            self.status = "只读分页文档无法剪切，可使用复制".into();
            return;
        }
        let Some(text) = ed.doc.selected_text() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            ed.doc.delete();
            ed.reveal(self.grid, &self.prefs);
        }
    }

    pub(crate) fn end_edit_drag(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_terminal_drag = self.interaction.terminal_drag;
        self.interaction.cancel_drags();
        if was_terminal_drag
            && self.prefs.auto_copy
            && self.interaction.selection.is_some_and(|(a, b)| a != b)
            && self.prompt.is_none()
            && self.picker.is_none()
        {
            self.copy(cx);
            cx.notify();
        }
        self.minimap.drag = false;
        self.minimap.grab = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn hit_testing_matches_wide_and_combining_cells_and_tab_width() {
        let s = "A\t中e\u{301}";
        let doc = Document::from_remote(s).unwrap();
        for tab in [2, 4, 8] {
            let after_tab = tab as f32;
            assert_eq!(edit_columns(&doc, 0, 5, tab), tab + 3);
            assert_eq!(offset(s.chars(), 0, 1.1, tab, false), 1);
            assert_eq!(offset(s.chars(), 0, after_tab - 0.1, tab, false), 2);
            assert_eq!(offset(s.chars(), 0, after_tab + 1.5, tab, false), 3);
            assert_eq!(offset(s.chars(), 0, after_tab + 1.5, tab, true), 2);
            assert_eq!(offset(s.chars(), 0, after_tab + 2.9, tab, false), 5);
            // The same tab starts at local x=0 after a wrap at column 1.
            assert_eq!(offset(s.chars().skip(1), 1, after_tab - 1.1, tab, false), 1);
        }
    }

    #[test]
    fn hit_and_reveal_share_the_path_setting_and_wrapped_column() {
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./board.dts".into(),
        };
        let tab = Tab::from_remote(file, "A\t中e\u{301}".into()).unwrap();
        let Content::Code(mut ed) = tab.content else {
            panic!()
        };
        let mut prefs = appearance::Options {
            ty: appearance::Typography {
                numbers: false,
                ..Default::default()
            },
            wrap: false,
            ..Default::default()
        };
        let grid = (5, 3);
        ed.doc.set_cursor(0, 2);
        ed.reveal(grid, &prefs);
        assert_eq!(ed.left, 4);
        assert_eq!(ed.hit(0, 3.1, &prefs, grid, false), (0, 2));
        assert_eq!(ed.hit(0, 3.1, &prefs, grid, true), (0, 1));
        assert_eq!(ed.hit(0, 4.1, &prefs, grid, true), (0, 2));

        ed.doc = Document::from_remote("a 中e\u{301}\tX").unwrap();
        prefs.wrap = true;
        prefs.ty.auto_indent = false;
        prefs.ty.tab_width = 4;
        ed.doc.set_cursor(0, 6);
        ed.reveal(grid, &prefs);
        assert_eq!(ed.left, 0);
        assert_eq!(ed.hit(2, 1.6, &prefs, grid, false), (0, 6));
        assert_eq!(ed.hit(2, 2.9, &prefs, grid, true), (0, 5));
        assert_eq!(ed.hit(2, 3.1, &prefs, grid, true), (0, 6));
    }

    #[test]
    fn drag_and_shift_click_keep_the_original_anchor() {
        let mut doc = Document::from_remote("A中B\r\nXY").unwrap();
        let mut drag = EditDrag::start(&mut doc, (1, 1), Unit::Scalar, false);
        assert!(drag.update(&mut doc, (0, 1)));
        assert_eq!(doc.selected_text().as_deref(), Some("中B\r\nX"));
        assert!(!drag.update(&mut doc, (0, 1)));
        EditDrag::start(&mut doc, (1, 2), Unit::Scalar, true);
        assert_eq!(doc.selected_text().as_deref(), Some("Y"));
        assert!(edit_key(&mut doc, "backspace", false, 10, 4, true));
        assert_eq!(doc.export_text().unwrap(), "A中B\r\nX");
    }

    #[test]
    fn double_and_triple_drag_extend_by_whole_words_and_lines() {
        let mut doc = Document::from_remote("one two three\nfour\nfive").unwrap();
        let mut drag = EditDrag::start(&mut doc, (0, 5), Unit::at(2, false), false);
        assert_eq!(doc.selected_text().as_deref(), Some("two"));
        drag.update(&mut doc, (0, 1));
        assert_eq!(doc.selected_text().as_deref(), Some("one two"));
        drag.update(&mut doc, (0, 10));
        assert_eq!(doc.selected_text().as_deref(), Some("two three"));
        let mut drag = EditDrag::start(&mut doc, (1, 2), Unit::at(3, false), false);
        assert_eq!(doc.selected_text().as_deref(), Some("four\n"));
        drag.update(&mut doc, (0, 3));
        assert_eq!(
            doc.selected_text().as_deref(),
            Some("one two three\nfour\n")
        );
        drag.update(&mut doc, (2, 1));
        assert_eq!(doc.selected_text().as_deref(), Some("four\nfive"));
    }

    #[test]
    fn keyboard_extends_replaces_and_indents_without_converting_crlf() {
        let mut doc = Document::from_remote("a\r\nb").unwrap();
        let key = |d: &mut Document, k, shift| assert!(edit_key(d, k, shift, 10, 2, true));
        key(&mut doc, "end", true);
        assert_eq!(doc.selected_text().as_deref(), Some("a"));
        key(&mut doc, "home", true);
        assert_eq!(doc.selection(), None);
        key(&mut doc, "right", true);
        doc.insert("z");
        assert_eq!(doc.line(0), "z");
        doc.select_all();
        key(&mut doc, "tab", false);
        assert_eq!(doc.export_text().unwrap(), "  z\r\n  b");
        key(&mut doc, "tab", true);
        assert_eq!(doc.export_text().unwrap(), "z\r\nb");
        key(&mut doc, "escape", false);
        assert_eq!(doc.selection(), None);
    }
}
