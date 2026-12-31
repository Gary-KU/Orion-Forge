//! A capped, cancellable local walk or the exact remote folder already displayed.
//! Never feed a typed path to a filesystem or an SSH command.
use super::*;
use crate::files::Request;
use forge_remote::browser::{ProjectRoot, ReadSession};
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
struct RemoteTree {
    host: String,
    owner: Weak<()>,
    generation: Weak<()>,
    project: ProjectRoot,
    paths: Vec<String>,
}
pub(crate) struct Files {
    root: PathBuf,
    remote: Option<Remote>,
    remote_tree: Option<RemoteTree>,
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
pub(crate) fn split_leaf_parent(path: &str) -> (&str, Option<&str>) {
    let trimmed = path.strip_suffix(['/', '\\']).unwrap_or(path);
    let Some((parent, leaf)) = trimmed.rsplit_once(['/', '\\']) else {
        return (path, None);
    };
    if leaf.is_empty() {
        return (path, None);
    }
    let leaf_with_sep = path.get(parent.len() + 1..).unwrap_or(leaf);
    let parent = if parent.is_empty() {
        path.get(..1)
    } else {
        Some(parent)
    };
    (leaf_with_sep, parent)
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
type ScanResult = (Vec<(String, usize)>, Vec<String>, bool);

fn scan_project(
    session: &mut ReadSession,
    project: &ProjectRoot,
    start: &str,
    stop: &AtomicBool,
) -> Result<ScanResult, String> {
    // Keep this bounded like the local quick-open walk. Prefer depth-first
    // order from the displayed directory so neighboring driver files appear
    // before unrelated top-level Android trees.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut pending = VecDeque::from([start.to_owned()]);
    let mut visited = 0usize;
    let mut partial = false;
    let mut items = Vec::new();
    let mut paths = Vec::new();
    let root = project.path();
    while let Some(dir) = pending.pop_back() {
        if stop.load(Ordering::Acquire) || std::time::Instant::now() >= deadline {
            partial = true;
            break;
        }
        if visited >= 192 {
            partial = true;
            break;
        }
        visited += 1;
        let entries = match session.project_list(project, &dir) {
            Ok(entries) => entries,
            Err(error) => {
                if dir == start {
                    return Err(error);
                }
                partial = true;
                continue;
            }
        };
        let mut children = Vec::new();
        for entry in entries {
            let path = if dir == "/" {
                format!("/{}", entry.name)
            } else {
                format!("{dir}/{}", entry.name)
            };
            if entry.is_dir {
                let name = entry.name.as_str();
                if matches!(name, "out" | "prebuilts" | "node_modules" | "build")
                    || name.starts_with("out_")
                {
                    partial = true;
                    continue;
                }
                children.push(path);
            } else if paths.len() < 4096 {
                let label = path
                    .strip_prefix(root)
                    .map(|tail| tail.trim_start_matches('/').to_owned())
                    .filter(|tail| !tail.is_empty())
                    .unwrap_or_else(|| path.clone());
                let index = paths.len();
                paths.push(path);
                items.push((label, index));
            } else {
                partial = true;
            }
        }
        for child in children.into_iter().rev() {
            if pending.len() < 192 {
                pending.push_back(child);
            } else {
                partial = true;
            }
        }
    }
    Ok((items, paths, partial))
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
        if self.jobs.operation.is_some() {
            self.status = "请先完成当前操作".into();
            return;
        }
        let mut files = Files {
            root: self.cwd.clone(),
            remote: None,
            remote_tree: None,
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
            files.remote = Some((d.owner(), folder.clone()));
            let project = d.bound_project().cloned();
            let host = d.host.clone();
            let owner = d.owner();
            let generation = d.index.binding_id();
            let start = folder.path.clone();
            let stop = files.stop.clone();
            self.ask(Mode::Quick(files));
            if let Some(project) = project
                && project.contains(&start)
            {
                let project_scan = project.clone();
                let stop_scan = stop.clone();
                self.file_request_with_context(
                    Request::Read,
                    "正在列出远程项目…   Esc 取消",
                    move |session| scan_project(session, &project_scan, &start, &stop_scan),
                    move |s, result, cx| {
                        let mut message = None;
                        if let Some(Prompt {
                            mode: Mode::Quick(files),
                            ..
                        }) = &mut s.prompt
                            && Arc::ptr_eq(&files.stop, &stop)
                        {
                            match result {
                                Ok((items, paths, partial)) => {
                                    let count = items.len();
                                    files.remote = None;
                                    files.remote_tree = Some(RemoteTree {
                                        host,
                                        owner,
                                        generation,
                                        project,
                                        paths,
                                    });
                                    files.items = items;
                                    files.limited = partial;
                                    files.selected = 0;
                                    message = Some(format!(
                                        "远程项目快开：{count} 个文件{}",
                                        if partial {
                                            " · 结果已截断，可缩小当前目录"
                                        } else {
                                            ""
                                        }
                                    ));
                                }
                                Err(error) => {
                                    message = Some(format!("远程项目列表失败：{error}"));
                                }
                            }
                        }
                        if let Some(message) = message {
                            s.status = message;
                        }
                        cx.notify();
                    },
                    cx,
                );
                cx.notify();
                return;
            }
            cx.notify();
            return;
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
        if let Some(tree) = &files.remote_tree {
            let Some(path) = tree.paths.get(*index).cloned() else {
                return;
            };
            let current = self.desk().is_some_and(|d| {
                d.host == tree.host
                    && d.owner().ptr_eq(&tree.owner)
                    && d.index.binding_id().ptr_eq(&tree.generation)
                    && d.bound_project() == Some(&tree.project)
            });
            if current {
                let file = RemoteFile {
                    host: tree.host.clone(),
                    path,
                };
                self.read_remote(file, None, cx);
            } else {
                self.status = "远程项目或会话已变化，请重新打开快开面板".into();
            }
        } else if let Some((owner, folder)) = &files.remote {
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
        } else if f.remote_tree.is_some() {
            "远程项目"
        } else if f.remote.is_some() {
            "远程目录"
        } else {
            "本地项目"
        };
        let panel = div()
            .bg(rgb(skin.elevated))
            .rounded(px(crate::view::R_XL))
            .border_1()
            .border_color(rgba(skin.edge))
            .shadow_md()
            .p_3()
            .text_size(px(forge_ui::TEXT_BODY))
            .overflow_hidden()
            .max_h(px(height.max(0.)))
            .child(self.prompt_input(p, "输入文件名或路径片段", cx))
            .child(
                div()
                    .my_2()
                    .text_size(px(forge_ui::TEXT_META))
                    .text_color(rgb(skin.secondary))
                    .child(format!(
                        "{}    {}    ↑ ↓ 选择   Enter 打开{}",
                        heading,
                        hits.len(),
                        if f.limited || hits.len() == LIMIT {
                            "   · 限量显示"
                        } else {
                            ""
                        }
                    )),
            )
            .children(
                hits.iter()
                    .enumerate()
                    .skip(start)
                    .take(n)
                    .map(|(i, &idx)| {
                        let is_selected = i == selected;
                        let (leaf, parent) = split_leaf_parent(&f.items[idx].0);
                        div()
                            .id(("quick", i))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .rounded(px(crate::view::R_SM))
                            .border_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .when(is_selected, |d| {
                                d.bg(rgba(skin.soft))
                                    .border_color(rgba((skin.accent << 8) | 0x99))
                            })
                            .when(!is_selected, |d| {
                                d.border_color(rgba(0))
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(3.))
                                    .h(px(16.))
                                    .rounded_full()
                                    .bg(if is_selected {
                                        rgb(skin.accent)
                                    } else {
                                        rgba(0)
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .when(parent.is_some(), |d| d.max_w(relative(0.65)))
                                            .when(parent.is_none(), |d| d.flex_1())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_color(rgb(skin.primary))
                                            .when(is_selected, |d| {
                                                d.font_weight(FontWeight::MEDIUM)
                                            })
                                            .child(leaf.to_owned()),
                                    )
                                    .when_some(parent, |d, dir| {
                                        d.child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .text_size(px(forge_ui::TEXT_META))
                                                .text_color(rgb(skin.secondary))
                                                .child(dir.to_owned()),
                                        )
                                    }),
                            )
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
    use super::{rank, split_leaf_parent};
    #[test]
    fn file_rank_prefers_leaf_and_rejects_shuffled_names() {
        assert!(rank("rk", "arch/rk3566.dts") < rank("rk", "rk/drivers/foo.c"));
        assert!(rank("dgfo", "drivers/gpu/foo.c").is_some());
        assert_eq!(rank("zfoo", "drivers/foo.c"), None);
    }

    #[test]
    fn split_leaf_parent_preserves_leaf_and_trailing_slash() {
        assert_eq!(
            split_leaf_parent("drivers/gpu/drm/panel.c"),
            ("panel.c", Some("drivers/gpu/drm"))
        );
        assert_eq!(split_leaf_parent("Makefile"), ("Makefile", None));
        assert_eq!(split_leaf_parent("drivers/"), ("drivers/", None));
        assert_eq!(
            split_leaf_parent("vendor/mediatek/"),
            ("mediatek/", Some("vendor"))
        );
        assert_eq!(split_leaf_parent("/init.rc"), ("init.rc", Some("/")));
        assert_eq!(
            split_leaf_parent(r"crates\app\src\quick.rs"),
            ("quick.rs", Some(r"crates\app\src"))
        );
    }

    #[test]
    fn active_selection_indicator_meets_contrast_across_all_themes() {
        for theme in crate::theme::Theme::ALL {
            let p = theme.palette();
            assert!(
                forge_ui::contrast_ratio(p.accent, p.elevated) >= 3.0,
                "{theme:?} accent selection indicator must meet >= 3:1 vs elevated"
            );
        }
    }
}
