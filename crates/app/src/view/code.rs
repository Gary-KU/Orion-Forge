//! Project the visible slice only. Both lexers return the original characters,
//! so document coordinates are stable across highlighting and tab expansion.
use super::*;
#[cfg(test)]
use crate::appearance::{SelectionColors, Typography};
use crate::{
    input::{edit_width, gutter},
    wrapped::Row,
};
use forge_editor::diff::Mark;

fn mix(a: u32, b: u32, weight: u32) -> u32 {
    let channel = |shift: u32| {
        let a = (a >> shift) & 255;
        let b = (b >> shift) & 255;
        ((a * (256 - weight) + b * weight + 128) >> 8) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Background fill used for the active editor pane's current cursor row.
pub(super) fn active_row_bg(skin: Palette, has_jump: bool) -> u32 {
    if has_jump {
        mix(skin.canvas, skin.accent, 40)
    } else {
        mix(skin.canvas, skin.primary, 15)
    }
}

/// Find the faintest accent tint distinguishable from this canvas. Use the
/// normal text ink whenever it still contrasts with the selected background.
#[cfg(test)]
fn selection_colors(p: Palette) -> (u32, u32) {
    p.selection_colors(SelectionColors::default())
}

/// Keep partially visible characters in the scalar range. The painter clips
/// their cell coverage, including a tab intersecting both viewport edges.
fn unwrapped(doc: &Document, line: usize, left: usize, room: usize, tab: usize) -> Row {
    let mut row = Row {
        line,
        start: 0,
        end: 0,
        column: 0,
        next_column: 0,
        last: true,
    };
    let right = left.saturating_add(room);
    for ch in doc.line_chars(line) {
        let width = edit_width(ch, row.next_column, tab);
        if row.next_column >= right && width > 0 {
            row.last = false;
            break;
        }
        row.next_column += width;
        row.end += 1;
        if row.next_column <= left {
            row.start = row.end;
            row.column = row.next_column;
        }
    }
    row
}

fn wrap_row(
    doc: &Document,
    line: usize,
    start: usize,
    column: usize,
    width: usize,
    tab: usize,
) -> Row {
    let mut x = column;
    let mut end = start;
    let mut split = None;
    for c in doc.line_chars_from(line, start) {
        let w = edit_width(c, x, tab);
        if w > 0 && x > column && x + w > column + width {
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

fn wrap_visible_unfolded(
    ed: &Editor,
    width: usize,
    tab: usize,
    count: usize,
) -> impl Iterator<Item = Row> + '_ {
    let line_count = ed.doc.line_count();
    let first = (count > 0 && ed.top < line_count)
        .then(|| wrap_row(&ed.doc, ed.top, ed.wrap_start, ed.wrap_column, width, tab));
    std::iter::successors(first, move |r| {
        if r.last {
            let next_line = (r.line + 1 < line_count).then_some(r.line + 1)?;
            Some(wrap_row(&ed.doc, next_line, 0, 0, width, tab))
        } else {
            Some(wrap_row(&ed.doc, r.line, r.end, r.next_column, width, tab))
        }
    })
    .take(count)
}

fn line_indent_cols(doc: &Document, line: usize, tab_width: usize) -> Option<usize> {
    let tab = tab_width.max(1);
    let mut cols = 0usize;
    for ch in doc.line_chars(line) {
        if ch == ' ' {
            cols += 1;
        } else if ch == '\t' {
            cols += tab - (cols % tab);
        } else {
            return Some(cols);
        }
    }
    None
}

fn effective_indent_cols(
    doc: &Document,
    folds: Option<&forge_editor::folding::FoldState>,
    line: usize,
    tab_width: usize,
) -> usize {
    if let Some(cols) = line_indent_cols(doc, line, tab_width) {
        return cols;
    }
    const SCAN: usize = 64;
    let line_count = doc.line_count();
    let active = folds.filter(|f| !f.is_empty());
    let prev = {
        let mut cur = line;
        let mut found = None;
        for _ in 0..SCAN {
            let Some(p) = (match active {
                Some(f) => f.prev_visible(cur),
                None => cur.checked_sub(1),
            }) else {
                break;
            };
            cur = p;
            if let Some(cols) = line_indent_cols(doc, cur, tab_width) {
                found = Some(cols);
                break;
            }
        }
        found
    };
    let next = {
        let mut cur = line;
        let mut found = None;
        for _ in 0..SCAN {
            let Some(nx) = (match active {
                Some(f) => f.next_visible(cur, line_count),
                None => (cur + 1 < line_count).then_some(cur + 1),
            }) else {
                break;
            };
            cur = nx;
            if let Some(cols) = line_indent_cols(doc, cur, tab_width) {
                found = Some(cols);
                break;
            }
        }
        found
    };
    match (prev, next) {
        (Some(a), Some(b)) => a.min(b),
        _ => 0,
    }
}

fn decimal_digits(mut n: usize) -> usize {
    let mut digits = 1;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}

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
fn bracket_depth_before(doc: &Document, target_line: usize) -> usize {
    let start = target_line.saturating_sub(240);
    let mut depth = 0usize;
    for line in start..target_line {
        let mut state = BracketLineState::default();
        scan_line_brackets(doc, line, usize::MAX, &mut depth, &mut state);
    }
    depth
}

impl Editor {
    #[cfg(test)]
    pub(super) fn frame(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        ty: Typography,
        wrap: bool,
    ) -> Frame {
        self.frame_with_selection(
            grid,
            breakpoints,
            skin,
            ty,
            wrap,
            SelectionColors::default(),
        )
    }

    #[cfg(test)]
    pub(super) fn frame_with_selection(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        ty: Typography,
        wrap: bool,
        selection_style: SelectionColors,
    ) -> Frame {
        let prefs = appearance::Options {
            ty,
            wrap,
            selection: selection_style,
            ..Default::default()
        };
        self.frame_with_options(grid, breakpoints, skin, &prefs)
    }

    pub(super) fn frame_with_options(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        prefs: &appearance::Options,
    ) -> Frame {
        self.frame_for_pane(grid, breakpoints, skin, prefs, true)
    }

    pub(super) fn frame_for_pane(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        prefs: &appearance::Options,
        active: bool,
    ) -> Frame {
        let ty = self.typography(prefs.ty);
        let wrap = prefs.wrap;
        let selection_style = prefs.selection;
        let code_folding = prefs.code_folding;
        let rainbow_brackets = prefs.rainbow_brackets;
        let active_folds = self.folding.active_state(code_folding);
        let (row, col) = self.doc.cursor();
        let numbers = gutter(ty.numbers, grid.0);
        let room = usize::from(grid.0) - numbers;
        if room == 0 {
            let mut overlay = self.folding.overlay.borrow_mut();
            overlay.gutter_cells = 0;
            overlay.tab_width = ty.tab_width.max(1);
            overlay.scroll_left = self.left;
            overlay.rows.clear();
            overlay.pair_cells.clear();
            return Frame::default();
        }
        let mut lines = Vec::with_capacity(grid.1 as usize);
        let selection = self.doc.selection().map(|(mut a, b)| {
            // Scalar keyboard selection can start inside a combining cluster.
            // Colour its base as a unit without changing the copied text.
            if self
                .doc
                .line_chars_from(a.0, a.1)
                .next()
                .is_some_and(|c| edit_width(c, 0, ty.tab_width) == 0)
            {
                a.1 = self
                    .doc
                    .line_chars(a.0)
                    .take(a.1)
                    .enumerate()
                    .filter_map(|(i, c)| (edit_width(c, 0, ty.tab_width) != 0).then_some(i))
                    .last()
                    .unwrap_or(0);
            }
            (a, b)
        });
        let selected = selection.map(|_| skin.selection_colors(selection_style));
        // Walk the sorted secondary ranges in lockstep with visible glyphs.
        // A collapsed range paints a faint block, not a replacement selection.
        let mut secondary = self.doc.secondary_selections().peekable();
        let mut secondary_at = |pos| {
            while let Some(&(a, b)) = secondary.peek() {
                if pos < a {
                    break;
                }
                if pos < b {
                    return Some(true);
                }
                secondary.next();
                if a == b && pos == a {
                    return Some(false);
                }
            }
            None
        };
        let path = self.origin.language_path();
        let pair = self.colors.pair(&self.doc, &path);
        let marks = self.colors.gutter(&self.doc);
        let pair_bg = mix(skin.canvas, skin.accent, 48);
        let jump = self.visible_mark();
        let current_bg = active_row_bg(skin, jump.is_some());
        let highlight_row = active.then_some(row);
        let bracket_palette = rainbow_brackets.then(|| skin.brackets());
        let mut depth = 0usize;
        let mut depth_line = usize::MAX;
        let mut depth_col = 0usize;
        let mut bracket_state = BracketLineState::default();
        let mut visual_folded = wrapped::Wrap::new(grid, ty).visible(
            self,
            if wrap && active_folds.is_some() {
                grid.1.into()
            } else {
                0
            },
        );
        let mut visual_unfolded = wrap_visible_unfolded(
            self,
            room,
            ty.tab_width,
            if wrap && active_folds.is_none() {
                grid.1.into()
            } else {
                0
            },
        );
        let mut cursor = None;
        let line_count = self.doc.line_count();
        let mut next_doc_line = match active_folds {
            Some(folds) => folds.snap_forward(self.top, line_count),
            None => (self.top < line_count).then_some(self.top),
        };
        let mut fold_rows = Vec::with_capacity(grid.1 as usize);
        let mut pair_cells = Vec::new();
        for y in 0..usize::from(grid.1) {
            let (r, left) = if wrap {
                let next = if active_folds.is_some() {
                    visual_folded.next()
                } else {
                    visual_unfolded.next()
                };
                let Some(r) = next else { break };
                (r, r.column)
            } else {
                let Some(line) = next_doc_line else { break };
                next_doc_line = match active_folds {
                    Some(folds) => folds.next_visible(line, line_count),
                    None => (line + 1 < line_count).then_some(line + 1),
                };
                (
                    unwrapped(&self.doc, line, self.left, room, ty.tab_width),
                    self.left,
                )
            };
            let n = r.line;
            let first_vis = !wrap || r.start == 0;
            let last_vis = !wrap || r.last;
            let foldable = code_folding && first_vis && self.folding.report.is_foldable(n);
            let collapsed = active_folds.is_some_and(|folds| folds.is_collapsed(n));
            let hidden_lines = if collapsed {
                active_folds.map_or(0, |folds| folds.hidden_count(n))
            } else {
                0
            };
            let leading_cols = effective_indent_cols(&self.doc, active_folds, n, ty.tab_width);
            let jump = jump.filter(|_| n == row);
            let background = if highlight_row == Some(n) {
                current_bg
            } else {
                skin.canvas
            };
            let right = left.saturating_add(room);
            let mut line = Vec::new();
            if numbers != 0 {
                let marked = breakpoints.binary_search(&((n + 1) as u32)).is_ok();
                let diff = marks
                    .and_then(|m| m.at(n))
                    .filter(|_| !wrap || r.start == 0);
                line.push(Run {
                    text: if wrap && r.start != 0 {
                        "       ".into()
                    } else if n < 99_999 {
                        format!("{:>5}{} ", n + 1, if marked { '●' } else { ' ' })
                    } else if n < 999_999 {
                        // Keep the fixed gutter width when line numbers grow.
                        format!("{:>6}{}", n + 1, if marked { '●' } else { ' ' })
                    } else if n < 9_999_999 {
                        (n + 1).to_string()
                    } else {
                        format!("…{:06}", (n + 1) % 1_000_000)
                    },
                    fg: if marked {
                        skin.error
                    } else if highlight_row == Some(n) {
                        skin.accent
                    } else {
                        skin.muted
                    },
                    bg: skin.canvas,
                });
                if let Some(mark) = diff {
                    // Reserve the final gutter cell, leaving breakpoint and
                    // source column coordinates stable during asynchronous work.
                    let label = &mut line[0].text;
                    if n < 99_999 {
                        label.pop();
                    } else if n < 999_999 {
                        *label = (n + 1).to_string();
                    } else {
                        *label = format!("…{:05}", (n + 1) % 100_000);
                    }
                    line.push(Run {
                        text: "▎".into(),
                        fg: match mark {
                            Mark::Added => skin.ok,
                            Mark::Changed => skin.warn,
                            Mark::Deleted => skin.error,
                        },
                        bg: skin.canvas,
                    });
                }
                // Dedicated 2-cell fold chevron slot (cols 7..9), or muted continuation mark on wrapped rows.
                line.push(Run {
                    text: if wrap && r.start != 0 {
                        "↪ ".into()
                    } else {
                        "  ".into()
                    },
                    fg: skin.muted,
                    bg: skin.canvas,
                });
            }
            let prefixes = line.len();
            let runs = if let Some(tree) = self.colors.at(self.doc.stamp().0) {
                tree.line_slice(n, r.start..r.end)
            } else {
                let fragment: String = self
                    .doc
                    .line_chars_from(n, r.start)
                    .take(r.end - r.start)
                    .collect();
                forge_editor::highlight_for_path(&path, &fragment)
            };
            let mut x = r.column;
            let mut offset = r.start;
            let mut attach = false;
            let mut caret = None;
            if rainbow_brackets {
                if n != depth_line {
                    // Keep depth aligned across wrapped lines or scrolled jumps.
                    depth = bracket_depth_before(&self.doc, n);
                    depth_line = n;
                    depth_col = 0;
                    bracket_state.reset();
                }
                if r.start > depth_col && depth_col == 0 {
                    scan_line_brackets(&self.doc, n, r.start, &mut depth, &mut bracket_state);
                }
            }
            for (text, color) in runs {
                let normal = skin.ink(color, true);
                let in_comment = color == forge_editor::COMMENT;
                for c in text.chars() {
                    let pos = (n, offset);
                    if pos == (row, col) {
                        caret = Some(x);
                    }
                    offset += 1;
                    // Track lightweight rainbow bracket nesting depth (skipping strings & // comments).
                    let bracket_tint = bracket_palette.and_then(|palette| {
                        bracket_state
                            .step(c, in_comment, &self.doc, n, offset, &mut depth)
                            .map(|d| palette[d % 3])
                    });
                    let width = edit_width(c, x, ty.tab_width);
                    if width == 0 {
                        // Never separate a mark from its glyph or attach it
                        // to a blank used for a clipped wide character.
                        if attach && let Some(run) = line.last_mut() {
                            run.text.push(c);
                        }
                        continue;
                    }
                    let prev_x = x;
                    let next = x + width;
                    let cells = next.min(right).saturating_sub(prev_x.max(left));
                    x = next;
                    attach = c != '\t' && cells == width;
                    if cells == 0 {
                        continue;
                    }
                    let vis_col = numbers + prev_x.max(left) - left;
                    let extra = secondary_at(pos);
                    let (fg, bg) = if let Some(colors) = selected
                        && (selection.is_some_and(|(a, b)| a <= pos && pos < b)
                            || extra == Some(true))
                    {
                        colors
                    } else if extra == Some(false) {
                        (skin.primary, skin.active)
                    } else if jump.is_some_and(|m| m.start <= pos.1 && pos.1 < m.end) {
                        (skin.canvas, skin.accent)
                    } else if pair.is_some_and(|(a, b)| a == pos || b == pos) {
                        pair_cells.push((y, vis_col, cells));
                        (bracket_tint.unwrap_or(skin.primary), pair_bg)
                    } else {
                        (bracket_tint.unwrap_or(normal), background)
                    };
                    if line.len() == prefixes
                        || line.last().is_none_or(|r| r.fg != fg || r.bg != bg)
                    {
                        line.push(Run {
                            text: String::new(),
                            fg,
                            bg,
                        });
                    }
                    if let Some(run) = line.last_mut() {
                        if attach {
                            run.text.push(c);
                        } else {
                            run.text.extend(std::iter::repeat_n(' ', cells));
                        }
                    }
                }
            }
            if rainbow_brackets {
                if r.last {
                    depth_line = n + 1;
                    depth_col = 0;
                    bracket_state.reset();
                } else if !wrap {
                    depth_line = usize::MAX;
                    depth_col = 0;
                    bracket_state.reset();
                } else {
                    depth_col = r.end;
                }
            }
            if r.last && (n, r.end) == (row, col) {
                caret = Some(r.next_column);
            }
            if let Some(x) = caret
                && x >= left
                && (wrap || x < right)
            {
                // A full final wrapped row has no spare cell for its caret.
                cursor = Some((numbers + (x - left).min(room - 1), y));
            }
            let mut used = r.next_column.saturating_sub(left).min(room);
            if r.last && (left..right).contains(&r.next_column) {
                let eol = (n, r.end);
                let cell = if selection.is_some_and(|(a, b)| a <= eol && n < b.0) {
                    selected
                } else if secondary_at(eol) == Some(false) {
                    Some((skin.primary, skin.active))
                } else {
                    None
                };
                if let Some((fg, bg)) = cell {
                    line.push(Run {
                        text: " ".into(),
                        fg,
                        bg,
                    });
                    used += 1;
                }
            }
            if highlight_row == Some(n) && used < room {
                line.push(Run {
                    text: " ".repeat(room - used),
                    fg: skin.primary,
                    bg: background,
                });
            }
            let pill_w = if hidden_lines > 0 {
                5 + decimal_digits(hidden_lines)
            } else {
                4
            };
            let pill_cells = if collapsed && last_vis && (r.next_column > left || r.end == 0) {
                if used + 1 + pill_w <= room {
                    Some((numbers + used + 1, numbers + used + 1 + pill_w))
                } else if room >= pill_w {
                    Some((numbers + room - pill_w, numbers + room))
                } else if room >= 4 {
                    Some((numbers + room - 4, numbers + room))
                } else {
                    None
                }
            } else {
                None
            };
            fold_rows.push(crate::folding_ui::RowFoldMeta {
                line: n,
                is_first_visual_row: first_vis,
                is_last_visual_row: last_vis,
                foldable,
                collapsed,
                hidden_lines,
                leading_cols,
                pill_cells,
            });
            lines.push(line);
        }
        {
            let mut overlay = self.folding.overlay.borrow_mut();
            overlay.gutter_cells = numbers;
            overlay.tab_width = ty.tab_width.max(1);
            overlay.scroll_left = if wrap { 0 } else { self.left };
            overlay.rows = fold_rows;
            overlay.pair_cells = pair_cells;
        }
        Frame {
            lines,
            cursor,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    fn editor(source: &str) -> Box<Editor> {
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./demo.c".into(),
        };
        let tab = Tab::from_remote(file, source.into()).unwrap();
        let Content::Code(ed) = tab.content else {
            panic!()
        };
        ed
    }

    fn selected(line: &[Run], p: Palette) -> String {
        line.iter()
            .filter(|r| r.bg == selection_colors(p).1)
            .map(|r| r.text.as_str())
            .collect()
    }

    fn four() -> Typography {
        Typography {
            numbers: false,
            tab_width: 4,
            auto_indent: false,
            ..Default::default()
        }
    }

    #[test]
    fn definition_is_paint_only_and_uses_scalar_columns() {
        let skin = theme::Theme::Graphite.palette();
        for (name, source, col) in [
            (Some("init"), "初始化 init_more init()", 14),
            (None, "int init()", 4),
        ] {
            let mut ed = editor(source);
            if name.is_none() {
                ed.doc.set_cursor(0, col);
            }
            ed.mark_definition(name);
            assert_eq!(ed.doc.cursor(), (0, col));
            assert!(ed.doc.selection().is_none() && !ed.doc.dirty());
            let f = ed.frame((40, 3), &[], skin, four(), false);
            let text: String = f.lines[0]
                .iter()
                .filter(|run| run.bg == skin.accent)
                .map(|r| r.text.as_str())
                .collect();
            assert_eq!(text, "init");
            ed.doc.insert("X");
            assert!(ed.visible_mark().is_none());
            assert!(ed.doc.line(0).contains("Xinit"));
        }
    }

    #[test]
    fn gutter_marks_preserve_breakpoints_and_reject_stale_edits() {
        let base = "old\nsame\nomitted\nend";
        let mut ed = editor(base);
        ed.doc.select_all();
        ed.doc.insert("new\nadded\nsame\nend");
        let key = ed.doc.gutter_stamp().unwrap();
        let input = ed.doc.gutter_input(Some(base.into())).unwrap();
        ed.colors.update_gutter(&ed.doc, key, input.compute());
        let skin = theme::Theme::Graphite.palette();
        let f = ed.frame((24, 4), &[1], skin, Typography::default(), false);
        assert!(f.lines[0][0].text.contains('●'));
        for (line, color) in [(0, skin.warn), (1, skin.ok), (3, skin.error)] {
            assert_eq!(f.lines[line][1].text, "▎");
            assert_eq!(f.lines[line][1].fg, color);
            assert_eq!(
                columns(&f.lines[line][0].text, usize::MAX)
                    + columns(&f.lines[line][1].text, usize::MAX)
                    + columns(&f.lines[line][2].text, usize::MAX),
                9
            );
        }
        assert_eq!(f.cursor, Some((12, 3)));
        ed.doc.insert("!");
        assert!(ed.colors.gutter(&ed.doc).is_none());
    }

    #[test]
    fn matching_pair_current_line_and_multiple_carets_are_distinct() {
        let p = theme::Theme::Obsidian.palette();
        let mut ed = editor("call(gpio);\ngpio");
        ed.doc.set_cursor(0, 4);
        let f = ed.frame((20, 2), &[], p, four(), false);
        let brackets: String = f.lines[0]
            .iter()
            .filter(|r| r.bg == mix(p.canvas, p.accent, 48))
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(brackets, "()");
        assert_eq!(f.lines[0].last().unwrap().bg, mix(p.canvas, p.primary, 15));
        assert_eq!(f.lines[1].last().unwrap().bg, p.canvas);
        ed.doc.set_cursor(0, 6);
        ed.doc.select_next_occurrence();
        ed.doc.select_next_occurrence();
        let f = ed.frame((20, 2), &[], p, four(), false);
        for line in &f.lines {
            assert_eq!(selected(line, p), "gpio");
        }
        ed.doc.insert("gpio2");
        let f = ed.frame((20, 2), &[], p, four(), false);
        assert!(f.lines[0].iter().any(|r| r.bg == p.active && r.text == ")"));
        ed.doc.clear_selection();
        let f = ed.frame((20, 2), &[], p, four(), false);
        assert!(!f.lines[0].iter().any(|r| r.bg == p.active));
    }

    #[test]
    fn clip_both_edges_and_show_only_visible_selected_crlf_cells() {
        let mut ed = editor("a\t中e\u{301}\tZ\r\n\t\r\nX");
        ed.doc.set_cursor(0, 1);
        ed.doc.extend_cursor(2, 0);
        let p = theme::Theme::Obsidian.palette();
        for (left, width, first, second) in [
            (1, 2, "  ", "  "),
            (2, 3, "   ", "   "),
            (2, 7, "  中e\u{301} Z", "   "),
            (5, 8, " e\u{301} Z ", ""),
        ] {
            ed.left = left;
            let f = ed.frame((width, 3), &[], p, four(), false);
            assert_eq!(selected(&f.lines[0], p), first);
            assert_eq!(selected(&f.lines[1], p), second);
            assert_eq!(selected(&f.lines[2], p), "");
            assert_eq!(f.cursor, None);
        }
        assert_eq!(
            ed.doc.selected_text().as_deref(),
            Some("\t中e\u{301}\tZ\r\n\t\r\n")
        );
    }

    #[test]
    fn wrap_keeps_tabs_aligned_without_selecting_soft_breaks() {
        let mut ed = editor("a 中e\u{301}\tX\r\n\r\nY");
        let p = theme::Theme::Graphite.palette();
        ed.doc.set_cursor(0, 6);
        let f = ed.frame((5, 5), &[], p, four(), true);
        assert_eq!(f.cursor, Some((3, 2)));
        ed.doc.set_cursor(0, 0);
        ed.doc.extend_cursor(2, 0);
        let f = ed.frame((5, 5), &[], p, four(), true);
        let lines: Vec<_> = f.lines.iter().map(|line| selected(line, p)).collect();
        assert_eq!(lines, ["a ", "中e\u{301}", "   X ", " ", ""]);
        assert_eq!(f.cursor, Some((0, 4)));
        let wrap = wrapped::Wrap::new((5, 2), four());
        wrap.scroll(&mut ed, -2);
        assert_eq!((ed.wrap_start, ed.wrap_column), (5, 5));
        let scrolled = ed.frame((5, 2), &[], p, four(), true);
        assert_eq!(selected(&scrolled.lines[0], p), "   X ");
        wrap.scroll(&mut ed, 2);
        assert_eq!((ed.wrap_start, ed.wrap_column), (0, 0));
    }

    #[test]
    fn narrow_grid_and_combining_selection_never_overpaint_the_pane() {
        let p = theme::Theme::Paper.palette();
        let mut ed = editor("\t中\u{301}A\r\n");
        ed.doc.set_cursor(0, 0);
        ed.doc.extend_cursor(0, 4);
        let f = ed.frame((1, 3), &[], p, Typography::default(), true);
        let lines: Vec<_> = f.lines.iter().map(|line| selected(line, p)).collect();
        assert_eq!(lines, [" ", " ", "A"]);
        assert_eq!(f.cursor, Some((0, 2)));
        ed.doc.set_cursor(0, 2);
        ed.doc.extend_cursor(0, 3);
        let f = ed.frame((18, 1), &[], p, Typography::default(), false);
        assert_eq!(selected(&f.lines[0], p), " ");
        let f = ed.frame((24, 1), &[], p, Typography::default(), false);
        assert_eq!(selected(&f.lines[0], p), "中\u{301}");
        assert_eq!(ed.doc.selected_text().as_deref(), Some("\u{301}"));
        assert_eq!(f.cursor, Some((19, 0)));
    }

    #[test]
    fn find_keeps_the_whole_hit_in_view_going_both_directions() {
        let text = format!(
            "{}{}ForgeTerm\n{}1. 把 [forgeterm.bash](forgeterm.bash)",
            "\n".repeat(18),
            "中\t".repeat(64),
            "\n".repeat(11)
        );
        let mut ed = editor(&text);
        let prefs = appearance::Options {
            wrap: false,
            ..Default::default()
        };
        let p = theme::Theme::ModernDark.palette();
        let grid = (22, 6);
        for (backward, line, hit) in [
            (false, 18, "ForgeTerm"),
            (false, 30, "forgeterm"),
            (false, 30, "forgeterm"),
            (true, 30, "forgeterm"),
        ] {
            assert!(ed.doc.search("FORGETERM", backward, false));
            ed.reveal(grid, &prefs);
            assert_eq!(ed.doc.cursor().0, line);
            let frame = ed.frame(grid, &[], p, prefs.ty, false);
            assert_eq!(selected(&frame.lines[line - ed.top], p), hit);
            assert!(frame.cursor.is_some());
        }
        assert_eq!(ed.doc.cursor(), (30, 15));
    }

    #[test]
    fn custom_selection_colors_apply_to_runs_and_keep_readable_auto_ink() {
        let p = theme::Theme::Obsidian.palette();
        let mut ed = editor("abc\ndef");
        ed.doc.set_cursor(0, 0);
        ed.doc.extend_cursor(0, 2);
        let custom = crate::appearance::SelectionColors {
            bg: Some(0xfff4c2),
            fg: Some(0x112233),
        };
        let frame = ed.frame_with_selection((10, 2), &[], p, four(), false, custom);
        let run = frame.lines[0]
            .iter()
            .find(|run| run.bg == 0xfff4c2)
            .unwrap();
        assert_eq!((run.text.as_str(), run.fg), ("ab", 0x112233));
        let auto = crate::appearance::SelectionColors {
            bg: Some(0xffee66),
            fg: None,
        };
        let (fg, bg) = p.selection_colors(auto);
        assert_eq!(bg, 0xffee66);
        assert!(crate::theme::ratio(fg, bg) >= 4.5);
    }

    #[test]
    fn selection_has_visible_ink_and_matches_source_in_all_themes() {
        let mut ed = editor("\t中文 = 1;\n");
        ed.doc.set_cursor(0, 1);
        ed.doc.extend_cursor(0, 3);
        for theme in theme::Theme::ALL {
            let p = theme.palette();
            for tab_width in [2, 4, 8] {
                let ty = Typography {
                    tab_width,
                    ..four()
                };
                ed.left = tab_width - 1;
                let frame = ed.frame((30, 3), &[], p, ty, false);
                assert_eq!(frame.cursor, Some((5, 0)));
                assert_eq!(selected(&frame.lines[0], p), "中文");
                for r in frame.lines[0]
                    .iter()
                    .filter(|r| r.bg == selection_colors(p).1)
                {
                    assert!(theme::ratio(r.fg, r.bg) >= 4.5, "{}", theme.name());
                    assert!(theme::ratio(r.bg, p.canvas) >= 3., "{}", theme.name());
                }
            }
        }
    }

    #[test]
    fn blank_lines_inherit_min_indent_wrap_marks_gutter_and_long_fold_pins_pill() {
        let p = theme::Theme::ModernDark.palette();
        let src = concat!(
            "void demo_very_long_function_signature_that_overflows_viewport(int alpha, int beta) {\n",
            "    int a = 1;\n",
            "\n",
            "        int b = 2;\n",
            "}\n",
        );
        let mut ed = editor(src);
        let ty = Typography {
            numbers: true,
            tab_width: 4,
            auto_indent: false,
            ..Default::default()
        };
        let _ = ed.frame((32, 6), &[], p, ty, false);
        {
            let overlay = ed.folding.overlay.borrow();
            // Blank line 2 sits between indent 4 (line 1) and indent 8 (line 3) -> min = 4.
            assert_eq!(overlay.rows[2].leading_cols, 4);
        }
        // Soft-wrapped continuation row shows muted `↪ ` at the end of the 9-cell gutter.
        let wrapped = ed.frame((24, 6), &[], p, ty, true);
        assert_eq!(wrapped.lines[1][1].text, "↪ ");
        assert_eq!(wrapped.lines[1][1].fg, p.muted);
        assert_eq!(
            columns(&wrapped.lines[1][0].text, usize::MAX)
                + columns(&wrapped.lines[1][1].text, usize::MAX),
            9
        );
        // Collapsed long unwrapped header clamps its pill flush to the viewport right edge and records hidden_lines.
        assert!(ed.toggle_fold(0));
        let _ = ed.frame((32, 4), &[], p, ty, false);
        let overlay = ed.folding.overlay.borrow();
        assert_eq!(overlay.rows[0].hidden_lines, 3);
        assert_eq!(overlay.rows[0].pill_cells, Some((26, 32)));
        drop(overlay);
        // Matched bracket pair cells are recorded for 1px border drawing.
        assert!(ed.unfold_all());
        ed.doc.set_cursor(0, 62);
        let _ = ed.frame((96, 4), &[], p, ty, false);
        assert_eq!(ed.folding.overlay.borrow().pair_cells.len(), 2);
    }

    fn rust_editor(source: &str) -> Box<Editor> {
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./demo.rs".into(),
        };
        let tab = Tab::from_remote(file, source.into()).unwrap();
        let Content::Code(ed) = tab.content else {
            panic!()
        };
        ed
    }

    fn bracket_colors(line: &[Run]) -> Vec<(char, u32)> {
        let mut out = Vec::new();
        for run in line {
            for ch in run.text.chars() {
                if matches!(ch, '{' | '}' | '(' | ')' | '[' | ']') {
                    out.push((ch, run.fg));
                }
            }
        }
        out
    }

    #[test]
    fn rainbow_brackets_ignore_rust_lifetimes_but_respect_char_literals() {
        let p = theme::Theme::ModernDark.palette();
        let palette = p.brackets();
        let src = concat!(
            "fn demo<'a>(x: &'a str, y: &'static str) -> (&'a str, [u8; 1]) {\n",
            "    let a = '(';\n",
            "    let b = '\\'';\n",
            "    let c = '\\u{1234}';\n",
            "    let d = '中';\n",
            "    (x, [0])\n",
            "}\n",
        );
        let ed = rust_editor(src);
        // Line 0 opens 1 net `{` despite multiple `'a` / `'static` lifetimes.
        assert_eq!(bracket_depth_before(&ed.doc, 1), 1);
        // Char literals `'('`, `'\''`, `'\u{1234}'`, `'中'` never disturb depth.
        assert_eq!(bracket_depth_before(&ed.doc, 5), 1);
        assert_eq!(bracket_depth_before(&ed.doc, 6), 1);

        let f = ed.frame((80, 7), &[], p, four(), false);
        assert_eq!(
            bracket_colors(&f.lines[0]),
            vec![
                ('(', palette[0]),
                (')', palette[0]),
                ('(', palette[0]),
                ('[', palette[1]),
                (']', palette[1]),
                (')', palette[0]),
                ('{', palette[0]),
            ]
        );
        assert_eq!(
            bracket_colors(&f.lines[5]),
            vec![
                ('(', palette[1]),
                ('[', palette[2]),
                (']', palette[2]),
                (')', palette[1]),
            ]
        );
        assert_eq!(bracket_colors(&f.lines[6]), vec![('}', palette[0])]);
    }

    #[test]
    fn rainbow_brackets_stay_stable_under_horizontal_scroll() {
        let p = theme::Theme::ModernDark.palette();
        let palette = p.brackets();
        let src = concat!(
            "fn outer<'a>(x: &'a str) { let v = ((a + [b + {c}])); }\n",
            "fn next<'b>(y: &'b str)  { let w = ((d + [e + {f}])); }\n",
        );
        let mut ed = rust_editor(src);
        let full = ed.frame((80, 3), &[], p, four(), false);
        let full_line0 = bracket_colors(&full.lines[0]);
        let full_line1 = bracket_colors(&full.lines[1]);
        // Scroll horizontally past `fn outer<'a>(x: &'a str) { let v = (` (36 columns).
        ed.left = 36;
        let scrolled = ed.frame((40, 3), &[], p, four(), false);
        let expected = vec![
            ('(', palette[2]),
            ('[', palette[0]),
            ('{', palette[1]),
            ('}', palette[1]),
            (']', palette[0]),
            (')', palette[2]),
            (')', palette[1]),
            ('}', palette[0]),
        ];
        for (vis, full_line) in [
            (bracket_colors(&scrolled.lines[0]), &full_line0),
            (bracket_colors(&scrolled.lines[1]), &full_line1),
        ] {
            assert_eq!(vis, expected);
            assert_eq!(vis, full_line[full_line.len() - vis.len()..]);
        }
    }

    #[test]
    fn rainbow_brackets_preference_gates_nesting_tint() {
        let p = theme::Theme::ModernDark.palette();
        let palette = p.brackets();
        let ed = rust_editor("fn f() { let v = ((a + [b])); }\n");
        let prefs = appearance::Options {
            ty: four(),
            wrap: false,
            rainbow_brackets: false,
            ..Default::default()
        };
        let frame = ed.frame_with_options((80, 2), &[], p, &prefs);
        let colors = bracket_colors(&frame.lines[0]);
        assert!(!colors.is_empty());
        assert!(colors.iter().all(|&(_, fg)| !palette.contains(&fg)));
    }

    #[test]
    fn code_folding_preference_unfolds_display_and_clears_markers() {
        let p = theme::Theme::ModernDark.palette();
        let src = "void demo(void) {\n    int a = 1;\n    int b = 2;\n}\n";
        let mut ed = editor(src);
        assert!(ed.toggle_fold(0));
        for wrap in [false, true] {
            let prefs = appearance::Options {
                ty: Typography {
                    numbers: true,
                    tab_width: 4,
                    auto_indent: false,
                    ..Default::default()
                },
                wrap,
                code_folding: false,
                ..Default::default()
            };
            let frame = ed.frame_with_options((40, 6), &[], p, &prefs);
            assert_eq!(frame.lines.len(), 5);
            let overlay = ed.folding.overlay.borrow();
            assert_eq!(overlay.rows.len(), 5);
            assert!(overlay.rows.iter().all(|r| !r.foldable
                && !r.collapsed
                && r.hidden_lines == 0
                && r.pill_cells.is_none()));
        }
    }

    #[test]
    fn inactive_pane_omits_active_row_highlight_and_accent_gutter_digit() {
        let p = theme::Theme::Obsidian.palette();
        let mut ed = editor("int alpha = 1;\nint beta = 2;\n");
        ed.doc.set_cursor(0, 4);
        let prefs = appearance::Options {
            ty: Typography {
                numbers: true,
                tab_width: 4,
                auto_indent: false,
                ..Default::default()
            },
            wrap: false,
            ..Default::default()
        };
        let active = ed.frame_for_pane((40, 3), &[], p, &prefs, true);
        let inactive = ed.frame_for_pane((40, 3), &[], p, &prefs, false);
        let row_bg = active_row_bg(p, false);
        assert_eq!(active.lines[0][0].fg, p.accent);
        assert!(active.lines[0].iter().any(|r| r.bg == row_bg));
        assert_eq!(inactive.lines[0][0].fg, p.muted);
        assert!(inactive.lines[0].iter().all(|r| r.bg == p.canvas));
    }
}
