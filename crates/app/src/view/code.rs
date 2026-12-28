//! Project the visible slice only. Both lexers return the original characters,
//! so document coordinates are stable across highlighting and tab expansion.
use super::*;
use crate::{
    appearance::{SelectionColors, Typography},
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

/// Bounded lookback computing bracket nesting depth just before `target_line`.
fn bracket_depth_before(doc: &Document, target_line: usize) -> usize {
    let start = target_line.saturating_sub(240);
    let mut depth = 0usize;
    for line in start..target_line {
        let mut in_str: Option<char> = None;
        let mut escape = false;
        let mut prev = '\0';
        for c in doc.line_chars(line) {
            if let Some(q) = in_str {
                if escape {
                    escape = false;
                } else if c == '\\' {
                    escape = true;
                } else if c == q {
                    in_str = None;
                }
                prev = c;
                continue;
            }
            if c == '/' && prev == '/' {
                break;
            }
            if c == '"' || c == '\'' {
                in_str = Some(c);
            } else {
                match c {
                    '{' | '(' | '[' => depth = depth.saturating_add(1),
                    '}' | ')' | ']' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            prev = c;
        }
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

    pub(super) fn frame_with_selection(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        ty: Typography,
        wrap: bool,
        selection_style: SelectionColors,
    ) -> Frame {
        let ty = self.typography(ty);
        let (row, col) = self.doc.cursor();
        let numbers = gutter(ty.numbers, grid.0);
        let room = usize::from(grid.0) - numbers;
        if room == 0 {
            let mut overlay = self.folding.overlay.borrow_mut();
            overlay.gutter_cells = 0;
            overlay.tab_width = ty.tab_width.max(1);
            overlay.scroll_left = self.left;
            overlay.rows.clear();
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
        let current_bg = if jump.is_some() {
            mix(skin.canvas, skin.accent, 40)
        } else {
            mix(skin.canvas, skin.primary, 8)
        };
        let bracket_palette = skin.brackets();
        let mut depth = bracket_depth_before(&self.doc, self.top);
        let mut depth_line = self.top;
        let mut in_str: Option<char> = None;
        let mut line_comment = false;
        let mut escape = false;
        let mut visual =
            wrapped::Wrap::new(grid, ty).visible(self, if wrap { grid.1.into() } else { 0 });
        let mut cursor = None;
        let line_count = self.doc.line_count();
        let mut next_doc_line = if self.folding.state.is_empty() {
            (self.top < line_count).then_some(self.top)
        } else {
            self.folding.state.snap_forward(self.top, line_count)
        };
        let mut fold_rows = Vec::with_capacity(grid.1 as usize);
        for y in 0..usize::from(grid.1) {
            let (r, left) = if wrap {
                let Some(r) = visual.next() else { break };
                (r, r.column)
            } else {
                let Some(line) = next_doc_line else { break };
                next_doc_line = if self.folding.state.is_empty() {
                    (line + 1 < line_count).then_some(line + 1)
                } else {
                    self.folding.state.next_visible(line, line_count)
                };
                (
                    unwrapped(&self.doc, line, self.left, room, ty.tab_width),
                    self.left,
                )
            };
            let n = r.line;
            let first_vis = !wrap || r.start == 0;
            let last_vis = r.last;
            let foldable = first_vis && self.folding.report.is_foldable(n);
            let collapsed = self.folding.state.is_collapsed(n);
            let mut leading_cols = 0usize;
            for ch in self.doc.line_chars(n) {
                if ch == ' ' {
                    leading_cols += 1;
                } else if ch == '\t' {
                    leading_cols += ty.tab_width.max(1) - (leading_cols % ty.tab_width.max(1));
                } else {
                    break;
                }
            }
            let jump = jump.filter(|_| n == row);
            let background = if n == row { current_bg } else { skin.canvas };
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
                    } else if n == row {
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
                // Dedicated 2-cell fold chevron slot (cols 7..9).
                line.push(Run {
                    text: "  ".into(),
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
            if n != depth_line {
                // Keep depth aligned across wrapped lines or scrolled jumps.
                depth = bracket_depth_before(&self.doc, n);
                depth_line = n;
                in_str = None;
                line_comment = false;
                escape = false;
            }
            for (text, color) in runs {
                let normal = skin.ink(color, true);
                for c in text.chars() {
                    let pos = (n, offset);
                    if pos == (row, col) {
                        caret = Some(x);
                    }
                    offset += 1;
                    // Track lightweight rainbow bracket nesting depth (skipping strings & // comments).
                    let mut bracket_tint = None;
                    if !line_comment {
                        if let Some(q) = in_str {
                            if escape {
                                escape = false;
                            } else if c == '\\' {
                                escape = true;
                            } else if c == q {
                                in_str = None;
                            }
                        } else if c == '"' || c == '\'' {
                            in_str = Some(c);
                        } else if c == '/'
                            && text[..].contains("//")
                            && color == forge_editor::COMMENT
                        {
                            line_comment = true;
                        } else if color != forge_editor::COMMENT {
                            match c {
                                '{' | '(' | '[' => {
                                    bracket_tint = Some(bracket_palette[depth % 3]);
                                    depth = depth.saturating_add(1);
                                }
                                '}' | ')' | ']' => {
                                    depth = depth.saturating_sub(1);
                                    bracket_tint = Some(bracket_palette[depth % 3]);
                                }
                                _ => {}
                            }
                        }
                    }
                    let width = edit_width(c, x, ty.tab_width);
                    if width == 0 {
                        // Never separate a mark from its glyph or attach it
                        // to a blank used for a clipped wide character.
                        if attach && let Some(run) = line.last_mut() {
                            run.text.push(c);
                        }
                        continue;
                    }
                    let next = x + width;
                    let cells = next.min(right).saturating_sub(x.max(left));
                    x = next;
                    attach = c != '\t' && cells == width;
                    if cells == 0 {
                        continue;
                    }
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
            if n == row && used < room {
                line.push(Run {
                    text: " ".repeat(room - used),
                    fg: skin.primary,
                    bg: background,
                });
            }
            let pill_cells = if collapsed
                && last_vis
                && (r.next_column > left || r.end == 0)
                && used + 5 <= room
            {
                Some((numbers + used + 1, numbers + used + 5))
            } else {
                None
            };
            fold_rows.push(crate::folding_ui::RowFoldMeta {
                line: n,
                is_first_visual_row: first_vis,
                is_last_visual_row: last_vis,
                foldable,
                collapsed,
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
        assert_eq!(f.lines[0].last().unwrap().bg, mix(p.canvas, p.primary, 8));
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
}
