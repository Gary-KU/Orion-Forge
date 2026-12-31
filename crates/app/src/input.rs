use super::*;
use crate::focus::Route;
use forge_terminal::ScrollState;
use unicode_width::UnicodeWidthChar;

mod autoscroll;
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
const PROMPT_LIMIT: usize = 1024;

fn sanitize_prompt_input(
    text: &str,
    is_new_entry: bool,
    typing: bool,
) -> Result<&str, &'static str> {
    let text = if is_new_entry && !typing {
        text.trim_matches(['\r', '\n'])
    } else {
        text
    };
    if text.contains(char::is_control) {
        return Err("路径不能包含换行或控制字符");
    }
    Ok(text)
}

fn trim_new_entry_value(value: &mut String) {
    let trimmed = value.trim();
    if trimmed.len() != value.len() {
        *value = trimmed.to_owned();
    }
}

impl Prompt {
    fn is_new_entry(&self) -> bool {
        matches!(
            self.mode,
            Mode::NewRemoteEntry { .. } | Mode::NewLocalEntry { .. }
        )
    }

    pub(super) fn field_error(&self) -> Option<&str> {
        match &self.mode {
            Mode::Hex { error, .. } => error.as_deref(),
            Mode::Connect(form) => form.error.as_deref(),
            Mode::SerialBaud { .. } => {
                let trimmed = self.value.trim();
                if trimmed.is_empty() {
                    return None;
                }
                match trimmed.parse::<u32>() {
                    Ok(baud) if (50..=12_000_000).contains(&baud) => None,
                    _ => Some("请输入 50 – 12000000 之间的整数波特率"),
                }
            }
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
                | Mode::NewRemoteEntry { .. }
                | Mode::NewLocalEntry { .. }
                | Mode::Sftp
                | Mode::GitFilter(_)
                | Mode::Search
                | Mode::Hex { .. }
                | Mode::SerialBaud { .. }
        )
    }
}

impl Workspace {
    // Buttons and keyboard share the same cancellation path. The file browser
    // must be restored when an operation opened from it is cancelled.
    pub(super) fn prompt_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.prompt.as_ref().is_some_and(Prompt::is_new_entry)
            && !self.interaction.marked.is_empty()
        {
            match key {
                // Keep uncommitted IME text intact instead of submitting or
                // discarding the whole creation prompt.
                "enter" => return,
                "escape" => {
                    self.interaction.marked.clear();
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if key == "escape"
            && (self.dev_tools_open()
                || self.appearance_open()
                || matches!(&self.prompt, Some(Prompt { mode: Mode::Index(req), .. }) if req.installs_agent()))
        {
            self.release_agent_offer();
        }
        self.interaction.marked.clear();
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
            "enter" => {
                if let Some(p) = &mut self.prompt
                    && p.is_new_entry()
                {
                    trim_new_entry_value(&mut p.value);
                }
                self.submit(cx);
            }
            _ => return,
        }
        cx.notify();
        cx.stop_propagation();
    }

    pub fn insert(&mut self, text: &str) {
        self.insert_text(text, false);
    }
    fn insert_text(&mut self, text: &str, typing: bool) {
        let route = self.focus_route();
        if route == Route::Workspace && self.region_active() {
            return;
        }
        match route {
            Route::Preview | Route::Welcome | Route::Picker => return,
            Route::Session => {
                self.session_insert(text);
                return;
            }
            Route::Settings => {
                let a = &self.appearance;
                if a.recording.is_none() && !a.controls.focused() {
                    if a.search_focused {
                        self.append_settings_search(text);
                    } else if (a.font_editor.is_some()
                        || a.color_editor.is_some()
                        || (a.search.is_empty() && (a.page == 2 || a.log_editor)))
                        && let Some(p) = &mut self.prompt
                        && !text.contains(char::is_control)
                        && p.value.len().saturating_add(text.len()) <= 1024
                    {
                        p.value.push_str(text);
                    }
                }
                return;
            }
            Route::Drawer => {
                self.drawer_insert(text);
                return;
            }
            r if r.is_hub() => {
                self.hub_insert(text);
                return;
            }
            _ => {}
        }
        if let Some(p) = &mut self.prompt {
            if !p.editable() {
                return;
            }
            let is_new_entry = p.is_new_entry();
            let text = match sanitize_prompt_input(text, is_new_entry, typing) {
                Ok(text) => text,
                Err(msg) => {
                    if is_new_entry {
                        self.status = msg.into();
                    }
                    return;
                }
            };
            if text.is_empty() {
                return;
            }
            if p.value.len().saturating_add(text.len()) <= PROMPT_LIMIT {
                p.edit_value().push_str(text);
                if is_new_entry {
                    self.status.clear();
                }
            } else if is_new_entry {
                self.status = format!("路径过长（最多 {PROMPT_LIMIT} 字节）");
            }
            return;
        }
        if route == Route::TerminalSearch {
            // Reject invalid paste/IME commits here. Never fall through into the PTY.
            if !text.contains(char::is_control)
                && self.interaction.term_search.query.len() + text.len() <= 256
            {
                self.interaction.term_search.query.push_str(text);
                self.refresh_term_search(true);
            }
            return;
        }
        self.interaction.selection = None;
        self.interaction.edit_drag = None;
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
        let route = self.focus_route();
        if route == Route::Preview || (route == Route::Workspace && self.region_active()) {
            return;
        }
        // A rejected paste must disarm the old endpoint even above the
        // generic terminal limit. Session fields enforce their own byte cap.
        if self.session_insert(&text) {
            return;
        }
        if text.len() > 1024 * 1024 {
            self.status = "粘贴上限为 1 MiB".into();
        } else if matches!(
            route,
            Route::Drawer | Route::TerminalSearch | Route::Welcome
        ) {
            self.insert(&text);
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
        if self.focus_route() == Route::TerminalSearch {
            self.close_term_search();
        }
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
                self.interaction.edit_drag = None;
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
            let anchored = self.terminal_anchor_live().filter(|(a, b)| a != b);
            let text = if let Some((a, b)) = anchored {
                s.term.scrollback_text(a, b)
            } else if let Some((a, b)) = self.interaction.selection.filter(|(a, b)| a != b) {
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
        let route = self.focus_route();
        if self.region_input(route, event, window, cx) {
            return;
        }
        if route == Route::Preview {
            window.prevent_default();
            cx.stop_propagation();
            if event.keystroke.key == "escape" {
                self.weather.cancel_preview();
                cx.notify();
            }
            return;
        }
        self.interaction.edit_drag = None;
        self.interaction.terminal_drag = false;
        self.stop_drag_autoscroll();
        if route == Route::Session {
            self.session_key(event, cx);
            return;
        }
        if route == Route::Drawer {
            self.drawer_key(event, cx);
            return;
        }
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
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
        if bare_escape && editor && !self.interaction.marked.is_empty() {
            self.interaction.marked.clear();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        self.route_key(route, event, editor, cx);
    }
}
mod keys;
mod pointer;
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
mod ime;
#[cfg(test)]
mod tests {
    #[test]
    fn serial_baud_prompt_is_editable_and_validates_range() {
        use super::{Mode, Prompt};

        let mut prompt = Prompt {
            mode: Mode::SerialBaud {
                owner: std::rc::Weak::new(),
                port: "COM3".into(),
                current: 115200,
            },
            value: String::new(),
        };
        assert!(prompt.editable());
        assert!(!prompt.mount_consent());
        assert!(!prompt.tool_confirmation());
        assert_eq!(prompt.field_error(), None);

        for valid in ["50", "115200", "921600", " 1000000 ", "1500000", "12000000"] {
            prompt.value = valid.into();
            assert_eq!(prompt.field_error(), None, "{valid:?}");
        }
        for invalid in ["0", "49", "12000001", "-1", "115200.5", "abc", "99999999999"] {
            prompt.value = invalid.into();
            assert_eq!(
                prompt.field_error(),
                Some("请输入 50 – 12000000 之间的整数波特率"),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn new_entry_prompts_are_editable() {
        use super::{Mode, PROMPT_LIMIT, Prompt, sanitize_prompt_input, trim_new_entry_value};
        use std::path::PathBuf;

        for mode in [
            Mode::NewRemoteEntry {
                host: "dev@box".into(),
                dir: "/srv/app".into(),
                is_dir: true,
            },
            Mode::NewRemoteEntry {
                host: "dev@box".into(),
                dir: "/srv/app".into(),
                is_dir: false,
            },
            Mode::NewLocalEntry {
                dir: PathBuf::from("src"),
                is_dir: true,
            },
            Mode::NewLocalEntry {
                dir: PathBuf::new(),
                is_dir: false,
            },
        ] {
            let mut prompt = Prompt {
                mode,
                value: String::new(),
            };
            assert!(prompt.editable());
            assert!(prompt.is_new_entry());
            assert!(!prompt.mount_consent());
            assert!(!prompt.tool_confirmation());
            assert_eq!(prompt.field_error(), None);
            for path in ["helper.cpp", "drivers/panel/new.c", "drivers/panel/"] {
                let text = sanitize_prompt_input(path, true, true).unwrap();
                prompt.edit_value().clear();
                prompt.edit_value().push_str(text);
                assert_eq!(prompt.value, path);
            }
            assert_eq!(
                sanitize_prompt_input("drivers/panel/new.c\r\n", true, false),
                Ok("drivers/panel/new.c")
            );
            assert!(sanitize_prompt_input("foo.c\nbar.c", true, false).is_err());
            assert!(sanitize_prompt_input("drivers/panel/new.c\n", true, true).is_err());
            assert!(sanitize_prompt_input("a\0b", true, false).is_err());
            assert_eq!(sanitize_prompt_input("\r\n", true, false), Ok(""));

            let mut padded = "  drivers/panel/new.c  ".to_owned();
            trim_new_entry_value(&mut padded);
            assert_eq!(padded, "drivers/panel/new.c");
            let mut spaced_inner = "\tdrivers/my panel/new.c ".to_owned();
            trim_new_entry_value(&mut spaced_inner);
            assert_eq!(spaced_inner, "drivers/my panel/new.c");
            let mut only_space = "   ".to_owned();
            trim_new_entry_value(&mut only_space);
            assert_eq!(only_space, "");
        }
        const { assert!(PROMPT_LIMIT >= 256) };
        assert!(
            !(Prompt {
                mode: Mode::Search,
                value: String::new(),
            })
            .is_new_entry()
        );
        assert!(sanitize_prompt_input("abc\n", false, false).is_err());
    }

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
        assert_eq!(special("f6"), Some(&b"\x1b[17~"[..]));
        assert_eq!(special("tab"), Some(&b"\t"[..]));
        assert_eq!(special("escape"), Some(&b"\x1b"[..]));
        assert_eq!(special("up"), Some(&b"\x1b[A"[..]));
        assert_eq!(special("a"), None);
    }
}
