use super::*;

/// Full-screen apps need the same control bytes as on a native terminal.
/// Query terminal state only for ambiguous shortcuts, never for plain typing.
fn tty_override(
    key: &str,
    m: Modifiers,
    alternate: impl FnOnce() -> bool,
) -> Option<&'static [u8]> {
    if m.alt || m.platform {
        return None;
    }
    let data: &'static [u8] = match (key, m.control, m.shift) {
        ("o", true, false) => b"\x0f",
        ("p", true, false) => b"\x10",
        ("k", true, false) => b"\x0b",
        ("f8", false, false) => b"\x1b[19~",
        ("f8", false, true) => b"\x1b[19;2~",
        _ => return None,
    };
    alternate().then_some(data)
}

// Windows GPUI translates shifted punctuation (Ctrl+Shift+6 becomes Ctrl+^).
// Keep Ctrl+1..9, Ctrl+Tab and Ctrl+F6 in the workspace navigation layer.
fn tty_control(key: &str, m: Modifiers) -> Option<&'static [u8]> {
    if !m.alt && !m.platform {
        match (key, m.control, m.shift) {
            ("tab", false, true) => return Some(b"\x1b[Z"),
            ("space" | "@", true, false) | ("2", true, true) => return Some(b"\x00"),
            ("[", true, false) => return Some(b"\x1b"),
            ("\\", true, false) => return Some(b"\x1c"),
            ("]", true, false) => return Some(b"\x1d"),
            ("^", true, false) | ("6", true, true) => return Some(b"\x1e"),
            ("_" | "/", true, false) | ("-", true, true) => return Some(b"\x1f"),
            _ => {}
        }
    }
    None
}

impl Workspace {
    fn send_terminal_key(&mut self, data: &[u8], raw: bool) {
        self.interaction.selection = None;
        if !self.send_to_shells(data, raw) {
            self.status = "终端忙或已退出".into();
        }
    }

    fn step_diagnostic(&mut self, reverse: bool, cx: &mut Context<Self>) -> bool {
        if self.paged() {
            self.log_key("f8", reverse, cx);
            true
        } else {
            let moved = self.diagnostic(reverse, cx);
            if moved {
                self.dismiss_hover_if_unpinned();
            }
            moved
        }
    }

    pub(super) fn route_key(
        &mut self,
        route: Route,
        event: &KeyDownEvent,
        editor: bool,
        cx: &mut Context<Self>,
    ) {
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let bare_escape = k == "escape" && !m.modified();
        if route == Route::Prompt
            && (self.serial_tools_key(event, cx) || self.session_log_key(event, cx))
        {
            return;
        }
        if route.is_hub() {
            if bare_escape && !self.interaction.marked.is_empty() {
                self.interaction.marked.clear();
                cx.notify();
                cx.stop_propagation();
                return;
            }
            self.hub_key(event, cx);
            return;
        }
        // A composition owns Enter, Tab, arrows, Backspace and number selection.
        // Let the platform finish it; only committed text reaches the PTY,
        // editor, or search box.
        if matches!(
            route,
            Route::Workspace | Route::TerminalSearch | Route::Prompt
        ) && !self.interaction.marked.is_empty()
        {
            if bare_escape {
                self.interaction.marked.clear();
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if route == Route::Workspace
            && !editor
            && let Some(data) = tty_override(
                k,
                m,
                || matches!(self.tabs.get(self.active).map(|t| &t.content), Some(Content::Shell(sh)) if sh.term.alternate_screen()),
            )
        {
            self.send_terminal_key(data, true);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Preserve bare F1 in running shells and full-screen terminal applications.
        if k == "f1"
            && !m.alt
            && !m.platform
            && !m.shift
            && (m.control || self.welcome.is_some() || self.tabs.is_empty())
            && self.prompt.is_none()
            && self.picker.is_none()
            && self.interaction.marked.is_empty()
        {
            if !event.is_held {
                self.show_hub(hub::Page::Guide, String::new(), cx);
            }
            cx.stop_propagation();
            return;
        }
        if matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::DevTools))
            && self.settings_navigation(event, cx)
        {
            return;
        }
        if (route.allows_commands()
            || (route == Route::Settings && self.appearance.recording.is_none()))
            && m.control
            && m.alt
            && !m.shift
            && !m.platform
            && k == "m"
            && self.interaction.marked.is_empty()
        {
            if !event.is_held {
                self.toggle_mute(cx);
            }
            cx.stop_propagation();
            return;
        }
        if route == Route::Settings {
            self.settings_key(event, cx);
            return;
        }
        let is_fn = matches!(
            k,
            "f1" | "f2"
                | "f3"
                | "f4"
                | "f5"
                | "f6"
                | "f7"
                | "f8"
                | "f9"
                | "f10"
                | "f11"
                | "f12"
        );
        if route.allows_commands()
            && (m.control || is_fn)
            && !m.platform
            && self.interaction.marked.is_empty()
        {
            if m.control {
                // Dedicated global folder collapse-all (`Ctrl+Shift+Alt+E`) works from
                // any tab (editor, terminal, or graph); `Ctrl+Shift+Alt+[` also collapses
                // folders outside the editor where `FoldAll` does not apply.
                let collapse_folders = m.shift
                    && m.alt
                    && (k.eq_ignore_ascii_case("e")
                        || (!editor && matches!(k, "[" | "{" | "bracketleft")));
                if collapse_folders && !event.is_held {
                    if self.panels.section == Section::Remote || self.desk_index().is_some() {
                        if self.panels.section == Section::Project
                            && self.project.show_tree
                            && self.project.has_tree
                        {
                            self.collapse_all_local(cx);
                        } else {
                            self.collapse_all(cx);
                        }
                        cx.stop_propagation();
                        return;
                    } else if self.project.show_tree && self.project.has_tree {
                        self.collapse_all_local(cx);
                        cx.stop_propagation();
                        return;
                    }
                }
            }
            use crate::bindings::{CommandId, Resolution};
            match self
                .keys
                .resolve_chord(k, m.control, m.shift, m.alt, self.key_context())
            {
                Resolution::Command(
                    id @ (CommandId::NextDiagnostic | CommandId::PrevDiagnostic),
                ) => {
                    if route == Route::Workspace
                        && self.step_diagnostic(id == CommandId::PrevDiagnostic, cx)
                    {
                        cx.notify();
                        cx.stop_propagation();
                        return;
                    }
                }
                Resolution::Command(id) => {
                    if !event.is_held || id.repeatable() {
                        self.execute_command(id, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                Resolution::Suppress => {
                    cx.stop_propagation();
                    return;
                }
                Resolution::Pass => {}
            }
        }
        if route.allows_commands() && !m.platform && self.interaction.marked.is_empty() {
            if !m.alt
                && m.control
                && m.shift
                && (k == "g" || (k == "i" && self.tool_desk_index().is_some()))
            {
                if !event.is_held {
                    self.act(
                        if k == "g" {
                            Action::GitGraph
                        } else {
                            Action::DevTools
                        },
                        cx,
                    );
                }
                cx.stop_propagation();
                return;
            }
            if self.git_key(k, m, event.is_held, cx) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.prompt.is_none()
            && self.picker.is_none()
            && self.welcome.is_none()
            && !m.platform
            && self.interaction.marked.is_empty()
            && m.control
            && m.shift
            && !m.alt
            && k == "n"
        {
            if !event.is_held {
                self.toggle_line_numbers(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.prompt.is_none()
            && self.picker.is_none()
            && !m.platform
            && self.interaction.marked.is_empty()
        {
            if m.control && m.shift && !m.alt && k == "k" {
                if !event.is_held {
                    self.show_commands(cx);
                }
                cx.stop_propagation();
                return;
            }
            if route == Route::Workspace
                && !m.control
                && !m.shift
                && !m.alt
                && self.recall_key(k, cx)
            {
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        if route.allows_commands()
            && m.control
            && !m.platform
            && !m.alt
            && !m.shift
            && k == "k"
            && self.interaction.marked.is_empty()
        {
            if !event.is_held {
                self.open_menu(hub::Menu::Bar(5), point(px(48.), px(36.)), cx);
            }
            cx.stop_propagation();
            return;
        }
        if m.alt && k == "f4" {
            return;
        }
        if route.allows_commands() && k == "f5" && m.shift && self.debugger.active() {
            self.end_debug();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if route == Route::Picker {
            let navigation = matches!(k, "up" | "down" | "pageup" | "pagedown" | "home" | "end");
            if !m.control
                && !m.platform
                && !m.alt
                && (!m.shift || k == "tab")
                && (!event.is_held || navigation)
                && self.interaction.marked.is_empty()
            {
                self.picker_key(if m.shift { "backtab" } else { k }, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.interaction.marked.is_empty() && self.quick_key(k, m.shift, cx) {
            cx.stop_propagation();
            return;
        }
        if route == Route::TerminalSearch && self.interaction.marked.is_empty() && !m.platform {
            let handled = match (k, m.control, m.alt, m.shift) {
                ("left", ctrl, false, false) => self.interaction.term_search.move_left(ctrl),
                ("right", ctrl, false, false) => self.interaction.term_search.move_right(ctrl),
                ("home", false, false, false) => self.interaction.term_search.move_home(),
                ("end", false, false, false) => self.interaction.term_search.move_end(),
                ("a", true, false, false) => self.interaction.term_search.select_all(),
                ("c", true, false, false) => {
                    if !self.interaction.term_search.query.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.interaction.term_search.query.clone(),
                        ));
                    }
                    true
                }
                ("x", true, false, false) => {
                    if !self.interaction.term_search.query.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.interaction.term_search.query.clone(),
                        ));
                        self.interaction.term_search.clear();
                        self.refresh_term_search(false);
                    }
                    true
                }
                ("v", true, false, _) => {
                    self.paste(cx);
                    true
                }
                ("escape", false, false, false) => {
                    self.close_term_search();
                    true
                }
                ("up", false, false, false) | ("down", false, false, false) => {
                    self.step_term_search(k == "up");
                    true
                }
                ("enter", false, false, rev) | ("f3", false, false, rev) => {
                    self.step_term_search(rev);
                    true
                }
                ("backspace", ctrl, false, false) => {
                    if self.interaction.term_search.backspace(ctrl) {
                        self.refresh_term_search(true);
                    }
                    true
                }
                ("delete", ctrl, false, false) => {
                    if self.interaction.term_search.delete_forward(ctrl) {
                        self.refresh_term_search(true);
                    }
                    true
                }
                ("u", true, false, false) => {
                    if self.interaction.term_search.clear() {
                        self.refresh_term_search(false);
                    }
                    true
                }
                ("c", false, true, false) => {
                    if !event.is_held {
                        self.interaction.term_search.case_sensitive =
                            !self.interaction.term_search.case_sensitive;
                        self.refresh_term_search(true);
                    }
                    true
                }
                ("f", true, true, false) => {
                    self.open_term_search(cx);
                    true
                }
                _ => false,
            };
            if handled || m.control || m.alt || special(k).is_some() {
                if handled {
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
        }
        if route == Route::Workspace && bare_escape && self.interaction.marked.is_empty() {
            if self.interaction.crumb_menu {
                if !event.is_held {
                    self.interaction.crumb_menu = false;
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
            if self.paste_lines_active() {
                if !event.is_held {
                    self.cancel_paste_lines();
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
        }
        // The break card must never steal typing: only Esc (dismiss) and
        // Alt+Enter / Alt+Space (choose) are routed to it; Space and Enter
        // keep reaching the shell or editor.
        if route == Route::Workspace
            && self.audio.break_decision.is_some()
            && self.interaction.marked.is_empty()
            && ((!m.modified() && k == "escape")
                || (m.alt && !m.control && !m.shift && matches!(k, "enter" | "space")))
        {
            if !event.is_held {
                match k {
                    "escape" => {
                        self.audio.break_decision = None;
                    }
                    "enter" => self.choose_focus_break(true, cx),
                    "space" => self.choose_focus_break(false, cx),
                    _ => {}
                }
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if route == Route::Workspace
            && bare_escape
            && self.interaction.marked.is_empty()
            && self.interaction.jump_hint.is_some()
            && self.jobs.operation.is_none()
        {
            if !event.is_held {
                self.interaction.jump_hint = None;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.prompt.is_none() && self.welcome.is_none() {
            if !m.platform && self.interaction.marked.is_empty() {
                let consumed = match (k, m.control, m.alt, m.shift) {
                    ("f", true, true, false) if !editor => {
                        if !event.is_held {
                            self.open_term_search(cx);
                        }
                        true
                    }
                    ("o", true, false, true) | ("t", true, false, false)
                        if editor && self.tabs[self.active].remote_file().is_some() =>
                    {
                        if !event.is_held {
                            self.dismiss();
                            self.ask_index(
                                if k == "o" {
                                    language::index::Op::Outline
                                } else {
                                    language::index::Op::Fuzzy
                                },
                                cx,
                            );
                        }
                        true
                    }
                    ("p", true, false, false) => {
                        self.quick_files(cx);
                        true
                    }
                    ("z", false, true, false) => {
                        if !event.is_held {
                            self.toggle_zen(cx);
                        }
                        true
                    }
                    ("o", false, true, false) if editor => {
                        if !event.is_held {
                            self.switch_alternate_file(cx);
                        }
                        true
                    }
                    ("s", true, true, false) => {
                        if !event.is_held {
                            self.toggle_broadcast(cx);
                        }
                        true
                    }
                    ("up" | "down", true, true, false) if !editor => {
                        if let Some(Tab {
                            content: Content::Shell(sh),
                            ..
                        }) = self.tabs.get_mut(self.active)
                        {
                            let up = k == "up";
                            if sh.term.scroll_to_prompt(up) {
                                self.interaction.selection = None;
                                self.status = if up {
                                    "已跳到上一条命令".into()
                                } else {
                                    "已跳到下一条命令".into()
                                };
                            } else {
                                self.status = if up {
                                    "已到最早命令".into()
                                } else {
                                    "已在最新输出".into()
                                };
                            }
                        }
                        true
                    }
                    ("left" | "right", true, true, false) if self.split.is_some() => {
                        self.next_tile(k == "left");
                        true
                    }
                    ("enter", true, true, false) if self.split.is_some() => {
                        self.toggle_max();
                        true
                    }
                    ("r", true, false, false) => self.open_history(event.is_held, cx),
                    ("r", true, false, true) if editor => {
                        if !event.is_held {
                            self.request_reload(cx);
                        }
                        true
                    }
                    ("f3" | "f4", false, false, reverse) if self.paged() => {
                        self.log_key(k, reverse, cx);
                        true
                    }
                    ("l", true, true, false) if self.can_session_log() => {
                        self.open_serial_log();
                        true
                    }
                    ("left" | "right", false, true, false)
                        if editor || self.can_navigate(k == "right") =>
                    {
                        self.travel_and_reveal(k == "right", cx);
                        self.dismiss_hover_if_unpinned();
                        true
                    }
                    ("d", true, false, false) if editor => {
                        if let Content::Code(ed) = &mut self.tabs[self.active].content {
                            let count = ed.doc.select_next_occurrence();
                            ed.reveal(self.grid, &self.prefs);
                            self.status = if count == 0 {
                                "光标处没有可选符号".into()
                            } else {
                                format!("已选 {count} 处 · Esc 取消")
                            };
                        }
                        self.dismiss_hover_if_unpinned();
                        true
                    }
                    ("[" | "]", true, true, false) if self.split.is_some() => {
                        self.adjust_tiles(if k == "[" { -5 } else { 5 });
                        true
                    }
                    _ => false,
                };
                if consumed {
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
            }
            if self.tabs.is_empty()
                && self.jobs.operation.is_none()
                && !m.control
                && !m.alt
                && !m.platform
                && self.home_key(k, m.shift, cx)
            {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Switch(_)))
            && self.interaction.marked.is_empty()
            && matches!(k, "up" | "down" | "tab")
        {
            self.move_switcher(if k == "up" || (k == "tab" && m.shift) {
                -1
            } else {
                1
            });
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.prompt.is_none() && self.jobs.operation.is_some() && k == "escape" {
            self.interaction.jump_hint = None;
            self.dismiss();
            self.status.clear();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if matches!(
            self.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Publish(_))
        ) {
            match k {
                "r" if m.control => self.review_action(review::Choice::Verify, cx),
                "enter" if !event.is_held && m.control => {
                    self.review_action(review::Choice::Replace, cx)
                }
                "enter" if !event.is_held => self.review_action(review::Choice::Publish, cx),
                "escape" => self.review_action(review::Choice::Cancel, cx),
                _ => (),
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.prompt.is_none()
            && editor
            && m.control
            && !m.shift
            && (k == "f12" || (k == "space" && m.alt))
            && self.tabs[self.active].remote_file().is_some()
        {
            self.dismiss();
            self.ask_intel(k == "f12", cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if m.control && !m.alt && k == "v" && (m.shift || editor || self.prompt.is_some()) {
            self.paste(cx);
            if editor && self.prompt.is_none() {
                self.dismiss_hover_if_unpinned();
            }
        } else if self.prompt.is_some() {
            match k {
                "enter" | "backspace" if !self.interaction.marked.is_empty() => return,
                "enter"
                    if self.prompt.as_ref().is_some_and(|p| {
                        p.tool_confirmation() || matches!(p.mode, Mode::DevTools)
                    }) => {}
                "enter"
                    if m.shift
                        && !m.control
                        && !m.alt
                        && !m.platform
                        && self
                            .prompt
                            .as_ref()
                            .is_some_and(|p| matches!(p.mode, Mode::Paste(_))) =>
                {
                    let can_paste_lines = !event.is_held
                        && self.prompt.as_ref().is_some_and(|prompt| {
                            board::split_commands(&prompt.value).len() >= 2
                                && !prompt
                                    .value
                                    .chars()
                                    .any(forge_terminal::forbidden_paste_char)
                        });
                    if can_paste_lines
                        && let Some(prompt) = self.prompt.take()
                        && let Mode::Paste(paste) = prompt.mode
                    {
                        self.confirm_paste_lines(paste, &prompt.value, cx);
                    }
                }
                "enter"
                    if self.prompt.as_ref().is_some_and(Prompt::raw_paste)
                        && (!m.control
                            || m.platform
                            || m.alt
                            || m.shift
                            || !self.interaction.marked.is_empty()) => {}
                "enter"
                    if matches!(
                        self.prompt.as_ref().map(|p| &p.mode),
                        Some(
                            Mode::DropUpload(_)
                                | Mode::ConfirmFtProject(_)
                                | Mode::ReloadLocal(_)
                                | Mode::Discard(_)
                                | Mode::DeleteProfile
                        )
                    ) && (!m.control
                        || m.platform
                        || m.shift != self.prompt.as_ref().is_some_and(Prompt::mount_consent)
                        || m.alt
                        || event.is_held
                        || !self.interaction.marked.is_empty()) => {}
                "enter"
                    if event.is_held
                        && matches!(
                            self.prompt.as_ref().map(|p| &p.mode),
                            Some(
                                Mode::Paste(_)
                                    | Mode::Index(_)
                                    | Mode::NewRemoteEntry { .. }
                                    | Mode::NewLocalEntry { .. }
                            )
                        ) => {}
                "escape" | "enter" => return self.prompt_key(k, cx),
                "u" if m.control
                    && !m.alt
                    && !m.platform
                    && self.interaction.marked.is_empty()
                    && self.prompt.as_ref().is_some_and(Prompt::editable) =>
                {
                    if let Some(p) = &mut self.prompt {
                        let is_new = p.is_new_entry();
                        p.edit_value().clear();
                        if is_new {
                            self.status.clear();
                        }
                    }
                }
                "backspace" => {
                    if let Some(p) = &mut self.prompt
                        && p.editable()
                    {
                        let is_new = p.is_new_entry();
                        p.edit_value().pop();
                        if is_new {
                            self.status.clear();
                        }
                    }
                }
                _ => return,
            }
        } else if bare_escape
            && self.welcome.is_none()
            && self.interaction.marked.is_empty()
            && self.interaction.hover.card.is_some()
        {
            // A pinned card advertises "Esc 关闭": Esc always closes it first.
            if !event.is_held {
                if let Some(card) = self.interaction.hover.card.as_mut() {
                    card.pinned = false;
                }
                self.dismiss_hover_if_unpinned();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        } else if editor && bare_escape && self.welcome.is_none() && self.escape_to_ssh() {
            // Consume this event before dispatch can send it to the newly
            // focused shell. A following physical Escape still reaches Vim.
            cx.notify();
            cx.stop_propagation();
            return;
        } else if editor && k == "f5" {
            self.act(
                if m.shift {
                    Action::EndDebug
                } else {
                    Action::Debug
                },
                cx,
            );
        } else if editor && k == "f9" {
            self.act(
                if m.shift {
                    Action::ClearBreakpoints
                } else {
                    Action::Breakpoint
                },
                cx,
            );
        } else if editor && k == "f10" {
            self.act(Action::Step, cx);
        } else if editor
            && self.tabs[self.active].remote_file().is_some()
            && ((k == "f2" && !m.modified())
                || (k == "f12" && m.alt && m.number_of_modifiers() == 1))
        {
            self.ask_index(
                if k == "f2" {
                    language::index::Op::Rename
                } else {
                    language::index::Op::Preview
                },
                cx,
            );
        } else if editor && k == "f12" {
            self.act(
                if m.shift {
                    Action::References
                } else {
                    Action::Definition
                },
                cx,
            );
        } else if let Some(nav) = crate::bindings::Navigation::resolve(k, m) {
            use crate::bindings::Navigation;
            match nav {
                Navigation::Previous if !self.tabs.is_empty() => {
                    self.cycle_tab(true);
                    self.reveal_active_file_if_enabled(cx);
                }
                Navigation::Number(index) if index < self.tabs.len() => {
                    self.act(Action::Select(index), cx)
                }
                _ => {}
            }
        } else if !editor
            && route == Route::Workspace
            && let Some(data) = tty_control(k, m)
            && matches!(
                self.tabs.get(self.active).map(|t| &t.content),
                Some(Content::Shell(_))
            )
        {
            self.send_terminal_key(data, true);
        } else if m.control && (m.shift || editor || matches!(k, "o" | "tab")) {
            match k {
                "home" | "end" if editor && m.shift => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        let limit = if k == "home" { 0 } else { usize::MAX };
                        e.doc.extend_cursor(limit, limit);
                        e.reveal(self.grid, &self.prefs);
                    }
                    self.dismiss_hover_if_unpinned();
                }
                "pageup" | "pagedown" | "home" | "end" if editor => {
                    self.move_page(k, cx);
                    self.dismiss_hover_if_unpinned();
                }
                "t" if !m.shift && !m.alt => self.act(self.new_terminal(), cx),
                "w" if !m.shift && !m.alt => self.act(Action::Close, cx),
                "space" if editor => self.act(Action::Complete, cx),
                "f" if editor && !m.shift && !m.alt => self.act(Action::Find, cx),
                "c" if !m.alt => self.copy(cx),
                "x" if editor && !m.shift && !m.alt => {
                    self.copy_code(true, cx);
                    self.dismiss_hover_if_unpinned();
                }
                "a" if editor && !m.shift && !m.alt => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        e.doc.select_all();
                        e.reveal(self.grid, &self.prefs);
                    }
                    self.dismiss_hover_if_unpinned();
                }
                "left" | "right" if editor && !m.alt => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        e.doc.move_word(k == "right", m.shift);
                        e.reveal(self.grid, &self.prefs);
                    }
                    self.dismiss_hover_if_unpinned();
                }
                "backspace" if editor && !m.shift && !m.alt => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        e.doc.delete_word_backward();
                        e.reveal(self.grid, &self.prefs);
                    }
                    self.dismiss_hover_if_unpinned();
                }
                "z" | "y" if editor => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        if k == "y" || m.shift {
                            e.doc.redo()
                        } else {
                            e.doc.undo()
                        }
                        e.reveal(self.grid, &self.prefs);
                    }
                    self.dismiss_hover_if_unpinned();
                }
                _ => return,
            }
        } else if let Some(t) = self.tabs.get_mut(self.active) {
            match &mut t.content {
                Content::Graph(_) => return,
                Content::Shell(s) => {
                    let ctrl;
                    let data = if m.control && k == "right" {
                        b"\x1b[1;5C".as_slice()
                    } else if m.control && k == "left" {
                        b"\x1b[1;5D".as_slice()
                    } else if m.control && k == "backspace" {
                        b"\x17".as_slice()
                    } else if m.alt && k == "right" {
                        b"\x1bf".as_slice()
                    } else if m.alt && k == "left" {
                        b"\x1bb".as_slice()
                    } else if m.control && k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() {
                        ctrl = [k.as_bytes()[0] & 31];
                        &ctrl[..]
                    } else if let Some(bytes) = special(k) {
                        bytes
                    } else {
                        return;
                    };
                    if k == "enter" && !m.control && !m.alt {
                        s.capture_line();
                    }
                    // Enter and command shortcuts follow the configured serial
                    // line ending. Other control keys remain literal bytes.
                    self.send_terminal_key(data, k != "enter");
                }
                Content::Code(e) => {
                    let ty = e.typography(self.prefs.ty);
                    let top = (e.top, e.wrap_start);
                    if !e.folding.state.is_empty()
                        && matches!(k, "up" | "down" | "pageup" | "pagedown")
                    {
                        let page = usize::from(self.grid.1).max(1);
                        let steps = if matches!(k, "pageup" | "pagedown") {
                            page
                        } else {
                            1
                        };
                        let down = matches!(k, "down" | "pagedown");
                        let start_row = e.doc.cursor().0;
                        let line_count = e.doc.line_count();
                        let mut target = start_row;
                        for _ in 0..steps {
                            let next = if down {
                                e.folding.state.next_visible(target, line_count)
                            } else {
                                e.folding.state.prev_visible(target)
                            };
                            let Some(row) = next else { break };
                            target = row;
                        }
                        let delta = target as i32 - start_row as i32;
                        if delta != 0 {
                            if m.shift {
                                e.doc.extend_by(0, delta);
                            } else {
                                e.doc.move_by(0, delta);
                            }
                        }
                    } else if !e.folding.state.is_empty() && k == "right" && {
                        let (r, c) = e.doc.cursor();
                        c >= e.doc.width(r) && e.folding.state.is_collapsed(r)
                    } {
                        let (r, _) = e.doc.cursor();
                        if let Some(next_row) = e.folding.state.next_visible(r, e.doc.line_count())
                        {
                            if m.shift {
                                e.doc.extend_cursor(next_row, 0);
                            } else {
                                e.doc.set_cursor(next_row, 0);
                            }
                        }
                    } else if !e.folding.state.is_empty() && k == "left" && {
                        let (r, c) = e.doc.cursor();
                        c == 0 && r > 0 && e.folding.state.is_hidden(r - 1)
                    } {
                        let (r, _) = e.doc.cursor();
                        let prev_row = e.folding.state.snap_backward(r - 1);
                        let end_col = e.doc.width(prev_row);
                        if m.shift {
                            e.doc.extend_cursor(prev_row, end_col);
                        } else {
                            e.doc.set_cursor(prev_row, end_col);
                        }
                    } else if !edit_key(
                        &mut e.doc,
                        k,
                        m.shift,
                        self.grid.1.into(),
                        ty.tab_width,
                        ty.spaces,
                    ) {
                        return;
                    }
                    e.reveal(self.grid, &self.prefs);
                    if (e.top, e.wrap_start) != top {
                        self.show_grid_bars(self.active, cx);
                    }
                    self.dismiss_hover_if_unpinned();
                }
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{tty_control, tty_override};
    use gpui::{Keystroke, Modifiers};
    #[test]
    fn vim_keeps_jump_completion_digraph_and_function_keys() {
        for (key, data) in [
            ("ctrl-o", b"\x0f".as_slice()),
            ("ctrl-p", b"\x10"),
            ("ctrl-k", b"\x0b"),
            ("f8", b"\x1b[19~"),
            ("shift-f8", b"\x1b[19;2~"),
        ] {
            let k = Keystroke::parse(key).unwrap();
            assert_eq!(tty_override(&k.key, k.modifiers, || true), Some(data));
            assert_eq!(tty_override(&k.key, k.modifiers, || false), None);
        }
    }
    #[test]
    fn ordinary_keys_and_app_chords_do_not_lock_the_screen() {
        for key in [
            "a",
            "i",
            "escape",
            "tab",
            "f6",
            "ctrl-c",
            "ctrl-r",
            "ctrl-shift-k",
            "ctrl-f6",
            "ctrl-shift-f6",
            "ctrl-tab",
            "ctrl-1",
            "ctrl-alt-p",
        ] {
            let k = Keystroke::parse(key).unwrap();
            assert_eq!(tty_override(&k.key, k.modifiers, || panic!("{key}")), None);
        }
    }
    #[test]
    fn vim_control_bytes_and_backtab() {
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        for (key, byte) in [
            ("space", 0),
            ("@", 0),
            ("[", 27),
            ("\\", 28),
            ("]", 29),
            ("^", 30),
            ("_", 31),
            ("/", 31),
        ] {
            assert_eq!(tty_control(key, ctrl), Some(&[byte][..]));
        }
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(tty_control("tab", shift), Some(&b"\x1b[Z"[..]));
        assert_eq!(tty_control("tab", Modifiers::default()), None);
    }
}
