//! Incremental swimlanes for a child-before-parent Git log.
//!
//! Each outstanding parent owns one lane. A row contains its own links and a
//! compact mask of straight rails, so a virtual list can paint at any offset
//! without replaying earlier commits. Reset the layout when replacing the log.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// Long-lived rails visible at once. Larger graphs keep distinct logical
/// lanes and exact links. The renderer marks continuations outside this strip.
pub const VISIBLE: usize = 10;
pub const COLORS: usize = 6;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Parent {
    pub lane: usize,
    pub color: usize,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Row {
    pub lane: usize,
    /// True when the node continues a child from an earlier row.
    pub incoming: bool,
    /// A pending right-hand rail can converge on the first-parent spine
    /// without passing through the current node.
    pub join_from: Option<usize>,
    /// Same order as the input parents.
    pub parents: Arc<[Parent]>,
    through: u16,
}

fn bit(lane: usize) -> u16 {
    if lane < VISIBLE { 1 << lane } else { 0 }
}

impl Row {
    pub fn through(&self) -> impl Iterator<Item = usize> + '_ {
        (0..VISIBLE).filter(|&lane| self.through & bit(lane) != 0)
    }

    pub fn color(&self) -> usize {
        self.lane % COLORS
    }
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    waiting: HashMap<Box<str>, usize>,
    free: BTreeSet<usize>,
    columns: usize,
    visible: u16,
}

impl Layout {
    /// High-water mark. Once a lane appears the text column never shifts
    /// back and forth as branches close and reopen.
    pub fn columns(&self) -> usize {
        self.columns
    }

    fn reserve(&mut self, near: usize) -> usize {
        // Prefer the nearest gap, breaking ties to the right. Remaining
        // branches then stay vertical even when a middle branch ends.
        let right = self.free.range(near..).next().copied();
        let left = self.free.range(..near).next_back().copied();
        let gap = match (left, right) {
            (Some(l), Some(r)) if near - l < r - near => Some(l),
            (Some(l), None) => Some(l),
            (_, r) => r,
        };
        let lane = if let Some(gap) = gap {
            self.free.remove(&gap);
            gap
        } else {
            self.columns += 1;
            self.columns - 1
        };
        self.visible |= bit(lane);
        lane
    }

    fn release(&mut self, lane: usize) {
        self.visible &= !bit(lane);
        self.free.insert(lane);
    }

    /// Feed a single stream in topo order using full, consistent object IDs.
    /// A page boundary never flushes pending parents. A new tip (including a
    /// disconnected history) has no incoming stroke.
    pub fn push(&mut self, sha: &str, parents: &[String]) -> Row {
        let prior = self.waiting.remove(sha);
        let lane = prior.unwrap_or_else(|| self.reserve(0));
        let color = lane % COLORS;
        let mut through = self.visible & !bit(lane);
        let mut join_from = None;
        let mut occupied = false;
        let mut links = Vec::with_capacity(parents.len());
        let mut unique = HashSet::new();
        for parent in parents {
            if parent.is_empty() || parent == sha || (parents.len() > 1 && !unique.insert(parent)) {
                continue;
            }
            if let Some(other) = self.waiting.get_mut(parent.as_str()) {
                // A diamond can arrive in either order. Keep its left spine
                // straight when the side branch reached the shared base first.
                if parents.len() == 1 && *other > lane {
                    let right = std::mem::replace(other, lane);
                    self.release(right);
                    through &= !bit(right);
                    join_from = Some(right);
                    occupied = true;
                    links.push(Parent { lane, color });
                } else {
                    links.push(Parent {
                        lane: *other,
                        color,
                    });
                }
            } else {
                // An octopus can temporarily exhaust the drawing strip.
                // Bring surviving branches back as gaps open so a long
                // first-parent chain does not stay clipped forever.
                let target = if lane >= VISIBLE && self.free.first().is_some_and(|&n| n < VISIBLE) {
                    self.reserve(0)
                } else if occupied {
                    self.reserve(lane)
                } else {
                    lane
                };
                occupied |= target == lane;
                self.waiting.insert(parent.as_str().into(), target);
                links.push(Parent {
                    lane: target,
                    color: target % COLORS,
                });
            }
        }
        if !occupied {
            self.release(lane);
        }
        Row {
            lane,
            incoming: prior.is_some(),
            join_from,
            parents: links.into(),
            through,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(layout: &mut Layout, sha: &str, parents: &[&str]) -> Row {
        layout.push(
            sha,
            &parents.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
    }

    #[test]
    fn uninterrupted_linear_history_has_no_false_incoming_or_outgoing_edge() {
        let mut l = Layout::default();
        let tip = push(&mut l, "tip", &["base"]);
        let base = push(&mut l, "base", &[]);
        let orphan = push(&mut l, "orphan", &[]);
        assert!(!tip.incoming && base.incoming && !orphan.incoming);
        assert_eq!(tip.parents[0].lane, base.lane);
        assert_eq!(tip.color(), base.color());
        assert!(base.parents.is_empty());
        assert!(l.waiting.is_empty());
        assert_eq!(l.columns(), 1);
    }

    #[test]
    fn diamonds_keep_the_first_parent_spine_in_both_topological_orders() {
        for reverse in [false, true] {
            let mut l = Layout::default();
            let merge = push(&mut l, "m", &["a", "b"]);
            assert_eq!(merge.parents.len(), 2);
            assert_ne!(merge.parents[0].color, merge.parents[1].color);
            let (first, second) = if reverse { ("b", "a") } else { ("a", "b") };
            let one = push(&mut l, first, &["base"]);
            let two = push(&mut l, second, &["base"]);
            let base = push(&mut l, "base", &[]);
            assert_eq!(one.through().collect::<Vec<_>>(), [two.lane]);
            assert_eq!(one.lane, merge.parents[usize::from(reverse)].lane);
            assert_eq!(two.join_from, reverse.then_some(1));
            assert_eq!(two.parents.len(), 1);
            assert_eq!(two.parents[0].lane, base.lane);
            assert_eq!((base.lane, base.color()), (0, merge.color()));
            assert!(base.incoming && l.waiting.is_empty());
        }
    }

    #[test]
    fn crossing_retains_unrelated_rail_and_reuses_only_free_columns() {
        let mut l = Layout::default();
        let merge = push(&mut l, "octopus", &["a", "b", "c", "d"]);
        assert_eq!(merge.parents.len(), 4);
        let fork = push(&mut l, "c", &["a"]);
        assert_eq!(fork.parents[0].lane, 0);
        assert_eq!(fork.through().collect::<Vec<_>>(), [0, 1, 3]);
        let next = push(&mut l, "d", &["e", "f"]);
        assert_eq!(next.parents[1].lane, 2);
        assert_eq!(next.through().collect::<Vec<_>>(), [0, 1]);
        let base = push(&mut l, "b", &["a", "a", "b", ""]);
        assert_eq!(base.parents.len(), 1);
        assert_eq!(l.columns(), 4);
        assert!(l.waiting.contains_key("a"));
        assert_eq!(l.waiting.len(), 3);
    }

    #[test]
    fn pagination_matches_single_pass_including_octopus_merges() {
        let mut log = Vec::new();
        for i in (1..=1000).rev() {
            let mut parents = vec![(i - 1).to_string()];
            if i % 5 == 0 {
                parents.push((i - 3).to_string());
            }
            if i % 10 == 0 {
                parents.push((i - 8).to_string());
            }
            log.push((i.to_string(), parents));
        }
        let mut one = Layout::default();
        let rows: Vec<_> = log
            .iter()
            .map(|(sha, parents)| one.push(sha, parents))
            .collect();
        for page_size in [1, 7, 200, 300] {
            let mut paged = Layout::default();
            let mut actual = vec![];
            for page in log.chunks(page_size) {
                actual.extend(page.iter().map(|(sha, parents)| paged.push(sha, parents)));
                paged = paged.clone();
            }
            assert_eq!(rows, actual);
            assert_eq!(one.columns(), paged.columns());
            assert_eq!(one.waiting, paged.waiting);
        }
    }

    #[test]
    fn long_branch_returns_to_a_visible_gap_after_wide_merge() {
        let mut l = Layout::default();
        let branches: Vec<_> = (0..=VISIBLE).map(|i| i.to_string()).collect();
        l.push("octopus", &branches);
        for name in &branches[..VISIBLE] {
            l.push(name, &[]);
        }
        let tail = push(&mut l, &branches[VISIBLE], &["continuation", "side"]);
        assert_eq!(tail.lane, VISIBLE);
        assert_eq!(tail.parents[0].lane, 0);
        assert_eq!(tail.parents[1].lane, 1);
        assert!(l.free.contains(&VISIBLE));
        let continuation = push(&mut l, "continuation", &[]);
        assert_eq!(continuation.lane, 0);
        assert_eq!(continuation.through().collect::<Vec<_>>(), [1]);
        push(&mut l, "side", &[]);
        assert!(l.waiting.is_empty());
        assert_eq!(l.free.len(), l.columns());
    }

    #[test]
    fn wide_graph_keeps_distinct_parent_ids_but_limits_paint_storage() {
        let mut l = Layout::default();
        let branches: Vec<_> = (0..256).map(|i| i.to_string()).collect();
        let merge = l.push("merge", &branches);
        for (i, name) in branches.iter().enumerate().rev() {
            let r = l.push(name, &[]);
            assert!(r.incoming);
            assert_eq!(r.lane, i);
            assert_eq!(r.lane, merge.parents[i].lane);
            assert!(r.through().count() <= VISIBLE);
        }
        assert!(l.waiting.is_empty());
    }
}
