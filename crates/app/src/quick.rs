//! A capped, cancellable local walk or the exact remote folder already displayed.
//! Never feed a typed path to a filesystem or an SSH command.
use super::*;
use std::{
    collections::VecDeque,
    rc::Weak,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
const CAP: usize = 4096;
const LIMIT: usize = 80;
type Remote = (Weak<()>, Rc<bridge::Folder>);
pub(crate) struct Files {
    root: PathBuf,
    remote: Option<Remote>,
    items: Vec<(String, usize)>,
    selected: usize,
    pending: bool,
    limited: bool,
    stop: Arc<AtomicBool>,
}
impl Drop for Files {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn list(root: &std::path::Path, stop: &AtomicBool) -> (Vec<(String, usize)>, bool) {
    let mut dirs = VecDeque::from([PathBuf::new()]);
    let mut results = vec![];
    let mut limited = false;
    let mut visited = 0;
    while let Some(dir) = dirs.pop_front() {
        if stop.load(Ordering::Acquire) || visited >= 128 {
            limited = true;
            break;
        }
        visited += 1;
        let Ok(entries) = forge_project::tree::list(root, &dir, stop) else {
            limited = true;
            continue;
        };
        for entry in entries {
            if entry.is_dir {
                if dirs.len() < 128 {
                    dirs.push_back(entry.relative);
                } else {
                    limited = true;
                }
            } else if let Some(path) = entry.relative.to_str().filter(|s| s.len() <= 1024) {
                results.push((path.to_string(), 0));
                if results.len() >= CAP {
                    return (results, true);
                }
            }
        }
    }
    (results, limited)
}
fn rank(query: &str, label: &str) -> Option<(usize, usize, usize)> {
    if query.is_empty() {
        return Some((0, 0, 0));
    }
    let leaf = label.rsplit(['/', '\\']).next()?;
    let mut needle = query.chars();
    let mut selected = needle.next()?;
    let mut first = None;
    for (i, c) in label.char_indices() {
        if c.eq_ignore_ascii_case(&selected) || c == '\\' && selected == '/' {
            let begin = *first.get_or_insert(i);
            if let Some(next) = needle.next() {
                selected = next;
            } else {
                let bucket = if leaf
                    .get(..query.len())
                    .is_some_and(|x| x.eq_ignore_ascii_case(query))
                {
                    0
                } else if begin >= label.len() - leaf.len() {
                    1
                } else {
                    2
                };
                return Some((bucket, i - begin, label.len()));
            }
        }
    }
    None
}
impl Files {
    pub(crate) fn reset(&mut self) {
        self.selected = 0;
    }
    fn hits(&self, query: &str) -> Vec<usize> {
        let mut hits = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, (name, _))| Some((rank(query.trim(), name)?, i)))
            .collect::<Vec<_>>();
        if hits.len() > LIMIT {
            hits.select_nth_unstable(LIMIT);
            hits.truncate(LIMIT);
        }
        hits.sort_unstable();
        hits.into_iter().map(|(_, i)| i).collect()
    }
}
impl Workspace {
    pub(crate) fn quick_files(&mut self, cx: &mut Context<Self>) {
        if self.operation.is_some() {
            self.status = "请先完成当前操作".into();
            return;
        }
        let mut files = Files {
            root: self.cwd.clone(),
            remote: None,
            items: vec![],
            selected: 0,
            pending: false,
            limited: false,
            stop: Arc::new(AtomicBool::new(false)),
        };
        if self.tabs.get(self.active).is_some_and(|t|t.remote_file().is_some()||t.desk().is_some())
            && !self.desk_index().is_some_and(|i|matches!(&self.tabs[i].content,Content::Shell(sh) if !sh.term.exited()&&!sh.frame.exited)) {
                self.status="原 SSH 已断开 · 请在重连的终端重新确认目录并选择文件".into();
                return;
            }
        if let Some(d) = self.desk() {
            let Some(folder) = d.folder.clone() else {
                self.act(Action::OpenRemote, cx);
                return;
            };
            files.limited = folder.entries.len() > CAP;
            files.items = folder
                .entries
                .iter()
                .take(CAP)
                .enumerate()
                .filter(|(_, e)| forge_project::public_name(&e.name))
                .map(|(i, e)| {
                    (
                        if e.is_dir {
                            format!("{}/", e.name)
                        } else {
                            e.name.clone()
                        },
                        i,
                    )
                })
                .collect();
            files.remote = Some((d.owner(), folder));
        } else {
            let root = files.root.clone();
            files.pending = true;
            let stop = files.stop.clone();
            cx.spawn(async move |this, cx| {
                let signal = stop.clone();
                let (items, limited) = cx
                    .background_executor()
                    .spawn(async move { list(&root, &signal) })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    if let Some(Prompt {
                        mode: Mode::Quick(files),
                        ..
                    }) = &mut s.prompt
                        && Arc::ptr_eq(&files.stop, &stop)
                    {
                        files.pending = false;
                        files.items = items;
                        files.limited = limited;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.ask(Mode::Quick(files));
    }
    pub(crate) fn quick_key(&mut self, k: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let Some(Prompt {
            mode: Mode::Quick(files),
            value,
        }) = &mut self.prompt
        else {
            return false;
        };
        if !matches!(k, "up" | "down" | "tab") {
            return false;
        }
        let n = files.hits(value).len().max(1);
        files.selected = (files.selected.min(n - 1)
            + if k == "up" || (k == "tab" && shift) {
                n - 1
            } else {
                1
            })
            % n;
        cx.notify();
        true
    }
    pub(crate) fn open_quick(&mut self, files: Files, query: &str, cx: &mut Context<Self>) {
        let hits = files.hits(query);
        let Some(&idx) = hits.get(files.selected.min(hits.len().saturating_sub(1))) else {
            self.prompt = Some(Prompt {
                mode: Mode::Quick(files),
                value: query.into(),
            });
            return;
        };
        let (label, index) = &files.items[idx];
        if let Some((owner, folder)) = &files.remote {
            if self.desk().is_some_and(|d| {
                d.owner().ptr_eq(owner)
                    && d.folder
                        .as_ref()
                        .is_some_and(|current| Rc::ptr_eq(current, folder))
            }) && self.desk_index().is_some_and(
                |i| matches!(&self.tabs[i].content,Content::Shell(sh) if !sh.term.exited()),
            ) {
                self.open_entry(folder, *index, cx);
            } else {
                self.status = "远程目录或会话已变化，请重新打开快开面板".into();
            }
        } else if self.cwd == files.root {
            self.open_checked(files.root.join(label), None, Some(files.root.clone()), cx);
        }
    }
    pub(crate) fn quick_panel(
        &self,
        p: &Prompt,
        f: &Files,
        room: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let hits = f.hits(&p.value);
        let selected = f.selected.min(hits.len().saturating_sub(1));
        let n = (((height - 125.) / 30.) as usize).clamp(1, 9);
        let start = selected
            .saturating_sub(n / 2)
            .min(hits.len().saturating_sub(n));
        let heading = if f.pending {
            "正在读取本地项目…"
        } else if hits.is_empty() {
            "无匹配结果"
        } else if f.remote.is_some() {
            "远程目录"
        } else {
            "本地项目"
        };
        let panel = div()
            .bg(rgb(skin.elevated))
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(skin.edge))
            .p_3()
            .text_size(px(13.))
            .overflow_hidden()
            .max_h(px(height.max(0.)))
            .child(self.prompt_input(p, "输入文件名或路径片段", cx))
            .child(div().my_2().text_color(rgb(skin.secondary)).child(format!(
                "{}    {}    ↑ ↓ 选择   Enter 打开{}",
                heading,
                hits.len(),
                if f.limited || hits.len() == LIMIT {
                    "   · 限量显示"
                } else {
                    ""
                }
            )))
            .children(
                hits.iter()
                    .enumerate()
                    .skip(start)
                    .take(n)
                    .map(|(i, &idx)| {
                        div()
                            .id(("quick", i))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .px_2()
                            .rounded(px(4.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .when(i == selected, |d| d.bg(rgb(skin.active)))
                            .hover(|d| d.bg(rgb(skin.hover)))
                            .child(f.items[idx].0.clone())
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(Prompt {
                                    mode: Mode::Quick(f),
                                    ..
                                }) = &mut s.prompt
                                {
                                    f.selected = i;
                                    s.submit(cx);
                                    cx.notify();
                                }
                            }))
                    }),
            );
        self.overlay(room, ((height - 405.) * 0.2).clamp(0., 66.), panel)
    }
}
#[cfg(test)]
mod tests {
    use super::rank;
    #[test]
    fn file_rank_prefers_leaf_and_rejects_shuffled_names() {
        assert!(rank("rk", "arch/rk3566.dts") < rank("rk", "rk/drivers/foo.c"));
        assert!(rank("dgfo", "drivers/gpu/foo.c").is_some());
        assert_eq!(rank("zfoo", "drivers/foo.c"), None);
    }
}
