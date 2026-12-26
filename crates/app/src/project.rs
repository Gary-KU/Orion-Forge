use super::*;
use forge_project::tree::{self, Entry};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod hits;
pub(crate) use hits::{LocalPosition, SearchHit};

const MAX_ROWS: usize = 4096;

pub struct Row {
    pub entry: Entry,
    pub depth: usize,
    pub expanded: bool,
}

struct Loading {
    relative: PathBuf,
    cancel: Arc<AtomicBool>,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub struct Project {
    pub hits: Vec<Arc<SearchHit>>,
    pub rows: Vec<Row>,
    pub has_tree: bool,
    pub show_tree: bool,
    loading: Option<Loading>,
    cancel: Arc<AtomicBool>,
}

impl Project {
    pub fn tree_busy(&self) -> bool {
        self.loading.is_some()
    }

    pub fn loading(&self, relative: &Path) -> bool {
        self.loading
            .as_ref()
            .is_some_and(|l| l.relative == relative)
    }

    fn finish_loading(&mut self, token: &Arc<AtomicBool>) -> bool {
        // A stale callback must not clear the next job, even for the same directory.
        if self
            .loading
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(&job.cancel, token))
        {
            self.loading = None;
            return true;
        }
        false
    }

    pub fn tree_index(&self, relative: &Path) -> Option<usize> {
        self.rows.iter().position(|r| r.entry.relative == relative)
    }

    fn insert(&mut self, relative: &Path, entries: Vec<Entry>) -> Result<(), String> {
        if self.rows.len() + entries.len() > MAX_ROWS {
            return Err("文件树已达 4096 项，请先折叠其他目录".into());
        }
        let (start, depth) = if relative.as_os_str().is_empty() {
            self.has_tree = true;
            self.show_tree = true;
            (0, 0)
        } else {
            let index = self.tree_index(relative).ok_or("目录已关闭")?;
            let parent = &mut self.rows[index];
            if !parent.entry.is_dir || parent.expanded {
                return Err("目录状态已变化".into());
            }
            parent.expanded = true;
            (index + 1, parent.depth + 1)
        };
        self.rows.splice(
            start..start,
            entries.into_iter().map(|entry| Row {
                entry,
                depth,
                expanded: false,
            }),
        );
        Ok(())
    }

    fn collapse(&mut self, index: usize) {
        self.rows[index].expanded = false;
        let depth = self.rows[index].depth;
        let start = index + 1;
        let count = self.rows[start..]
            .iter()
            .take_while(|row| row.depth > depth)
            .count();
        self.rows.drain(start..start + count);
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Workspace {
    pub fn open_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load_tree(path, PathBuf::new(), cx);
    }

    pub fn activate_tree(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.project.rows.get(index) else {
            return;
        };
        let relative = row.entry.relative.clone();
        let (dir, expanded) = (row.entry.is_dir, row.expanded);
        self.prompt = None;
        self.dismiss();
        self.status.clear();
        let cancel = self.project.loading(&relative);
        self.project.loading = None;
        if !dir {
            self.open_checked(self.cwd.join(relative), None, Some(self.cwd.clone()), cx);
        } else if expanded {
            self.project.collapse(index);
            self.paint
                .motion
                .disclose(crate::motion::Branch::Folder(relative), false);
        } else if !cancel {
            self.load_tree(self.cwd.clone(), relative, cx);
        }
        cx.notify();
    }

    fn load_tree(&mut self, root: PathBuf, relative: PathBuf, cx: &mut Context<Self>) {
        let ticket = relative
            .as_os_str()
            .is_empty()
            .then(|| self.ticket("正在打开项目…"));
        let cancel = Arc::new(AtomicBool::new(false));
        self.project.loading = Some(Loading {
            relative: relative.clone(),
            cancel: cancel.clone(),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (base, dir, token) = (root.clone(), relative.clone(), cancel.clone());
            let result = cx
                .background_executor()
                .spawn(async move { tree::list(&base, &dir, &token) })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !s.project.finish_loading(&cancel) {
                    return;
                }
                cx.notify();
                if let Some(ticket) = ticket {
                    if ticket.upgrade().is_none() {
                        return;
                    }
                    s.jobs.operation = None;
                    // Commit a new root only after validation succeeds. The previous
                    // project and open tabs remain usable on a failed directory read.
                    if result.is_ok() {
                        s.jobs.language_worker = Default::default();
                        s.navigation.set_root(root.clone());
                        s.recents.project(&root);
                        s.cwd = root;
                        s.project = Project::default();
                        s.reveal_section(Section::Project);
                    }
                }
                let status = match result {
                    Ok(entries) => {
                        let empty = entries.is_empty();
                        match s.project.insert(&relative, entries) {
                            Err(e) => e,
                            Ok(()) => {
                                if !relative.as_os_str().is_empty()
                                    && s.panels.section == Section::Project
                                {
                                    s.paint
                                        .motion
                                        .disclose(crate::motion::Branch::Folder(relative), true);
                                }
                                if empty {
                                    "没有可见文件".into()
                                } else {
                                    String::new()
                                }
                            }
                        }
                    }
                    Err(e) => e,
                };
                // An expansion may finish while a different command owns the footer.
                if s.jobs.operation.is_none() {
                    s.status = status;
                }
            });
        })
        .detach();
    }

    pub fn search(&mut self, query: String, cx: &mut Context<Self>) {
        self.project.cancel.store(true, Ordering::Release);
        self.project.cancel = Arc::default();
        self.project.hits.clear();
        self.reveal_section(Section::Project);
        self.project.show_tree = false;
        let cancel = self.project.cancel.clone();
        let root = self.cwd.clone();
        self.status = "正在扫描项目…".into();
        cx.spawn(async move |this, cx| {
            let token = cancel.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    forge_project::search(&root, &query, &token).map(|hits| {
                        hits.into_iter()
                            .map(|hit| Arc::new(SearchHit::new(hit, &root, &query)))
                            .collect::<Vec<_>>()
                    })
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                match found {
                    Ok(hits) => {
                        s.status = format!("{} 项结果，最多显示 100 项", hits.len());
                        s.project.hits = hits;
                    }
                    Err(err) => s.status = err,
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Workspace {
    pub fn move_page(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        let Some((page, count)) = e.doc.page() else {
            if matches!(key, "home" | "end") {
                if key == "home" {
                    e.doc.set_cursor(0, 0);
                } else {
                    e.doc.set_cursor(usize::MAX, usize::MAX);
                }
                e.reveal(self.grid, &self.prefs);
            }
            return;
        };
        let next = match key {
            "home" => 0,
            "end" => count - 1,
            "pageup" => page.saturating_sub(1),
            _ => (page + 1).min(count - 1),
        };
        self.page_log(if key == "end" { u64::MAX } else { next }, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Loading, MAX_ROWS, Project};
    use std::{
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            relative: name.into(),
            is_dir,
        }
    }

    #[test]
    fn collapse_removes_descendants_only_and_rejects_late_children() {
        let mut p = Project::default();
        p.insert(Path::new(""), vec![entry("a", true), entry("b", true)])
            .unwrap();
        p.insert(Path::new("a"), vec![entry("a/c", true)]).unwrap();
        p.insert(Path::new("a/c"), vec![entry("a/c/f", false)])
            .unwrap();
        p.insert(Path::new("b"), vec![entry("b/file", false)])
            .unwrap();
        assert_eq!(p.tree_index(Path::new("a/c/f")), Some(2));
        assert!(p.insert(Path::new("a"), vec![]).is_err());
        p.collapse(0);
        assert!(p.insert(Path::new("a/c"), vec![]).is_err());
        assert_eq!(p.tree_index(Path::new("b/file")), Some(2));
        assert!(!p.rows[0].expanded);
        assert!(p.rows[1].expanded);
    }

    #[test]
    fn stale_root_response_cannot_clear_a_new_request_for_the_same_path() {
        let mut p = Project::default();
        let old = Arc::new(AtomicBool::new(false));
        let new = Arc::new(AtomicBool::new(false));
        for cancel in [old.clone(), new.clone()] {
            p.loading = Some(Loading {
                relative: Default::default(),
                cancel,
            });
        }
        assert!(old.load(Ordering::Acquire));
        assert!(!p.finish_loading(&old));
        assert!(p.tree_busy());
        assert!(p.finish_loading(&new));
        assert!(!p.tree_busy());
    }

    #[test]
    fn overflow_keeps_parent_collapsed_and_replacing_project_cancels_jobs() {
        let mut p = Project::default();
        p.insert(Path::new(""), vec![entry("a", true)]).unwrap();
        let entries = (0..MAX_ROWS).map(|_| entry("a/file", false)).collect();
        assert!(p.insert(Path::new("a"), entries).is_err());
        assert_eq!(p.rows.len(), 1);
        assert!(!p.rows[0].expanded);
        let search = p.cancel.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        p.loading = Some(Loading {
            relative: "a".into(),
            cancel: cancel.clone(),
        });
        drop(p);
        assert!(cancel.load(Ordering::Acquire));
        assert!(search.load(Ordering::Acquire));
    }
}
