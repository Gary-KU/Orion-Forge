//! A layout records where the user was working. Restoration is additive:
//! a running session or an edited buffer is never replaced by a disk read.
use super::*;
use crate::layout::{self, Layout, Location};
use std::path::Path;

const RESTORE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILE: u64 = 16 * 1024 * 1024;

impl Tab {
    pub fn local_key(&self) -> Option<PathBuf> {
        self.local().map(layout::local_key)
    }
    fn local(&self) -> Option<&Path> {
        let Content::Code(e) = &self.content else {
            return None;
        };
        let Origin::Local(path) = &e.origin else {
            return None;
        };
        Some(path)
    }
    fn position(&self) -> Option<Location> {
        let Content::Code(e) = &self.content else {
            return None;
        };
        if e.doc.page().is_some() {
            return None;
        }
        let (row, col) = e.doc.cursor();
        Some(Location {
            path: self.local()?.to_owned(),
            row,
            col,
        })
    }
    pub fn local_document(path: PathBuf, doc: Document) -> Self {
        Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            content: Content::Code(Box::new(Editor {
                log: Default::default(),
                doc,
                folding: Default::default(),
                origin: Origin::Local(path),
                read_id: Rc::new(()),
                jump_mark: None,
                top: 0,
                left: 0,
                wrap_start: 0,
                wrap_column: 0,
                colors: Default::default(),
            })),
        }
    }
}

use crate::tiles::Tree;
fn capture(cwd: &Path, tabs: &[Tab], active: usize, split: Option<&Tree>) -> Layout {
    let mut state = Layout {
        cwd: cwd.to_owned(),
        files: Vec::new(),
        active: 0,
        split: None,
    };
    let mut positions = vec![None; tabs.len()];
    for (i, tab) in tabs.iter().enumerate() {
        if let Some(file) = tab.position() {
            if i == active {
                state.active = state.files.len();
            }
            positions[i] = Some(state.files.len());
            state.files.push(file);
        }
    }
    state.split = split
        .and_then(|t| t.remap(&|i| positions.get(i).copied().flatten()))
        .filter(|t| matches!(t, Tree::Cut { .. }));
    if let Some(t) = &state.split
        && !t.contains(state.active)
    {
        state.active = t.leaves()[0].unwrap();
    }
    state
}

struct Loaded {
    layout: Layout,
    docs: Vec<Option<Document>>,
}

fn load_documents(
    layout: Layout,
    existing: std::collections::HashSet<PathBuf>,
    ticket: std::sync::Weak<()>,
) -> Result<Loaded, String> {
    layout::check_directory(&layout.cwd)?;
    let mut left = RESTORE_BYTES;
    let mut docs = Vec::with_capacity(layout.files.len());
    for loc in &layout.files {
        if ticket.upgrade().is_none() {
            return Err("已取消恢复".into());
        }
        if existing.contains(&layout::local_key(&loc.path)) {
            docs.push(None);
            continue;
        }
        let mut read = || {
            layout::check_existing(&loc.path).ok()?;
            let bytes = loc.path.metadata().ok()?.len();
            if bytes > MAX_FILE || bytes > left {
                return None;
            }
            let doc = Document::open(&loc.path).ok()?;
            if doc.page().is_some() {
                return None;
            }
            // Account for the actual snapshot in case the file grew during I/O.
            let actual = doc.byte_len() as u64;
            left = left.checked_sub(bytes.max(actual))?;
            Some(doc)
        };
        docs.push(read());
    }
    Ok(Loaded { layout, docs })
}

fn merge(tabs: &mut Vec<Tab>, snapshot: Loaded) -> (Option<usize>, Option<Tree>, usize) {
    let Loaded { layout, docs } = snapshot;
    let mut mapped = Vec::with_capacity(docs.len());
    for (loc, doc) in layout.files.into_iter().zip(docs) {
        let key = layout::local_key(&loc.path);
        let existing = tabs
            .iter()
            .position(|tab| tab.local_key().as_ref() == Some(&key));
        let index = existing.or_else(|| {
            let doc = doc?;
            let i = tabs.len();
            tabs.push(Tab::local_document(loc.path, doc));
            Some(i)
        });
        if let Some(i) = index
            && let Content::Code(e) = &mut tabs[i].content
            && !e.doc.dirty()
            && e.doc.page().is_none()
        {
            e.doc.set_cursor(loc.row, loc.col);
        }
        mapped.push(index);
    }
    let active = mapped
        .get(layout.active)
        .copied()
        .flatten()
        .or_else(|| mapped.iter().flatten().next().copied());
    let split = layout
        .split
        .and_then(|t| t.remap(&|i| mapped.get(i).copied().flatten()))
        .filter(|t| matches!(t, Tree::Cut { .. }));
    let active = if let Some(t) = &split {
        active.filter(|&i| t.contains(i)).or(t.leaves()[0])
    } else {
        active
    };
    (active, split, mapped.iter().flatten().count())
}

fn is_same_dir(a: &Path, b: &Path) -> bool {
    layout::local_key(a) == layout::local_key(b)
}

fn should_restore_project(cwd: &Path, file_count: usize, automatic: bool, exe_dir: Option<&Path>) -> bool {
    if !cwd.is_dir() {
        return false;
    }
    if let Some(app_dir) = exe_dir
        && is_same_dir(cwd, app_dir)
    {
        return false;
    }
    !automatic || file_count > 0
}

impl Workspace {
    pub(crate) fn save_resume(&self) -> Result<(), String> {
        layout::save_resume(&capture(
            &self.cwd,
            &self.tabs,
            self.active,
            self.split.as_ref(),
        ))
    }
    pub(crate) fn auto_restore(&mut self, cx: &mut Context<Self>) {
        let ticket = self.ticket("正在读取上次工作区…");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { layout::load_resume() })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                s.status.clear();
                match result {
                    Ok(Some(state)) if s.tabs.is_empty() && s.prompt.is_none() => {
                        let exe_dir = std::env::current_exe()
                            .ok()
                            .and_then(|p| p.parent().map(Path::to_path_buf));
                        if !state.files.is_empty()
                            || should_restore_project(&state.cwd, 0, true, exe_dir.as_deref())
                        {
                            s.restore_layout_inner(state, true, cx);
                        }
                    }
                    Err(e) => s.status = e,
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn save_layout(&mut self, cx: &mut Context<Self>) {
        if self.layout.saving_layout {
            self.status = "正在保存布局".into();
            return;
        }
        let state = capture(&self.cwd, &self.tabs, self.active, self.split.as_ref());
        let count = state.files.len();
        self.layout.saving_layout = true;
        self.status = "正在保存本地布局…".into();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { layout::save(&state) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.layout.saving_layout = false;
                s.status = match result {
                    Ok(()) => {
                        format!("已保存布局  ·  {count} 个本地文件  ·  不含正文、终端和远程连接")
                    }
                    Err(err) => err,
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn review_layout(&mut self, cx: &mut Context<Self>) {
        if self.layout.saving_layout {
            self.status = "请等待布局保存完成".into();
            return;
        }
        if self.layout.restoring {
            self.status = "正在结束上次恢复，请稍后重试".into();
            return;
        }
        let ticket = self.ticket("正在读取工作区布局…");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { layout::load() })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                s.status.clear();
                match result {
                    Ok(state) => {
                        let value = format!(
                            "{} 个本地文件   ·   {}",
                            state.files.len(),
                            state.cwd.display()
                        );
                        s.prompt = Some(Prompt {
                            mode: Mode::Restore(Box::new(state)),
                            value,
                        });
                    }
                    Err(err) => s.status = err,
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn restore_layout(&mut self, state: Layout, cx: &mut Context<Self>) {
        self.restore_layout_inner(state, false, cx);
    }

    fn restore_layout_inner(&mut self, state: Layout, automatic: bool, cx: &mut Context<Self>) {
        let ticket = self.ticket("正在恢复工作区…   Esc 取消");
        let existing = self.tabs.iter().filter_map(Tab::local_key).collect();
        self.layout.restoring = true;
        let cancel = ticket.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load_documents(state, existing, cancel) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.layout.restoring = false;
                if ticket.upgrade().is_none() {
                    return;
                }
                s.jobs.operation = None;
                match loaded {
                    Ok(loaded) => {
                        // A layout restores files and a working directory only.
                        // Never carry forward the language server's project grant.
                        s.jobs.language_worker = Default::default();
                        s.navigation = Default::default();
                        let cwd = loaded.layout.cwd.clone();
                        let total = loaded.layout.files.len();
                        let exe_dir = std::env::current_exe()
                            .ok()
                            .and_then(|p| p.parent().map(Path::to_path_buf));
                        let open_tree =
                            should_restore_project(&cwd, total, automatic, exe_dir.as_deref());
                        if open_tree || !automatic {
                            s.cwd = cwd.clone();
                            s.project = project::Project::default();
                        }
                        let (active, split, count) = merge(&mut s.tabs, loaded);
                        if let Some(i) = active {
                            s.single();
                            s.select(i);
                            s.split = split;
                            s.layout.reveal_layout = true;
                        }
                        if open_tree {
                            s.open_project(cwd, cx);
                        }
                        if open_tree {
                            s.status = format!(
                                "已恢复目录和 {count} 个文件  ·  跳过 {} 个  ·  已保留原有标签",
                                total - count
                            );
                        } else if !automatic || count > 0 {
                            s.status = format!(
                                "已恢复 {count} 个文件  ·  跳过 {} 个  ·  已保留原有标签",
                                total - count
                            );
                        } else {
                            s.status.clear();
                        }
                    }
                    Err(err) => s.status = err,
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Tree;
    use super::{Content, Document, Layout, Loaded, Location, RemoteFile, Tab, capture, merge};
    use std::path::Path;
    fn loc(name: &str) -> Location {
        Location {
            path: name.into(),
            row: 1,
            col: 2,
        }
    }
    fn document() -> Document {
        Document::from_remote("abc\n文字行").unwrap()
    }
    #[test]
    fn skipped_files_and_unsaved_edits_do_not_shift_split_target() {
        let mut tabs = vec![Tab::local_document("open.rs".into(), document())];
        if let Content::Code(e) = &mut tabs[0].content {
            e.doc.insert("new");
        }
        let layout = Layout {
            cwd: ".".into(),
            files: vec![loc("gone"), loc("other.rs"), loc("open.rs")],
            active: 1,
            split: Some(Tree::pair(1, 2, false, 50)),
        };
        let loaded = Loaded {
            layout,
            docs: vec![None, Some(document()), Some(document())],
        };
        assert_eq!(
            merge(&mut tabs, loaded),
            (Some(1), Some(Tree::pair(1, 0, false, 50)), 2)
        );
        assert_eq!(tabs[0].position().unwrap().col, 3);
        assert!(tabs[0].dirty());
        assert_eq!(tabs[1].position().unwrap().row, 1);
    }
    #[cfg(windows)]
    #[test]
    fn ordinary_and_verbatim_paths_share_the_dirty_buffer() {
        let mut tabs = vec![Tab::local_document(r"\\?\C:\WORK\a.rs".into(), document())];
        if let Content::Code(e) = &mut tabs[0].content {
            e.doc.insert("dirty");
        }
        let layout = Layout {
            cwd: r"C:\work".into(),
            files: vec![loc("c:/work/A.rs")],
            active: 0,
            split: None,
        };
        let result = merge(
            &mut tabs,
            Loaded {
                layout,
                docs: vec![Some(document())],
            },
        );
        assert_eq!(result, (Some(0), None, 1));
        assert_eq!(tabs.len(), 1);
        assert!(tabs[0].dirty());
    }
    #[test]
    fn cancelled_read_skips_all_file_work() {
        let layout = Layout {
            cwd: std::env::temp_dir(),
            files: vec![loc("missing")],
            active: 0,
            split: None,
        };
        assert!(super::load_documents(layout, Default::default(), std::sync::Weak::new()).is_err());
    }
    #[test]
    fn capture_omits_remote_text_and_remaps_indices() {
        let remote = Tab::from_remote(
            RemoteFile {
                host: "excluded".into(),
                path: "./sensitive".into(),
            },
            "secret".into(),
        )
        .unwrap();
        let tabs = vec![
            remote,
            Tab::local_document("a.rs".into(), document()),
            Tab::local_document("b.rs".into(), document()),
        ];
        let layout = capture(Path::new("."), &tabs, 2, Some(&Tree::pair(2, 1, false, 50)));
        assert_eq!(layout.files.len(), 2);
        assert_eq!(
            (layout.active, layout.split),
            (1, Some(Tree::pair(1, 0, false, 50)))
        );
        assert_eq!(layout.files[0].path, Path::new("a.rs"));
    }

    #[test]
    fn auto_restore_keeps_project_panel_clean_without_files_or_for_exe_dir() {
        let dir = std::env::temp_dir();
        // Auto-restore with 0 files never opens the implicit launch folder.
        assert!(!super::should_restore_project(&dir, 0, true, None));
        // Auto-restore never opens the ForgeTerm installation directory even with files.
        assert!(!super::should_restore_project(&dir, 2, true, Some(&dir)));
        // Manual restore also skips the app install directory.
        assert!(!super::should_restore_project(&dir, 0, false, Some(&dir)));
        // Auto-restore with real project files outside the exe dir still opens the tree.
        assert!(super::should_restore_project(&dir, 1, true, None));
        // Manual restore of a non-exe folder still opens it.
        assert!(super::should_restore_project(&dir, 0, false, None));
        #[cfg(windows)]
        {
            assert!(super::is_same_dir(
                Path::new(r"\\?\D:\App\ForgeTerm"),
                Path::new(r"d:/app/forgeterm/")
            ));
            assert!(!super::is_same_dir(
                Path::new(r"D:\App\ForgeTerm"),
                Path::new(r"D:\App\ForgeTerm2")
            ));
            if let Some(raw) = dir.to_str()
                && !raw.starts_with(r"\\?\")
                && raw.as_bytes().get(1) == Some(&b':')
            {
                let verbatim = std::path::PathBuf::from(format!(r"\\?\{raw}"));
                assert!(!super::should_restore_project(
                    &dir,
                    2,
                    true,
                    Some(&verbatim)
                ));
            }
        }
    }
}
