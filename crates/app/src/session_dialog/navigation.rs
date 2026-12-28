//! Modal-only traversal. Each virtual list and segmented option group occupies
//! one tab stop regardless of its length. Never resolve a row that hasn't
//! actually been displayed.
use super::*;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum List {
    Hosts,
    Groups,
    Ports,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Page,
    Shell,
    Terminal,
    Timeout,
    Keepalive,
    Baud,
    Data,
    Parity,
    Stop,
    Flow,
    Ending,
}

impl Group {
    pub(super) fn of(intent: &Intent) -> Option<Self> {
        match intent {
            Intent::Page(_) => Some(Self::Page),
            Intent::Shell(_) => Some(Self::Shell),
            Intent::Terminal(_) => Some(Self::Terminal),
            Intent::Timeout(_) => Some(Self::Timeout),
            Intent::Keepalive(_) => Some(Self::Keepalive),
            Intent::Baud(_) => Some(Self::Baud),
            Intent::Data(_) => Some(Self::Data),
            Intent::Parity(_) => Some(Self::Parity),
            Intent::Stop(_) => Some(Self::Stop),
            Intent::Flow(_) => Some(Self::Flow),
            Intent::Ending(_) => Some(Self::Ending),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Navigation {
    pub order: RefCell<Vec<Intent>>,
    pub groups: RefCell<Vec<(Group, Vec<Intent>)>>,
    pub focus: Option<Intent>,
    pub error_field: Option<(Kind, Field)>,
    pub scroll: ScrollHandle,
    pub lists: [UniformListScrollHandle; 3],
    pub lengths: [Cell<usize>; 3],
    pub row: usize,
    pub rendered: RefCell<Option<Intent>>,
    pub reveal: Cell<bool>,
}

impl Navigation {
    pub fn begin_frame(&self) {
        self.order.borrow_mut().clear();
        self.groups.borrow_mut().clear();
        self.rendered.take();
    }

    pub fn register(&self, intent: &Intent, selected: bool) {
        if matches!(intent, Intent::Focus(_)) {
            let mut order = self.order.borrow_mut();
            if !order.contains(intent) {
                order.push(intent.clone());
            }
            return;
        }
        if let Some(group) = Group::of(intent) {
            {
                let mut groups = self.groups.borrow_mut();
                if let Some((_, items)) = groups.iter_mut().find(|(g, _)| *g == group) {
                    if !items.contains(intent) {
                        items.push(intent.clone());
                    }
                } else {
                    groups.push((group, vec![intent.clone()]));
                }
            }
            let mut order = self.order.borrow_mut();
            if let Some(slot) = order.iter_mut().find(|i| Group::of(i) == Some(group)) {
                let focus_in_group = self.focus.as_ref().and_then(Group::of) == Some(group);
                if self.focus.as_ref() == Some(intent) || (selected && !focus_in_group) {
                    *slot = intent.clone();
                }
            } else {
                order.push(intent.clone());
            }
            return;
        }
        self.order.borrow_mut().push(intent.clone());
    }

    pub fn step(&mut self, active: Field, back: bool) -> Option<Field> {
        let order = self.order.get_mut();
        let n = order.len();
        if n == 0 {
            return None;
        }
        let target = self.focus.take().unwrap_or(Intent::Focus(active));
        let pos = order.iter().position(|i| *i == target);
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

    pub fn step_group(&mut self, back: bool, can_switch_protocol: bool) -> Option<Intent> {
        let current = self.focus.as_ref()?.clone();
        let group = Group::of(&current)?;
        let next = if group == Group::Page {
            if !can_switch_protocol {
                return None;
            }
            let Intent::Page(k) = current else {
                return None;
            };
            let n = Kind::ALL.len();
            Intent::Page(Kind::ALL[(k as usize + if back { n - 1 } else { 1 }) % n])
        } else {
            let groups = self.groups.borrow();
            let (_, items) = groups.iter().find(|(g, _)| *g == group)?;
            if items.len() < 2 {
                return None;
            }
            let pos = items.iter().position(|i| *i == current)?;
            let n = items.len();
            items[(pos + if back { n - 1 } else { 1 }) % n].clone()
        };
        if let Some(slot) = self
            .order
            .get_mut()
            .iter_mut()
            .find(|i| Group::of(i) == Some(group))
        {
            *slot = next.clone();
        }
        self.focus = Some(next.clone());
        self.reveal.set(true);
        Some(next)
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
