//! Transient panels own their request generation. Switching tabs or closing
//! a panel invalidates the outstanding response without blocking the UI.
use super::*;
use forge_remote::{
    browser,
    profiles::{self, Profile},
};
pub enum Choices {
    Symbols(Box<language::index::Symbols>),
    RemoteHits(agent::Results),
    Launch(debug::Confirm),
    Trust(language::Permission),
    Definitions(language::Targets),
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
            Choices::Trust(_) | Choices::Launch(_) => 2,
            Choices::Definitions(targets) => targets.entries.len(),
            Choices::RemoteHits(results) => results.report.hits.len(),
            Choices::Symbols(results) => results.hits.items.len(),
            Choices::Hosts(list) => list.len(),
            Choices::Transfers(rows) => rows.len(),
            Choices::Files { entries, .. } => entries.len() + 1,
            Choices::Completions { items, .. } => items.len(),
        }
    }
    pub fn title(&self) -> String {
        match &self.items {
            Choices::Trust(prompt) => prompt.title(),
            Choices::Launch(_) => "调试将以当前用户权限运行下列程序，仅运行可信文件".into(),
            Choices::Definitions(targets) => targets.title(),
            Choices::RemoteHits(results) => results.title(),
            Choices::Symbols(results) => results.title(),
            Choices::Transfers(_) => "传输队列   ·   Delete 取消等待项".into(),
            Choices::Hosts(_) => "收藏会话   ·   Enter 连接   ·   Delete 移除".into(),
            Choices::Files { host, dir, .. } => format!("SFTP   {host}   /   {dir}"),
            Choices::Completions { .. } => "CSS 补全   ·   Tab 或 Enter 应用".into(),
        }
    }
    pub fn label(&self, n: usize) -> (String, String) {
        match &self.items {
            Choices::Trust(prompt) => prompt.label(n),
            Choices::Launch(_) => {
                if n == 0 {
                    ("取消".into(), "Esc".into())
                } else {
                    ("启动调试".into(), "Enter".into())
                }
            }
            Choices::Definitions(targets) => targets.label(n),
            Choices::RemoteHits(results) => results.label(n),
            Choices::Symbols(results) => results.label(n),
            Choices::Transfers(rows) => (rows[n].label.clone(), rows[n].state.into()),
            Choices::Hosts(list) => {
                let p = &list[n];
                (
                    format!(
                        "{}    {}    {}",
                        p.name,
                        p.group.as_deref().unwrap_or("未分组"),
                        p.destination
                    ),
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
    if value.contains(char::is_control) {
        return Err("收藏不能包含控制字符".into());
    }
    let (name, host) = value
        .trim()
        .split_once('|')
        .ok_or("请用 | 分隔收藏名称与地址")?;
    let (host, group) = match host.split_once('|') {
        Some((host, path)) => {
            profiles::validate_group(path.trim())?;
            (host, Some(path.trim().to_owned()))
        }
        None => (host, None),
    };
    Ok(Profile {
        settings: Default::default(),
        name: name.trim().into(),
        destination: host.trim().into(),
        sftp,
        group,
    })
}
impl Workspace {
    pub fn dismiss(&mut self) {
        self.jobs.language_worker.cancel();
        self.picker = None;
        self.jobs.operation = None;
        self.jobs.operation_started = None;
    }
    pub fn ticket(&mut self, status: &str) -> std::sync::Weak<()> {
        self.dismiss();
        self.status = status.into();
        let key = std::sync::Arc::new(());
        let ticket = std::sync::Arc::downgrade(&key);
        self.jobs.operation = Some(key);
        self.jobs.operation_started = Some(std::time::Instant::now());
        ticket
    }
    pub fn profile_list(&mut self, result: Result<Vec<Profile>, String>) {
        if let Ok(list) = &result {
            self.saved.install(list.clone());
        }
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
    pub fn store_sftp_profile(&mut self, value: &str) {
        let result = parse_profile(value, true).and_then(|mut profile| {
            if profile.group.is_none() {
                profile.group.clone_from(&self.saved.target);
            }
            profiles::add(profile)
        });
        if result.is_err() {
            self.prompt = Some(Prompt {
                mode: Mode::AddSftp,
                value: value.into(),
            });
        } else {
            self.saved.set_filter(String::new());
        }
        self.profile_list(result);
    }
    pub(crate) fn connect_profile(&mut self, item: &Profile, cx: &mut Context<Self>) {
        if item.sftp {
            self.browse(item.destination.clone(), ".".into(), cx);
        } else {
            self.launch_session_with_term(
                item.name.clone(),
                item.settings.command(&item.destination),
                Some((item.destination.clone(), bridge::Protocol::Ssh)),
                &item.settings.terminal,
                cx,
            );
        }
    }
    pub fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(p) = self.picker.take() else { return };
        if index >= p.len() {
            return;
        }
        self.status.clear();
        match p.items {
            Choices::Launch(request) => {
                if index == 1 {
                    self.start_debug(request, cx);
                }
            }
            Choices::Trust(prompt) => {
                if index == 1 {
                    prompt.allow(self, cx);
                }
            }
            Choices::Definitions(targets) => self.jump_to_target(targets, index, cx),
            Choices::RemoteHits(results) => self.jump_remote(results, index, cx),
            Choices::Symbols(results) => self.pick_symbol(*results, index, cx),
            Choices::Transfers(rows) => {
                self.status = if rows[index].state == "失败"
                    && !rows[index].label.starts_with("传输失败")
                {
                    format!("传输失败 · {}", rows[index].label)
                } else {
                    rows[index].label.clone()
                };
                self.picker = Some(Picker {
                    items: Choices::Transfers(rows),
                    selected: index,
                });
            }
            Choices::Hosts(list) => self.connect_profile(&list[index], cx),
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
                        e.reveal(self.grid, &self.prefs);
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
            "enter" if idx < p.len() => self.pick(idx, cx),
            "tab" if matches!(&p.items, Choices::Completions { .. }) && idx < p.len() => {
                self.pick(idx, cx)
            }
            "tab" => p.selected = if idx >= last { 0 } else { idx + 1 },
            "backtab" => p.selected = idx.checked_sub(1).unwrap_or(last),
            "e" => self.edit_remote(idx, cx),
            "l" if matches!(&p.items, Choices::Files { .. }) => {
                if let Choices::Files { host, dir, entries } = &p.items
                    && let Some(file) = idx.checked_sub(1).and_then(|i| entries.get(i))
                    && !file.is_dir
                {
                    let file = RemoteFile {
                        host: host.clone(),
                        path: format!("{dir}/{}", file.name),
                    };
                    self.open_log(file, cx);
                } else {
                    self.status = "请选择普通文件查看日志".into();
                }
            }
            "f" if matches!(&p.items, Choices::Files { .. }) => {
                if matches!(&p.items,Choices::Files {dir,..} if dir==".") {
                    self.status = "请进入项目子目录再搜索，登录目录不允许整盘扫描".into();
                } else if let Some(panel) = self.picker.take() {
                    self.dismiss();
                    self.status.clear();
                    self.ask(Mode::AgentSearch(Box::new(agent::Search::Files(panel))));
                }
            }
            "s" if matches!(&p.items, Choices::Files { .. }) => {
                self.status = self.jobs.file_worker.toggle_sort(p).into();
            }
            "n" if matches!(&p.items, Choices::Files { .. }) => {
                if let Some(panel) = self.picker.take() {
                    self.dismiss();
                    self.status.clear();
                    self.ask(Mode::Mkdir(Box::new(panel)));
                }
            }
            "d" if matches!(&p.items, Choices::Files { .. }) => self.disconnect_files(cx),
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
            "delete" if idx < p.len() => {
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
        assert_eq!(p.group, None);
        let grouped = parse_profile("开发板 | board | RK3566/开发板", false).unwrap();
        assert_eq!(grouped.destination, "board");
        assert_eq!(grouped.group.as_deref(), Some("RK3566/开发板"));
        for invalid in [
            "主机|host|",
            "主机|host|a//b",
            "主机|host|a|b",
            "主机|host|a/..",
            "主机|host|a\tb",
        ] {
            assert!(parse_profile(invalid, false).is_err());
        }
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
