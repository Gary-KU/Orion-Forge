use super::*;
use forge_terminal::ScrollState;
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

mod editor;
mod symbol;
mod workspace_ops;
pub(crate) use editor::{EditDrag, edit_width, gutter};
use editor::{Unit, edit_key};
pub(crate) use symbol::{Mark as SymbolMark, Symbols};

pub(crate) fn cell_width(c: char) -> usize {
    // Terminal frames already contain cells. Document tabs need the current
    // visual column and are expanded only by the editor's layout code.
    c.width().unwrap_or(0)
}
pub(crate) fn columns(line: &str, n: usize) -> usize {
    let prefix = &line.as_bytes()[..n.min(line.len())];
    if prefix.iter().all(|b| (b' '..=b'~').contains(b)) {
        return prefix.len();
    }
    line.chars().take(n).map(cell_width).sum()
}
fn special(key: &str) -> Option<&'static [u8]> {
    Some(match key {
        "enter" => b"\r",
        "tab" => b"\t",
        "escape" => b"\x1b",
        "backspace" => b"\x7f",
        "delete" => b"\x1b[3~",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[H",
        "end" => b"\x1b[F",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "insert" => b"\x1b[2~",
        "f1" => b"\x1bOP",
        "f2" => b"\x1bOQ",
        "f3" => b"\x1bOR",
        "f4" => b"\x1bOS",
        "f5" => b"\x1b[15~",
        "f6" => b"\x1b[17~",
        "f7" => b"\x1b[18~",
        "f8" => b"\x1b[19~",
        "f9" => b"\x1b[20~",
        "f10" => b"\x1b[21~",
        "f11" => b"\x1b[23~",
        "f12" => b"\x1b[24~",
        _ => return None,
    })
}
impl Prompt {
    pub(super) fn field_error(&self) -> Option<&str> {
        match &self.mode {
            Mode::Hex { error, .. } => error.as_deref(),
            Mode::Connect(form) => form.error.as_deref(),
            _ => self.ssh_error(),
        }
    }

    pub(super) fn ssh_error(&self) -> Option<&str> {
        match &self.mode {
            Mode::Connect(form) if form.kind == session_dialog::Kind::Ssh => form.error.as_deref(),
            _ => None,
        }
    }

    fn edit_value(&mut self) -> &mut String {
        match &mut self.mode {
            Mode::Hex { error, .. } => *error = None,
            Mode::Connect(form) => form.error = None,
            Mode::Quick(files) => files.reset(),
            Mode::Switch(index) => *index = 0,
            _ => {}
        }
        &mut self.value
    }

    pub(super) fn mount_consent(&self) -> bool {
        matches!(&self.mode, Mode::DropUpload(offer) if offer.authorizing())
    }

    pub(super) fn approval(&self) -> Option<Approval> {
        match &self.mode {
            Mode::GitLink(req) => Some(req.approval.clone()),
            Mode::Index(req) => Some(req.approval.clone()),
            Mode::ConfirmFtProject(req) => req.approval(),
            _ => None,
        }
    }
    pub(super) fn tool_confirmation(&self) -> bool {
        matches!(&self.mode, Mode::GitLink(_))
            || matches!(&self.mode,Mode::Index(req) if req.requires_click())
    }
    pub(super) fn editable(&self) -> bool {
        if let Mode::Connect(form) = &self.mode {
            return form.editable();
        }
        if let Mode::Index(req) = &self.mode {
            return req.editable();
        }
        if self.mount_consent() {
            return false;
        }
        matches!(
            self.mode,
            Mode::Hub
                | Mode::Keys
                | Mode::Quick(_)
                | Mode::SerialLog(_)
                | Mode::Switch(_)
                | Mode::Replace(_)
                | Mode::AddSftp
                | Mode::FilterProfiles
                | Mode::RemoteDirectory { .. }
                | Mode::DropUpload(_)
                | Mode::Browse
                | Mode::AgentSearch(_)
                | Mode::Mkdir(_)
                | Mode::Sftp
                | Mode::GitFilter(_)
                | Mode::Search
                | Mode::Hex { .. }
        )
    }
}

impl Workspace {
    // Buttons and keyboard share the same cancellation path. The file browser
    // must be restored when an operation opened from it is cancelled.
    pub(super) fn prompt_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if key == "escape"
            && (self.dev_tools_open()
                || self.appearance_open()
                || matches!(&self.prompt, Some(Prompt { mode: Mode::Index(req), .. }) if req.installs_agent()))
        {
            self.release_agent_offer();
        }
        self.marked.clear();
        match key {
            "escape" if matches!(self.prompt.as_ref().map(|p|&p.mode),Some(Mode::Index(req)) if req.tools()) =>
            {
                self.ask(Mode::DevTools);
            }
            "escape" if matches!(self.prompt.as_ref().map(|p|&p.mode),Some(Mode::Index(req)) if req.settings()) =>
            {
                self.ask(Mode::Appearance);
            }
            "escape"
                if matches!(
                    self.prompt.as_ref().map(|p| &p.mode),
                    Some(Mode::ReloadLocal(_))
                ) =>
            {
                self.prompt = None;
                self.status = "已取消重新加载，当前修改已保留".into();
            }
            "escape" => match self.prompt.take().map(|p| p.mode) {
                Some(Mode::Upload(_, _, picker) | Mode::Mkdir(picker)) => {
                    self.picker = Some(*picker)
                }
                Some(Mode::AgentSearch(origin)) => self.picker = origin.cancel(),
                _ => {}
            },
            "enter" => self.submit(cx),
            _ => return,
        }
        cx.notify();
        cx.stop_propagation();
    }

    pub fn insert(&mut self, text: &str) {
        self.insert_text(text, false);
    }
    fn insert_text(&mut self, text: &str, typing: bool) {
        if self.weather.preview_sky().is_some() {
            return;
        }
        if self.session_insert(text) {
            return;
        }
        if self.appearance_open() && self.appearance.search_focused {
            self.append_settings_search(text);
            return;
        }
        if self.drawer_focused() {
            self.drawer_insert(text);
            return;
        }
        if self.hub_open() {
            self.hub_insert(text);
            return;
        }
        if self.picker.is_some() || self.appearance.recording.is_some() {
            return;
        }
        if let Some(p) = &mut self.prompt {
            if p.editable()
                && !text.contains(char::is_control)
                && p.value.len() + text.len() <= 1024
            {
                p.edit_value().push_str(text);
            }
            return;
        }
        if self.term_search.open
            && matches!(
                self.tabs.get(self.active).map(|t| &t.content),
                Some(Content::Shell(_))
            )
            && !text.contains(char::is_control)
            && self.term_search.query.len() + text.len() <= 256
        {
            self.term_search.query.push_str(text);
            self.refresh_term_search(true);
            return;
        }
        self.selection = None;
        self.edit_drag = None;
        match self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            Some(Content::Shell(_)) => {
                if !self.send_to_shells(text.as_bytes(), false) {
                    self.status = "终端忙或已退出，输入未发送".into()
                }
            }
            Some(Content::Code(e)) => {
                if text.contains('\0') {
                    self.status = "文本不能包含空字节".into();
                    return;
                }
                e.doc.set_default_crlf(self.prefs.crlf);
                let result = if typing {
                    e.doc.type_text(text)
                } else {
                    e.doc.insert_checked(text)
                };
                if let Err(error) = result {
                    self.status = error;
                    return;
                }
                e.reveal(self.grid, &self.prefs);
            }
            _ => {}
        }
    }
    pub(crate) fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.paste_text(text);
        }
    }
    pub(crate) fn paste_text(&mut self, text: String) {
        if self.weather.preview_sky().is_some() {
            return;
        }
        // A rejected paste must disarm the old endpoint even above the
        // generic terminal limit. Session fields enforce their own byte cap.
        if self.session_insert(&text) {
            return;
        }
        if text.len() > 1024 * 1024 {
            self.status = "粘贴上限为 1 MiB".into();
        } else if self.drawer_focused() {
            self.drawer_insert(&text);
        } else if self.prompt.is_none()
            && self.picker.is_none()
            && self.appearance.recording.is_none()
            && let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content)
        {
            let paste = board::Paste {
                id: Rc::downgrade(&sh.id),
                generation: sh.term.serial_generation(),
                bracketed: sh.term.bracketed_paste(),
            };
            if board::needs_preview(&text) {
                self.prompt = Some(Prompt {
                    mode: Mode::Paste(paste),
                    value: text,
                });
            } else {
                self.confirm_paste(paste, &text);
            }
        } else {
            self.insert(&text);
        }
    }
    pub(crate) fn context_grid(
        &mut self,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() || self.picker.is_some() || self.tabs.is_empty() {
            return;
        }
        w.focus(&self.focus);
        if self.in_minimap(e.position) {
            self.open_menu(hub::Menu::Minimap, e.position, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(&self.tabs[self.active].content, Content::Shell(_)) && self.prefs.right_paste {
            self.paste(cx);
        } else {
            let (row, x) = self.coordinates(e.position);
            let mut selected_hit = None;
            if let Content::Code(ed) = &mut self.tabs[self.active].content {
                let pos = ed.hit(row, x, &self.prefs, self.grid, true);
                if ed.doc.selection().is_some_and(|(a, b)| a <= pos && pos < b) {
                    selected_hit = Some(pos);
                } else {
                    ed.doc.set_cursor(pos.0, pos.1);
                }
                self.edit_drag = None;
            }
            self.open_menu(hub::Menu::Surface(selected_hit), e.position, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(Tab {
            content: Content::Shell(s),
            ..
        }) = self.tabs.get(self.active)
        {
            let text = if let Some((a, b)) = self.selection.filter(|(a, b)| a != b) {
                s.frame.selected_text(a, b)
            } else {
                let mut text = s.frame.selected_text((0, 0), (s.frame.lines.len(), 0));
                text.truncate(text.trim_end_matches(['\r', '\n']).len());
                text
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.status = "已复制终端文本".into();
        } else {
            self.copy_code(false, cx);
        }
    }
    pub fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.weather.preview_sky().is_some() {
            window.prevent_default();
            cx.stop_propagation();
            if event.keystroke.key == "escape" {
                self.weather.cancel_preview();
                cx.notify();
            }
            return;
        }
        self.edit_drag = None;
        if self.session_key(event, cx) {
            return;
        }
        if self.drawer_focused() {
            self.drawer_key(event, cx);
            return;
        }
        let mut k = event.keystroke.key.as_str();
        let mut m = event.keystroke.modifiers;
        let editor = matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Code(_))
        );
        let bare_escape = k == "escape" && !m.modified();
        if k == "enter" && self.repeated_history_enter(event.is_held) {
            cx.stop_propagation();
            return;
        }
        if k == "escape" && ((editor && event.is_held) || self.returning_escape(event.is_held)) {
            cx.stop_propagation();
            return;
        }
        if bare_escape && editor && !self.marked.is_empty() {
            self.marked.clear();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.hub_open() {
            self.hub_key(event, cx);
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
            && self.marked.is_empty()
        {
            if !event.is_held {
                self.show_hub(hub::Page::Guide, String::new(), cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.appearance_open() {
            self.settings_key(event, cx);
            return;
        }
        if self.prompt.is_none()
            && self.picker.is_none()
            && self.welcome.is_none()
            && !m.platform
            && self.marked.is_empty()
            && !m.alt
        {
            if m.control
                && m.shift
                && (k == "g" || (k == "i" && self.tool_desk_index().is_some()))
                && self.keys.translate_for(k, true, false, editor) == Some((k, true, false))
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
            if self.git_key(k, m, cx) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.prompt.is_none()
            && self.picker.is_none()
            && self.welcome.is_none()
            && !m.platform
            && self.marked.is_empty()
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
        if self.prompt.is_none() && self.picker.is_none() && !m.platform && self.marked.is_empty() {
            if m.control
                && m.shift
                && !m.alt
                && k == "k"
                && self.keys.translate_for(k, true, false, editor) == Some(("k", true, false))
            {
                if !event.is_held {
                    self.show_commands(cx);
                }
                cx.stop_propagation();
                return;
            }
            if !m.control && !m.shift && !m.alt && self.recall_key(k, cx) {
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        if self.prompt.is_none() && self.picker.is_none() && m.control && !m.platform {
            let Some((key, shift, alt)) = self.keys.translate_for(k, m.shift, m.alt, editor) else {
                cx.stop_propagation();
                return;
            };
            k = key;
            m.shift = shift;
            m.alt = alt;
            if !alt && !shift && k == "k" && self.welcome.is_none() && self.marked.is_empty() {
                self.open_menu(hub::Menu::Bar(5), point(px(48.), px(36.)), cx);
                cx.stop_propagation();
                return;
            }
            if !alt && !shift && matches!(k, "=" | "-" | "0") {
                match k {
                    "=" => self.zoom_pane(self.active, 1, false),
                    "-" => self.zoom_pane(self.active, -1, false),
                    _ => self.zoom_pane(self.active, 0, true),
                }
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        if self.prompt.is_none()
            && self.picker.is_none()
            && m.control
            && !m.shift
            && !m.alt
            && (k == "," || k == "comma")
        {
            self.open_appearance(cx);
            cx.stop_propagation();
            return;
        }
        if m.alt && k == "f4" {
            return;
        }
        if k == "f5" && m.shift && self.debugger.active() {
            self.end_debug();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.picker.is_some() {
            self.picker_key(k, cx);
            cx.stop_propagation();
            return;
        }
        if self.quick_key(k, m.shift, cx) {
            cx.stop_propagation();
            return;
        }
        if self.prompt.is_none()
            && self.picker.is_none()
            && self.term_search.open
            && !editor
            && self.marked.is_empty()
            && !m.platform
        {
            let handled = match (k, m.control, m.alt, m.shift) {
                ("escape", false, false, false) => {
                    self.close_term_search();
                    true
                }
                ("enter", false, false, rev) | ("f3", false, false, rev) => {
                    self.step_term_search(rev);
                    true
                }
                ("backspace", false, false, false) => {
                    self.term_search.query.pop();
                    self.refresh_term_search(true);
                    true
                }
                ("u" | "a", true, false, false) => {
                    self.term_search.query.clear();
                    self.refresh_term_search(false);
                    true
                }
                ("f", true, true, false) => {
                    self.open_term_search(cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        if self.prompt.is_none() && self.welcome.is_none() {
            if !m.platform && self.marked.is_empty() {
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
                                self.selection = None;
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
                    ("f3" | "f4" | "f8", false, false, reverse) if self.paged() => {
                        self.log_key(k, reverse, cx);
                        true
                    }
                    ("f8", false, false, reverse) => self.diagnostic(reverse, cx),
                    ("l", true, true, false) if self.can_session_log() => {
                        self.open_serial_log();
                        true
                    }
                    ("left" | "right", false, true, false)
                        if editor || self.can_navigate(k == "right") =>
                    {
                        self.travel(k == "right");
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
            if m.control && m.shift && !m.alt && k == "p" && !self.tabs.is_empty() {
                self.act(Action::Switch, cx);
                cx.stop_propagation();
                return;
            }
            if self.tabs.is_empty()
                && self.operation.is_none()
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
        if self.prompt.is_none() && self.operation.is_some() && k == "escape" {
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
        } else if self.prompt.is_some() {
            match k {
                "enter"
                    if self.prompt.as_ref().is_some_and(|p| {
                        p.tool_confirmation() || matches!(p.mode, Mode::DevTools)
                    }) => {}
                "enter"
                    if self.prompt.as_ref().is_some_and(Prompt::raw_paste)
                        && (!m.control
                            || m.platform
                            || m.alt
                            || m.shift
                            || !self.marked.is_empty()) => {}
                "enter"
                    if matches!(
                        self.prompt.as_ref().map(|p| &p.mode),
                        Some(
                            Mode::DropUpload(_) | Mode::ConfirmFtProject(_) | Mode::ReloadLocal(_)
                        )
                    ) && (!m.control
                        || m.platform
                        || m.shift != self.prompt.as_ref().is_some_and(Prompt::mount_consent)
                        || m.alt
                        || event.is_held
                        || !self.marked.is_empty()) => {}
                "enter"
                    if event.is_held
                        && matches!(
                            self.prompt.as_ref().map(|p| &p.mode),
                            Some(Mode::Paste(_) | Mode::Index(_))
                        ) => {}
                "escape" | "enter" => return self.prompt_key(k, cx),
                "u" if m.control
                    && !m.alt
                    && self.prompt.as_ref().is_some_and(Prompt::editable) =>
                {
                    if let Some(p) = &mut self.prompt
                        && matches!(
                            p.mode,
                            Mode::RemoteDirectory { .. }
                                | Mode::DropUpload(_)
                                | Mode::FilterProfiles
                                | Mode::Index(_)
                        )
                    {
                        p.edit_value().clear();
                    }
                }
                "backspace" => {
                    if let Some(p) = &mut self.prompt
                        && p.editable()
                    {
                        p.edit_value().pop();
                    }
                }
                _ => return,
            }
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
        } else if m.control
            && !m.alt
            && !m.shift
            && !m.platform
            && let [digit @ b'1'..=b'9'] = k.as_bytes()
        {
            let index = (digit - b'1') as usize;
            if index < self.tabs.len() {
                self.act(Action::Select(index), cx);
            }
        } else if m.control && (m.shift || editor || matches!(k, "o" | "tab")) {
            match k {
                "home" | "end" if editor && m.shift => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        let limit = if k == "home" { 0 } else { usize::MAX };
                        e.doc.extend_cursor(limit, limit);
                        e.reveal(self.grid, &self.prefs);
                    }
                }
                "pageup" | "pagedown" | "home" | "end" if editor => self.move_page(k, cx),
                "b" if m.shift => self.toggle_sidebar(cx),
                "m" if m.shift => self.toggle_minimap(cx),
                "l" if m.shift => self.cycle_theme(cx),
                "e" if m.shift => self.act(Action::OpenRemote, cx),
                "j" if m.shift => self.act(Action::SwitchPeer, cx),
                "t" => self.act(self.new_terminal(), cx),
                "w" => self.act(Action::Close, cx),
                "o" => self.act(Action::Open, cx),
                "space" if editor => self.act(Action::Complete, cx),
                "s" if editor && m.shift => self.act(Action::SaveCopy, cx),
                "s" if editor => self.act(Action::Save, cx),
                "f" if m.shift => self.act(
                    if self.section == Section::Remote {
                        Action::RemoteSearch
                    } else {
                        Action::Search
                    },
                    cx,
                ),
                "f" if editor => self.act(Action::Find, cx),
                "g" if editor && !m.shift && !m.alt => self.editor_prompt(None, cx),
                "h" if editor && !m.shift && !m.alt => self.editor_prompt(Some(true), cx),
                "c" if !m.alt => self.copy(cx),
                "x" if editor && !m.shift && !m.alt => self.copy_code(true, cx),
                "a" if editor && !m.shift && !m.alt => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        e.doc.select_all();
                        e.reveal(self.grid, &self.prefs);
                    }
                }
                "/" | "slash" if editor && !m.shift && !m.alt => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        e.doc.toggle_comment_for_path(e.origin.syntax_path());
                        e.reveal(self.grid, &self.prefs);
                    }
                }
                "tab" if !self.tabs.is_empty() => self.cycle_tab(m.shift),
                "left" | "right" if editor && !m.alt => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        e.doc.move_word(k == "right", m.shift);
                        e.reveal(self.grid, &self.prefs);
                    }
                }
                "backspace" if editor && !m.shift && !m.alt => {
                    if let Content::Code(e) = &mut self.tabs[self.active].content {
                        e.doc.delete_word_backward();
                        e.reveal(self.grid, &self.prefs);
                    }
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
                    self.selection = None;
                    if k == "enter" && !m.control && !m.alt {
                        s.capture_line();
                    }
                    // Enter and command shortcuts follow the configured serial
                    // line ending. Other control keys remain literal bytes.
                    let queued = self.send_to_shells(data, k != "enter");
                    if !queued {
                        self.status = "终端忙或已退出".into();
                    }
                }
                Content::Code(e) => {
                    let ty = e.typography(self.prefs.ty);
                    let top = (e.top, e.wrap_start);
                    if !edit_key(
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
                }
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn coordinates(&self, pos: Point<Pixels>) -> (usize, f32) {
        let row =
            (f32::from(pos.y - self.origin.y) / f32::from(self.face(self.active).height)) as usize;
        let col = f32::from(pos.x - self.origin.x) / self.face(self.active).cell();
        (
            row.min(self.grid.1.saturating_sub(1) as usize),
            col.clamp(0., self.grid.0.into()),
        )
    }
    fn in_minimap(&self, pos: Point<Pixels>) -> bool {
        self.minimap_rect
            .get()
            .is_some_and(|[left, top, width, height]| {
                let x = f32::from(pos.x);
                let y = f32::from(pos.y);
                x >= left && x <= left + width && y >= top && y <= top + height
            })
    }
    fn scroll_minimap_to(&mut self, y: f32, grab_offset: f32, cx: &mut Context<Self>) -> bool {
        let Some([_, top, _, height]) = self.minimap_rect.get() else {
            return false;
        };
        if height <= 0. {
            return false;
        }
        let frac = if let Some(layout) = self.minimap_layout.get() {
            layout.scroll_frac(y - top, grab_offset)
        } else {
            (((y - top) / height).clamp(0., 1.)) as f64
        };
        let Some(Tab {
            content: Content::Code(ed),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return false;
        };
        if self.prefs.wrap {
            let wrap = wrapped::Wrap::new(self.grid, ed.typography(self.prefs.ty));
            let last = wrap.last_page(&ed.doc, self.grid.1 as usize).max(1.);
            wrap.seek(ed, frac * last);
        } else {
            let max_top = ed.doc.line_count().saturating_sub(self.grid.1 as usize);
            ed.top = (frac * max_top as f64).round() as usize;
        }
        self.selection = None;
        self.link_hover = None;
        cx.notify();
        true
    }
    pub fn click_grid(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus);
        self.edit_drag = None;
        if self.prompt.is_some() || self.picker.is_some() {
            return;
        }
        if self.in_minimap(e.position) {
            if e.click_count == 3 {
                self.toggle_minimap(cx);
                cx.stop_propagation();
                return;
            }
            let grab = self
                .minimap_rect
                .get()
                .zip(self.minimap_layout.get())
                .map_or(0., |([_, top, _, _], layout)| {
                    layout.grab_offset(f32::from(e.position.y) - top)
                });
            self.minimap_drag = true;
            self.minimap_grab = Some(grab);
            self.terminal_drag = false;
            if self.scroll_minimap_to(f32::from(e.position.y), grab, cx) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            self.minimap_drag = false;
            self.minimap_grab = None;
        }
        self.minimap_drag = false;
        self.minimap_grab = None;
        let (y, x) = self.coordinates(e.position);
        self.terminal_drag = false;
        if self.click_symbol(e, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if e.modifiers.control
            && let Some(link) = self.link_at(y, x.floor() as usize)
        {
            self.open_link(link, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(t) = self.tabs.get_mut(self.active) {
            match &mut t.content {
                Content::Graph(_) => return,
                Content::Code(ed) => {
                    self.selection = None;
                    let unit = Unit::at(
                        e.click_count,
                        x < gutter(self.prefs.ty.numbers, self.grid.0) as f32,
                    );
                    let pos = ed.hit(y, x, &self.prefs, self.grid, unit == Unit::Word);
                    self.edit_drag =
                        Some(EditDrag::start(&mut ed.doc, pos, unit, e.modifiers.shift));
                }
                Content::Shell(s) => {
                    if let Some(prefix) = s.prompt_text() {
                        s.recall.dismissed = Some(prefix);
                        s.recall.engaged = false;
                        s.recall.pick = 0;
                    }
                    if e.click_count == 2 {
                        self.terminal_drag = false;
                        self.selection = s.frame.word_bounds(y, x.floor() as usize);
                        if self.prefs.auto_copy && self.selection.is_some_and(|(a, b)| a != b) {
                            self.copy(cx);
                        }
                    } else if e.click_count >= 3 {
                        self.terminal_drag = false;
                        self.selection = s.frame.line_bounds(y);
                        if self.prefs.auto_copy && self.selection.is_some_and(|(a, b)| a != b) {
                            self.copy(cx);
                        }
                    } else {
                        let pos = (y, x.round() as usize);
                        self.terminal_drag = true;
                        self.selection = Some((pos, pos));
                    }
                }
            }
            cx.notify();
        }
    }
    pub fn drag(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.minimap_drag {
            if e.dragging() && self.prompt.is_none() && self.picker.is_none() {
                let grab = self.minimap_grab.unwrap_or(0.);
                self.scroll_minimap_to(f32::from(e.position.y), grab, cx);
            } else if !e.dragging() {
                self.minimap_drag = false;
                self.minimap_grab = None;
            }
            return;
        }
        let hovering_minimap =
            self.prompt.is_none() && self.picker.is_none() && self.in_minimap(e.position);
        if hovering_minimap != self.minimap_hover {
            self.minimap_hover = hovering_minimap;
            cx.notify();
        }
        if self.picker.is_some() || self.prompt.is_some() || !e.dragging() {
            self.edit_drag = None;
            let (row, col) = self.coordinates(e.position);
            let hover = if self.picker.is_none()
                && self.prompt.is_none()
                && e.position.x >= self.origin.x
                && e.position.y >= self.origin.y
                && matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                self.link_at(row, col.floor() as usize)
            } else {
                None
            };
            if hover != self.link_hover {
                self.link_hover = hover;
                cx.notify();
            }
            return;
        }
        let (y, x) = self.coordinates(e.position);
        if let Some(drag) = &mut self.edit_drag
            && let Some(Tab {
                content: Content::Code(ed),
                ..
            }) = self.tabs.get_mut(self.active)
        {
            let pos = ed.hit(y, x, &self.prefs, self.grid, drag.word());
            if drag.update(&mut ed.doc, pos) {
                ed.reveal(self.grid, &self.prefs);
                cx.notify();
            }
        } else if self.terminal_drag
            && let Some((a, b)) = self.selection
        {
            // Slightly generous forward rounding prevents dropping the trailing
            // letter (e.g. `n` in `operation`) when dragging right to copy.
            let col = if y > a.0 || (y == a.0 && x >= a.1 as f32) {
                (x + 0.65).floor() as usize
            } else {
                x.round() as usize
            };
            let end = (y, col);
            if end != b {
                self.selection = Some((a, end));
                cx.notify();
            }
        }
    }
    fn toggle_line_numbers(&mut self, cx: &mut Context<Self>) {
        let message = match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Code(_)) => {
                self.prefs.ty.numbers = !self.prefs.ty.numbers;
                if self.prefs.ty.numbers {
                    "已显示编辑器行号"
                } else {
                    "已隐藏编辑器行号"
                }
            }
            Some(Content::Shell(_)) => {
                self.prefs.terminal_numbers = !self.prefs.terminal_numbers;
                if self.prefs.terminal_numbers {
                    "已显示终端行号"
                } else {
                    "已隐藏终端行号"
                }
            }
            _ => return,
        };
        self.reveal_layout = true;
        self.status = message.into();
        self.persist_options_toggle(cx);
        cx.notify();
    }

    pub fn wheel(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.picker {
            let y = f32::from(e.delta.pixel_delta(px(H_SCROLL)).y);
            if y == 0. || !y.is_finite() {
                return;
            }
            let old = p.selected;
            if y > 0. {
                p.selected = p.selected.saturating_sub(1)
            } else {
                p.selected = (p.selected + 1).min(p.len().saturating_sub(1));
            }
            if old != p.selected {
                cx.notify();
            }
            return;
        }
        self.wheel_grid(self.active, self.grid, e, cx);
    }
    pub(crate) fn wheel_grid(
        &mut self,
        index: usize,
        grid: (u16, u16),
        e: &ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) {
        let d = f32::from(e.delta.pixel_delta(px(H_SCROLL)).y);
        if d == 0. || !d.is_finite() {
            return;
        }
        if self.prefs.reduce_motion {
            let lines = (d / H_SCROLL).abs().ceil() as i32 * d.signum() as i32;
            let moving = self.board.scroll.take().is_some();
            let state = self.scroll_rows(index, lines, grid);
            if !state.moved && !moving {
                if state.can_up || state.can_down {
                    self.show_grid_bars(index, cx);
                }
                return;
            }
        } else {
            if self.board.scroll.as_ref().is_none_or(|v| v.index != index) {
                // Do not even schedule the first fractional frame when the
                // requested direction is already blocked.
                let state = self.scroll_rows(index, 0, grid);
                if !can_scroll(state, d) {
                    // Expose a way back even at EOF, without starting a glide.
                    if state.can_up || state.can_down {
                        self.show_grid_bars(index, cx);
                    }
                    return;
                }
                self.board.scroll = Some(Glide::new(index));
            }
            let g = self.board.scroll.as_mut().unwrap();
            g.target =
                (g.target + d / H_SCROLL).clamp(g.applied as f32 - 120., g.applied as f32 + 120.);
        }
        self.show_grid_bars(index, cx);
        cx.notify();
    }
    pub(crate) fn scroll_rows(
        &mut self,
        index: usize,
        lines: i32,
        grid: (u16, u16),
    ) -> ScrollState {
        match self.tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Shell(s)) => {
                let state = s.term.scroll_with_edges(lines);
                if state.moved {
                    self.link_hover = None;
                    if index == self.active {
                        self.selection = None;
                    }
                }
                state
            }
            Some(Content::Code(ed)) if self.prefs.wrap => {
                let wrap = wrapped::Wrap::new(grid, ed.typography(self.prefs.ty));
                wrap.scroll_view(ed, grid.1.into(), lines)
            }
            Some(Content::Code(ed)) => {
                let before = ed.top;
                let last = ed.doc.line_count().saturating_sub(grid.1.into());
                if lines != 0 {
                    ed.top = before.saturating_add_signed(-(lines as isize)).min(last);
                }
                ScrollState {
                    moved: ed.top != before,
                    can_up: ed.top > 0,
                    can_down: ed.top < last,
                }
            }
            _ => ScrollState::default(),
        }
    }
    pub(crate) fn glide_offset(&self, index: usize) -> f32 {
        self.board
            .scroll
            .as_ref()
            .filter(|v| v.index == index)
            .map_or(0., |g| {
                ((g.position - g.applied as f32) * f32::from(self.face(index).height))
                    .clamp(-10., 10.)
            })
    }
    pub(crate) fn tick_grid(&mut self, grids: &[(usize, (u16, u16))]) -> bool {
        let Some(mut g) = self.board.scroll.take() else {
            return false;
        };
        if !self.visible().contains(&Some(g.index))
            || self.prompt.is_some()
            || self.picker.is_some()
        {
            return false;
        }
        let elapsed = g.last.elapsed().as_secs_f32();
        g.last = std::time::Instant::now();
        let (delta, again) = g.step(elapsed);
        let state = self.scroll_rows(
            g.index,
            delta,
            grids
                .iter()
                .find(|(i, _)| *i == g.index)
                .map_or(self.grid, |(_, grid)| *grid),
        );
        // The logical rows may hit either edge before the interpolated
        // target. Discard both the pending distance and its pixel remainder.
        let again = again && can_scroll(state, g.target - g.position);
        if again {
            self.board.scroll = Some(g);
        }
        again
    }
}
fn can_scroll(state: ScrollState, direction: f32) -> bool {
    (direction > 0. && state.can_up) || (direction < 0. && state.can_down)
}
pub(crate) struct Glide {
    index: usize,
    last: std::time::Instant,
    target: f32,
    position: f32,
    applied: i32,
}
impl Glide {
    fn new(index: usize) -> Self {
        Self {
            index,
            last: std::time::Instant::now(),
            target: 0.,
            position: 0.,
            applied: 0,
        }
    }
    fn step(&mut self, dt: f32) -> (i32, bool) {
        self.position +=
            (self.target - self.position) * (1. - (-dt.clamp(0.001, 0.08) * 42.).exp());
        let moving = (self.target - self.position).abs() > 0.025;
        if !moving {
            self.position = self.target;
        }
        let rows = self.position.round() as i32;
        let delta = rows - self.applied;
        self.applied = rows;
        (delta, moving)
    }
}
const H_SCROLL: f32 = 20.;
fn ime_columns(text: &str, utf16: usize) -> usize {
    let mut offset = 0;
    text.chars()
        .take_while(|ch| {
            offset += ch.len_utf16();
            offset <= utf16
        })
        .map(cell_width)
        .sum()
}
// GPUI on Windows routes committed WM_CHAR and IME results here. Preedit
// text must never be sent to a shell until the input method commits it.
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text: Vec<u16> = self.marked.encode_utf16().collect();
        let slice = text.get(r.clone())?;
        *actual = Some(r);
        String::from_utf16(slice).ok()
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.weather.preview_sky().is_some() {
            return;
        }
        self.marked.clear();
        if self.welcome.is_none() && !text.is_empty() && !text.contains(char::is_control) {
            self.insert_text(text, true);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.welcome.is_some() || self.weather.preview_sky().is_some() {
            return;
        }
        self.marked = text.into();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let mut bounds = self.ime;
        if self.prompt.is_none() && !self.drawer_focused() && !self.marked.is_empty() {
            let cell = self.face(self.active).cell();
            let extra = ime_columns(&self.marked, range.start) as f32 * cell;
            bounds.origin.x = (bounds.origin.x + px(extra))
                .min(self.origin.x + px(f32::from(self.grid.0.saturating_sub(1)) * cell));
        }
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ssh_port_errors_stay_local_to_the_field_until_edited() {
        use super::{Mode, Prompt};

        for value in [
            "dev@build:",
            "dev@build:0",
            "dev@build:65536",
            "test@127.0.0.1:99999",
            "dev@build:22x",
            "dev@[::1]:-1",
        ] {
            let error = forge_remote::ssh(value).unwrap_err();
            let mut prompt = Prompt {
                mode: Mode::Connect(Box::new(crate::session_dialog::Form::ssh_fixture(error))),
                value: value.into(),
            };
            assert!(prompt.editable());
            assert_eq!(prompt.ssh_error(), Some("端口必须是 1 到 65535 的整数"));
            assert_eq!(prompt.value, value);
            prompt.edit_value().pop();
            assert_eq!(prompt.ssh_error(), None);
        }
    }

    #[test]
    fn printable_prefix_matches_cell_width_with_control_and_mixed_text() {
        for text in ["", "abcdef  ", "A\tB\r\n", "x\u{7f}z", "a中🙂e\u{301}"] {
            for n in [0, 1, 2, 3, 5, usize::MAX] {
                let expected: usize = text.chars().take(n).map(super::cell_width).sum();
                assert_eq!(super::columns(text, n), expected, "{text:?}, {n}");
            }
        }
    }
    use super::{Frame, special};
    #[test]
    fn ime_and_scroll_follow_wide_glyphs_and_settle_without_drift() {
        assert_eq!(super::ime_columns("中🙂a", 2), 2);
        assert_eq!(super::ime_columns("中🙂a", 4), 5);
        for hz in [60., 120., 144., 240.] {
            let mut g = super::Glide::new(0);
            g.target = 7.;
            let mut sum = 0;
            for _ in 0..200 {
                let (d, again) = g.step(1. / hz);
                sum += d;
                if !again {
                    break;
                }
            }
            assert_eq!(sum, 7);
            assert_eq!(g.step(0.02), (0, false));
        }
    }
    #[test]
    fn edge_scroll_blocks_only_the_outward_direction() {
        use super::{ScrollState, can_scroll};
        let bottom = ScrollState {
            can_up: true,
            ..Default::default()
        };
        let top = ScrollState {
            can_down: true,
            ..Default::default()
        };
        for direction in [0.01, 1., 3., 120.] {
            assert!(!can_scroll(bottom, -direction));
            assert!(can_scroll(bottom, direction));
            assert!(!can_scroll(top, direction));
            assert!(can_scroll(top, -direction));
            assert!(!can_scroll(ScrollState::default(), direction));
        }
    }
    #[test]
    fn copy_backwards_across_wide_text() {
        let frame = Frame {
            lines: vec![vec![forge_terminal::Run {
                text: "A中B".into(),
                fg: 0,
                bg: 0,
            }]],
            ..Default::default()
        };
        assert_eq!(frame.selected_text((0, 3), (0, 1)), "中");
    }
    #[test]
    fn special_keys() {
        assert_eq!(special("up"), Some(&b"\x1b[A"[..]));
        assert_eq!(special("a"), None);
    }
}
