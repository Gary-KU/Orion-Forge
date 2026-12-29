//! Bounded cross-file jump history (`Alt+←` / `Alt+→`) supporting both remote
//! SSH documents and local files without mixing their identities.

use std::collections::VecDeque;
use std::path::PathBuf;

/// Maximum number of entries retained in each history direction.
pub const MAX_JUMP_HISTORY: usize = 64;

/// Adjacent jumps on the same target within this many lines are coalesced.
const DEDUPE_LINE_WINDOW: usize = 3;

/// Destination identity for a recorded jump location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JumpTarget {
    Remote { host: String, path: String },
    Local { path: PathBuf },
}

/// A cursor location in a remote or local document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpPoint {
    pub target: JumpTarget,
    pub line: usize,
    pub col: usize,
}

impl JumpPoint {
    fn is_near(&self, other: &Self) -> bool {
        self.target == other.target && self.line.abs_diff(other.line) <= DEDUPE_LINE_WINDOW
    }
}

/// Bounded back/forward navigation stack for cross-file jumps.
#[derive(Clone, Debug, Default)]
pub struct JumpHistory {
    back: VecDeque<JumpPoint>,
    forward: VecDeque<JumpPoint>,
    /// Tracks the point returned by the last `go_back` / `go_forward` call so
    /// stepping forward can push it back onto `back` for symmetric traversal.
    anchor: Option<JumpPoint>,
}

impl JumpHistory {
    /// Creates an empty jump history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a new jump origin.
    ///
    /// Truncates the forward branch, coalesces adjacent entries on the same
    /// target within 3 lines, and evicts the oldest entry once `back` exceeds
    /// [`MAX_JUMP_HISTORY`].
    pub fn push(&mut self, point: JumpPoint) {
        self.forward.clear();
        self.anchor = None;
        if self.back.back().is_some_and(|prev| prev.is_near(&point)) {
            return;
        }
        push_bounded(&mut self.back, point);
    }

    /// Moves backward from `current`, returning the previous jump point if one
    /// exists.
    ///
    /// Entries identical to `current` are skipped. When a valid destination is
    /// found, `current` is saved onto the forward stack if not already on top.
    pub fn go_back(&mut self, current: JumpPoint) -> Option<JumpPoint> {
        self.go_back_where(current, |_| true)
    }

    /// Moves backward from `current`, skipping entries that are equal to
    /// `current` or rejected by `is_valid`.
    ///
    /// `current` is only pushed onto `forward` (and `anchor` updated) once a
    /// valid destination is found, so closed targets never strand `current` in
    /// the opposite stack.
    pub fn go_back_where(
        &mut self,
        current: JumpPoint,
        mut is_valid: impl FnMut(&JumpPoint) -> bool,
    ) -> Option<JumpPoint> {
        while let Some(prev) = self.back.pop_back() {
            if prev == current || !is_valid(&prev) {
                continue;
            }
            if self.forward.back() != Some(&current) {
                push_bounded(&mut self.forward, current);
            }
            self.anchor = Some(prev.clone());
            return Some(prev);
        }
        None
    }

    /// Moves forward to the next jump point in the forward branch, if any.
    pub fn go_forward(&mut self) -> Option<JumpPoint> {
        self.go_forward_where(|_| true)
    }

    /// Moves forward to the next entry accepted by `is_valid`, discarding
    /// invalid entries without pushing `anchor` or any closed target onto
    /// `back`.
    pub fn go_forward_where(
        &mut self,
        mut is_valid: impl FnMut(&JumpPoint) -> bool,
    ) -> Option<JumpPoint> {
        while let Some(next) = self.forward.pop_back() {
            if !is_valid(&next) {
                continue;
            }
            if let Some(origin) = self.anchor.take()
                && self.back.back() != Some(&origin)
            {
                push_bounded(&mut self.back, origin);
            }
            self.anchor = Some(next.clone());
            return Some(next);
        }
        None
    }

    /// Returns `true` if there is at least one entry to navigate back to.
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// Returns `true` if there is at least one entry to navigate forward to.
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Removes all back and forward history entries.
    pub fn clear(&mut self) {
        self.back.clear();
        self.forward.clear();
        self.anchor = None;
    }

    /// Returns the total number of entries stored across back and forward stacks.
    pub fn len(&self) -> usize {
        self.back.len() + self.forward.len()
    }

    /// Returns `true` when both back and forward stacks are empty.
    pub fn is_empty(&self) -> bool {
        self.back.is_empty() && self.forward.is_empty()
    }
}

fn push_bounded(stack: &mut VecDeque<JumpPoint>, point: JumpPoint) {
    if stack.len() >= MAX_JUMP_HISTORY {
        stack.pop_front();
    }
    stack.push_back(point);
}

#[cfg(test)]
mod tests {
    use super::{JumpHistory, JumpPoint, JumpTarget, MAX_JUMP_HISTORY};
    use std::path::PathBuf;

    fn local(path: &str, line: usize, col: usize) -> JumpPoint {
        JumpPoint {
            target: JumpTarget::Local {
                path: PathBuf::from(path),
            },
            line,
            col,
        }
    }

    fn remote(host: &str, path: &str, line: usize, col: usize) -> JumpPoint {
        JumpPoint {
            target: JumpTarget::Remote {
                host: host.to_owned(),
                path: path.to_owned(),
            },
            line,
            col,
        }
    }

    #[test]
    fn empty_stack_is_safe() {
        let mut history = JumpHistory::new();
        assert!(history.is_empty());
        assert_eq!(history.len(), 0);
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());

        assert_eq!(history.go_back(local("/a.rs", 1, 0)), None);
        assert_eq!(history.go_forward(), None);
        assert!(history.is_empty());
        assert!(!history.can_go_forward());

        history.clear();
        assert!(history.is_empty());
    }

    #[test]
    fn multi_file_back_and_forward_round_trip() {
        let mut history = JumpHistory::new();
        let a = local("/src/main.rs", 10, 4);
        let b = remote("prod-1", "/etc/nginx/nginx.conf", 42, 2);
        let c = remote("prod-2", "/etc/nginx/nginx.conf", 42, 2);
        let d = local("/etc/nginx/nginx.conf", 42, 2);

        history.push(a.clone());
        history.push(b.clone());
        history.push(c.clone());
        assert_eq!(history.len(), 3);
        assert!(history.can_go_back());
        assert!(!history.can_go_forward());

        assert_eq!(history.go_back(d.clone()), Some(c.clone()));
        assert!(history.can_go_back());
        assert!(history.can_go_forward());

        assert_eq!(history.go_back(c.clone()), Some(b.clone()));
        assert_eq!(history.go_back(b.clone()), Some(a.clone()));
        assert!(!history.can_go_back());
        assert_eq!(history.go_back(a.clone()), None);

        assert_eq!(history.go_forward(), Some(b.clone()));
        assert_eq!(history.go_forward(), Some(c.clone()));
        assert_eq!(history.go_forward(), Some(d.clone()));
        assert!(!history.can_go_forward());
        assert_eq!(history.go_forward(), None);

        // Navigating forward rebuilds the back stack symmetrically.
        assert_eq!(history.go_back(d), Some(c.clone()));
        assert_eq!(history.go_back(c), Some(b.clone()));
        assert_eq!(history.go_back(b), Some(a));
    }

    #[test]
    fn new_push_truncates_forward_branch() {
        let mut history = JumpHistory::new();
        let a = local("/a.rs", 1, 0);
        let b = local("/b.rs", 10, 0);
        let c = local("/c.rs", 20, 0);
        let d = local("/d.rs", 30, 0);

        history.push(a.clone());
        history.push(b.clone());
        assert_eq!(history.go_back(c), Some(b.clone()));
        assert!(history.can_go_forward());

        history.push(d.clone());
        assert!(!history.can_go_forward());
        assert_eq!(history.go_forward(), None);
        assert_eq!(history.len(), 2);
        assert_eq!(history.go_back(local("/e.rs", 40, 0)), Some(d));
        assert_eq!(history.go_back(local("/d.rs", 30, 0)), Some(a));
    }

    #[test]
    fn dedupes_adjacent_same_target_within_three_lines() {
        let mut history = JumpHistory::new();
        let base = remote("host-a", "/app/server.py", 10, 0);

        history.push(base.clone());
        history.push(remote("host-a", "/app/server.py", 10, 5));
        history.push(remote("host-a", "/app/server.py", 13, 0));
        history.push(remote("host-a", "/app/server.py", 7, 2));
        assert_eq!(history.len(), 1);

        // 4 lines away is outside the 3-line window and must be recorded.
        let far = remote("host-a", "/app/server.py", 14, 0);
        history.push(far.clone());
        assert_eq!(history.len(), 2);

        // Same path on a different host or local filesystem must never dedupe.
        let other_host = remote("host-b", "/app/server.py", 14, 0);
        let local_same = local("/app/server.py", 14, 0);
        history.push(other_host);
        history.push(local_same);
        assert_eq!(history.len(), 4);

        // Non-adjacent return to the first target must be kept.
        history.push(base);
        assert_eq!(history.len(), 5);
    }

    #[test]
    fn deduping_push_still_truncates_forward_branch() {
        let mut history = JumpHistory::new();
        let a = local("/a.rs", 10, 0);
        let b = local("/b.rs", 50, 0);
        let c = local("/c.rs", 90, 0);

        history.push(a.clone());
        history.push(b.clone());
        assert_eq!(history.go_back(c), Some(b));
        assert!(history.can_go_forward());

        history.push(local("/a.rs", 12, 0));
        assert!(!history.can_go_forward());
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn go_back_skips_current_and_does_not_duplicate_forward_top() {
        let mut history = JumpHistory::new();
        let a = local("/a.rs", 1, 0);
        let b = local("/b.rs", 20, 0);
        let c = local("/c.rs", 40, 0);

        history.push(a.clone());
        history.push(b.clone());

        // Passing b as current skips b and lands directly on a.
        assert_eq!(history.go_back(b.clone()), Some(a.clone()));
        assert_eq!(history.len(), 1);
        assert_eq!(history.go_forward(), Some(b.clone()));

        // Repeating go_back with the same current does not duplicate forward top.
        let mut h2 = JumpHistory::new();
        h2.push(a.clone());
        h2.push(b.clone());
        assert_eq!(h2.go_back(c.clone()), Some(b));
        assert_eq!(h2.go_back(c.clone()), Some(a));
        assert_eq!(h2.len(), 1);
        assert_eq!(h2.go_forward(), Some(c));
        assert_eq!(h2.go_forward(), None);
    }

    #[test]
    fn evicts_oldest_past_max_jump_history() {
        let mut history = JumpHistory::new();
        let overflow = 10;
        let total = MAX_JUMP_HISTORY + overflow;

        for i in 0..total {
            history.push(local(&format!("/file_{i}.rs"), i * 10, 0));
        }
        assert_eq!(history.len(), MAX_JUMP_HISTORY);

        let mut popped = Vec::new();
        let mut current = local("/end.rs", 999, 0);
        while let Some(point) = history.go_back(current) {
            popped.push(point.clone());
            current = point;
        }

        assert_eq!(popped.len(), MAX_JUMP_HISTORY);
        assert_eq!(popped.first(), Some(&local(&format!("/file_{}.rs", total - 1), (total - 1) * 10, 0)));
        assert_eq!(popped.last(), Some(&local(&format!("/file_{overflow}.rs"), overflow * 10, 0)));
        assert!(!history.can_go_back());
    }

    #[test]
    fn clear_resets_both_stacks() {
        let mut history = JumpHistory::new();
        history.push(local("/a.rs", 1, 0));
        history.push(local("/b.rs", 2, 0));
        let _ = history.go_back(local("/c.rs", 3, 0));
        assert!(!history.is_empty());

        history.clear();
        assert!(history.is_empty());
        assert_eq!(history.len(), 0);
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());
        assert_eq!(history.go_back(local("/c.rs", 3, 0)), None);
        assert_eq!(history.go_forward(), None);
    }

    #[test]
    fn go_back_where_does_not_strand_current_when_all_targets_invalid() {
        let mut history = JumpHistory::new();
        history.push(local("/closed_1.rs", 1, 0));
        history.push(local("/closed_2.rs", 2, 0));

        let current = local("/open.rs", 10, 0);
        assert_eq!(
            history.go_back_where(current, |p| matches!(
                &p.target,
                JumpTarget::Local { path } if path.ends_with("open.rs")
            )),
            None
        );
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());
        assert!(history.is_empty());
        assert!(history.anchor.is_none());
    }

    #[test]
    fn go_back_and_forward_where_skip_closed_targets_without_polluting_stacks() {
        let mut history = JumpHistory::new();
        let a = local("/a.rs", 1, 0);
        let closed_b = local("/closed_b.rs", 2, 0);
        let c = local("/c.rs", 3, 0);
        let closed_d = local("/closed_d.rs", 4, 0);
        let e = local("/e.rs", 5, 0);

        history.push(a.clone());
        history.push(closed_b);
        history.push(c.clone());
        history.push(closed_d);

        let is_open = |p: &JumpPoint| match &p.target {
            JumpTarget::Local { path } => !path.to_string_lossy().contains("closed"),
            JumpTarget::Remote { .. } => false,
        };

        assert_eq!(history.go_back_where(e.clone(), is_open), Some(c.clone()));
        assert_eq!(history.go_back_where(c.clone(), is_open), Some(a.clone()));
        assert!(!history.can_go_back());

        // Forward skips nothing invalid here and rebuilds valid back stack.
        assert_eq!(history.go_forward_where(is_open), Some(c.clone()));
        assert_eq!(history.go_forward_where(is_open), Some(e.clone()));
        assert!(!history.can_go_forward());

        // If all forward targets are invalid, anchor is preserved and not pushed.
        let mut h2 = JumpHistory::new();
        h2.push(a.clone());
        h2.push(c.clone());
        assert_eq!(h2.go_back_where(local("/closed_x.rs", 9, 0), is_open), Some(c.clone()));
        assert_eq!(h2.anchor, Some(c.clone()));
        assert_eq!(h2.go_forward_where(is_open), None);
        assert_eq!(h2.anchor, Some(c.clone()));
        assert_eq!(h2.back.len(), 1);
        assert_eq!(h2.back.back(), Some(&a));

        // Closed target between valid forward entries is never pushed to back.
        let mut h3 = JumpHistory::new();
        h3.push(a.clone());
        h3.push(local("/closed_mid.rs", 20, 0));
        h3.push(e.clone());
        assert_eq!(h3.go_back_where(local("/end.rs", 30, 0), |_| true), Some(e.clone()));
        assert_eq!(h3.go_back_where(e.clone(), is_open), Some(a.clone()));
        h3.forward.push_front(local("/valid_far.rs", 40, 0));
        h3.forward.push_back(local("/closed_near.rs", 25, 0));
        assert_eq!(
            h3.go_forward_where(is_open),
            Some(e.clone())
        );
        assert_eq!(h3.back.back(), Some(&a));
        assert!(!h3.back.iter().any(|p| !is_open(p)));
    }
}
