//! Compare snapshots by chunk, reducing the work on shared Rope storage.
//! InputEdit positions use byte columns, even when multiple UTF-8 characters
//! have the same leading byte. LF increments the row, CR is an ordinary byte.
use ropey::Rope;
use tree_sitter::{InputEdit, Point};

pub(super) fn chunk(text: &Rope, start: usize) -> &[u8] {
    if start >= text.len_bytes() {
        return &[];
    }
    let (s, base, _, _) = text.chunk_at_byte(start);
    &s.as_bytes()[start - base..]
}

fn tail(text: &Rope, end: usize) -> &[u8] {
    let (s, base, _, _) = text.chunk_at_byte(end - 1);
    &s.as_bytes()[..end - base]
}

fn point(text: &Rope, offset: usize) -> Point {
    let row = text.byte_to_line(offset);
    Point {
        row,
        column: offset - text.line_to_byte(row),
    }
}

fn equal(a: &[u8], b: &[u8]) -> bool {
    std::ptr::eq(a.as_ptr(), b.as_ptr()) || a == b
}

pub(super) fn between(old: &Rope, new: &Rope) -> Option<InputEdit> {
    let (mut old_end, mut new_end) = (old.len_bytes(), new.len_bytes());
    let mut start = 0;
    while start < old_end.min(new_end) {
        let a = chunk(old, start);
        let b = chunk(new, start);
        let len = a.len().min(b.len());
        if !equal(&a[..len], &b[..len]) {
            start += a.iter().zip(b).take_while(|(x, y)| x == y).count();
            break;
        }
        start += len;
    }
    if start == old_end && start == new_end {
        return None;
    }
    start = old.char_to_byte(old.byte_to_char(start));
    while start < old_end.min(new_end) {
        let a = tail(old, old_end);
        let b = tail(new, new_end);
        let len = a.len().min(b.len()).min(old_end.min(new_end) - start);
        if !equal(&a[a.len() - len..], &b[b.len() - len..]) {
            let count = a
                .iter()
                .rev()
                .zip(b.iter().rev())
                .take_while(|(x, y)| x == y)
                .count();
            old_end -= count;
            new_end -= count;
            break;
        }
        old_end -= len;
        new_end -= len;
    }
    // The matching suffix may start with one or more continuation bytes.
    while old_end < old.len_bytes() && old.byte(old_end) & 0xc0 == 0x80 {
        old_end += 1;
        new_end += 1;
    }
    Some(InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: point(old, start),
        old_end_position: point(old, old_end),
        new_end_position: point(new, new_end),
    })
}
