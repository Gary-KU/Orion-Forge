//! Per-project layout only. No connection commands, paths to open or grants.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, rc::Weak, time::Duration};

#[derive(Default)]
pub(crate) struct Board {
    ratio: i8,
    seen: HashSet<String>,
    tip: Option<Weak<()>>,
    pub(crate) scroll: Option<crate::input::Glide>,
}
impl Board {
    pub(crate) fn adjust(&mut self, step: i8) {
        self.ratio = (self.ratio + step).clamp(-20, 20);
    }
    pub(crate) fn percent(&self) -> u8 {
        (50 + self.ratio) as u8
    }
}
fn unsafe_control(c: char) -> bool {
    (c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
        || matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}
pub(crate) fn needs_preview(text: &str) -> bool {
    text.chars().any(|c| c.is_control() || unsafe_control(c))
}
pub(crate) fn preview(text: &str) -> String {
    let notice = if text.chars().any(unsafe_control) {
        "已阻止不安全控制符"
    } else {
        "换行可能执行命令"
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
struct Snapshot {
    percent: u8,
    split: u8,
    tree: u8,
    tab: u8,
    serial: String,
}
const BAD: &str = "项目布局受损，已保留原文件";
impl Snapshot {
    fn bytes(&self) -> Vec<u8> {
        let data = format!(
            "board1 {} {} {} {} {}",
            self.percent, self.split, self.tree, self.tab, self.serial
        );
        format!("{data}\n{:x}", Sha256::digest(data.as_bytes())).into_bytes()
    }
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let input = std::str::from_utf8(bytes).map_err(|_| BAD)?;
        let (data, hash) = input.split_once('\n').ok_or(BAD)?;
        if hash != format!("{:x}", Sha256::digest(data.as_bytes())) {
            return Err(BAD.into());
        }
        let mut words = data.splitn(6, ' ');
        if words.next() != Some("board1") {
            return Err(BAD.into());
        }
        let mut next = || words.next().and_then(|w| w.parse::<u8>().ok()).ok_or(BAD);
        let (percent, split, tree, tab) = (next()?, next()?, next()?, next()?);
        let serial = words.next().ok_or(BAD)?;
        if !(20..=80).contains(&percent)
            || split > 3
            || tree > 2
            || !matches!(tab, 0 | 2 | 4 | 8 | 12 | 14 | 18)
            || serial.len() > 48
            || !serial
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ')
        {
            return Err(BAD.into());
        }
        Ok(Self {
            percent,
            split,
            tree,
            tab,
            serial: serial.into(),
        })
    }
    fn access(key: String, write: Option<Self>) -> Result<Self, String> {
        let dir = layout::config_directory()?;
        let _lock = layout::lock(&dir, write.is_some())?;
        let name = format!("board-{:x}.v1", Sha256::digest(key.as_bytes()));
        let before = layout::read_bytes(&dir.join(&name))?;
        let old = before.as_deref().map(Self::parse).transpose()?;
        if let Some(data) = write {
            let bytes = data.bytes();
            Self::parse(&bytes)?;
            layout::commit(&dir, &name, before.as_deref(), &bytes)?;
            Ok(data)
        } else {
            old.ok_or_else(|| "此主机和项目还没有保存布局".into())
        }
    }
}
impl Workspace {
    pub(crate) fn confirm_paste(&mut self, id: Weak<()>, value: &str) {
        if value.chars().any(unsafe_control) {
            self.status = "粘贴已取消，请移除不可见控制符后重试".into();
            return;
        }
        if !matches!(self.tabs.get(self.active).map(|t|&t.content),Some(Content::Shell(sh)) if id.ptr_eq(&Rc::downgrade(&sh.id))&&!sh.term.exited())
        {
            self.status = "目标会话已变化，未发送".into();
            return;
        }
        self.insert(value);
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
    pub(crate) fn indicators(&self) -> Option<String> {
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
            "原位保存（自动备份）"
        } else {
            "修订模式"
        };
        Some(format!("SSH · {ft} · {save} · {}", d.clangd.label()))
    }
    fn board_key(&self) -> Option<(Weak<()>, String)> {
        let d = self.desk()?;
        Some((
            d.owner(),
            format!("{}\n{}", d.host, d.scope.as_ref()?.root()),
        ))
    }
    pub(crate) fn board_snapshot(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some((owner, key)) = self.board_key() else {
            self.status = "请先用 Ctrl+Shift+E 确认项目".into();
            return;
        };
        let id = key.clone();
        let write = save.then(|| {
            let ty = self.prefs.ty;
            let serial = self
                .visible_all()
                .into_iter()
                .flatten()
                .filter_map(|i| self.tabs.get(i))
                .find(|t| matches!(&t.content,Content::Shell(sh) if sh.term.serial_log().is_some()))
                .map(|t| t.name.clone())
                .unwrap_or_default();
            Snapshot {
                percent: self.split_ratio(),
                split: if self.split.is_none() {
                    0
                } else if self.visible_all()[2].is_some() && !serial.is_empty() {
                    3
                } else if self.stack() {
                    2
                } else {
                    1
                },
                tree: if self.sidebar_hidden {
                    0
                } else if self.section == Section::Remote {
                    1
                } else {
                    2
                },
                tab: if ty.auto_indent {
                    0
                } else {
                    ty.tab_width as u8 + if ty.spaces { 10 } else { 0 }
                },
                serial,
            }
        });
        cx.spawn(async move|this,cx|{
            let result=cx.background_executor().spawn(async move{Snapshot::access(id,write)}).await;
            let _=this.update(cx,|s,cx|{
                if !s.board_key().is_some_and(|(o,k)|o.ptr_eq(&owner)&&k==key)||s.appearance_open(){return;}
                match result{
                    Err(e)=>s.status=e,
                    Ok(_) if save=>s.status="已记住当前主机和项目的布局".into(),
                    Ok(snapshot)=>{
                        s.board.ratio=snapshot.percent as i8-50;
                        s.sidebar_hidden=snapshot.tree==0;
                        s.section=if snapshot.tree==1{Section::Remote}else{Section::Sessions};
                        s.prefs.ty.auto_indent=snapshot.tab==0;
                        if snapshot.tab!=0 {s.prefs.ty.tab_width=(snapshot.tab%10) as usize;s.prefs.ty.spaces=snapshot.tab>10;}
                        let serial=snapshot.serial;
                        let other=if snapshot.split==0 {None}else if serial.is_empty(){s.peer_index()}else{
                            s.tabs.iter().position(|t|t.name==serial&&matches!(&t.content,Content::Shell(sh) if sh.term.serial_log().is_some()&&!sh.term.exited()))
                        };
                        s.single();
                        if let Some(j)=other && j!=s.active {
                            let (first,second)=if s.desk_index()==Some(s.active){(s.active,j)}else{(j,s.active)};
                            s.split=Some(tiles::Tree::pair(first,second,snapshot.split==2,snapshot.percent));
                            if snapshot.split==3 && let Some(code)=s.peer_index() && let Some(shell)=s.desk_index(){
                                let editor=if s.active==shell {code}else{s.active};
                                s.split=Some(tiles::Tree::branch(tiles::Tree::Leaf(editor),tiles::Tree::pair(shell,j,true,50),false,snapshot.percent));
                            }
                        }
                        s.reveal_layout=true;
                        s.status=if !serial.is_empty()&&s.split.is_none(){format!("布局已恢复 · 请手动连接 {serial}")}else{"已恢复本窗口的项目布局及缩进".into()};
                    }
                }
                cx.notify();
            });
        }).detach();
    }
}
#[cfg(test)]
mod tests {
    use super::{Snapshot, needs_preview, preview};
    #[test]
    fn paste_shows_whole_lines_and_blocks_hidden_controls() {
        assert!(!needs_preview("中文"));
        assert!(needs_preview("a\r\nb"));
        assert!(needs_preview("a\u{202e}b"));
        assert!(preview("a\r\nb\n").contains("3 行"));
        assert!(preview("\x1b[31m").contains("已阻止"));
    }
    #[test]
    fn no_paths_or_commands_in_board_file() {
        let mut data = Snapshot {
            percent: 65,
            split: 1,
            tree: 1,
            tab: 18,
            serial: "COM4 115200".into(),
        };
        let mut bytes = data.bytes();
        assert_eq!(Snapshot::parse(&bytes).unwrap(), data);
        bytes[7] ^= 1;
        assert!(Snapshot::parse(&bytes).is_err());
        data.serial = "x\rstart".into();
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
