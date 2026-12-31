//! Explicitly saved shortcuts and opt-in, volatile shell history.
use super::*;
use serde::{Deserialize, Serialize};
mod reference;
pub(crate) use reference::{RightPanel, ShortcutList};
pub(crate) mod slash;
pub(crate) mod suggest;
const HEADER: &[u8] = b"ForgeTerm/Commands/1\n";
const FILE: &str = "commands-v1";
const BAD: &str = "快捷命令文件损坏或版本不兼容，已保留原文件";
const LIMIT: usize = 192 * 1024;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Shortcut {
    pub name: String,
    pub group: String,
    pub text: String,
    pub fill: bool,
    pub confirm: bool,
}
impl Default for Shortcut {
    fn default() -> Self {
        Self {
            name: String::new(),
            group: String::new(),
            text: String::new(),
            fill: true,
            confirm: false,
        }
    }
}
fn secret(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "token",
        "private key",
        "authorization:",
        "secret",
        "api_key",
        "api-key",
        "sshpass",
        "--password",
        "-p=",
        "bearer ",
        "access_key",
        "credential",
        "密钥",
        "密码",
    ]
    .iter()
    .any(|x| s.contains(x))
        || s.contains("://") && s.contains('@')
        || s.split_whitespace().any(|x| {
            x.len() > 38
                && x.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_+=".contains(&b))
        })
}
fn safe(text: &str) -> bool {
    !text.chars().any(|c| c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'↵'))
}
impl Shortcut {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty()
            || self.name.len() > 80
            || self.group.len() > 80
            || !safe(&self.name)
            || !safe(&self.group)
        {
            return Err("需填写名称，名称与分组各限 80 字节".into());
        }
        if self.text.trim().is_empty() || self.text.len() > 1024 || !self.text.split('\n').all(safe)
        {
            return Err("命令为空、过长或包含控制符".into());
        }
        if secret(&self.text) || secret(&self.name) || secret(&self.group) {
            return Err("检测到疑似凭证，拒绝保存".into());
        }
        if self.fill && self.text.contains('\n') {
            return Err("多行不能仅填入。请关闭仅填入，发送前会显示完整预览".into());
        }
        Ok(())
    }
    pub fn risky(&self) -> bool {
        self.confirm
            || self.text.len() > 128
            || self
                .text
                .contains(['\n', ';', '&', '>', '<', '|', '\u{60}', '$', '\\'])
            || self
                .text
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|t| {
                    matches!(
                        t,
                        "rm" | "rmdir"
                            | "del"
                            | "erase"
                            | "dd"
                            | "mkfs"
                            | "reboot"
                            | "shutdown"
                            | "poweroff"
                            | "format"
                            | "wipefs"
                            | "halt"
                            | "sudo"
                            | "kill"
                            | "killall"
                            | "fastboot"
                            | "flash"
                            | "eval"
                            | "sh"
                            | "bash"
                            | "powershell"
                            | "diskpart"
                            | "truncate"
                            | "fdisk"
                            | "chmod"
                            | "chown"
                    )
                })
    }
    pub fn matches(&self, q: &str) -> bool {
        let key = format!("{} {} {}", self.name, self.group, self.text).to_lowercase();
        q.split_whitespace()
            .all(|w| key.contains(&w.to_lowercase()))
    }
    pub fn payload(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        // A CR is one logical Enter here. Terminal::send applies the
        // current serial session's line ending exactly once.
        let mut bytes = self.text.replace('\n', "\r").into_bytes();
        if !self.fill {
            bytes.push(b'\r');
        }
        Ok(bytes)
    }
}
pub(crate) fn samples() -> Vec<Shortcut> {
    [
        ("内核版本", "uname -a"),
        ("内核消息", "dmesg | tail -n 60"),
        ("设备树型号", "cat /proc/device-tree/model"),
        ("块设备", "lsblk -f"),
    ]
    .into_iter()
    .map(|(n, t)| Shortcut {
        name: n.into(),
        text: t.into(),
        group: "嵌入式".into(),
        ..Default::default()
    })
    .collect()
}
#[derive(Default)]
pub(crate) struct Book {
    pub entries: Vec<Shortcut>,
    before: Option<Vec<u8>>,
}
impl Book {
    fn validate(items: &[Shortcut]) -> Result<(), String> {
        if items.len() > 100 {
            return Err("快捷命令最多保存 100 项".into());
        }
        let mut keys = std::collections::HashSet::new();
        for item in items {
            item.validate()?;
            if !keys.insert((item.group.trim(), item.name.trim())) {
                return Err("该分组内已有同名命令".into());
            }
        }
        Ok(())
    }
    pub fn read(dir: &std::path::Path) -> Result<Self, String> {
        let before = layout::read_limited(&dir.join(FILE), LIMIT)?;
        let entries = if let Some(b) = &before {
            let list: Vec<Shortcut> =
                serde_json::from_slice(b.strip_prefix(HEADER).ok_or(BAD)?).map_err(|_| BAD)?;
            Self::validate(&list).map_err(|_| BAD)?;
            list
        } else {
            Vec::new()
        };
        Ok(Self { entries, before })
    }
    pub fn save(&mut self, dir: &std::path::Path, items: Vec<Shortcut>) -> Result<(), String> {
        Self::validate(&items)?;
        let _guard = layout::lock(dir, true)?;
        let mut bytes = HEADER.to_vec();
        serde_json::to_writer(&mut bytes, &items).map_err(|_| BAD)?;
        layout::commit_limited(dir, FILE, self.before.as_deref(), &bytes, LIMIT)?;
        self.entries = items;
        self.before = Some(bytes);
        Ok(())
    }
}

fn history_text(s: &str) -> bool {
    let http = s.split_whitespace().any(|word| {
        matches!(
            word.rsplit(['/', '\\']).next(),
            Some("curl" | "curl.exe" | "wget" | "wget.exe")
        )
    });
    s.len() <= 256
        && safe(s)
        && !secret(s)
        && !s.starts_with(char::is_whitespace)
        && !s.contains(['=', '\u{200b}', '\u{feff}'])
        && !s.contains(" -p")
        && !s.split_whitespace().any(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "--user" | "--proxy-user" | "--cookie" | "--auth" | "--header" | "passphrase"
            ) || (http
                && ["-u", "-U", "-b", "-H"]
                    .iter()
                    .any(|x| word.starts_with(*x)))
                || (word.starts_with("-u") && word.contains(':'))
        })
}

// The render frame pads a row to its full width. A blank Bash or PowerShell
// prompt has one meaningful space before the cursor, unlike a CMD prompt.
fn prompt_input(line: &str, x: usize) -> Option<&str> {
    let trimmed = line.trim_end_matches(' ');
    let gap = x.checked_sub(input::columns(trimmed, usize::MAX))?;
    if gap > 1 {
        return None;
    }
    let line = line.get(..trimmed.len() + gap)?;
    if secret(line)
        || !safe(line)
        || line.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "pin" | "otp" | "passphrase" | "passcode" | "口令" | "验证码"
            )
        })
    {
        return None;
    }
    let body = ["$ ", "# ", "% ", "> "]
        .into_iter()
        .filter_map(|s| line.split_once(s).map(|(_, b)| b))
        .chain(
            line.get(1..)
                .and_then(|tail| tail.strip_prefix(":\\"))
                .and_then(|tail| tail.split_once('>').map(|(_, b)| b)),
        )
        .max_by_key(|s| s.len())?;
    history_text(body).then_some(body)
}

#[derive(Default)]
struct ScannedCommands {
    signature: Option<(u64, usize)>,
    items: Rc<Vec<(i32, String)>>,
}

fn frame_signature(frame: &Frame) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    frame.cursor.hash(&mut h);
    frame.exited.hash(&mut h);
    frame.lines.len().hash(&mut h);
    #[cfg(windows)]
    frame.line_hashes.hash(&mut h);
    #[cfg(not(windows))]
    for line in &frame.lines {
        line.len().hash(&mut h);
        for run in line {
            run.text.hash(&mut h);
        }
    }
    h.finish()
}

#[derive(Default)]
pub(crate) struct Recall {
    pub enabled: bool,
    pub recent: Vec<String>,
    pub pick: usize,
    pub last_prefix: String,
    pub engaged: bool,
    pub dismissed: Option<String>,
    scanned: std::cell::RefCell<ScannedCommands>,
}
impl Recall {
    pub fn toggle(&mut self) {
        *self = Self {
            enabled: !self.enabled,
            ..Default::default()
        };
    }
    fn remember(&mut self, s: String) {
        self.pick = 0;
        self.dismissed = None;
        if !self.enabled || s.len() < 2 || !history_text(&s) {
            return;
        }
        self.recent.retain(|t| t != &s);
        self.recent.insert(0, s);
        self.recent.truncate(60);
    }
    fn suggestion(&self, prefix: &str) -> Option<String> {
        if !self.enabled
            || prefix.len() < 2
            || prefix.trim().is_empty()
            || self.dismissed.as_deref() == Some(prefix)
        {
            return None;
        }
        let choices = self
            .recent
            .iter()
            .filter(|s| s.starts_with(prefix) && s.len() > prefix.len());
        let n = choices.clone().count();
        choices.into_iter().nth(self.pick % n.max(1)).cloned()
    }
}
impl Session {
    pub fn recall_supported(&self) -> bool {
        self.term.serial_log().is_none()
            && !self.term.exited()
            && (self.desk.is_some() || self.local_root.is_some())
    }
    // Only the echoed, complete command at a common end-of-line prompt.
    // Never track keyboard events, password input or output history.
    pub(crate) fn history_prefix(&self) -> Option<String> {
        if !self.recall.enabled {
            return None;
        }
        self.prompt_text()
    }

    // An explicit user action may fill a fixed command without enabling history.
    // This check does not capture keystrokes or add a history entry.
    pub(crate) fn prompt_text(&self) -> Option<String> {
        if !self.recall_supported() || self.term.is_dirty() || self.term.alternate_screen() {
            return None;
        }
        let (x, y) = self.frame.cursor?;
        let line = self
            .frame
            .lines
            .get(y)?
            .iter()
            .map(|r| r.text.as_str())
            .collect::<String>();
        prompt_input(&line, x).map(str::to_owned)
    }
    fn echoed(&self) -> Option<String> {
        self.history_prefix()
            .filter(|s| !s.is_empty() && !s.ends_with(' '))
    }
    pub(crate) fn fill_history(&mut self, command: &str) -> Result<(), &'static str> {
        let prefix = self.history_prefix().ok_or("提示符已变化，未填入命令")?;
        if !history_text(command) || !self.recall.recent.iter().any(|s| s == command) {
            return Err("历史记录已变化，请重新选择");
        }
        let suffix = command
            .strip_prefix(&prefix)
            .ok_or("请先清除终端中已有的输入")?;
        if !suffix.is_empty() && !self.term.send(suffix.as_bytes()) {
            return Err("终端忙，未填入");
        }
        self.recall.dismissed = Some(command.into());
        Ok(())
    }
    pub fn capture_line(&mut self) {
        if let Some(s) = self.echoed() {
            self.recall.remember(s);
        }
    }
    pub fn candidate(&self) -> Option<(String, String)> {
        if self.recall.recent.is_empty() {
            return None;
        }
        let prefix = self.echoed()?;
        let next = self.recall.suggestion(&prefix)?;
        Some((prefix, next))
    }

    fn scanned_commands(&self, limit: usize) -> Rc<Vec<(i32, String)>> {
        let key = (frame_signature(&self.frame), limit);
        {
            let cache = self.recall.scanned.borrow();
            if cache.signature == Some(key) {
                return Rc::clone(&cache.items);
            }
        }
        let items = Rc::new(self.term.scan_commands(limit));
        let mut cache = self.recall.scanned.borrow_mut();
        cache.signature = Some(key);
        cache.items = Rc::clone(&items);
        items
    }
}
impl Workspace {
    fn right_shell_index(&self) -> Option<usize> {
        match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Shell(_)) => Some(self.active),
            Some(Content::Code(_)) => self.desk_index().filter(|&i| {
                self.visible().contains(&Some(i))
                    && matches!(
                        self.tabs.get(i).map(|t| &t.content),
                        Some(Content::Shell(sh)) if sh.recall_supported() && !sh.frame.exited
                    )
            }),
            _ => None,
        }
    }
    pub fn toggle_recall(&mut self) {
        if let Some(index) = self.right_shell_index()
            && let Some(Content::Shell(sh)) = self.tabs.get_mut(index).map(|t| &mut t.content)
            && sh.recall_supported()
        {
            sh.recall.toggle();
        }
    }
    pub(crate) fn dismiss_autocomplete(&mut self) {
        if let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
            && let Some(prefix) = sh.prompt_text()
        {
            sh.recall.dismissed = Some(prefix);
            sh.recall.engaged = false;
            sh.recall.pick = 0;
        }
    }

    pub fn suggest_menu(&self) -> Option<suggest::Menu> {
        if self.focus_route() != crate::focus::Route::Workspace || self.region_active() {
            return None;
        }
        if self.prompt.is_some()
            || self.picker.is_some()
            || !self.interaction.marked.is_empty()
            || self.welcome.is_some()
        {
            return None;
        }
        let Content::Shell(sh) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let cursor = sh.frame.cursor?;
        let prefix = sh.prompt_text()?;
        if prefix.is_empty()
            || prefix.ends_with(' ')
            || sh.recall.dismissed.as_deref() == Some(prefix.as_str())
        {
            return None;
        }
        let items = suggest::suggest(&prefix, &sh.recall.recent, sh.recall.enabled);
        if items.is_empty() {
            return None;
        }
        let is_slash = slash::is_slash_prefix(&prefix);
        let same_prefix = sh.recall.last_prefix == prefix;
        let pick = if same_prefix { sh.recall.pick } else { 0 };
        let engaged = if is_slash {
            true
        } else {
            same_prefix && sh.recall.engaged
        };
        let selected = engaged.then(|| pick % items.len());
        Some(suggest::Menu {
            prefix,
            items,
            selected,
            cursor,
        })
    }

    pub fn accept_suggestion(&mut self, index: usize, execute_slash: bool, cx: &mut Context<Self>) {
        let Some(menu) = self.suggest_menu() else {
            return;
        };
        let Some(item) = menu.items.get(index) else {
            return;
        };
        if execute_slash && let Some(spec) = slash::find_exact(&item.text) {
            if let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
            {
                let erase = vec![0x7f; menu.prefix.chars().count()];
                let _ = sh.term.send_raw(&erase);
                sh.recall.dismissed = None;
                sh.recall.pick = 0;
                sh.recall.engaged = false;
                sh.recall.last_prefix.clear();
            }
            self.run_slash(spec.action, cx);
            return;
        }
        let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
        else {
            return;
        };
        let sent = if item.is_prefix {
            sh.term.send(&item.text.as_bytes()[menu.prefix.len()..])
        } else {
            let mut payload = vec![0x7f; menu.prefix.chars().count()];
            payload.extend_from_slice(item.text.as_bytes());
            sh.term.send_raw(&payload)
        };
        if !sent {
            self.status = "终端忙，未补全".into();
        }
        sh.recall.dismissed = Some(item.text.clone());
        sh.recall.pick = 0;
        sh.recall.engaged = false;
        sh.recall.last_prefix.clear();
    }

    pub fn recall_key(&mut self, k: &str, cx: &mut Context<Self>) -> bool {
        if !matches!(k, "tab" | "escape" | "up" | "down" | "enter") {
            return false;
        }
        let Some(menu) = self.suggest_menu() else {
            return false;
        };
        let is_slash = slash::is_slash_prefix(&menu.prefix);
        // Never hijack ↑ when the user hasn't actively engaged a regular popup;
        // let ↑ go straight to native Bash history!
        if k == "up" && menu.selected.is_none() {
            return false;
        }
        if k == "enter" {
            if is_slash {
                self.accept_suggestion(menu.selected.unwrap_or(0), true, cx);
                return true;
            }
            if let Some(sel) = menu.selected {
                self.accept_suggestion(sel, false, cx);
                return true;
            }
            return false;
        }
        let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
        else {
            return false;
        };
        match k {
            "escape" => {
                sh.recall.dismissed = Some(menu.prefix);
                sh.recall.engaged = false;
                sh.recall.pick = 0;
            }
            "tab" => self.accept_suggestion(menu.selected.unwrap_or(0), false, cx),
            "down" => {
                let n = menu.items.len().max(1);
                let next = match menu.selected {
                    None => 0,
                    Some(cur) => (cur + 1) % n,
                };
                sh.recall.last_prefix = menu.prefix;
                sh.recall.engaged = true;
                sh.recall.pick = next;
            }
            "up" => {
                let n = menu.items.len().max(1);
                let cur = menu.selected.unwrap_or(0);
                sh.recall.last_prefix = menu.prefix;
                sh.recall.engaged = true;
                sh.recall.pick = (cur + n - 1) % n;
            }
            _ => return false,
        }
        true
    }
    pub fn history_hint(&self) -> Option<String> {
        if self.focus_route() != crate::focus::Route::Workspace {
            return None;
        }
        if self.prompt.is_some() || self.picker.is_some() || !self.interaction.marked.is_empty() {
            return None;
        }
        // The autocomplete popup already lists history; avoid a duplicate cue.
        if self.suggest_menu().is_some() {
            return None;
        }
        if let Content::Shell(sh) = &self.tabs.get(self.active)?.content {
            sh.candidate()
                .map(|(_, s)| format!("↑↓   {s}     Tab 补全 · Esc 跳过"))
        } else {
            None
        }
    }
    pub fn right_column(&self, width: f32, cx: &mut Context<Self>) -> Div {
        self.begin_panel(true);
        if !self.right_expanded() {
            return self.shortcut_tab(width, cx);
        }
        if self.panels.shortcut_rail {
            return self.shortcut_reference(width, cx);
        }
        let p = self.theme.palette();
        let shell_index = self.right_shell_index();
        let linked_shell = shell_index.filter(|&i| i != self.active);
        let history_on = shell_index
            .and_then(|i| self.tabs.get(i))
            .is_some_and(|t| matches!(&t.content, Content::Shell(sh) if sh.recall.enabled));
        let label = |s: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child(s)
        };
        let mut side = self
            .glass_surface(p.surface, 0.)
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .border_l_1()
            .border_color(rgba(p.hairline))
            .p_3()
            .child(self.right_header(cx))
            .child(
                div()
                    .id("right-sessions")
                    .track_scroll(&self.panels.keyboard.sessions)
                    .min_h_0()
                    .max_h(relative(0.36))
                    .overflow_y_scroll()
                    .children(
                        self.tabs
                            .iter()
                            .enumerate()
                            .filter(|(_, t)| matches!(t.content, Content::Shell(_)))
                            .map(|(i, t)| {
                                let selected = i == self.active || Some(i) == linked_shell;
                                div()
                                    .id(("right-session", i))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .rounded(px(crate::view::R_SM))
                                    .p_2()
                                    .cursor_pointer()
                                    .when(selected, |d| {
                                        d.bg(rgba(p.soft)).text_color(rgb(p.accent))
                                    })
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .child(div().size(px(5.)).rounded_full().bg(rgb(if selected {
                                        p.accent
                                    } else {
                                        p.secondary
                                    })))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(t.name.clone()),
                                    )
                                    .map(|button| {
                                        self.panel_button(button, true, cx, move |s, _, _, cx| {
                                            if s.picker.is_none()
                                                && s.prompt.is_none()
                                                && i < s.tabs.len()
                                            {
                                                s.select_session(i);
                                                cx.notify();
                                            }
                                        })
                                    })
                            }),
                    ),
            )
            .child(
                div()
                    .id("right-commands")
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .p_2()
                    .rounded(px(crate::view::R_SM))
                    .bg(rgb(p.elevated))
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child("快捷命令")
                    .child(label("Ctrl+Shift+K"))
                    .map(|button| {
                        self.panel_button(button, true, cx, |s, _, _, cx| {
                            if s.prompt.is_none()
                                && s.picker.is_none()
                                && let Some(i) = s.right_shell_index()
                                && i != s.active
                            {
                                s.select(i);
                            }
                            s.show_commands(cx);
                        })
                    }),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .pt_2()
                    .child(label(if linked_shell.is_some() {
                        if history_on {
                            "关联 SSH 历史   ·   Ctrl+R 搜索"
                        } else {
                            "关联 SSH 历史"
                        }
                    } else if history_on {
                        "当前会话历史   ·   Ctrl+R 搜索"
                    } else {
                        "当前会话历史"
                    })),
            );
        if let Some(index) = shell_index
            && let Some(Content::Shell(sh)) = self.tabs.get(index).map(|t| &t.content)
            && sh.recall_supported()
        {
            let on = sh.recall.enabled;
            let id = Rc::downgrade(&sh.id);
            let scrolled_cmds = sh.scanned_commands(40);
            side = side
                .child(
                    div()
                        .id("history-switch")
                        .h(px(28.))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .rounded(px(crate::view::R_SM))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(rgb(p.accent))
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .child(if on {
                            "停止并清空"
                        } else {
                            "启用 · 仅保存在内存"
                        })
                        .map(|button| {
                            self.panel_button(button, true, cx, |s, _, _, cx| {
                                s.toggle_recall();
                                cx.notify();
                            })
                        }),
                )
                .child(
                    div()
                        .id("current-history")
                        .track_scroll(&self.panels.keyboard.history)
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .children(sh.recall.recent.iter().enumerate().map(|(i, line)| {
                            let id = id.clone();
                            let cmd = line.clone();
                            div()
                                .id(("recall", i))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .cursor_pointer()
                                .py_1()
                                .px_1()
                                .rounded(px(crate::view::R_SM))
                                .hover(move |d| d.bg(rgb(p.hover)))
                                .font_family(fonts::mono())
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .size(px(5.))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(rgb(p.info)),
                                )
                                .child(cmd.clone())
                                .map(|button| {
                                    self.panel_button(button, true, cx, move |s, _, _, cx| {
                                        if s.prompt.is_none()
                                            && s.picker.is_none()
                                            && let Some(idx) = s.right_shell_index()
                                            && let Some(Content::Shell(sh)) =
                                                s.tabs.get_mut(idx).map(|t| &mut t.content)
                                            && id.ptr_eq(&Rc::downgrade(&sh.id))
                                            && sh.recall.enabled
                                        {
                                            match sh.fill_history(&cmd) {
                                                Ok(()) if idx != s.active => s.select(idx),
                                                Ok(()) => {}
                                                Err(error) => s.status = error.into(),
                                            }
                                        }
                                        cx.notify();
                                    })
                                })
                        }))
                        .when(!scrolled_cmds.is_empty(), |d| {
                            d.child(
                                div()
                                    .border_t_1()
                                    .border_color(rgba(p.hairline))
                                    .mt_2()
                                    .pt_2()
                                    .pb_1()
                                    .child(label("输出中的命令 · 点击定位")),
                            )
                            .children(
                                scrolled_cmds.iter().enumerate().map(|(i, (raw, cmd))| {
                                    let id = id.clone();
                                    let raw = *raw;
                                    let cmd = cmd.clone();
                                    div()
                                        .id(("scroll-cmd", i))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .cursor_pointer()
                                        .py_1()
                                        .px_1()
                                        .rounded(px(crate::view::R_SM))
                                        .hover(move |d| d.bg(rgb(p.hover)))
                                        .font_family(fonts::mono())
                                        .text_size(px(12.))
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .size(px(5.))
                                                .flex_none()
                                                .rounded_full()
                                                .bg(rgb(p.accent)),
                                        )
                                        .child(cmd.clone())
                                        .map(|button| {
                                            self.panel_button(
                                                button,
                                                true,
                                                cx,
                                                move |s, _, w, cx| {
                                                    w.focus(&s.focus);
                                                    if s.prompt.is_none()
                                                        && s.picker.is_none()
                                                        && let Some(idx) = s.right_shell_index()
                                                        && let Some(Content::Shell(sh)) = s
                                                            .tabs
                                                            .get_mut(idx)
                                                            .map(|t| &mut t.content)
                                                        && id.ptr_eq(&Rc::downgrade(&sh.id))
                                                        && sh.term.scroll_to_raw_line(raw)
                                                    {
                                                        s.interaction.selection = None;
                                                        s.status = format!("已定位命令：{cmd}");
                                                    }
                                                    cx.notify();
                                                },
                                            )
                                        })
                                }),
                            )
                        }),
                );
        } else {
            side = side
                .child(label("选择本地或 SSH 终端"))
                .child(div().flex_1());
        }
        side
    }
}

#[cfg(test)]
mod tests {
    use super::{Book, FILE, Recall, Shortcut, prompt_input, samples};
    #[test]
    fn search_requires_a_visible_end_of_line_prompt() {
        for (text, prefix) in [
            ("user@host:~$ ", ""),
            ("# ", ""),
            (r"C:\Users\Local>", ""),
            (r"C:\src>git", "git"),
            (r"PS C:\src> ", ""),
            ("编译机$ make ", "make "),
        ] {
            let padded = format!("{text}    ");
            let width = crate::input::columns(text, usize::MAX);
            assert_eq!(prompt_input(&padded, width), Some(prefix));
        }
        for text in [
            "Password: ",
            "password> ",
            "OTP> ",
            "Enter passphrase> ",
            "PIN> ",
            "login: ",
            "$  git",
            "$ curl -u foo:bar",
            "$ TOKEN=foo",
        ] {
            assert_eq!(prompt_input(text, text.len()), None);
        }
        assert_eq!(prompt_input("$ git status  ", 4), None);
    }
    #[test]
    fn saved_commands_roundtrip_corruption_and_stale_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let mut b = Book::read(&dir).unwrap();
        b.save(&dir, samples()).unwrap();
        assert_eq!(Book::read(&dir).unwrap().entries, samples());
        std::fs::write(dir.join(FILE), b"damaged").unwrap();
        assert!(Book::read(&dir).is_err());
        assert!(b.save(&dir, vec![]).is_err());
        assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), b"damaged");
    }
    #[test]
    fn high_risk_commands_require_review_and_fill_never_appends_return() {
        for input in [
            "rm -rf tmp",
            "/bin/dd if=demo",
            "mkfs.ext4 /dev/x",
            "ReBoot",
            "ls\npwd",
            &"x".repeat(129),
        ] {
            let c = Shortcut {
                text: input.into(),
                ..Default::default()
            };
            assert!(c.risky());
        }
        let mut c = samples().remove(0);
        assert_eq!(c.payload().unwrap(), b"uname -a");
        assert!(!c.risky());
        c.confirm = true;
        assert!(c.risky());
        c.text = "uname\npwd".into();
        assert!(c.payload().is_err());
        c.fill = false;
        assert_eq!(c.payload().unwrap(), b"uname\rpwd\r");
        for bad in ["echo \x1b]7", "password=secret", "echo \u{202e}"] {
            c.text = bad.into();
            assert!(c.payload().is_err());
        }
    }
    #[test]
    fn history_is_volatile_deduplicated_and_excludes_sensitive_lines() {
        let mut r = Recall::default();
        r.remember("ls -l".into());
        assert!(r.recent.is_empty());
        r.toggle();
        for s in [
            "git status",
            "git log",
            "git status",
            " password",
            "TOKEN=xyz",
            "curl -p hi",
            "echo \x1b",
        ] {
            r.remember(s.into());
        }
        assert_eq!(r.recent.len(), 2);
        assert_eq!(r.suggestion("git").as_deref(), Some("git status"));
        r.pick = 1;
        assert_eq!(r.suggestion("gi").as_deref(), Some("git log"));
        r.toggle();
        assert!(r.recent.is_empty());
    }
}
