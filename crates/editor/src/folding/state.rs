//! Active collapsed folds and derived O(log M) line visibility index.
use super::{FoldRange, FoldReport};
use std::collections::BTreeMap;

/// Active collapsed folds and derived O(log M) line visibility index.
#[derive(Debug, Clone, Default)]
pub struct FoldState {
    collapsed: BTreeMap<usize, usize>,
    hidden_spans: Vec<(usize, usize)>,
    prefix_hidden: Vec<usize>,
    revision: u64,
    fold_rev: u64,
}

impl FoldState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.collapsed.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Monotonic counter incremented whenever `collapsed` actually changes.
    /// Safe to use as a cache key for minimap/scrollbar without touching `Document::stamp()`.
    pub fn fold_rev(&self) -> u64 {
        self.fold_rev
    }

    fn bump_rev(&mut self) {
        self.fold_rev = self.fold_rev.wrapping_add(1);
    }

    pub fn is_collapsed(&self, header_line: usize) -> bool {
        self.collapsed.contains_key(&header_line)
    }

    pub fn hidden_count(&self, header_line: usize) -> usize {
        self.collapsed
            .get(&header_line)
            .map_or(0, |&end| end.saturating_sub(header_line))
    }

    fn rebuild_spans(&mut self) {
        self.hidden_spans.clear();
        self.prefix_hidden.clear();
        let mut total = 0usize;
        for (&start, &end) in &self.collapsed {
            let h_start = start.saturating_add(1);
            if h_start > end {
                continue;
            }
            if let Some(last) = self.hidden_spans.last_mut()
                && h_start <= last.1.saturating_add(1)
            {
                if end > last.1 {
                    total += end - last.1;
                    last.1 = end;
                    *self.prefix_hidden.last_mut().expect("non-empty") = total;
                }
            } else {
                total += end - h_start + 1;
                self.hidden_spans.push((h_start, end));
                self.prefix_hidden.push(total);
            }
        }
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        if line == 0 || self.hidden_spans.is_empty() {
            return false;
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s <= line);
        idx > 0 && line <= self.hidden_spans[idx - 1].1
    }

    pub fn visible_lines(&self, line_count: usize) -> usize {
        if line_count == 0 {
            return 0;
        }
        let hidden = self.hidden_before(line_count);
        line_count.saturating_sub(hidden)
    }

    pub fn hidden_before(&self, line: usize) -> usize {
        if self.hidden_spans.is_empty() || line == 0 {
            return 0;
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s < line);
        if idx == 0 {
            return 0;
        }
        let (s, e) = self.hidden_spans[idx - 1];
        let prev = if idx >= 2 {
            self.prefix_hidden[idx - 2]
        } else {
            0
        };
        let end = e.min(line - 1);
        prev + end.saturating_sub(s) + 1
    }

    pub fn doc_to_visual(&self, line: usize) -> Option<usize> {
        (!self.is_hidden(line)).then(|| line.saturating_sub(self.hidden_before(line)))
    }

    pub fn visual_to_doc(&self, visual_row: usize, line_count: usize) -> Option<usize> {
        if visual_row >= self.visible_lines(line_count) {
            return None;
        }
        if self.hidden_spans.is_empty() {
            return Some(visual_row);
        }
        let mut lo = 0usize;
        let mut hi = self.hidden_spans.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            let prev = if mid > 0 {
                self.prefix_hidden[mid - 1]
            } else {
                0
            };
            let first_hidden_vis = self.hidden_spans[mid].0 - prev;
            if first_hidden_vis <= visual_row {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let hidden = if lo > 0 {
            self.prefix_hidden[lo - 1]
        } else {
            0
        };
        let doc = visual_row + hidden;
        (doc < line_count).then_some(doc)
    }

    pub fn next_visible(&self, line: usize, line_count: usize) -> Option<usize> {
        self.snap_forward(line.saturating_add(1), line_count)
    }

    pub fn prev_visible(&self, line: usize) -> Option<usize> {
        if line == 0 {
            return None;
        }
        Some(self.snap_backward(line - 1))
    }

    pub fn snap_forward(&self, line: usize, line_count: usize) -> Option<usize> {
        if line >= line_count {
            return None;
        }
        if !self.is_hidden(line) {
            return Some(line);
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s <= line);
        let after = self.hidden_spans[idx - 1].1.saturating_add(1);
        (after < line_count).then_some(after)
    }

    pub fn snap_backward(&self, line: usize) -> usize {
        if !self.is_hidden(line) {
            return line;
        }
        let idx = self.hidden_spans.partition_point(|&(s, _)| s <= line);
        self.hidden_spans[idx - 1].0.saturating_sub(1)
    }

    pub fn fold(&mut self, range: FoldRange) -> bool {
        if range.end <= range.start {
            return false;
        }
        let changed = self.collapsed.insert(range.start, range.end) != Some(range.end);
        if changed {
            self.bump_rev();
            self.rebuild_spans();
        }
        changed
    }

    pub fn unfold(&mut self, start_line: usize) -> bool {
        let removed = self.collapsed.remove(&start_line).is_some();
        if removed {
            self.bump_rev();
            self.rebuild_spans();
        }
        removed
    }

    pub fn toggle(&mut self, line: usize, ranges: &[FoldRange]) -> bool {
        if self.collapsed.contains_key(&line) {
            self.unfold(line)
        } else if let Ok(i) = ranges.binary_search_by_key(&line, |r| r.start) {
            self.fold(ranges[i])
        } else {
            false
        }
    }

    pub fn toggle_recursive(&mut self, line: usize, report: &FoldReport) -> bool {
        let Some(parent) = report.find(line) else {
            return false;
        };
        let nested = report.nested_in(parent);
        let mut changed = false;
        if self.collapsed.contains_key(&line) {
            changed |= self.collapsed.remove(&line).is_some();
            for r in nested {
                changed |= self.collapsed.remove(&r.start).is_some();
            }
        } else {
            changed |= self.collapsed.insert(parent.start, parent.end) != Some(parent.end);
            for r in nested {
                changed |= self.collapsed.insert(r.start, r.end) != Some(r.end);
            }
        }
        if changed {
            self.bump_rev();
            self.rebuild_spans();
        }
        changed
    }

    pub fn unfold_enclosing(&mut self, line: usize) -> bool {
        if !self.is_hidden(line) {
            return false;
        }
        let to_remove: Vec<usize> = self
            .collapsed
            .range(..line)
            .filter_map(|(&s, &e)| (e >= line).then_some(s))
            .collect();
        if to_remove.is_empty() {
            return false;
        }
        for s in to_remove {
            self.collapsed.remove(&s);
        }
        self.bump_rev();
        self.rebuild_spans();
        true
    }

    pub fn fold_all(&mut self, ranges: &[FoldRange], revision: u64) {
        let before = self.collapsed.clone();
        self.collapsed.clear();
        for r in ranges {
            if r.end > r.start {
                self.collapsed.insert(r.start, r.end);
            }
        }
        self.revision = revision;
        if self.collapsed != before {
            self.bump_rev();
            self.rebuild_spans();
        }
    }

    pub fn unfold_all(&mut self) {
        if !self.collapsed.is_empty() {
            self.collapsed.clear();
            self.hidden_spans.clear();
            self.prefix_hidden.clear();
            self.bump_rev();
        }
    }

    pub fn reconcile(&mut self, fresh: &[FoldRange], line_count: usize, revision: u64) {
        if self.collapsed.is_empty() {
            self.revision = revision;
            return;
        }
        let mut next = BTreeMap::new();
        for &start in self.collapsed.keys() {
            if let Ok(idx) = fresh.binary_search_by_key(&start, |r| r.start) {
                let r = fresh[idx];
                if r.end > r.start && r.end < line_count {
                    next.insert(r.start, r.end);
                }
            }
        }
        let changed = next != self.collapsed;
        self.collapsed = next;
        self.revision = revision;
        if changed {
            self.bump_rev();
            self.rebuild_spans();
        }
    }
}
