//! Keep one logical cursor for the active panel. Only the focused panel retains
//! the current keyboard action. Other rows use GPUI mouse listeners directly.
//! A virtual file list occupies a single registry slot.
use super::*;
use commands::RightPanel;
use std::cell::{Cell, RefCell};

type Invoke = dyn Fn(&mut Workspace, &ClickEvent, &mut Window, &mut Context<Workspace>);

#[derive(Default)]
pub(crate) struct PanelKeys {
    count: Cell<usize>,
    selected: RefCell<Option<ElementId>>,
    action: RefCell<Option<Rc<Invoke>>>,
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

impl PanelKeys {
    pub(crate) fn reset_index(&self) {
        self.index.set(0);
    }
}

fn is_collapse_all_chord(key: &str, m: Modifiers) -> bool {
    m.control
        && m.shift
        && m.alt
        && !m.platform
        && (key.eq_ignore_ascii_case("e") || matches!(key, "[" | "{" | "bracketleft"))
}

fn is_create_entry_chord(key: &str, m: Modifiers) -> Option<bool> {
    (m.control && !m.alt && !m.platform && key.eq_ignore_ascii_case("n")).then_some(m.shift)
}

fn local_create_dir(rows: &[crate::project::Row], selected: Option<usize>) -> std::path::PathBuf {
    let Some(row) = selected.and_then(|i| rows.get(i)) else {
        return std::path::PathBuf::new();
    };
    if row.entry.is_dir {
        row.entry.relative.clone()
    } else {
        row.entry
            .relative
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default()
    }
}

fn remote_create_dir(
    root: &str,
    rows: Option<&[crate::bridge::TreeRow]>,
    selected: Option<usize>,
) -> String {
    let Some(row) = selected.and_then(|i| rows?.get(i)) else {
        return root.to_owned();
    };
    if row.entry().is_dir {
        row.path()
    } else {
        row.folder.path.clone()
    }
}

fn is_content_action(id: Option<&ElementId>) -> bool {
    matches!(
        id,
        Some(ElementId::NamedInteger(kind, n))
            if kind.as_ref() == "command"
                && matches!(n, 8 | 9 | 10 | 20 | 22 | 25 | 26 | 32 | 33)
    )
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
        self.action.take();
        self.selected.take();
        self.pos.set(pos);
        self.wanted.replace(None);
        self.reveal.set(true);
    }

    pub(crate) fn begin_content(&self) {
        self.content.set(self.count.get());
        if self.first_content.replace(false) {
            self.select(self.content.get());
        }
    }
    fn register(&self, id: ElementId) -> bool {
        let i = self.count.get();
        self.count.set(i + 1);
        // Filtering must jump past folding controls and "add host" buttons.
        if self.result.get() && is_result(&id) {
            self.result.set(false);
            self.select(i);
        }
        let matched = self.wanted.borrow().as_ref() == Some(&id);
        if matched {
            self.pos.set(i);
        }
        let active = !self.first_content.get()
            && !self.result.get()
            && (matched || (self.wanted.borrow().is_none() && self.pos.get() == i));
        if active {
            self.selected.replace(Some(id));
        }
        active
    }

    fn selected_row(&self) -> Option<usize> {
        let (pos, count) = self.list.get()?;
        (pos == self.pos.get()).then(|| self.index.get().min(count - 1))
    }
}

impl Workspace {
    pub(crate) fn enter_panel(&mut self, right: bool, _: &mut Context<Self>) {
        let k = &self.panels.keyboard;
        k.count.set(0);
        k.selected.take();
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
            k.action.take();
            if k.rendered.replace(false) {
                k.wanted.replace(k.selected.take());
            }
            k.count.set(0);
            k.list.set(None);
            k.content.set(3);
        } else if !self.region_active() {
            k.count.set(0);
            k.selected.take();
            k.action.take();
        }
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
        let k = &self.panels.keyboard;
        if !k.register(id) {
            return d.on_click(cx.listener(f));
        }
        let f = Rc::new(f);
        k.action.replace(Some(f.clone()));
        d.on_click(cx.listener(move |s, e, w, cx| f(s, e, w, cx)))
            .map(|d| self.panel_ring(d, right, cx))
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
        k.list.set(Some((k.count.get(), count)));
        if k.register("panel-virtual-list".into()) {
            k.action.replace(Some(Rc::new(move |s, _, w, cx| {
                if let Some(i) = s.panels.keyboard.selected_row() {
                    f(s, i, w, cx);
                }
            })));
        }
    }

    pub(crate) fn panel_row(
        &self,
        d: Stateful<Div>,
        i: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        d.when(
            self.panel_focused(false)
                && self.panels.keyboard.action.borrow().is_some()
                && self.panels.keyboard.selected_row() == Some(i),
            |d| self.panel_ring(d, false, cx),
        )
    }

    fn panel_ring(&self, d: Stateful<Div>, right: bool, cx: &Context<Self>) -> Stateful<Div> {
        let k = &self.panels.keyboard;
        k.rendered.set(true);
        let bounds = k.bounds.clone();
        let entity = cx.weak_entity();
        let reveal = k.reveal.replace(false);
        let p = self.theme.palette();
        d.opacity(1.)
            .child(
                canvas(
                    move |b, w, _| {
                        bounds.set(b);
                        if reveal {
                            w.on_next_frame(move |_, cx| {
                                let _ = entity.update(cx, |s, cx| s.panel_reveal(right, b, cx));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(forge_ui::focus_ring(
                div().absolute().inset_0(),
                crate::view::R_MD,
                p.accent,
            ))
    }

    fn panel_reveal(&mut self, right: bool, b: Bounds<Pixels>, cx: &mut Context<Self>) {
        if !self.panel_focused(right) || self.panels.keyboard.bounds.get() != b {
            return;
        }
        let k = &self.panels.keyboard;
        let pos = k.pos.get();
        let selected = k.selected.borrow();
        let Some(id) = selected.as_ref() else {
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
                || self.panels.section == Section::Git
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
        if !right && !self.panels.sidebar_hidden && is_collapse_all_chord(key, m) {
            match self.panels.section {
                Section::Remote if self.desk().is_some_and(|d| d.tree_rows().is_some()) => {
                    self.collapse_all(cx);
                    return;
                }
                Section::Project if self.project.show_tree && self.project.has_tree => {
                    self.collapse_all_local(cx);
                    return;
                }
                _ => {}
            }
        }
        if m.platform || m.alt {
            return;
        }
        if !right
            && !self.panels.sidebar_hidden
            && let Some(is_dir) = is_create_entry_chord(key, m)
        {
            if !event.is_held {
                match self.panels.section {
                    Section::Remote => {
                        if let Some(target) = self.desk().and_then(|d| {
                            let folder = d.folder.as_ref()?;
                            let rows = d.tree_rows();
                            Some(remote_create_dir(
                                &folder.path,
                                rows.as_deref().map(Vec::as_slice),
                                self.panels.keyboard.selected_row(),
                            ))
                        }) {
                            self.start_new_remote_entry(target, is_dir, cx);
                        }
                    }
                    Section::Project if self.project.show_tree && self.project.has_tree => {
                        let target = local_create_dir(
                            &self.project.rows,
                            self.panels.keyboard.selected_row(),
                        );
                        self.start_new_local_entry(target, is_dir, cx);
                    }
                    _ => {}
                }
            }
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
        let len = k.count.get();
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
            if self.panels.section == Section::Remote
                && let Some(rows) = self.desk().and_then(|d| d.tree_rows())
                && let Some(row) = rows.get(i)
            {
                match key {
                    "left" if row.expanded => activate = true,
                    "left" => next = (0..i).rev().find(|&j| rows[j].depth < row.depth),
                    "right" if row.entry().is_dir && !row.expanded => activate = true,
                    "right" if rows.get(i + 1).is_some_and(|child| child.depth > row.depth) => {
                        next = Some(i + 1);
                    }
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
            let Some(action) = k.action.borrow().clone() else {
                return;
            };
            let click = ClickEvent::Keyboard(KeyboardClickEvent {
                bounds: k.bounds.get(),
                ..Default::default()
            });
            let selected = k.selected.borrow().clone();
            let expanded = self.right_expanded();
            let open = !self.panels.sidebar_hidden;
            let old = self.active;
            let count = self.tabs.len();
            action(self, &click, w, cx);
            if self.active != old
                || self.tabs.len() != count
                || (!right && is_content_action(selected.as_ref()))
            {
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
    use super::{
        PanelKeys, advance, is_collapse_all_chord, is_content_action, is_create_entry_chord,
        is_result, local_create_dir, remote_create_dir,
    };
    use gpui::Modifiers;
    use std::path::PathBuf;
    use std::rc::Rc;

    #[test]
    fn create_entry_chord_matches_ctrl_n_and_ctrl_shift_n() {
        let ctrl_n = Modifiers {
            control: true,
            shift: false,
            alt: false,
            platform: false,
            function: false,
        };
        assert_eq!(is_create_entry_chord("n", ctrl_n), Some(false));
        assert_eq!(is_create_entry_chord("N", ctrl_n), Some(false));
        assert_eq!(
            is_create_entry_chord("n", Modifiers { shift: true, ..ctrl_n }),
            Some(true)
        );
        assert_eq!(
            is_create_entry_chord("N", Modifiers { shift: true, ..ctrl_n }),
            Some(true)
        );
        assert_eq!(
            is_create_entry_chord("n", Modifiers { control: false, ..ctrl_n }),
            None
        );
        assert_eq!(
            is_create_entry_chord("n", Modifiers { alt: true, ..ctrl_n }),
            None
        );
        assert_eq!(
            is_create_entry_chord("n", Modifiers { platform: true, ..ctrl_n }),
            None
        );
        assert_eq!(is_create_entry_chord("f", ctrl_n), None);
    }

    #[test]
    fn local_create_dir_resolves_folder_file_parent_and_root() {
        let row = |rel: &str, is_dir: bool| crate::project::Row {
            entry: forge_project::tree::Entry {
                relative: PathBuf::from(rel),
                is_dir,
            },
            depth: 0,
            expanded: false,
        };
        let rows = vec![
            row("src", true),
            row("src/ui/button.rs", false),
            row("Cargo.toml", false),
        ];
        assert_eq!(local_create_dir(&rows, None), PathBuf::new());
        assert_eq!(local_create_dir(&rows, Some(9)), PathBuf::new());
        assert_eq!(local_create_dir(&rows, Some(0)), PathBuf::from("src"));
        assert_eq!(local_create_dir(&rows, Some(1)), PathBuf::from("src/ui"));
        assert_eq!(local_create_dir(&rows, Some(2)), PathBuf::new());
    }

    #[test]
    fn remote_create_dir_resolves_folder_file_parent_and_root() {
        let entry = |name: &str, is_dir: bool| forge_remote::browser::Entry {
            name: name.into(),
            is_dir,
            size: 0,
        };
        let root_folder = Rc::new(crate::bridge::Folder::new(
            "/work".into(),
            vec![entry("src", true), entry("Cargo.toml", false)],
        ));
        let nested_folder = Rc::new(crate::bridge::Folder::new(
            "/work/src".into(),
            vec![entry("main.rs", false)],
        ));
        let rows = vec![
            crate::bridge::TreeRow {
                folder: root_folder.clone(),
                index: 0,
                depth: 0,
                rails: 0,
                last: false,
                expanded: true,
                loading: false,
                empty: false,
            },
            crate::bridge::TreeRow {
                folder: nested_folder,
                index: 0,
                depth: 1,
                rails: 0,
                last: true,
                expanded: false,
                loading: false,
                empty: false,
            },
            crate::bridge::TreeRow {
                folder: root_folder,
                index: 1,
                depth: 0,
                rails: 0,
                last: true,
                expanded: false,
                loading: false,
                empty: false,
            },
        ];
        assert_eq!(remote_create_dir("/work", None, None), "/work");
        assert_eq!(remote_create_dir("/work", Some(&rows), None), "/work");
        assert_eq!(remote_create_dir("/work", Some(&rows), Some(9)), "/work");
        assert_eq!(remote_create_dir("/work", Some(&rows), Some(0)), "/work/src");
        assert_eq!(remote_create_dir("/work", Some(&rows), Some(1)), "/work/src");
        assert_eq!(remote_create_dir("/work", Some(&rows), Some(2)), "/work");
    }

    #[test]
    fn tool_row_content_actions_return_focus_to_content() {
        for id in [8usize, 9, 10, 20, 22, 25, 26, 32, 33] {
            let elem = ("command", id).into();
            assert!(is_content_action(Some(&elem)), "command {id}");
        }
        assert!(!is_content_action(Some(&("command", 6usize).into())));
        assert!(!is_content_action(Some(&("command", 61usize).into())));
        assert!(!is_content_action(Some(&("open-tab", 8usize).into())));
        assert!(!is_content_action(None));
    }

    #[test]
    fn collapse_all_chord_matches_ctrl_shift_alt_left_bracket() {
        let on = Modifiers {
            control: true,
            shift: true,
            alt: true,
            platform: false,
            function: false,
        };
        assert!(is_collapse_all_chord("[", on));
        assert!(is_collapse_all_chord("{", on));
        assert!(is_collapse_all_chord("bracketleft", on));
        assert!(is_collapse_all_chord("e", on));
        assert!(is_collapse_all_chord("E", on));
        assert!(!is_collapse_all_chord("]", on));
        assert!(!is_collapse_all_chord("[", Modifiers { alt: false, ..on }));
        assert!(!is_collapse_all_chord(
            "[",
            Modifiers {
                platform: true,
                ..on
            }
        ));
    }

    #[test]
    fn only_the_matching_item_registers_an_action() {
        let keys = PanelKeys::default();
        keys.select(37);
        let count = (0..100usize)
            .filter(|&i| keys.register(("command", i).into()))
            .count();
        assert_eq!(count, 1);
        keys.count.set(0);
        keys.wanted.replace(Some(("command", 37usize).into()));
        assert!(!(100..200usize).any(|i| keys.register(("command", i).into())));
        assert!(keys.register(("command", 37usize).into()));
        assert_eq!(keys.pos.get(), 100);
    }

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
