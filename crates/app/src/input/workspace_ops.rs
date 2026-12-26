//! Ergonomic workspace actions extracted from `input.rs`:
//! - `Alt+O`: C/C++ header ↔ source quick switch
//! - `Ctrl+Alt+S`: opt-in broadcast input across visible split terminal panes
use super::*;
use std::path::Path;

const SOURCE_EXTS: &[&str] = &["c", "cc", "cpp", "cxx"];
const HEADER_EXTS: &[&str] = &["h", "hpp", "hxx"];

pub(crate) fn alternate_extensions(ext: &str) -> Option<&'static [&'static str]> {
    if SOURCE_EXTS.iter().any(|s| ext.eq_ignore_ascii_case(s)) {
        Some(HEADER_EXTS)
    } else if HEADER_EXTS.iter().any(|h| ext.eq_ignore_ascii_case(h)) {
        Some(SOURCE_EXTS)
    } else {
        None
    }
}

pub(crate) fn alternate_candidates(path: &Path) -> Vec<PathBuf> {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return Vec::new();
    };
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let Some(targets) = alternate_extensions(ext) else {
        return Vec::new();
    };
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let to_header = targets == HEADER_EXTS;
    let mut dirs = vec![parent.to_path_buf()];
    if to_header {
        dirs.push(parent.join("include"));
        if let Some(grand) = parent.parent() {
            dirs.push(grand.join("include"));
        }
    } else {
        dirs.push(parent.join("src"));
        if let Some(grand) = parent.parent() {
            dirs.push(grand.join("src"));
        }
    }
    let mut out = Vec::new();
    for dir in dirs {
        for next_ext in targets {
            out.push(dir.join(format!("{stem}.{next_ext}")));
        }
    }
    out
}

pub(crate) fn remote_alternate_match(current: &str, candidate: &str) -> bool {
    let cur = Path::new(current);
    let cand = Path::new(candidate);
    let (Some(cur_ext), Some(cur_stem), Some(cand_ext), Some(cand_stem)) = (
        cur.extension().and_then(|e| e.to_str()),
        cur.file_stem().and_then(|s| s.to_str()),
        cand.extension().and_then(|e| e.to_str()),
        cand.file_stem().and_then(|s| s.to_str()),
    ) else {
        return false;
    };
    let Some(targets) = alternate_extensions(cur_ext) else {
        return false;
    };
    cur_stem == cand_stem
        && targets.iter().any(|t| cand_ext.eq_ignore_ascii_case(t))
        && cur.parent() == cand.parent()
}

impl Workspace {
    pub(crate) fn switch_alternate_file(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Content::Code(ed) = &tab.content else {
            return;
        };
        match &ed.origin {
            Origin::Local(path) => {
                let candidates = alternate_candidates(path);
                if candidates.is_empty() {
                    self.status = "当前文件不是 C/C++ 源文件或头文件".into();
                    return;
                }
                if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
                    self.open(found, cx);
                } else {
                    self.status = "未找到对应的头文件/源文件".into();
                }
            }
            Origin::Remote { file: rf, .. } => {
                let current = rf.path.clone();
                if let Some(index) = self.tabs.iter().enumerate().find_map(|(i, t)| {
                    if i == self.active {
                        return None;
                    }
                    let other = t.remote_file()?;
                    (other.host == rf.host && remote_alternate_match(&current, &other.path))
                        .then_some(i)
                }) {
                    self.select(index);
                } else {
                    self.status = "已打开标签中未找到同名头/源文件（可按 Ctrl+P 快速打开）".into();
                }
            }
            _ => {
                self.status = "当前文件不支持头/源互切".into();
            }
        }
    }

    pub(crate) fn broadcast_shell_count(&self) -> usize {
        if self.split.is_none() {
            return usize::from(matches!(
                self.tabs.get(self.active).map(|t| &t.content),
                Some(Content::Shell(_))
            ));
        }
        self.visible()
            .into_iter()
            .flatten()
            .filter(|&i| {
                matches!(
                    self.tabs.get(i).map(|t| &t.content),
                    Some(Content::Shell(_))
                )
            })
            .count()
    }

    pub(crate) fn toggle_broadcast(&mut self, cx: &mut Context<Self>) {
        if self.interaction.broadcast_input {
            self.interaction.broadcast_input = false;
            self.status = "已关闭同步输入".into();
        } else {
            let count = self.broadcast_shell_count();
            if count < 2 {
                self.status = "需要至少 2 个分屏终端才能开启同步输入".into();
            } else {
                self.interaction.broadcast_input = true;
                self.status = format!("已开启同步输入（{count} 个窗格）· Ctrl+Alt+S 关闭");
            }
        }
        cx.notify();
    }

    pub(crate) fn send_to_shells(&mut self, data: &[u8], raw: bool) -> bool {
        let targets: Vec<usize> = if self.interaction.broadcast_input && self.split.is_some() {
            let list: Vec<usize> = self
                .visible()
                .into_iter()
                .flatten()
                .filter(|&i| {
                    matches!(
                        self.tabs.get(i).map(|t| &t.content),
                        Some(Content::Shell(_))
                    )
                })
                .collect();
            if list.len() < 2 {
                self.interaction.broadcast_input = false;
                vec![self.active]
            } else {
                list
            }
        } else {
            vec![self.active]
        };
        let mut active_ok = false;
        let mut any_ok = false;
        for i in targets {
            if let Some(Tab {
                content: Content::Shell(sh),
                ..
            }) = self.tabs.get_mut(i)
            {
                let ok = if raw {
                    sh.term.send_raw(data)
                } else {
                    sh.term.send(data)
                };
                any_ok |= ok;
                if i == self.active {
                    active_ok = ok;
                }
            }
        }
        if self.interaction.broadcast_input {
            any_ok
        } else {
            active_ok
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn generates_header_and_source_candidates() {
        let cands = alternate_candidates(Path::new("/linux/drivers/net/foo.c"));
        assert!(cands.contains(&PathBuf::from("/linux/drivers/net/foo.h")));
        assert!(cands.contains(&PathBuf::from("/linux/drivers/include/foo.hpp")));
        let rev = alternate_candidates(Path::new("/proj/include/bar.hpp"));
        assert!(rev.contains(&PathBuf::from("/proj/include/bar.cpp")));
        assert!(rev.contains(&PathBuf::from("/proj/src/bar.c")));
        assert!(alternate_candidates(Path::new("/proj/main.rs")).is_empty());
    }

    #[test]
    fn matches_remote_sibling_header_and_source() {
        assert!(remote_alternate_match(
            "/alps/kernel/drivers/ide/ali14xx.c",
            "/alps/kernel/drivers/ide/ali14xx.h"
        ));
        assert!(!remote_alternate_match(
            "/alps/kernel/drivers/ide/ali14xx.c",
            "/alps/kernel/drivers/net/ali14xx.h"
        ));
    }
}
