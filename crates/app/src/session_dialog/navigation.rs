//! Modal-only traversal. Each virtual list occupies one tab stop regardless
//! of its length. Never resolve a row that hasn't actually been displayed.
use super::*;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum List {
    Hosts,
    Groups,
    Ports,
}

#[derive(Default)]
pub(super) struct Navigation {
    pub order: RefCell<Vec<Intent>>,
    pub focus: Option<Intent>,
    pub scroll: ScrollHandle,
    pub lists: [UniformListScrollHandle; 3],
    pub lengths: [Cell<usize>; 3],
    pub row: usize,
    pub rendered: RefCell<Option<Intent>>,
    pub reveal: Cell<bool>,
}

impl Navigation {
    pub fn step(&mut self, active: Field, back: bool) -> Option<Field> {
        let order = self.order.get_mut();
        let target = self.focus.take().unwrap_or(Intent::Focus(active));
        let pos = order.iter().position(|i| *i == target);
        let n = order.len();
        let index = match (pos, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.reveal.set(true);
        match order[index].clone() {
            Intent::Focus(field) => Some(field),
            intent => {
                if let Intent::List(id) = intent {
                    self.row = 0;
                    self.rendered.take();
                    self.lists[id as usize].scroll_to_item(0, ScrollStrategy::Top);
                }
                self.focus = Some(intent);
                None
            }
        }
    }

    pub fn move_row(&mut self, key: &str) -> bool {
        let Some(Intent::List(id)) = self.focus else {
            return false;
        };
        let last = self.lengths[id as usize].get().saturating_sub(1);
        self.row = match key {
            "home" => 0,
            "end" => last,
            "up" => self.row.saturating_sub(1).min(last),
            "down" => (self.row + 1).min(last),
            _ => return false,
        };
        self.rendered.take();
        self.lists[id as usize].scroll_to_item(self.row, ScrollStrategy::Center);
        self.reveal.set(true);
        true
    }

    pub fn selected(&self) -> Option<Intent> {
        let intent = self.focus.as_ref()?;
        if !self.order.borrow().contains(intent) {
            return None;
        }
        if matches!(intent, Intent::List(_)) {
            self.rendered.borrow().clone()
        } else {
            Some(intent.clone())
        }
    }
}
