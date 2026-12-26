//! Keep one logical cursor for the active panel. Only the focused panel retains
//! its visible callbacks. A virtual file list occupies a single registry slot.
use super::*;
use commands::RightPanel;
use std::cell::{Cell, RefCell};

type Invoke = dyn Fn(&mut Workspace, &ClickEvent, &mut Window, &mut Context<Workspace>);

#[derive(Default)]
pub(crate) struct PanelKeys {
    rows: RefCell<Vec<(ElementId, Rc<Invoke>)>>,
    pos: Cell<usize>,
    wanted: RefCell<Option<ElementId>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    reveal: Cell<bool>,
    pub(crate) sessions: ScrollHandle,
    pub(crate) history: ScrollHandle,
    pub(crate) reference: ScrollHandle,
    pub(crate) tree: UniformListScrollHandle,
    pub(crate) remote: UniformListScrollHandle,
    pub(crate) git: UniformListScrollHandle,
    list: Cell<Option<(usize, usize)>>,
    index: Cell<usize>,
    content: Cell<usize>,
    first_content: Cell<bool>,
    result: Cell<bool>,
    rendered: Cell<bool>,
}

fn is_result(id: &ElementId) -> bool {
    matches!(id,ElementId::NamedInteger(kind,_) if matches!(kind.as_ref(),"open-tab"|"command"|"connect-host"|"saved-device"|"favorite-row"))
}

fn advance(pos: usize, len: usize, key: &str, back: bool) -> Option<usize> {
    let end = len.checked_sub(1)?;
    Some(match key {
        "home" => 0,
        "end" => end,
        "up" => pos.saturating_sub(1),
        "down" => pos.saturating_add(1).min(end),
        "pageup" => pos.saturating_sub(8),
        "pagedown" => pos.saturating_add(8).min(end),
        "tab" if back => {
            if pos == 0 {
                end
            } else {
                pos - 1
            }
        }
        "tab" => {
            if pos >= end {
                0
            } else {
                pos + 1
            }
        }
        _ => return None,
    })
}

impl PanelKeys {
    fn select(&self, pos: usize) {
        self.rendered.set(false);
        self.pos.set(pos);
        self.wanted.replace(None);
        self.reveal.set(true);
    }

    pub(crate) fn begin_content(&self) {
        self.content.set(self.rows.borrow().len());
        if self.first_content.replace(false) {
            self.select(self.content.get());
        }
    }
    fn selected_row(&self) -> Option<usize> {
        let (pos, count) = self.list.get()?;
        (pos == self.pos.get()).then(|| self.index.get().min(count - 1))
    }
}

impl Workspace {
    pub(crate) fn enter_panel(&mut self, right: bool, _: &mut Context<Self>) {
        let k = &self.panels.keyboard;
        k.rows.borrow_mut().clear();
        k.list.set(None);
        k.index.set(0);
        k.result.set(false);
        k.first_content.set(false);
        let pos = if right {
            usize::from(self.panels.shortcut_rail)
        } else {
            Section::ORDER
                .iter()
                .filter(|s| s.visible(self.desk().is_some()))
                .position(|s| *s == self.panels.section)
                .unwrap_or(0)
                + 1
        };
        k.select(pos);
    }

    pub(crate) fn begin_panel(&self, right: bool) {
        let k = &self.panels.keyboard;
        if self.panel_focused(right) {
            let mut rows = k.rows.borrow_mut();
            if k.rendered.replace(false)
                && let Some((id, _)) = rows.get(k.pos.get())
            {
                k.wanted.replace(Some(id.clone()));
            }
            rows.clear();
            k.list.set(None);
            k.content.set(3);
        } else if !self.region_active() {
            k.rows.borrow_mut().clear();
        }
    }

    fn panel_register(&self, id: ElementId, action: Rc<Invoke>) -> bool {
        let k = &self.panels.keyboard;
        let mut rows = k.rows.borrow_mut();
        let i = rows.len();
        // Filtering must jump past folding controls and "add host" buttons.
        if k.result.get() && is_result(&id) {
            k.result.set(false);
            k.select(i);
        }
        let matched = k.wanted.borrow().as_ref() == Some(&id);
        if matched {
            k.pos.set(i);
        }
        rows.push((id, action));
        !k.first_content.get()
            && !k.result.get()
            && (matched || (k.wanted.borrow().is_none() && k.pos.get() == i))
    }

    pub(crate) fn panel_button(
        &self,
        d: Stateful<Div>,
        right: bool,
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        if !self.panel_focused(right) {
            return d.on_click(cx.listener(f));
        }
        let Some(id) = Element::id(&d) else {
            return d.on_click(cx.listener(f));
        };
        let f = Rc::new(f);
        let active = self.panel_register(id, f.clone());
        d.on_click(cx.listener(move |s, e, w, cx| f(s, e, w, cx)))
            .when(active, |d| self.panel_ring(d, right, cx))
    }

    pub(crate) fn panel_list(
        &self,
        count: usize,
        f: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.panel_focused(false) || count == 0 {
            return;
        }
        let k = &self.panels.keyboard;
        k.list.set(Some((k.rows.borrow().len(), count)));
        self.panel_register(
            "panel-virtual-list".into(),
            Rc::new(move |s, _, w, cx| {
                if let Some(i) = s.panels.keyboard.selected_row() {
                    f(s, i, w, cx);
                }
            }),
        );
    }

    pub(crate) fn panel_row(
        &self,
        d: Stateful<Div>,
        i: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        d.when(
            self.panel_focused(false) && self.panels.keyboard.selected_row() == Some(i),
            |d| self.panel_ring(d, false, cx),
        )
    }

    fn panel_ring(&self, d: Stateful<Div>, right: bool, cx: &Context<Self>) -> Stateful<Div> {
        let k = &self.panels.keyboard;
        k.rendered.set(true);
        let bounds = k.bounds.clone();
        let entity = cx.weak_entity();
        let reveal = k.reveal.replace(false);
        let accent = self.theme.palette().accent;
        d.opacity(1.).child(
            canvas(
                move |b, w, _| {
                    bounds.set(b);
                    if reveal {
                        w.on_next_frame(move |_, cx| {
                            let _ = entity.update(cx, |s, cx| s.panel_reveal(right, b, cx));
                        });
                    }
                },
                move |b, _, w, _| w.paint_quad(outline(b, rgb(accent), BorderStyle::Solid)),
            )
            .absolute()
            .inset_0(),
        )
    }

    fn panel_reveal(&mut self, right: bool, b: Bounds<Pixels>, cx: &mut Context<Self>) {
        if !self.panel_focused(right) || self.panels.keyboard.bounds.get() != b {
            return;
        }
        let k = &self.panels.keyboard;
        let pos = k.pos.get();
        let rows = k.rows.borrow();
        let Some((id, _)) = rows.get(pos) else {
            return;
        };
        let handle = if right {
            match id {
                ElementId::NamedInteger(n, _) if n == "recall" || n == "scroll-cmd" => &k.history,
                ElementId::NamedInteger(_, _) => &k.sessions,
                _ => return,
            }
        } else {
            if pos < k.content.get()
                || self.panels.section == Section::Remote
                || (self.panels.section == Section::Project
                    && self.project.show_tree
                    && self.project.has_tree)
            {
                return;
            }
            &self.paint.motion.scroll
        };
        let view = handle.bounds();
        let dy = (view.top() - b.top()).max(px(0.)) + (view.bottom() - b.bottom()).min(px(0.));
        if dy != px(0.) {
            if right {
                handle.set_offset(point(px(0.), handle.offset().y + dy));
            } else {
                self.paint.motion.panel_scroll(f32::from(dy));
            }
            cx.notify();
        }
    }

    pub(crate) fn focus_panel_results(&mut self, cx: &mut Context<Self>) {
        self.focus_region(crate::focus::Region::Left, cx);
        let k = &self.panels.keyboard;
        k.select(0);
        k.result.set(true);
    }

    pub(crate) fn panel_key(
        &mut self,
        right: bool,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if m.platform || m.alt {
            return;
        }
        if !right
            && (key == "/" || key == "f" && m.control)
            && self.panels.section == Section::Sessions
            && !self.panels.sidebar_hidden
        {
            self.focus_drawer_filter();
            cx.notify();
            return;
        }
        if m.control {
            return;
        }
        let k = &self.panels.keyboard;
        let len = k.rows.borrow().len();
        if len == 0 {
            return;
        }
        let pos = k.pos.get().min(len - 1);
        if right && matches!(key, "left" | "right") {
            let shortcuts = key == "right";
            k.select(usize::from(shortcuts));
            self.set_right_panel(
                Some(if shortcuts {
                    RightPanel::Shortcuts
                } else {
                    RightPanel::Sessions
                }),
                cx,
            );
            return;
        }
        if right
            && self.panels.shortcut_rail
            && self.right_expanded()
            && matches!(key, "pageup" | "pagedown")
        {
            let h = &k.reference;
            let dy = h.bounds().size.height * if key == "pageup" { 0.85 } else { -0.85 };
            h.set_offset(point(px(0.), h.offset().y + dy));
            if let Some(e) = self.panels.shortcut_list.borrow().as_ref() {
                e.update(cx, |_, cx| cx.notify());
            }
            cx.notify();
            return;
        }
        let mut activate = matches!(key, "enter" | "space") && !event.is_held;
        if !right
            && key == "right"
            && pos > 0
            && pos
                <= Section::ORDER
                    .iter()
                    .filter(|s| s.visible(self.desk().is_some()))
                    .count()
        {
            let Some(&section) = Section::ORDER
                .iter()
                .filter(|s| s.visible(self.desk().is_some()))
                .nth(pos - 1)
            else {
                return;
            };
            self.reveal_section(section);
            if section == Section::Git {
                self.show_git_drawer(cx);
            }
            self.layout.reveal_layout = true;
            if section == Section::Sessions {
                self.focus_drawer_filter();
            } else {
                self.panels.keyboard.first_content.set(true);
            }
            cx.notify();
            return;
        }
        if !right
            && let Some(i) = k.selected_row()
            && let Some((_, count)) = k.list.get()
        {
            let handle = match self.panels.section {
                Section::Project => &k.tree,
                Section::Git => &k.git,
                _ => &k.remote,
            };
            let mut next = advance(i, count, key, m.shift).filter(|j| *j != i && key != "tab");
            if self.panels.section == Section::Project
                && let Some(row) = self.project.rows.get(i)
            {
                match key {
                    "left" if row.entry.is_dir && row.expanded => activate = true,
                    "left" => {
                        next = (0..i)
                            .rev()
                            .find(|&j| self.project.rows[j].depth < row.depth)
                    }
                    "right" if row.entry.is_dir && !row.expanded => activate = true,
                    "right" if row.expanded && i + 1 < count => next = Some(i + 1),
                    _ => {}
                }
            }
            if let Some(j) = next {
                k.index.set(j);
                handle.scroll_to_item(j, ScrollStrategy::Center);
                cx.notify();
                return;
            }
        }
        if activate && !k.rendered.get() {
            // A filter or a refresh may remove the selected row. Never invoke
            // the control that happens to occupy the old position.
            if k.result.replace(false) {
                self.focus_drawer_filter();
            } else {
                self.enter_panel(right, cx);
            }
            cx.notify();
            return;
        }
        if activate {
            let action = k.rows.borrow()[pos].1.clone();
            let click = ClickEvent::Keyboard(KeyboardClickEvent {
                bounds: k.bounds.get(),
                ..Default::default()
            });
            let expanded = self.right_expanded();
            let open = !self.panels.sidebar_hidden;
            let old = self.active;
            let count = self.tabs.len();
            action(self, &click, w, cx);
            if self.active != old || self.tabs.len() != count {
                self.return_to_content(cx);
            } else if (right && expanded && !self.right_expanded())
                || (!right && open && self.panels.sidebar_hidden)
            {
                self.enter_panel(right, cx);
            }
            cx.notify();
            return;
        }
        if !right && key == "left" {
            self.enter_panel(false, cx);
            cx.notify();
            return;
        }
        if let Some(mut next) = advance(pos, len, key, m.shift) {
            k.result.set(false);
            if right && key == "tab" && !m.shift && pos < 2 && len > 3 {
                next = 3;
            }
            if let Some((slot, count)) = k.list.get()
                && next == slot
            {
                let i = if pos > slot || key == "end" {
                    count - 1
                } else {
                    0
                };
                k.index.set(i);
                let handle = match self.panels.section {
                    Section::Project => &k.tree,
                    Section::Git => &k.git,
                    _ => &k.remote,
                };
                handle.scroll_to_item(i, ScrollStrategy::Center);
            }
            k.select(next);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{advance, is_result};
    #[test]
    fn filter_skips_actions_and_headers() {
        for kind in [
            "host-group",
            "host-header",
            "host-more",
            "device-group",
            "saved-folder",
            "saved-new",
            "activity",
        ] {
            assert!(!is_result(&(kind, 1usize).into()));
        }
        for kind in [
            "open-tab",
            "connect-host",
            "saved-device",
            "favorite-row",
            "command",
        ] {
            assert!(is_result(&(kind, 1usize).into()));
        }
    }
    #[test]
    fn directional_keys_clamp_and_tab_wraps() {
        assert_eq!(advance(0, 0, "down", false), None);
        assert_eq!(advance(0, 5, "up", false), Some(0));
        assert_eq!(advance(0, 5, "tab", true), Some(4));
        assert_eq!(advance(4, 5, "tab", false), Some(0));
        assert_eq!(advance(3, 5, "pagedown", false), Some(4));
        assert_eq!(advance(1, 5, "enter", false), None);
    }
}
