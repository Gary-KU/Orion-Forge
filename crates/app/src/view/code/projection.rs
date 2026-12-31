//! Visible-slice editor frame projection with gutter, folding overlay, selection,
//! search/definition jump highlight, matching brackets, and rainbow brackets.
use super::{
    active_row_bg,
    brackets::BracketTracker,
    gutter::{GutterRow, push_gutter},
    mix,
    rows::{
        FoldPillSpec, effective_indent_cols, fold_pill_cells, unwrapped, wrap_visible_unfolded,
    },
};
use crate::{
    Editor, appearance,
    input::{edit_width, gutter},
    theme::Palette,
    wrapped,
};
use forge_editor::Document;
use forge_terminal::{Frame, Run};

type SelectionRange = ((usize, usize), (usize, usize));

fn normalize_selection(doc: &Document, tab_width: usize) -> Option<SelectionRange> {
    doc.selection().map(|(mut a, b)| {
        // Scalar keyboard selection can start inside a combining cluster.
        // Colour its base as a unit without changing the copied text.
        if doc
            .line_chars_from(a.0, a.1)
            .next()
            .is_some_and(|c| edit_width(c, 0, tab_width) == 0)
        {
            a.1 = doc
                .line_chars(a.0)
                .take(a.1)
                .enumerate()
                .filter_map(|(i, c)| (edit_width(c, 0, tab_width) != 0).then_some(i))
                .last()
                .unwrap_or(0);
        }
        (a, b)
    })
}

pub(super) fn frame_for_pane(
    ed: &Editor,
    grid: (u16, u16),
    breakpoints: &[u32],
    skin: Palette,
    prefs: &appearance::Options,
    active: bool,
) -> Frame {
    let ty = ed.typography(prefs.ty);
    let wrap = prefs.wrap;
    let selection_style = prefs.selection;
    let code_folding = prefs.code_folding;
    let rainbow_brackets = prefs.rainbow_brackets;
    let active_folds = ed.folding.active_state(code_folding);
    let (row, col) = ed.doc.cursor();
    let numbers = gutter(ty.numbers, grid.0);
    let room = usize::from(grid.0) - numbers;
    if room == 0 {
        let mut overlay = ed.folding.overlay.borrow_mut();
        overlay.gutter_cells = 0;
        overlay.tab_width = ty.tab_width.max(1);
        overlay.scroll_left = ed.left;
        overlay.rows.clear();
        overlay.pair_cells.clear();
        return Frame::default();
    }
    let mut lines = Vec::with_capacity(grid.1 as usize);
    let selection = normalize_selection(&ed.doc, ty.tab_width);
    let selected = selection.map(|_| skin.selection_colors(selection_style));
    // Walk the sorted secondary ranges in lockstep with visible glyphs.
    // A collapsed range paints a faint block, not a replacement selection.
    let mut secondary = ed.doc.secondary_selections().peekable();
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
    let path = ed.origin.language_path();
    let pair = ed.colors.pair(&ed.doc, &path);
    let marks = ed.colors.gutter(&ed.doc);
    let pair_bg = mix(skin.canvas, skin.accent, 48);
    let jump = ed.visible_mark();
    let current_bg = active_row_bg(skin, jump.is_some());
    let highlight_row = active.then_some(row);
    let mut brackets = BracketTracker::new(rainbow_brackets, skin);
    let mut visual_folded = wrapped::Wrap::new(grid, ty).visible(
        ed,
        if wrap && active_folds.is_some() {
            grid.1.into()
        } else {
            0
        },
    );
    let mut visual_unfolded = wrap_visible_unfolded(
        ed,
        room,
        ty.tab_width,
        if wrap && active_folds.is_none() {
            grid.1.into()
        } else {
            0
        },
    );
    let mut cursor = None;
    let line_count = ed.doc.line_count();
    let mut next_doc_line = match active_folds {
        Some(folds) => folds.snap_forward(ed.top, line_count),
        None => (ed.top < line_count).then_some(ed.top),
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
                unwrapped(&ed.doc, line, ed.left, room, ty.tab_width),
                ed.left,
            )
        };
        let n = r.line;
        let first_vis = !wrap || r.start == 0;
        let last_vis = !wrap || r.last;
        let foldable = code_folding && first_vis && ed.folding.report.is_foldable(n);
        let collapsed = active_folds.is_some_and(|folds| folds.is_collapsed(n));
        let hidden_lines = if collapsed {
            active_folds.map_or(0, |folds| folds.hidden_count(n))
        } else {
            0
        };
        let leading_cols = effective_indent_cols(&ed.doc, active_folds, n, ty.tab_width);
        let jump = jump.filter(|_| n == row);
        let background = if highlight_row == Some(n) {
            current_bg
        } else {
            skin.canvas
        };
        let right = left.saturating_add(room);
        let mut line = Vec::new();
        if numbers != 0 {
            let continuation = wrap && r.start != 0;
            push_gutter(
                &mut line,
                GutterRow {
                    line_index: n,
                    continuation,
                    highlighted: highlight_row == Some(n),
                    marked: breakpoints.binary_search(&((n + 1) as u32)).is_ok(),
                    diff: marks.and_then(|m| m.at(n)).filter(|_| !continuation),
                },
                skin,
            );
        }
        let prefixes = line.len();
        let runs = if let Some(tree) = ed.colors.at(ed.doc.stamp().0) {
            tree.line_slice(n, r.start..r.end)
        } else {
            let fragment: String = ed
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
        brackets.prepare_row(&ed.doc, n, r.start);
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
                let bracket_tint = brackets.tint(c, in_comment, &ed.doc, n, offset);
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
                if line.len() == prefixes || line.last().is_none_or(|r| r.fg != fg || r.bg != bg) {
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
        brackets.finish_row(n, r.end, r.last, wrap);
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
        let pill_cells = fold_pill_cells(FoldPillSpec {
            collapsed,
            last_vis,
            next_column: r.next_column,
            end: r.end,
            left,
            used,
            room,
            numbers,
            hidden_lines,
        });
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
        let mut overlay = ed.folding.overlay.borrow_mut();
        overlay.gutter_cells = numbers;
        overlay.tab_width = ty.tab_width.max(1);
        overlay.scroll_left = if wrap { 0 } else { ed.left };
        overlay.rows = fold_rows;
        overlay.pair_cells = pair_cells;
    }
    Frame {
        lines,
        cursor,
        ..Default::default()
    }
}
