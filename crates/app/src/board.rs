//! Per-project layout only. No connection commands, paths to open or grants.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, rc::Weak, time::Duration};
mod panes;
use panes::{Placement, Plan};

#[derive(Default)]
pub(crate) struct Board {
    ratio: i8,
    busy: bool,
    seen: HashSet<String>,
    tip: Option<Weak<()>>,
    paste_ticket: Option<Rc<()>>,
    pub(crate) scroll: Option<crate::input::Glide>,
}
impl Board {
    pub(crate) fn adjust(&mut self, step: i8) {
        self.ratio = self.ratio.saturating_add(step).clamp(-30, 30);
    }
    pub(crate) fn percent(&self) -> u8 {
        (50 + self.ratio) as u8
    }
    pub(crate) fn begin_paste_lines(&mut self) -> Weak<()> {
        let token = Rc::new(());
        let weak = Rc::downgrade(&token);
        self.paste_ticket = Some(token);
        weak
    }
    #[allow(dead_code)]
    pub(crate) fn paste_lines_active(&self) -> bool {
        self.paste_ticket.is_some()
    }
    pub(crate) fn cancel_paste_lines(&mut self) -> bool {
        self.paste_ticket.take().is_some()
    }
    pub(crate) fn finish_paste_lines(&mut self, ticket: &Weak<()>) {
        if self
            .paste_ticket
            .as_ref()
            .is_some_and(|active| ticket.ptr_eq(&Rc::downgrade(active)))
        {
            self.paste_ticket = None;
        }
    }
}
use forge_terminal::forbidden_paste_char as unsafe_control;

pub(crate) struct Paste {
    pub id: Weak<()>,
    pub generation: Option<u64>,
    pub bracketed: bool,
}

impl Prompt {
    pub(crate) fn raw_paste(&self) -> bool {
        matches!(&self.mode, Mode::Paste(paste) if !paste.bracketed)
    }
}
pub(crate) fn needs_preview(text: &str) -> bool {
    text.chars().any(|c| c.is_control() || unsafe_control(c))
}
pub(crate) fn preview(text: &str) -> String {
    let notice = if text.chars().any(unsafe_control) {
        "已阻止不安全控制符"
    } else {
        "请核对发送内容"
    };
    let cleaned = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = cleaned.split('\n');
    let mut snippet = Vec::new();
    for (i, line) in lines.by_ref().take(8).enumerate() {
        let mut chars = line.chars();
        let part: String = chars
            .by_ref()
            .take(100)
            .flat_map(|c| c.escape_debug())
            .collect();
        snippet.push(format!(
            "{:02}   {}{}",
            i + 1,
            part,
            if chars.next().is_some() { "…" } else { "" }
        ));
    }
    let more = lines.count();
    let count = snippet.len() + more;
    if more > 0 {
        snippet.push(format!("… 还有 {more} 行"));
    }
    format!(
        "{} 字节 · {} 行 · {notice}\n{}",
        text.len(),
        count,
        snippet.join("\n")
    )
}
#[derive(Debug, PartialEq, Eq)]
enum Saved {
    Legacy { split: u8, serial: String },
    Exact(Plan),
}
#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    percent: u8,
    tree: u8,
    tab: u8,
    panes: Saved,
}
const BAD: &str = "项目布局受损，已保留原文件";
impl Snapshot {
    fn bytes(&self) -> Vec<u8> {
        let data = match &self.panes {
            Saved::Legacy { split, serial } => format!(
                "board1 {} {split} {} {} {serial}",
                self.percent, self.tree, self.tab
            ),
            Saved::Exact(plan) => format!(
                "board2 {} {} {} {}",
                self.percent,
                self.tree,
                self.tab,
                plan.encode()
            ),
        };
        format!("{data}\n{:x}", Sha256::digest(data.as_bytes())).into_bytes()
    }
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 1024 {
            return Err(BAD.into());
        }
        let input = std::str::from_utf8(bytes).map_err(|_| BAD)?;
        let (data, hash) = input.split_once('\n').ok_or(BAD)?;
        if hash != format!("{:x}", Sha256::digest(data.as_bytes())) {
            return Err(BAD.into());
        }
        let legacy = data.starts_with("board1 ");
        let mut words = data.splitn(if legacy { 6 } else { 5 }, ' ');
        if !matches!(words.next(), Some("board1" | "board2")) {
            return Err(BAD.into());
        }
        let mut next = || words.next().and_then(|w| w.parse::<u8>().ok()).ok_or(BAD);
        let percent = next()?;
        let split = if legacy { next()? } else { 0 };
        let (tree, tab) = (next()?, next()?);
        let payload = words.next().ok_or(BAD)?;
        if !(20..=80).contains(&percent)
            || tree > 15
            || !matches!(tab, 0 | 2 | 4 | 8 | 12 | 14 | 18)
        {
            return Err(BAD.into());
        }
        let panes = if legacy {
            if split > 3
                || tree > 2
                || payload.len() > 48
                || !payload
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b' ')
            {
                return Err(BAD.into());
            }
            Saved::Legacy {
                split,
                serial: payload.into(),
            }
        } else {
            Saved::Exact(Plan::parse(payload, percent).ok_or(BAD)?)
        };
        let snapshot = Self {
            percent,
            tree,
            tab,
            panes,
        };
        if !legacy && snapshot.bytes() != bytes {
            return Err(BAD.into());
        }
        Ok(snapshot)
    }
    fn access(dir: &std::path::Path, key: &str, write: Option<Self>) -> Result<Self, String> {
        let _lock = layout::lock(dir, write.is_some())?;
        // Keep the lookup path stable. The checksummed body carries the version.
        let name = format!("board-{:x}.v1", Sha256::digest(key.as_bytes()));
        let before = layout::read_limited(&dir.join(&name), 1024)?;
        let old = before.as_deref().map(Self::parse).transpose()?;
        if let Some(data) = write {
            let bytes = data.bytes();
            Self::parse(&bytes)?;
            layout::commit(dir, &name, before.as_deref(), &bytes)?;
            Ok(data)
        } else {
            old.ok_or_else(|| "此主机和项目还没有保存布局".into())
        }
    }
}
pub(crate) fn split_commands(text: &str) -> Vec<String> {
    let cleaned = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = cleaned.split('\n').map(str::to_owned).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

impl Workspace {
    pub(crate) fn confirm_paste(&mut self, paste: Paste, value: &str) {
        let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
        else {
            self.status = "目标会话已变化，未发送".into();
            return;
        };
        if !paste.id.ptr_eq(&Rc::downgrade(&sh.id)) || sh.term.exited() {
            self.status = "目标会话已变化，未发送".into();
            return;
        }
        if sh.term.serial_generation() != paste.generation {
            self.status = "串口连接已变化，未发送。请重新粘贴".into();
            return;
        }
        match sh.term.paste_for(value, paste.bracketed, paste.generation) {
            Err(error) => self.status = error.into(),
            Ok(()) => {
                self.board.cancel_paste_lines();
                self.interaction.selection = None;
                self.interaction.edit_drag = None;
            }
        }
    }

    #[allow(dead_code)]
    pub(crate) fn paste_lines_active(&self) -> bool {
        self.board.paste_lines_active()
    }

    #[allow(dead_code)]
    pub(crate) fn cancel_paste_lines(&mut self) -> bool {
        if self.board.cancel_paste_lines() {
            self.status = "已取消逐行发送".into();
            true
        } else {
            false
        }
    }

    /// Send pasted multi-line commands one line at a time (180 ms spacing),
    /// aborting immediately if cancelled or if the target session closes,
    /// switches, exits or reconnects.
    pub(crate) fn confirm_paste_lines(
        &mut self,
        paste: Paste,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        if value.chars().any(unsafe_control) {
            self.status = "已阻止不安全控制符，未发送".into();
            return;
        }
        let lines = split_commands(value);
        if lines.is_empty() {
            return;
        }
        let total = lines.len();
        let target_index = self.active;
        let Some(Content::Shell(sh)) = self.tabs.get_mut(target_index).map(|t| &mut t.content)
        else {
            self.status = "目标会话已变化，未发送".into();
            return;
        };
        if !paste.id.ptr_eq(&Rc::downgrade(&sh.id)) || sh.term.exited() {
            self.status = "目标会话已变化，未发送".into();
            return;
        }
        if sh.term.serial_generation() != paste.generation {
            self.status = "串口连接已变化，未发送。请重新粘贴".into();
            return;
        }
        let mut iter = lines.into_iter();
        if let Some(first) = iter.next() {
            let mut payload = first.into_bytes();
            payload.push(b'\r');
            if !sh.term.send_for(&payload, paste.generation) {
                self.status = "终端忙，逐行发送未启动".into();
                return;
            }
        }
        self.board.cancel_paste_lines();
        self.interaction.selection = None;
        self.interaction.edit_drag = None;
        let rest: Vec<String> = iter.collect();
        if rest.is_empty() {
            return;
        }
        let ticket = self.board.begin_paste_lines();
        self.status = format!("逐行发送 1/{total}…");
        let id = paste.id;
        let generation = paste.generation;
        cx.spawn(async move |this, cx| {
            for (idx, line) in rest.into_iter().enumerate() {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                if ticket.upgrade().is_none() {
                    break;
                }
                let keep_going = this.update(cx, |s, cx| {
                    if ticket.upgrade().is_none() {
                        return false;
                    }
                    let Some(Content::Shell(sh)) = s.tabs.get_mut(s.active).map(|t| &mut t.content)
                    else {
                        s.board.finish_paste_lines(&ticket);
                        s.status = "目标会话已关闭，已停止逐行发送".into();
                        cx.notify();
                        return false;
                    };
                    if !id.ptr_eq(&Rc::downgrade(&sh.id))
                        || sh.term.exited()
                        || sh.term.serial_generation() != generation
                    {
                        s.board.finish_paste_lines(&ticket);
                        s.status = "会话已变化，已停止逐行发送".into();
                        cx.notify();
                        return false;
                    }
                    let mut payload = line.into_bytes();
                    payload.push(b'\r');
                    if !sh.term.send_for(&payload, generation) {
                        s.board.finish_paste_lines(&ticket);
                        s.status = format!("终端忙，已在 {}/{} 处停止", idx + 1, total);
                        cx.notify();
                        return false;
                    }
                    let done = idx + 2;
                    if done == total {
                        s.board.finish_paste_lines(&ticket);
                        s.status = format!("已逐行发送 {total} 条命令");
                    } else {
                        s.status = format!("逐行发送 {done}/{total}…");
                    }
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
    pub(crate) fn suggest_ft(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.desk() else {
            return;
        };
        let owner = d.owner();
        let host = d.host.clone();
        if self.board.seen.contains(&host) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |s, cx| {
                if owner.upgrade().is_some() && !s.board.seen.contains(&host) {
                    s.board.tip = Some(owner);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn offer(&self) -> bool {
        let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return false;
        };
        if sh.desk.as_ref().is_some_and(|d| d.retry_ft) {
            return !sh.term.exited();
        }
        !sh.term.exited()
            && sh.term.working_directory().is_none()
            && sh.desk.as_ref().is_some_and(|d| {
                !d.ft_seen
                    && !self.board.seen.contains(&d.host)
                    && self
                        .board
                        .tip
                        .as_ref()
                        .is_some_and(|tip| tip.ptr_eq(&d.owner()))
            })
    }
    pub(crate) fn offer_ft(&self) -> bool {
        self.prompt.is_none() && self.picker.is_none() && self.offer()
    }
    pub(crate) fn ft_tip(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        div()
            .flex()
            .items_center()
            .gap_3()
            .text_color(rgb(p.secondary))
            .child(if self.desk().is_some_and(|d| d.retry_ft) {
                "当前 Bash 未加载 ft"
            } else {
                "在这台主机自动加载 ft？"
            })
            .children([(true, "记住并新开 SSH"), (false, "忽略")].into_iter().map(
                |(enable, label)| {
                    div()
                        .id(label)
                        .text_color(rgb(if enable { p.accent } else { p.secondary }))
                        .cursor_pointer()
                        .hover(|d| d.text_color(rgb(p.primary)))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !s.offer_ft() {
                                return;
                            }
                            let Some(d) = s.desk() else {
                                return;
                            };
                            let host = d.host.clone();
                            if let Some(d) = s.tabs[s.active].desk_mut() {
                                d.retry_ft = false;
                            }
                            s.board.seen.insert(host);
                            s.board.tip = None;
                            if enable {
                                s.toggle_auto_ft(true, cx);
                            }
                            cx.notify();
                        }))
                },
            ))
    }
    pub(crate) fn can_enable_ft(&self) -> bool {
        self.welcome.is_none()
            && matches!(
                self.tabs.get(self.active).map(|t| &t.content),
                Some(Content::Shell(sh)) if sh.desk.is_some() && !sh.term.exited()
            )
    }

    pub(crate) fn confirm_ft(&mut self, cx: &mut Context<Self>) {
        if self.can_enable_ft()
            && self.prompt.is_none()
            && self.picker.is_none()
            && let Content::Shell(sh) = &self.tabs[self.active].content
        {
            self.prompt = Some(Prompt {
                mode: Mode::EnableFt(Rc::downgrade(&sh.id)),
                value: "加载随应用提供的 forgeterm.bash，定义 ft 并接入提示符。使用 base64 和 gzip 解压，命令可能进入 Shell 历史。".into(),
            });
            cx.notify();
        }
    }

    pub(crate) fn start_ft(&mut self, id: Weak<()>) {
        if let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
            && sh.desk.is_some()
            && id.ptr_eq(&Rc::downgrade(&sh.id))
            && !sh.term.exited()
            && sh
                .term
                .send(format!("{}\r", ft_bootstrap::session_command()).as_bytes())
        {
            if let Some(d) = &mut sh.desk {
                d.retry_ft = false;
                self.board.seen.insert(d.host.clone());
            }
            self.status = "已发送 · 在项目目录中使用 ft . 打开".into();
        } else {
            self.status = "会话已变化或忙，未发送".into();
        }
    }
    pub(crate) fn indicators(&self, separate_index: bool) -> Option<String> {
        let i = self.desk_index()?;
        let Content::Shell(sh) = &self.tabs[i].content else {
            return None;
        };
        let d = sh.desk.as_deref()?;
        if sh.term.exited() {
            return Some("SSH 离线 · 缓冲保留".into());
        }
        let ft = if d.ft_seen {
            "ft 就绪"
        } else if sh.term.working_directory().is_some() {
            "ft 待验证"
        } else {
            "ft 未确认"
        };
        let save = if self.fast_save_enabled(i) {
            "原位备份"
        } else {
            "原位关闭"
        };
        if separate_index {
            return Some(format!("SSH · {ft} · {save}"));
        }
        let label = d
            .index
            .label(d.bound_project())
            .unwrap_or_else(|| d.clangd.label());
        Some(format!("SSH · {ft} · {save} · {label}"))
    }
    // A focused SSH tab (or its editor) always wins. Other panes can
    // bookmark a project only when there is one unambiguous visible owner.
    pub(crate) fn board_desk(&self) -> Option<&bridge::Desk> {
        if let Some(d) = self.desk() {
            return Some(d);
        }
        let mut found: Option<&bridge::Desk> = None;
        for i in self.visible_all().into_iter().flatten() {
            let tab = self.tabs.get(i)?;
            let d = match &tab.content {
                Content::Shell(_) => tab.desk(),
                Content::Graph(_) => None,
                Content::Code(e) => e.origin.peer().and_then(|(file, owner)| {
                    self.tabs
                        .iter()
                        .filter_map(Tab::desk)
                        .find(|d| d.host == file.host && d.owner().ptr_eq(owner))
                }),
            };
            if let Some(d) = d.filter(|d| d.scope.is_some()) {
                if found.is_some_and(|prev| !prev.owner().ptr_eq(&d.owner())) {
                    return None;
                }
                found = Some(d);
            }
        }
        found
    }
    fn board_key(&self) -> Option<(Weak<()>, String)> {
        let d = self.board_desk()?;
        Some((
            d.owner(),
            format!("{}\n{}", d.host, d.scope.as_ref()?.root()),
        ))
    }
    fn capture_board(&self, owner: &Weak<()>, key: &str) -> Result<Snapshot, String> {
        let ty = self.prefs.ty;
        let section = match self.panels.section {
            Section::Sessions => 0,
            Section::Remote => 1,
            Section::Project => 2,
            Section::Tools => 3,
            Section::Git => 2,
        };
        let plan = Plan::capture(
            &panes::keys(&self.tabs, owner, key),
            self.split.as_ref(),
            self.active,
            self.layout.maximized,
        )?;
        Ok(Snapshot {
            percent: self.split_ratio(),
            tree: section
                | (u8::from(self.panels.sidebar_hidden) << 2)
                | (u8::from(self.panels.right_tools) << 3),
            tab: if ty.auto_indent {
                0
            } else {
                ty.tab_width as u8 + if ty.spaces { 10 } else { 0 }
            },
            panes: Saved::Exact(plan),
        })
    }

    fn legacy_board(
        &self,
        owner: &Weak<()>,
        split: u8,
        serial: &str,
        pct: u8,
    ) -> Result<Placement, String> {
        use tiles::Tree;
        let shell = self
            .tabs
            .iter()
            .position(|t| t.desk().is_some_and(|d| d.owner().ptr_eq(owner)))
            .ok_or(BAD)?;
        let code = || {
            let linked = |i: usize| matches!(&self.tabs[i].content,Content::Code(e) if e.origin.peer().is_some_and(|(_,id)|id.ptr_eq(owner)));
            [Some(self.active), self.peer_index()]
                .into_iter()
                .flatten()
                .chain(0..self.tabs.len())
                .find(|&i| linked(i))
                .ok_or("请先打开本项目关联的代码文件，再恢复旧版布局")
        };
        let tree = if split == 0 {
            Tree::Leaf(shell)
        } else if serial.is_empty() {
            Tree::pair(shell, code()?, split == 2, pct)
        } else {
            let port = self.tabs.iter().position(|t| t.name==serial &&
                matches!(&t.content,Content::Shell(sh) if sh.term.serial_log().is_some()&&!sh.term.exited()))
                .ok_or_else(||format!("请先手动连接 {serial}，再恢复旧版布局"))?;
            if split == 3 {
                Tree::branch(
                    Tree::Leaf(code()?),
                    Tree::pair(shell, port, true, 50),
                    false,
                    pct,
                )
            } else {
                Tree::pair(shell, port, split == 2, pct)
            }
        };
        let active = if tree.contains(self.active) {
            self.active
        } else {
            shell
        };
        Ok(Placement {
            tree,
            active,
            maximized: false,
        })
    }

    fn restore_board(
        &mut self,
        snapshot: Snapshot,
        owner: &Weak<()>,
        key: &str,
    ) -> Result<(), String> {
        // Resolve the entire layout before mutating the current view.
        let placement = match &snapshot.panes {
            Saved::Legacy { split, serial } => {
                self.legacy_board(owner, *split, serial, snapshot.percent)?
            }
            Saved::Exact(plan) => plan.resolve(&panes::keys(&self.tabs, owner, key))?,
        };
        self.blur_drawer_filter();
        if let Some((label, host)) = self.tabs.iter().find_map(|t| {
            let d = t.desk()?;
            d.owner().ptr_eq(owner).then_some((&t.name, &d.host))
        }) {
            self.hub.expand_for_host(label, host);
        }
        self.single();
        if matches!(placement.tree, tiles::Tree::Cut { .. }) {
            self.split = Some(placement.tree);
        }
        self.select(placement.active);
        self.layout.maximized = placement.maximized;
        self.board.ratio = snapshot.percent as i8 - 50;
        if matches!(snapshot.panes, Saved::Legacy { .. }) {
            self.panels.sidebar_hidden = snapshot.tree == 0;
            self.panels.section = if snapshot.tree == 1 {
                Section::Remote
            } else {
                Section::Sessions
            };
        } else {
            self.panels.sidebar_hidden = snapshot.tree & 4 != 0;
            self.panels.right_tools = snapshot.tree & 8 != 0;
            if self.panels.right_tools {
                self.panels.shortcut_rail = false;
            }
            self.panels.section = match snapshot.tree & 3 {
                1 => Section::Remote,
                2 => Section::Project,
                3 => Section::Tools,
                _ => Section::Sessions,
            };
        }
        if !self.config_file.manages(appearance::Choice::AutoIndent) {
            self.prefs.ty.auto_indent = snapshot.tab == 0;
            if snapshot.tab != 0 {
                self.prefs.ty.tab_width = (snapshot.tab % 10) as usize;
                self.prefs.ty.spaces = snapshot.tab > 10;
            }
        }
        self.layout.reveal_layout = true;
        Ok(())
    }

    pub(crate) fn board_snapshot(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some((owner, key)) = self.board_key() else {
            self.status = "请先用 Ctrl+Shift+E 确认项目".into();
            return;
        };
        if self.board.busy || self.jobs.operation.is_some() || self.prompt.is_some() {
            self.status = "请等待当前操作完成".into();
            return;
        }
        let id = key.clone();
        let write = match save.then(|| self.capture_board(&owner, &key)).transpose() {
            Ok(data) => data,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        self.board.busy = true;
        let ticket = (!save).then(|| self.ticket("正在读取项目布局…"));
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Snapshot::access(&layout::config_directory()?, &id, write) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.board.busy = false;
                if let Some(ticket) = ticket {
                    if ticket.upgrade().is_none() {
                        return;
                    }
                    s.jobs.operation = None;
                }
                if s.prompt.is_some()
                    || s.picker.is_some()
                    || s.welcome.is_some()
                    || s.jobs.operation.is_some()
                {
                    return;
                }
                if !s
                    .board_key()
                    .is_some_and(|(o, k)| o.ptr_eq(&owner) && k == key)
                {
                    if !save {
                        s.status = "项目已变化，未恢复布局".into();
                        cx.notify();
                    }
                    return;
                }
                s.status = match result {
                    Err(e) => e,
                    Ok(_) if save => "已记住当前主机和项目的布局".into(),
                    Ok(snapshot) => match s.restore_board(snapshot, &owner, &key) {
                        Ok(()) => "已恢复本窗口的项目布局及缩进".into(),
                        Err(e) => e,
                    },
                };
                cx.notify();
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    use super::{Board, Saved, Snapshot, needs_preview, preview, split_commands};
    #[test]
    fn paste_shows_whole_lines_and_blocks_hidden_controls() {
        assert!(!needs_preview("中文"));
        assert!(needs_preview("a\r\nb"));
        assert!(needs_preview("a\u{202e}b"));
        assert!(preview("a\r\nb\n").contains("3 行"));
        assert!(preview("\x1b[31m").contains("已阻止"));
    }
    #[test]
    fn paste_lines_ticket_cancels_supersedes_and_finishes_cleanly() {
        let mut board = Board::default();
        assert!(!board.paste_lines_active());
        assert!(!board.cancel_paste_lines());

        let first = board.begin_paste_lines();
        assert!(board.paste_lines_active());
        assert!(first.upgrade().is_some());

        let second = board.begin_paste_lines();
        assert!(first.upgrade().is_none());
        assert!(second.upgrade().is_some());

        // Finishing an outdated ticket never clears the active one.
        board.finish_paste_lines(&first);
        assert!(board.paste_lines_active());

        assert!(board.cancel_paste_lines());
        assert!(!board.paste_lines_active());
        assert!(second.upgrade().is_none());
        assert_eq!(split_commands("echo 1\r\necho 2\n\n"), ["echo 1", "echo 2"]);
    }
    #[test]
    fn no_paths_or_commands_in_board_file() {
        let mut data = Snapshot {
            percent: 65,
            tree: 1,
            tab: 18,
            panes: Saved::Legacy {
                split: 1,
                serial: "COM4 115200".into(),
            },
        };
        let mut bytes = data.bytes();
        assert_eq!(Snapshot::parse(&bytes).unwrap(), data);
        bytes[7] ^= 1;
        assert!(Snapshot::parse(&bytes).is_err());
        data.panes = Saved::Legacy {
            split: 1,
            serial: "x\rstart".into(),
        };
        assert!(Snapshot::parse(&data.bytes()).is_err());
    }
}

impl bridge::Desk {
    pub(crate) fn check_ft_output(&mut self, frame: &Frame) {
        let Some((_, y)) = frame.cursor else { return };
        let missing = frame.lines.iter().take(y + 1).rev().take(3).any(|line| {
            if !line.iter().any(|r| {
                r.text.contains("found") || r.text.contains("未找到") || r.text.contains("找不到")
            }) {
                return false;
            }
            let text = line.iter().map(|r| r.text.as_str()).collect::<String>();
            let msg = text.trim();
            [
                "ft: command not found",
                "ft: 未找到命令",
                "ft: 找不到命令",
                "command not found: ft",
            ]
            .iter()
            .any(|s| {
                msg.strip_suffix(s)
                    .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(": "))
            })
        });
        // A terminal can request a hint, never authorize a shell command.
        if missing && !self.missing_ft {
            self.ft_seen = false;
            self.retry_ft = true;
        }
        self.missing_ft = missing;
    }
}
#[cfg(test)]
mod missing_tests {
    use crate::Frame;
    use crate::bridge;
    #[test]
    fn missing_ft_only_offers_a_per_session_retry() {
        let mut d = bridge::Desk::new("test".into());
        let mut f = Frame {
            cursor: Some((0, 1)),
            lines: vec![
                vec![forge_terminal::Run {
                    text: "bash: ft: command not found".into(),
                    ..Default::default()
                }],
                vec![],
            ],
            ..Default::default()
        };
        d.check_ft_output(&f);
        assert!(d.retry_ft && !d.ft_seen);
        d.retry_ft = false;
        d.check_ft_output(&f);
        assert!(!d.retry_ft);
        f.lines[0][0].text = "notft: command not found".into();
        d.check_ft_output(&f);
        assert!(!d.retry_ft);
    }
}
