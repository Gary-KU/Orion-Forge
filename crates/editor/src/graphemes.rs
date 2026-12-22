//! Keep editor and protocol positions in scalars. Borrow just the Rope chunks
//! needed by UAX #29, including look-behind across a leaf boundary.
use ropey::Rope;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

pub(super) fn advance(text: &Rope, at: usize, delta: i32) -> usize {
    let steps = delta.unsigned_abs() as usize;
    if delta < 0 && steps >= at {
        return 0;
    }
    if delta > 0 && steps >= text.len_chars() - at {
        return text.len_chars();
    }
    let byte = text.char_to_byte(at);
    let mut cursor = GraphemeCursor::new(byte, text.len_bytes(), true);
    let (mut chunk, mut start, ..) = text.chunk_at_byte(byte);
    let mut remaining = steps;
    while remaining > 0 {
        let result = if delta < 0 {
            cursor.prev_boundary(chunk, start)
        } else {
            cursor.next_boundary(chunk, start)
        };
        match result {
            Ok(Some(_)) => remaining -= 1,
            Ok(None) => break,
            Err(GraphemeIncomplete::PrevChunk) => {
                (chunk, start, ..) = text.chunk_at_byte(start - 1);
            }
            Err(GraphemeIncomplete::NextChunk) => {
                (chunk, start, ..) = text.chunk_at_byte(start + chunk.len());
            }
            Err(GraphemeIncomplete::PreContext(end)) => {
                let (before, base, ..) = text.chunk_at_byte(end - 1);
                cursor.provide_context(&before[..end - base], base);
            }
            Err(GraphemeIncomplete::InvalidOffset) => unreachable!("invalid Rope byte boundary"),
        }
    }
    text.byte_to_char(cursor.cur_cursor())
}

/// A scalar position supplied by a mouse hit or an external service can
/// land inside a cluster. Resolve both ends before removing any bytes.
pub(super) fn erase_span(text: &Rope, at: usize, direction: i32) -> Range<usize> {
    let edge = advance(text, at, direction);
    if edge == at {
        return at..at;
    }
    let other = advance(text, edge, -direction);
    edge.min(other)..edge.max(other)
}
