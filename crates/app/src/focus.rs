//! Derived on demand from the active overlay. Never cache a second focus stack:
//! cancelling a child immediately restores its parent and the current pane.
use crate::{Action, Content, Mode, Prompt, Workspace, hub};
use gpui::{Context, KeyDownEvent, Window, point, px};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Workspace,
    EditorTool,
    TerminalSearch,
    Drawer,
    Menu,
    Hub,
    Settings,
    Session,
    Picker,
    Prompt,
    Welcome,
    Preview,
}
impl Route {
    pub(crate) fn allows_commands(self) -> bool {
        matches!(self, Self::Workspace | Self::TerminalSearch)
    }
    pub(crate) fn blocks_pane(self) -> bool {
        !matches!(
            self,
            Self::Workspace | Self::Drawer | Self::EditorTool | Self::TerminalSearch
        )
    }
    pub(crate) fn is_hub(self) -> bool {
        matches!(self, Self::EditorTool | Self::Menu | Self::Hub)
    }
}
impl Workspace {
    #[inline]
    pub(crate) fn focus_route(&self) -> Route {
        if self.weather.preview_sky().is_some() {
            return Route::Preview;
        }
        match self.prompt.as_ref().map(|p| &p.mode) {
            Some(Mode::Connect(_)) => Route::Session,
            Some(Mode::Hub) => self.hub_route(),
            Some(Mode::Appearance | Mode::Keys) => Route::Settings,
            _ if self.picker.is_some() => Route::Picker,
            Some(_) => Route::Prompt,
            None if self.welcome.is_some() => Route::Welcome,
            None if self.drawer_focused() => Route::Drawer,
            None if self.interaction.term_search.open
                && matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) =>
            {
                Route::TerminalSearch
            }
            None => Route::Workspace,
        }
    }

    pub(crate) fn accepts_text_input(&self) -> bool {
        match self.focus_route() {
            Route::Preview | Route::Welcome | Route::Picker => false,
            Route::Workspace => {
                !self.region_active()
                    && matches!(
                        self.tabs.get(self.active).map(|t| &t.content),
                        Some(Content::Shell(_) | Content::Code(_))
                    )
            }
            Route::TerminalSearch | Route::Drawer | Route::EditorTool => true,
            Route::Hub | Route::Menu => self.hub.accepts_text_input(),
            Route::Session | Route::Prompt => self.prompt.as_ref().is_some_and(Prompt::editable),
            Route::Settings => {
                let a = &self.appearance;
                a.recording.is_none()
                    && !a.controls.focused()
                    && (a.search_focused
                        || a.font_editor.is_some()
                        || a.color_editor.is_some()
                        || (a.search.is_empty() && (a.page == 2 || a.log_editor)))
            }
        }
    }
}
/// The window keeps a single GPUI focus handle. This value only changes the
/// recipient inside the workspace; a modal Route always owns the keyboard.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Region {
    #[default]
    Content,
    Left,
    Right,
    Tabs,
}

impl Region {
    fn next(self, back: bool, has_tabs: bool) -> Self {
        use Region::*;
        // The activity rail and the folded right rail both remain actionable.
        match (self, back) {
            (Content, false) | (Right, true) => Left,
            (Left, false) | (Tabs, true) => Right,
            (Right, false) | (Content, true) if has_tabs => Tabs,
            (Content, true) => Right,
            _ => Content,
        }
    }
}

fn move_slot(current: usize, count: usize, key: &str, shift: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let current = current.min(last);
    Some(match key {
        "home" => 0,
        "end" => last,
        "left" | "up" => current.checked_sub(1).unwrap_or(last),
        "tab" if shift => current.checked_sub(1).unwrap_or(last),
        "right" | "down" | "tab" => (current + 1) % count,
        _ => return None,
    })
}

impl Workspace {
    pub(crate) fn region_active(&self) -> bool {
        self.panels.region != Region::Content
    }

    pub(crate) fn panel_focused(&self, right: bool) -> bool {
        self.panels.region == if right { Region::Right } else { Region::Left }
            && self.focus_route() == Route::Workspace
    }

    pub(crate) fn focused_tab_slot(&self) -> Option<usize> {
        if self.panels.region != Region::Tabs || self.focus_route() != Route::Workspace {
            return None;
        }
        let n = self.tab_strip_entries().len();
        Some(self.panels.tab_cursor.min(n.checked_sub(1)?))
    }

    pub(crate) fn return_to_content(&mut self, cx: &mut Context<Self>) {
        self.focus_region(Region::Content, cx);
    }

    pub(crate) fn focus_region(&mut self, region: Region, cx: &mut Context<Self>) {
        self.blur_drawer_filter();
        if region != Region::Content {
            self.interaction.marked.clear();
        }
        self.panels.region = region;
        match region {
            Region::Left | Region::Right => self.enter_panel(region == Region::Right, cx),
            Region::Tabs if self.tabs.is_empty() => self.panels.region = Region::Content,
            Region::Tabs => {
                self.paint.tab_names.groups.sync(self.tabs.len());
                let groups = &self.paint.tab_names.groups;
                let active = groups.slot(self.tab_strip_active());
                self.panels.tab_cursor = self
                    .tab_strip_entries()
                    .iter()
                    .position(|&i| groups.slot(i) == active)
                    .unwrap_or(0);
            }
            Region::Content => {}
        }
        cx.notify();
    }

    pub(crate) fn region_input(
        &mut self,
        route: Route,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let cycle = matches!(
            crate::bindings::Navigation::resolve(k, m),
            Some(crate::bindings::Navigation::CycleRegion(_))
        );
        if !event.is_held {
            self.panels.guard_repeat = false;
        }
        // Holding Enter/Esc when closing a picker must not send the next repeat
        // to the process underneath. GPUI marks only repeated downs as held.
        if event.is_held
            && self.panels.guard_repeat
            && (matches!(k, "enter" | "escape") || (k == "space" && route == Route::Workspace))
        {
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if !matches!(route, Route::Workspace | Route::Drawer) {
            self.panels.guard_repeat = matches!(k, "enter" | "escape" | "space");
            return false;
        }
        if !cycle && (route == Route::Drawer || !self.region_active()) {
            return false;
        }
        if !self.interaction.marked.is_empty() && route == Route::Drawer {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !self.interaction.marked.is_empty() {
            return true;
        }
        if cycle {
            if !event.is_held {
                let from = if route == Route::Drawer {
                    Region::Left
                } else {
                    self.panels.region
                };
                self.focus_region(from.next(m.shift, !self.tabs.is_empty()), cx);
            }
            return true;
        }
        self.panels.guard_repeat = matches!(k, "enter" | "escape" | "space");
        if k == "escape" && !m.modified() && self.interaction.crumb_menu {
            // Esc steps out one level: close the breadcrumb dropdown first and
            // keep region focus; held repeats are already swallowed above.
            if !event.is_held {
                self.interaction.crumb_menu = false;
                cx.notify();
            }
        } else if k == "escape" && !m.modified() {
            self.return_to_content(cx);
        } else if k == "k" && m.control && !m.shift && !m.alt && !m.platform {
            if !event.is_held {
                self.open_menu(hub::Menu::Bar(5), point(px(48.), px(36.)), cx);
            }
        } else if self.panels.region == Region::Tabs {
            if m.control || m.platform || m.alt {
                return true;
            }
            let groups = &mut self.paint.tab_names.groups;
            groups.sync(self.tabs.len());
            let entries = self.tab_strip_entries();
            let n = entries.len();
            if let Some(slot) = move_slot(self.panels.tab_cursor, n, k, m.shift) {
                self.panels.tab_cursor = slot;
                cx.notify();
            } else if !event.is_held && matches!(k, "enter" | "space") {
                if self.panels.tab_cursor < n {
                    let i = entries[self.panels.tab_cursor];
                    self.act(Action::Select(i), cx);
                }
                self.return_to_content(cx);
            }
        } else {
            self.panel_key(self.panels.region == Region::Right, event, window, cx);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Route::*;
    #[test]
    fn fixed_navigation_preserves_shell_keys_and_modifiers() {
        use crate::bindings::Navigation;
        let resolve = |key: &str| {
            let k = gpui::Keystroke::parse(key).unwrap();
            Navigation::resolve(&k.key, k.modifiers)
        };
        for key in [
            "ctrl-c",
            "ctrl-d",
            "ctrl-r",
            "ctrl-w",
            "ctrl-0",
            "ctrl-tab",
            "tab",
            "shift-tab",
            "f6",
            "shift-f6",
            "ctrl-alt-f6",
            "escape",
            "ctrl-pageup",
            "ctrl-pagedown",
        ] {
            assert_eq!(resolve(key), None, "{key}");
        }
        assert_eq!(resolve("ctrl-1"), Some(Navigation::Number(0)));
        assert_eq!(resolve("ctrl-9"), Some(Navigation::Number(8)));
        assert_eq!(resolve("ctrl-shift-tab"), Some(Navigation::Previous));
        assert_eq!(resolve("ctrl-f6"), Some(Navigation::CycleRegion(false)));
        assert_eq!(
            resolve("ctrl-shift-f6"),
            Some(Navigation::CycleRegion(true))
        );
    }
    #[test]
    fn cycle_skips_empty_tab_bar_and_reverses() {
        use super::Region::*;
        for tabs in [true, false] {
            let mut current = Content;
            for expected in [Left, Right, Tabs, Content] {
                if !tabs && expected == Tabs {
                    continue;
                }
                let next = current.next(false, tabs);
                assert_eq!(next, expected);
                assert_eq!(next.next(true, tabs), current);
                current = next;
            }
        }
    }
    #[test]
    fn keyboard_tabs_follow_visible_slots() {
        use super::move_slot;
        assert_eq!(move_slot(0, 0, "right", false), None);
        assert_eq!(move_slot(0, 3, "left", false), Some(2));
        assert_eq!(move_slot(2, 3, "tab", false), Some(0));
        assert_eq!(move_slot(0, 3, "tab", true), Some(2));
        assert_eq!(move_slot(10, 3, "home", false), Some(0));
        assert_eq!(move_slot(0, 200, "end", false), Some(199));
        assert_eq!(move_slot(0, 3, "enter", false), None);
    }
    #[test]
    fn modal_input_cannot_reach_background_commands_or_panes() {
        for r in [
            Menu, Hub, Settings, Session, Picker, Prompt, Welcome, Preview,
        ] {
            assert!(r.blocks_pane());
            assert!(!r.allows_commands());
        }
        for r in [EditorTool, Drawer] {
            assert!(!r.blocks_pane());
            assert!(!r.allows_commands());
        }
        assert!(Workspace.allows_commands());
        assert!(EditorTool.is_hub() && Menu.is_hub() && Hub.is_hub());
    }
}
