//! Transient panels own their request generation. Switching tabs or closing
//! a panel invalidates the outstanding response without blocking the UI.
use super::*;
use forge_remote::{
    browser,
    profiles::{self, Profile},
};
use forge_tools::desktop;

enum Response {
    Items(Vec<String>),
    Definition(usize, usize),
}
pub enum Choices {
    Transfers(Vec<transfer::Row>),
    Hosts(Vec<Profile>),
    Files {
        host: String,
        dir: String,
        entries: Vec<browser::Entry>,
    },
    Completions {
        stamp: (u64, usize, usize),
        prefix: usize,
        items: Vec<String>,
    },
}
pub struct Picker {
    pub items: Choices,
    pub selected: usize,
}
impl Picker {
    pub fn new(items: Choices) -> Self {
        Self { items, selected: 0 }
    }
    pub fn len(&self) -> usize {
        match &self.items {
            Choices::Hosts(list) => list.len(),
            Choices::Transfers(rows) => rows.len(),
            Choices::Files { entries, .. } => entries.len() + 1,
            Choices::Completions { items, .. } => items.len(),
        }
    }
    pub fn title(&self) -> String {
        match &self.items {
            Choices::Transfers(_) => "传输队列   ·   Delete 取消等待项".into(),
            Choices::Hosts(_) => "收藏会话   ·   Enter 连接   ·   Delete 移除".into(),
            Choices::Files { host, dir, .. } => format!("SFTP   {host}   /   {dir}"),
            Choices::Completions { .. } => "CSS 补全   ·   Tab 或 Enter 应用".into(),
        }
    }
    pub fn label(&self, n: usize) -> (String, String) {
        match &self.items {
            Choices::Transfers(rows) => (rows[n].label.clone(), rows[n].state.into()),
            Choices::Hosts(list) => {
                let p = &list[n];
                (
                    format!("{}    {}", p.name, p.destination),
                    if p.sftp { "SFTP".into() } else { "SSH".into() },
                )
            }
            Choices::Files { entries, dir, .. } => {
                if n == 0 {
                    return if dir == "." {
                        ("刷新当前目录".into(), "↻".into())
                    } else {
                        ("上级目录".into(), "↑".into())
                    };
                }
                let item = &entries[n - 1];
                if item.is_dir {
                    (format!("{}/", item.name), "打开".into())
                } else {
                    (item.name.clone(), format!("{} B  ↓", item.size))
                }
            }
            Choices::Completions { items, .. } => (items[n].clone(), "LSP".into()),
        }
    }
}
fn parse_profile(value: &str, sftp: bool) -> Result<Profile, String> {
    let (name, host) = value
        .trim()
        .split_once('|')
        .ok_or("请用 | 分隔收藏名称与地址")?;
    Ok(Profile {
        name: name.trim().into(),
        destination: host.trim().into(),
        sftp,
    })
}
impl Workspace {
    pub fn dismiss(&mut self) {
        self.picker = None;
        self.operation = None;
    }
    pub fn ticket(&mut self, status: &str) -> std::sync::Weak<()> {
        self.picker = None;
        self.status = status.into();
        let key = std::sync::Arc::new(());
        let ticket = std::sync::Arc::downgrade(&key);
        self.operation = Some(key);
        ticket
    }
    pub fn profile_list(&mut self, result: Result<Vec<Profile>, String>) {
        match result {
            Err(e) => self.status = e,
            Ok(list) if list.is_empty() => {
                self.status = "暂无收藏。使用「收藏 SSH」或「收藏 SFTP」添加。".into()
            }
            Ok(list) => {
                self.status = format!("共 {} 个收藏会话", list.len());
                self.picker = Some(Picker::new(Choices::Hosts(list)));
            }
        }
    }
    pub fn store_profile(&mut self, value: &str, sftp: bool) {
        self.profile_list(parse_profile(value, sftp).and_then(profiles::add));
    }
    pub fn browse(&mut self, host: String, dir: String, cx: &mut Context<Self>) {
        let ticket = self.ticket("正在读取远程目录…");
        cx.spawn(async move |this, cx| {
            let (h, d) = (host.clone(), dir.clone());
            let result = cx
                .background_executor()
                .spawn(async move { browser::list(&h, &d) })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
                match result {
                    Ok(entries) => {
                        s.status = format!(
                            "{} 项  ·  Enter 下载或进入目录    E 编辑    U 上传    R 刷新",
                            entries.len()
                        );
                        s.picker = Some(Picker::new(Choices::Files { host, dir, entries }));
                    }
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn language(&mut self, definition: bool, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get(self.active)
        else {
            return;
        };
        let text = match e.doc.completion_text() {
            Ok(t) => t,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        let stamp = e.doc.stamp();
        let (_, row, col) = stamp;
        let prefix = desktop::prefix_len(&e.doc.line(row), col);
        let path = e.origin.language_path();
        let ticket = self.ticket("正在查询语言服务器…");
        cx.spawn(async move |this, cx| {
            let reply = cx
                .background_executor()
                .spawn(async move {
                    if definition {
                        desktop::definition(&path, &text, row, col).and_then(|(dest, r, utf16)| {
                            if dest != path {
                                Err("当前仅支持文档内定义跳转".into())
                            } else {
                                Ok(Response::Definition(r, utf16))
                            }
                        })
                    } else {
                        desktop::complete(&path, &text, row, col).map(Response::Items)
                    }
                })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
                let Some(Tab {
                    content: Content::Code(e),
                    ..
                }) = s.tabs.get_mut(s.active)
                else {
                    return;
                };
                if e.doc.stamp() != stamp {
                    s.status.clear();
                    cx.notify();
                    return;
                }
                match reply {
                    Ok(Response::Definition(r, col)) => {
                        s.status = match e.doc.jump_utf16(r, col) {
                            Ok(()) => {
                                e.reveal(s.grid);
                                format!("已定位定义   行 {}   列 {}", r + 1, e.doc.cursor().1 + 1)
                            }
                            Err(err) => err,
                        };
                    }
                    Ok(Response::Items(items)) if !items.is_empty() => {
                        s.status = "选择建议，Esc 取消".into();
                        s.picker = Some(Picker::new(Choices::Completions {
                            stamp,
                            prefix,
                            items,
                        }));
                    }
                    Ok(_) => s.status = "没有合适的补全项".into(),
                    Err(err) => s.status = err,
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(p) = self.picker.take() else { return };
        if index >= p.len() {
            return;
        }
        self.status.clear();
        match p.items {
            Choices::Transfers(rows) => {
                self.status = rows[index].label.clone();
                self.picker = Some(Picker {
                    items: Choices::Transfers(rows),
                    selected: index,
                });
            }
            Choices::Hosts(list) => {
                let item = &list[index];
                if item.sftp {
                    self.browse(item.destination.clone(), ".".into(), cx);
                } else {
                    self.launch_session(
                        item.name.clone(),
                        remote::ssh(&item.destination),
                        true,
                        cx,
                    );
                }
            }
            Choices::Files { host, dir, entries } => {
                if index == 0 {
                    let parent = dir.rsplit_once('/').map_or(".", |(path, _)| path);
                    self.browse(host, parent.to_owned(), cx);
                } else {
                    let item = &entries[index - 1];
                    let path = format!("{dir}/{}", item.name);
                    if item.is_dir {
                        self.browse(host, path, cx);
                    } else {
                        self.download(host.clone(), path, &item.name, cx);
                        self.picker = Some(Picker {
                            items: Choices::Files { host, dir, entries },
                            selected: index,
                        });
                    }
                }
            }
            Choices::Completions {
                stamp,
                prefix,
                items,
            } => {
                if let Some(Tab {
                    content: Content::Code(e),
                    ..
                }) = self.tabs.get_mut(self.active)
                {
                    if e.doc.complete(stamp, prefix, &items[index]) {
                        e.reveal(self.grid);
                    } else {
                        self.status = "文档已变化，已丢弃过期建议".into();
                    }
                }
            }
        }
        cx.notify();
    }
    pub fn picker_key(&mut self, k: &str, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let last = p.len().saturating_sub(1);
        let idx = p.selected;
        match k {
            "up" => p.selected = idx.saturating_sub(1),
            "down" => p.selected = (idx + 1).min(last),
            "pageup" => p.selected = idx.saturating_sub(6),
            "pagedown" => p.selected = (idx + 6).min(last),
            "home" => p.selected = 0,
            "end" => p.selected = last,
            "enter" | "tab" => self.pick(idx, cx),
            "e" => self.edit_remote(idx, cx),
            "r" | "u" => {
                if let Choices::Files { host, dir, .. } = &p.items {
                    let (host, dir) = (host.clone(), dir.clone());
                    if k == "u" {
                        self.choose_upload(host, dir, cx);
                    } else {
                        self.browse(host, dir, cx);
                    }
                }
            }
            "delete" => {
                if let Choices::Transfers(rows) = &p.items {
                    let id = rows[idx].id;
                    self.cancel_waiting(id);
                } else if let Choices::Hosts(hosts) = &p.items {
                    self.prompt = Some(Prompt {
                        mode: Mode::DeleteProfile,
                        value: hosts[idx].name.clone(),
                    });
                    self.dismiss();
                }
            }
            "escape" => {
                self.dismiss();
                self.status.clear();
            }
            _ => {}
        }
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::{Choices, Picker, parse_profile};
    #[test]
    fn format_profile() {
        let p = parse_profile(" 服务器 A | dev@build:22 ", true).unwrap();
        assert_eq!(p.name, "服务器 A");
        assert_eq!(p.destination, "dev@build:22");
        assert!(p.sftp);
        assert!(parse_profile("host", false).is_err());
    }
    #[test]
    fn empty_remote_directory_has_navigation() {
        let p = Picker::new(Choices::Files {
            host: "example".into(),
            dir: "./logs".into(),
            entries: vec![],
        });
        assert_eq!(p.len(), 1);
        assert_eq!(p.label(0).0, "上级目录");
    }
}
