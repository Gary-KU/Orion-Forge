//! A display order over stable workspace indices. No terminal, file, or SSH
//! owner ever moves when the user drags a tab.
use crate::tiles::Tree;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Place {
    Before,
    Merge,
    After,
}

impl Place {
    pub(super) fn at(x: f32, width: f32) -> Self {
        let edge = (width * 0.25).clamp(20., 36.);
        if x < edge {
            Self::Before
        } else if x > width - edge {
            Self::After
        } else {
            Self::Merge
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Editor,
    Ssh,
    Serial,
    Other,
}

#[derive(Debug)]
pub(super) struct Card {
    pub tree: Tree,
    pub focus: usize,
}

impl Card {
    fn single(index: usize) -> Self {
        Self {
            tree: Tree::Leaf(index),
            focus: index,
        }
    }

    pub fn len(&self) -> usize {
        self.tree.leaves().iter().flatten().count()
    }

    fn without(&self, index: usize, closing: bool) -> Option<Self> {
        let map = |i| (i != index).then(|| i - usize::from(closing && i > index));
        let tree = self.tree.remap(&map)?;
        let focus = map(self.focus).or(tree.leaves()[0])?;
        Some(Self { tree, focus })
    }

    fn combine(&mut self, moving: Self, kind: impl Fn(usize) -> Kind) {
        let mut ids = [0; 4];
        let mut n = 0;
        let mut add = |i| {
            ids[n] = i;
            n += 1;
        };
        self.tree.visit(&mut add);
        moving.tree.visit(&mut add);
        // A code/SSH/serial set has the same layout regardless of drag order.
        // For arbitrary windows retain target-first reading order.
        let [a, b, c, d] = ids;
        // Keep the two stacked panes where they are when a fourth window
        // joins. Removing that fourth pane then restores the prior split.
        if n == 4 && moving.len() == 1 && self.len() == 3 {
            let single = match &self.tree {
                Tree::Cut { children, .. } if matches!(children[0], Tree::Leaf(_)) => a,
                _ => c,
            };
            self.tree.split(single, d, true);
            self.focus = moving.focus;
            return;
        }
        self.tree = match n {
            2 if kind(b) == Kind::Editor && kind(a) != Kind::Editor => Tree::pair(b, a, false, 46),
            2 if kind(a) == Kind::Editor && kind(b) != Kind::Editor => Tree::pair(a, b, false, 46),
            2 => Tree::pair(a, b, false, 50),
            3 => {
                let mut order = [a, b, c];
                if order.iter().any(|&i| kind(i) == Kind::Editor) {
                    order.sort_by_key(|&i| match kind(i) {
                        Kind::Editor => 0,
                        Kind::Ssh => 1,
                        Kind::Other => 2,
                        Kind::Serial => 3,
                    });
                }
                let [left, top, bottom] = order;
                Tree::branch(
                    Tree::Leaf(left),
                    Tree::pair(top, bottom, true, 50),
                    false,
                    51,
                )
            }
            4 => Tree::branch(
                Tree::pair(a, b, true, 50),
                Tree::pair(c, d, true, 50),
                false,
                50,
            ),
            _ => unreachable!(),
        };
        self.focus = moving.focus;
    }
}

#[derive(Default, Debug)]
pub(crate) struct Groups {
    // Both vectors stay empty until the first explicit drag.
    cards: Vec<Card>,
    slots: Vec<usize>,
    pub(super) revision: u64,
}

impl Groups {
    pub fn sync(&mut self, count: usize) {
        if self.cards.is_empty() || self.slots.len() == count {
            return;
        }
        if self.slots.len() > count {
            self.cards.clear();
            self.slots.clear();
            self.revision += 1;
        } else {
            self.append(count);
        }
    }

    fn append(&mut self, count: usize) {
        for index in self.slots.len()..count {
            self.slots.push(self.cards.len());
            self.cards.push(Card::single(index));
        }
    }

    fn rebuild(&mut self) {
        self.revision += 1;
        for (slot, card) in self.cards.iter().enumerate() {
            card.tree.visit(&mut |i| self.slots[i] = slot);
        }
    }

    pub fn count(&self, total: usize) -> usize {
        total.saturating_sub(self.slots.len() - self.cards.len())
    }

    pub fn slot(&self, tab: usize) -> usize {
        self.slots
            .get(tab)
            .copied()
            .unwrap_or_else(|| self.count(tab))
    }

    pub fn at(&self, slot: usize) -> usize {
        self.cards
            .get(slot)
            .map_or(slot + self.slots.len() - self.cards.len(), |c| c.focus)
    }

    pub fn group(&self, index: usize) -> Option<&Tree> {
        let card = self.cards.get(*self.slots.get(index)?)?;
        matches!(card.tree, Tree::Cut { .. }).then_some(&card.tree)
    }

    pub fn remember(&mut self, active: usize, current: Option<&Tree>) {
        if let Some(slot) = self.slots.get(active)
            && let Some(tree) = current
            && matches!(self.cards[*slot].tree, Tree::Cut { .. })
            && self.cards[*slot].tree != *tree
            && self.cards[*slot].tree.leaves() == tree.leaves()
        {
            self.cards[*slot].tree = tree.clone();
        }
    }

    pub fn focus(&mut self, tab: usize) {
        if let Some(slot) = self.slots.get(tab) {
            self.cards[*slot].focus = tab;
        }
    }

    pub fn close(&mut self, tab: usize) {
        if self.slots.get(tab).is_none() {
            return;
        }
        self.cards = self
            .cards
            .iter()
            .filter_map(|c| c.without(tab, true))
            .collect();
        self.slots.pop();
        self.rebuild();
    }

    pub fn extract(&mut self, tab: usize) {
        if self.group(tab).is_some() {
            let slot = self.slot(tab);
            let remaining = self.cards[slot]
                .without(tab, false)
                .expect("group has other tabs");
            self.cards
                .splice(slot..=slot, [remaining, Card::single(tab)]);
            self.rebuild();
        }
    }

    pub fn ungroup(&mut self, tab: usize) {
        if let Some(tree) = self.group(tab) {
            let ids = tree.leaves();
            let slot = self.slot(tab);
            self.cards
                .splice(slot..=slot, ids.into_iter().flatten().map(Card::single));
            self.rebuild();
        }
    }

    /// Returns the tab to focus. An edge drop moves a whole card, unless
    /// it originated on a pane caption. Dropping a child on its own group
    /// extracts it even when there is no blank space in the title bar.
    pub(super) fn arrange(
        &mut self,
        tab: usize,
        child: bool,
        target: Option<usize>,
        mut place: Place,
        total: usize,
        kind: impl Fn(usize) -> Kind,
    ) -> Result<Option<usize>, &'static str> {
        if tab >= total || target.is_some_and(|i| i >= total) {
            return Ok(None);
        }
        self.sync(total);
        self.append(total);
        let source = self.slot(tab);
        let dest = target.map_or(self.cards.len(), |i| self.slot(i));
        if child && self.cards[source].len() < 2 {
            return Ok(None);
        }
        if source == dest {
            if !child {
                return Ok(None);
            }
            if place == Place::Merge {
                place = Place::After;
            }
        }
        let merge = place == Place::Merge && target.is_some();
        let size = if child { 1 } else { self.cards[source].len() };
        if merge && size + self.cards[dest].len() > 4 {
            return Err("每组最多 4 个窗口，可拖到标签边缘排序");
        }
        let moving = if child {
            let Some(remaining) = self.cards[source].without(tab, false) else {
                return Ok(None);
            };
            self.cards[source] = remaining;
            Card::single(tab)
        } else {
            self.cards.remove(source)
        };
        let focus = moving.focus;
        let dest = dest - usize::from(!child && source < dest);
        if merge {
            self.cards[dest].combine(moving, kind);
        } else {
            let at = dest + usize::from(place == Place::After && target.is_some());
            self.cards.insert(at, moving);
        }
        self.rebuild();
        Ok(Some(focus))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(i: usize) -> Kind {
        match i {
            0 => Kind::Editor,
            1 => Kind::Ssh,
            2 => Kind::Serial,
            _ => Kind::Other,
        }
    }

    fn verify(g: &Groups, total: usize) {
        let mut ids = Vec::new();
        for (slot, card) in g.cards.iter().enumerate() {
            assert!(card.tree.contains(card.focus));
            assert!((1..=4).contains(&card.len()));
            card.tree.visit(&mut |i| {
                assert_eq!(g.slot(i), slot);
                ids.push(i);
            });
        }
        ids.sort_unstable();
        assert_eq!(ids, (0..total).collect::<Vec<_>>());
        assert_eq!(g.count(total), g.cards.len());
    }

    #[test]
    fn reorder_edges_give_generous_targets_and_center_merges() {
        for width in [92.0f32, 120., 174.] {
            let edge = (width * 0.25).clamp(20., 36.);
            for x in [4., edge - 1.] {
                assert_eq!(Place::at(x, width), Place::Before);
                assert_eq!(Place::at(width - x, width), Place::After);
            }
            for x in [edge + 1., width * 0.5, width - edge - 1.] {
                assert_eq!(Place::at(x, width), Place::Merge);
            }
        }
    }

    #[test]
    fn any_drag_order_makes_one_editor_ssh_serial_card() {
        for [a, b, c] in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut g = Groups::default();
            g.arrange(b, false, Some(a), Place::Merge, 4, kind).unwrap();
            g.arrange(c, false, Some(b), Place::Merge, 4, kind).unwrap();
            assert_eq!(g.count(4), 2);
            assert_eq!(g.at(0), c);
            assert_eq!(g.group(a).unwrap().encode(), "h51,0,v50,1,2");
            verify(&g, 4);
        }
    }

    #[test]
    fn child_can_exit_into_its_own_card_or_empty_tail_and_singletons_dissolve() {
        let mut g = Groups::default();
        g.arrange(1, false, Some(0), Place::Merge, 4, kind).unwrap();
        g.arrange(2, false, Some(0), Place::Merge, 4, kind).unwrap();
        g.arrange(0, true, Some(2), Place::Merge, 4, kind).unwrap();
        assert_eq!(g.group(2).unwrap().encode(), "v50,1,2");
        assert_eq!(g.at(1), 0);
        g.arrange(1, true, None, Place::After, 4, kind).unwrap();
        assert_eq!(g.at(3), 1);
        assert!(g.group(2).is_none());
        verify(&g, 4);
    }

    #[test]
    fn moving_a_group_and_its_children_preserves_siblings_and_rejects_fifth() {
        let mut g = Groups::default();
        g.arrange(1, false, Some(0), Place::Merge, 5, kind).unwrap();
        g.arrange(3, false, Some(2), Place::Merge, 5, kind).unwrap();
        g.arrange(0, false, None, Place::After, 5, kind).unwrap();
        assert_eq!(g.slot(1), 2);
        g.arrange(2, true, Some(0), Place::Merge, 5, kind).unwrap();
        assert!(g.group(3).is_none());
        g.arrange(3, false, Some(0), Place::Merge, 5, kind).unwrap();
        let rev = g.revision;
        assert!(g.arrange(4, false, Some(0), Place::Merge, 5, kind).is_err());
        assert_eq!(g.revision, rev);
        verify(&g, 5);
        g.ungroup(0);
        assert_eq!(g.count(5), 5);
        verify(&g, 5);
    }

    #[test]
    fn temporary_fourth_pane_leaves_console_positions_and_ratios_intact() {
        let mut g = Groups::default();
        for i in [1, 2] {
            g.arrange(i, false, Some(0), Place::Merge, 4, kind).unwrap();
        }
        let mut original = g.group(0).unwrap().clone();
        original.set_ratio(1, 59);
        original.set_ratio(3, 42);
        g.remember(0, Some(&original));
        g.arrange(3, false, Some(0), Place::Merge, 4, kind).unwrap();
        assert_eq!(g.group(0).unwrap().encode(), "h59,v50,0,3,v42,1,2");
        g.arrange(3, true, None, Place::After, 4, kind).unwrap();
        assert_eq!(g.group(0), Some(&original));
        verify(&g, 4);
    }

    #[test]
    fn close_remaps_only_ui_indices_and_retains_adjusted_divider() {
        let mut g = Groups::default();
        g.arrange(2, false, Some(1), Place::Merge, 5, kind).unwrap();
        g.arrange(3, false, Some(2), Place::Merge, 5, kind).unwrap();
        let mut tree = g.group(3).unwrap().clone();
        tree.set_ratio(1, 64);
        g.remember(3, Some(&tree));
        g.close(3);
        g.close(0);
        assert_eq!(g.group(1).unwrap().encode(), "h64,0,1");
        g.sync(5);
        verify(&g, 5);
        g.focus(1);
        assert_eq!(g.at(0), 1);
        g.close(1);
        verify(&g, 4);
        assert!(g.group(0).is_none());
    }

    #[test]
    fn mixed_moves_never_duplicate_or_lose_a_window() {
        let mut g = Groups::default();
        let mut seed = 78u32;
        for n in (1..=20).rev() {
            for _ in 0..120 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let tab = seed as usize % n;
                let dest = ((seed >> 8) as usize % (n + 1)).checked_sub(1);
                let place = [Place::Before, Place::After, Place::Merge][(seed >> 13) as usize % 3];
                let _ = g.arrange(tab, seed % 2 == 1, dest, place, n, kind);
                verify(&g, n);
            }
            g.close(seed as usize % n);
            verify(&g, n - 1);
        }
    }
}
