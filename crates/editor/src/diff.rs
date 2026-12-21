//! Bounded, display-only line differences. Save the original editor snapshot,
//! never reconstruct a payload from these rows.
use std::ops::Range;

mod gutter;
pub use gutter::{Gutter, GutterInput, Mark};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_EDITS: usize = 512;
const MAX_COMPARE_BYTES: usize = 8 * MAX_BYTES;
const MAX_ROWS: usize = 512;
const MAX_TEXT: usize = 512;
const CONTEXT: usize = 2;

#[derive(Debug, Default)]
pub struct Diff {
    pub rows: Vec<Row>,
    pub added: usize,
    pub removed: usize,
    /// The preview clipped text, omitted changes or grouped a complex region
    /// into one replacement. Hiding unchanged context does not set this.
    pub truncated: bool,
}

#[derive(Debug)]
pub struct Row {
    /// One-based line numbers. Both present = unchanged, neither = annotation.
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

// One u32 per line, including at most 4 MiB of offsets per 1 MiB input
// consisting solely of line breaks. Preserve delimiters for exact matching.
struct Lines<'a> {
    source: &'a str,
    ends: Vec<u32>,
}

impl<'a> Lines<'a> {
    fn new(source: &'a str) -> Self {
        let bytes = source.as_bytes();
        let mut ends = Vec::new();
        for (i, b) in source.bytes().enumerate() {
            if b == b'\n' || (b == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
                ends.push((i + 1) as u32);
            }
        }
        if !source.is_empty() && !source.ends_with(['\n', '\r']) {
            ends.push(source.len() as u32);
        }
        Self { source, ends }
    }
    fn get(&self, i: usize) -> &'a str {
        self.slice(i..i + 1)
    }
    fn slice(&self, range: Range<usize>) -> &'a str {
        let start = if range.start == 0 {
            0
        } else {
            self.ends[range.start - 1]
        };
        &self.source[start as usize..self.ends[range.end - 1] as usize]
    }
}

#[derive(Debug)]
struct Change {
    old: Range<usize>,
    new: Range<usize>,
}

// Myers frontier, indexed by number of deletions rather than signed diagonal.
// Each predecessor adds one deletion or one insertion. Resolve ties identically
// in the forward pass and traceback to keep repetitive input deterministic.
fn parent(prev: &[usize], deletes: usize) -> usize {
    if deletes > 0 && (deletes == prev.len() || prev[deletes - 1] >= prev[deletes]) {
        deletes - 1
    } else {
        deletes
    }
}

fn backtrack(trace: &[Vec<usize>], mut deletes: usize) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    for (depth, prev) in trace.iter().enumerate().rev() {
        let from = parent(prev, deletes);
        let x = prev[from];
        let y = x + depth - 2 * from;
        let end_x = x + usize::from(from < deletes);
        let end_y = y + usize::from(from == deletes);
        if let Some(next) = changes.last_mut()
            && (next.old.start, next.new.start) == (end_x, end_y)
        {
            next.old.start = x;
            next.new.start = y;
        } else {
            changes.push(Change {
                old: x..end_x,
                new: y..end_y,
            });
        }
        deletes = from;
    }
    changes.reverse();
    changes
}

fn common(
    a: &Lines<'_>,
    b: &Lines<'_>,
    left: Range<usize>,
    right: Range<usize>,
    reverse: bool,
    budget: &mut usize,
) -> Option<usize> {
    // After one equal line, compare adjacent lines in bulk. A failed block
    // caps the remaining scan to that block; a failed line ends the run.
    let mut limit = left.len().min(right.len());
    let mut count = 0;
    while count < limit {
        let step = if count > 0 && limit - count >= 256 {
            256
        } else {
            1
        };
        let chunk = |r: &Range<usize>| {
            let start = if reverse {
                r.end - count - step
            } else {
                r.start + count
            };
            start..start + step
        };
        let (x, y) = (a.slice(chunk(&left)), b.slice(chunk(&right)));
        let same = if x.len() == y.len() {
            *budget = budget.checked_sub(x.len())?;
            x == y
        } else {
            false
        };
        if same {
            count += step;
        } else {
            limit = count + step - 1;
        }
    }
    Some(count)
}

fn shortest(a: &Lines<'_>, b: &Lines<'_>, span: &Change) -> Option<Vec<Change>> {
    let (n, m) = (span.old.end, span.new.end);
    if n.abs_diff(m) > MAX_EDITS {
        return None;
    }
    let mut trace = vec![vec![span.old.start]];
    // A depth limit alone does not bound rescanning many long, repeated lines.
    let mut budget = MAX_COMPARE_BYTES;
    for depth in 1..=MAX_EDITS {
        let prev = trace.last()?;
        let mut frontier = Vec::with_capacity(depth + 1);
        for deletes in 0..=depth {
            let from = parent(prev, deletes);
            let x = prev[from] + usize::from(from < deletes);
            let y = x + depth - 2 * deletes;
            let count = common(a, b, x..n, y..m, false, &mut budget)?;
            if (x + count, y + count) == (n, m) {
                return Some(backtrack(&trace, deletes));
            }
            frontier.push(x + count);
        }
        trace.push(frontier);
    }
    None
}

fn split_ending(line: &str) -> (&str, &'static str) {
    if let Some(s) = line.strip_suffix("\r\n") {
        (s, "CRLF")
    } else if let Some(s) = line.strip_suffix('\n') {
        (s, "LF")
    } else if let Some(s) = line.strip_suffix('\r') {
        (s, "CR")
    } else {
        (line, "无换行")
    }
}

impl Diff {
    fn note(&mut self, text: String) {
        if self.rows.len() > MAX_ROWS {
            return;
        }
        self.rows.push(Row {
            old: None,
            new: None,
            text,
        });
    }

    fn line(
        &mut self,
        old: Option<usize>,
        new: Option<usize>,
        raw: &str,
        counterpart: Option<&str>,
    ) {
        if self.rows.len() > MAX_ROWS {
            return;
        }
        let (body, ending) = split_ending(raw);
        let mut text = String::with_capacity(body.len().min(MAX_TEXT));
        for c in body.chars() {
            if text.len() >= MAX_TEXT {
                text.push_str(" …〔长行已截短〕");
                self.truncated = true;
                break;
            }
            // Keep controls and bidirectional overrides out of the UI layout.
            if c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
            {
                text.extend(c.escape_default());
            } else {
                text.push(c);
            }
        }
        if matches!(ending, "CR" | "无换行")
            || counterpart.is_some_and(|other| split_ending(other).1 != ending)
        {
            text.push_str("  〔");
            text.push_str(ending);
            text.push('〕');
        }
        self.rows.push(Row { old, new, text });
    }

    fn context(&mut self, a: &Lines<'_>, old: usize, new: usize, count: usize, last: bool) {
        let head = if old == 0 && new == 0 {
            0
        } else {
            CONTEXT.min(count)
        };
        let tail = if last {
            count
        } else {
            head.max(count.saturating_sub(CONTEXT))
        };
        for i in 0..head {
            self.line(Some(old + i + 1), Some(new + i + 1), a.get(old + i), None);
        }
        if tail > head {
            self.note(format!("省略 {} 行未改动内容", tail - head));
        }
        for i in tail..count {
            self.line(Some(old + i + 1), Some(new + i + 1), a.get(old + i), None);
        }
    }

    fn side(
        &mut self,
        source: &Lines<'_>,
        other: &Lines<'_>,
        lines: Range<usize>,
        opposite: Range<usize>,
        deletion: bool,
    ) {
        // Reserve space for both sides even on a complete rewrite.
        const ROOM: usize = MAX_ROWS - 2 * CONTEXT - 5; // context and annotation rows
        let limit = ROOM - opposite.len().min(ROOM / 2);
        let omitted = lines.len().saturating_sub(limit);
        let head = if omitted > 0 {
            limit - CONTEXT
        } else {
            lines.len()
        };
        for offset in (0..head).chain(head + omitted..lines.len()) {
            if offset == head + omitted && omitted > 0 {
                self.note(format!("省略 {omitted} 行变更"));
                self.truncated = true;
            }
            let index = lines.start + offset;
            let n = Some(index + 1);
            let peer = (offset < opposite.len()).then(|| other.get(opposite.start + offset));
            if deletion {
                self.line(n, None, source.get(index), peer);
            } else {
                self.line(None, n, source.get(index), peer);
            }
        }
    }
}

fn edit_script(a: &Lines<'_>, b: &Lines<'_>) -> (Vec<Change>, bool) {
    let (mut n, mut m) = (a.ends.len(), b.ends.len());
    let mut budget = MAX_COMPARE_BYTES;
    let start = common(a, b, 0..n, 0..m, false, &mut budget).unwrap_or(0);
    let end = common(a, b, start..n, start..m, true, &mut budget).unwrap_or(0);
    n -= end;
    m -= end;
    let span = Change {
        old: start..n,
        new: start..m,
    };
    if start == n || start == m {
        (vec![span], false)
    } else if let Some(changes) = shortest(a, b, &span) {
        (changes, false)
    } else {
        (vec![span], true)
    }
}

/// Compare UTF-8 text up to the remote editor's 1 MiB limit on each side.
/// Counts describe the complete edit script, including rows hidden for display.
/// If the search budget expires, counts describe the marked block replacement.
pub fn compare(old: &str, new: &str) -> Diff {
    let mut diff = Diff::default();
    if old.len().max(new.len()) > MAX_BYTES {
        diff.truncated = true;
        diff.note("文本超过 1 MiB，未计算差异".into());
        return diff;
    }
    if old == new {
        return diff;
    }
    let (a, b) = (Lines::new(old), Lines::new(new));
    let (changes, grouped) = edit_script(&a, &b);
    if grouped {
        diff.truncated = true;
        diff.note("变更复杂，首尾相同内容之间按整段替换统计".into());
    }
    let (mut left, mut right) = (0, 0);
    for c in changes {
        diff.removed += c.old.len();
        diff.added += c.new.len();
        diff.context(&a, left, right, c.old.start - left, false);
        left = c.old.end;
        right = c.new.end;
        diff.side(&a, &b, c.old.clone(), c.new.clone(), true);
        diff.side(&b, &a, c.new, c.old, false);
    }
    diff.context(&a, left, right, a.ends.len() - left, true);
    if diff.rows.len() > MAX_ROWS {
        diff.truncated = true;
        diff.rows.truncate(MAX_ROWS - 1);
        diff.note("预览达到行数上限，后续内容已省略".into());
    }
    diff
}

#[cfg(test)]
#[path = "diff/tests.rs"]
mod tests;
