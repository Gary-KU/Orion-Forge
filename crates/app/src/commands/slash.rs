//! Client-side `/command` palette triggered right inside the shell prompt.
//!
//! Typing `/` opens the popup with ForgeTerm actions; continuing into a real
//! POSIX path (e.g. `/etc/...` or any second `/`) immediately yields back to
//! the remote shell so Linux paths are never hijacked.
use super::*;

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub name: &'static str,
    pub hint: &'static str,
    pub action: SlashAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashAction {
    OpenRemote,
    FindOutput,
    Search,
    QuickFiles,
    GitGraph,
    DevTools,
    SwitchPeer,
    Split(bool),
    SyncInput,
    Zen,
    Timestamps,
    SessionLog,
    Clear,
    Commands,
    Shortcuts,
    Theme,
    Help,
}

pub const ALL: &[Spec] = &[
    Spec {
        name: "/open",
        hint: "打开远程项目",
        action: SlashAction::OpenRemote,
    },
    Spec {
        name: "/find",
        hint: "查找终端输出",
        action: SlashAction::FindOutput,
    },
    Spec {
        name: "/search",
        hint: "全文搜索",
        action: SlashAction::Search,
    },
    Spec {
        name: "/files",
        hint: "快速打开文件",
        action: SlashAction::QuickFiles,
    },
    Spec {
        name: "/git",
        hint: "Git Graph",
        action: SlashAction::GitGraph,
    },
    Spec {
        name: "/tools",
        hint: "远端开发工具",
        action: SlashAction::DevTools,
    },
    Spec {
        name: "/code",
        hint: "终端与代码",
        action: SlashAction::SwitchPeer,
    },
    Spec {
        name: "/split",
        hint: "左右分屏",
        action: SlashAction::Split(false),
    },
    Spec {
        name: "/vsplit",
        hint: "上下分屏",
        action: SlashAction::Split(true),
    },
    Spec {
        name: "/sync",
        hint: "同步输入",
        action: SlashAction::SyncInput,
    },
    Spec {
        name: "/zen",
        hint: "专注模式",
        action: SlashAction::Zen,
    },
    Spec {
        name: "/time",
        hint: "显示/隐藏时间戳",
        action: SlashAction::Timestamps,
    },
    Spec {
        name: "/log",
        hint: "会话日志",
        action: SlashAction::SessionLog,
    },
    Spec {
        name: "/clear",
        hint: "清屏",
        action: SlashAction::Clear,
    },
    Spec {
        name: "/cmd",
        hint: "快捷命令",
        action: SlashAction::Commands,
    },
    Spec {
        name: "/keys",
        hint: "快捷键参考",
        action: SlashAction::Shortcuts,
    },
    Spec {
        name: "/theme",
        hint: "切换主题",
        action: SlashAction::Theme,
    },
    Spec {
        name: "/help",
        hint: "查看所有 /命令",
        action: SlashAction::Help,
    },
];

/// Return true only for a bare slash prefix like `/` or `/op` (never `/bin/ls`).
pub fn is_slash_prefix(prefix: &str) -> bool {
    let Some(rest) = prefix.strip_prefix('/') else {
        return false;
    };
    !rest.contains('/') && !rest.chars().any(char::is_whitespace)
}

pub fn find_exact(cmd: &str) -> Option<&'static Spec> {
    ALL.iter().find(|s| s.name.eq_ignore_ascii_case(cmd))
}

pub fn matching(prefix: &str) -> Vec<&'static Spec> {
    if !is_slash_prefix(prefix) {
        return Vec::new();
    }
    let q = prefix.to_ascii_lowercase();
    let mut hits: Vec<&'static Spec> = ALL.iter().filter(|s| s.name.starts_with(&q)).collect();
    if hits.is_empty() {
        hits = ALL.iter().filter(|s| s.name.contains(&q[1..])).collect();
    }
    hits.truncate(9);
    hits
}

impl Workspace {
    pub(crate) fn run_slash(&mut self, action: SlashAction, cx: &mut Context<Self>) {
        match action {
            SlashAction::OpenRemote => self.act(Action::OpenRemote, cx),
            SlashAction::FindOutput => self.open_term_search(cx),
            SlashAction::Search => {
                let act = if self.desk().is_some() {
                    Action::RemoteSearch
                } else {
                    Action::Search
                };
                self.act(act, cx);
            }
            SlashAction::QuickFiles => self.quick_files(cx),
            SlashAction::GitGraph => self.act(Action::GitGraph, cx),
            SlashAction::DevTools => self.act(Action::DevTools, cx),
            SlashAction::SwitchPeer => self.act(Action::SwitchPeer, cx),
            SlashAction::Split(down) => self.split_here(down),
            SlashAction::SyncInput => self.toggle_broadcast(cx),
            SlashAction::Zen => self.toggle_zen(cx),
            SlashAction::Timestamps => {
                if let Some(Tab {
                    content: Content::Shell(sh),
                    ..
                }) = self.tabs.get(self.active)
                {
                    let enabled = !sh.term.serial_timestamps();
                    if enabled && sh.term.serial_log().is_none() {
                        let _ = sh.term.enable_session_log();
                    }
                    sh.term.set_serial_timestamps(enabled);
                    self.selection = None;
                    self.status = if enabled {
                        "行首显示 UTC 接收时间".into()
                    } else {
                        String::new()
                    };
                }
            }
            SlashAction::SessionLog => {
                if self.can_session_log() {
                    self.open_serial_log();
                } else {
                    self.status = "当前会话不支持会话日志".into();
                }
            }
            SlashAction::Clear => {
                if let Some(Tab {
                    content: Content::Shell(sh),
                    ..
                }) = self.tabs.get_mut(self.active)
                {
                    self.status = if sh.term.clear_view() {
                        "已清屏 · 回滚记录仍可用"
                    } else {
                        "全屏终端程序运行中，未清屏"
                    }
                    .into();
                    self.selection = None;
                }
            }
            SlashAction::Commands => self.show_commands(cx),
            SlashAction::Shortcuts => self.toggle_shortcut_rail(cx),
            SlashAction::Theme => self.cycle_theme(cx),
            SlashAction::Help => {
                self.status =
                    "可用命令：/open /find /search /files /git /tools /code /split /vsplit /sync /zen /time /log /clear /cmd /keys /theme"
                        .into();
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn yields_for_real_posix_paths() {
        assert!(is_slash_prefix("/"));
        assert!(is_slash_prefix("/op"));
        assert!(!is_slash_prefix("/etc/hosts"));
        assert!(!is_slash_prefix("/home/user"));
        assert!(!is_slash_prefix("/open foo"));
        assert!(matching("/etc/hosts").is_empty());
        assert_eq!(matching("/gi").first().map(|s| s.name), Some("/git"));
        assert!(find_exact("/open").is_some());
        assert!(find_exact("/etc").is_none());
    }
}
