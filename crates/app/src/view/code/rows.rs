//! Visible row slicing, unfolded soft-wrap stepping, indent lookup, and fold-pill geometry.
use crate::{Editor, input::edit_width, wrapped::Row};
use forge_editor::Document;

/// Keep partially visible characters in the scalar range. The painter clips
/// their cell coverage, including a tab intersecting both viewport edges.
pub(super) fn unwrapped(doc: &Document, line: usize, left: usize, room: usize, tab: usize) -> Row {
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

pub(super) fn wrap_visible_unfolded(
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

pub(super) fn effective_indent_cols(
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

pub(super) struct FoldPillSpec {
    pub(super) collapsed: bool,
    pub(super) last_vis: bool,
    pub(super) next_column: usize,
    pub(super) end: usize,
    pub(super) left: usize,
    pub(super) used: usize,
    pub(super) room: usize,
    pub(super) numbers: usize,
    pub(super) hidden_lines: usize,
}

pub(super) fn fold_pill_cells(spec: FoldPillSpec) -> Option<(usize, usize)> {
    let pill_w = if spec.hidden_lines > 0 {
        5 + decimal_digits(spec.hidden_lines)
    } else {
        4
    };
    if spec.collapsed && spec.last_vis && (spec.next_column > spec.left || spec.end == 0) {
        if spec.used + 1 + pill_w <= spec.room {
            Some((
                spec.numbers + spec.used + 1,
                spec.numbers + spec.used + 1 + pill_w,
            ))
        } else if spec.room >= pill_w {
            Some((spec.numbers + spec.room - pill_w, spec.numbers + spec.room))
        } else if spec.room >= 4 {
            Some((spec.numbers + spec.room - 4, spec.numbers + spec.room))
        } else {
            None
        }
    } else {
        None
    }
}
