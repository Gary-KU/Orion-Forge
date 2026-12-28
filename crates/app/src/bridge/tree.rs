//! A per-shell, lazily loaded remote directory tree.
use super::{Desk, Entry, Folder, RemoteFile, Tab, Workspace};
use crate::Context;
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

pub(crate) const GUIDE_LEVELS: usize = 8;

#[derive(Clone)]
pub(crate) struct TreeRow {
    pub folder: Rc<Folder>,
    pub index: usize,
    pub depth: usize,
    pub rails: u16,
    pub last: bool,
    pub expanded: bool,
    pub loading: bool,
    pub empty: bool,
}

impl TreeRow {
    pub fn entry(&self) -> &Entry {
        &self.folder.entries[self.index]
    }

    pub fn path(&self) -> String {
        self.folder.child_path(&self.entry().name)
    }
}

type Rows = Rc<Vec<TreeRow>>;

#[derive(Default)]
struct Branch {
    expanded: bool,
    folder: Option<Rc<Folder>>,
    loading: Option<Arc<()>>,
}

#[derive(Default)]
pub(super) struct Tree {
    branches: HashMap<String, Branch>,
    visible: RefCell<Option<(Rc<Folder>, Rows)>>,
}

impl Tree {
    fn rows(&self, root: &Rc<Folder>) -> Rows {
        if let Some((cached_root, rows)) = &*self.visible.borrow()
            && Rc::ptr_eq(cached_root, root)
        {
            return rows.clone();
        }
        let mut rows = Vec::new();
        self.append(root, 0, 0, &mut rows);
        let rows = Rc::new(rows);
        self.visible.replace(Some((root.clone(), rows.clone())));
        rows
    }

    fn append(&self, folder: &Rc<Folder>, depth: usize, rails: u16, rows: &mut Vec<TreeRow>) {
        for (index, entry) in folder.entries.iter().enumerate() {
            let branch = entry
                .is_dir
                .then(|| folder.child_path(&entry.name))
                .and_then(|path| self.branches.get(&path))
                .filter(|branch| branch.expanded);
            let last = index + 1 == folder.entries.len();
            rows.push(TreeRow {
                folder: folder.clone(),
                index,
                depth,
                rails,
                last,
                expanded: branch.is_some(),
                loading: branch.is_some_and(|branch| branch.loading.is_some()),
                empty: branch
                    .and_then(|branch| branch.folder.as_ref())
                    .is_some_and(|folder| folder.entries.is_empty()),
            });
            if let Some(children) = branch.and_then(|branch| branch.folder.as_ref()) {
                let child_rails = if depth > 0 && depth < GUIDE_LEVELS && !last {
                    rails | (1 << (depth - 1))
                } else {
                    rails
                };
                self.append(children, depth + 1, child_rails, rows);
            }
        }
    }

    fn toggle(&mut self, path: &str) -> Option<Arc<()>> {
        self.invalidate();
        let branch = self.branches.entry(path.to_owned()).or_default();
        branch.expanded = !branch.expanded;
        if !branch.expanded {
            branch.loading = None;
            return None;
        }
        if branch.folder.is_some() {
            return None;
        }
        let ticket = Arc::new(());
        branch.loading = Some(ticket.clone());
        Some(ticket)
    }

    /// Expand a remote branch without ever collapsing an already-expanded one.
    /// Returns `(changed, load_ticket)`.
    pub(crate) fn expand_branch(&mut self, path: &str) -> (bool, Option<Arc<()>>) {
        self.invalidate();
        let branch = self.branches.entry(path.to_owned()).or_default();
        if branch.expanded {
            return (false, None);
        }
        branch.expanded = true;
        if branch.folder.is_some() {
            return (true, None);
        }
        let ticket = Arc::new(());
        branch.loading = Some(ticket.clone());
        (true, Some(ticket))
    }

    pub(crate) fn finish_branch(
        &mut self,
        path: &str,
        ticket: &Arc<()>,
        result: Result<Folder, String>,
    ) -> Option<String> {
        self.finish(path, ticket, result)
    }

    fn finish(
        &mut self,
        path: &str,
        ticket: &Arc<()>,
        result: Result<Folder, String>,
    ) -> Option<String> {
        let branch = self.branches.get_mut(path)?;
        if !branch
            .loading
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, ticket))
        {
            return None;
        }
        branch.loading = None;
        let error = match result {
            Ok(folder) => {
                branch.folder = Some(Rc::new(folder));
                None
            }
            Err(error) => {
                branch.expanded = false;
                Some(error)
            }
        };
        self.invalidate();
        error
    }

    pub(super) fn invalidate(&mut self) {
        self.visible.get_mut().take();
    }
}

impl Folder {
    pub(super) fn child_path(&self, name: &str) -> String {
        format!("{}/{}", self.path.trim_end_matches('/'), name)
    }
}

impl Desk {
    pub(super) fn install_folder(&mut self, folder: Option<Folder>) {
        self.tree = Tree::default();
        self.folder = folder.map(Rc::new);
    }

    pub(crate) fn tree_rows(&self) -> Option<Rows> {
        Some(self.tree.rows(self.folder.as_ref()?))
    }

    pub(super) fn listing_at(&self, path: &str) -> Option<&Rc<Folder>> {
        self.folder
            .as_ref()
            .filter(|folder| folder.path == path)
            .or_else(|| self.tree.branches.get(path)?.folder.as_ref())
    }

    pub(super) fn listing_at_mut(&mut self, path: &str) -> Option<&mut Rc<Folder>> {
        self.tree.invalidate();
        if self
            .folder
            .as_ref()
            .is_some_and(|folder| folder.path == path)
        {
            self.folder.as_mut()
        } else {
            self.tree.branches.get_mut(path)?.folder.as_mut()
        }
    }

    pub(crate) fn expand_tree_branch(&mut self, path: &str) -> (bool, Option<Arc<()>>) {
        self.tree.expand_branch(path)
    }

    pub(crate) fn finish_tree_branch(
        &mut self,
        path: &str,
        ticket: &Arc<()>,
        result: Result<Folder, String>,
    ) -> Option<String> {
        self.tree.finish_branch(path, ticket, result)
    }
}

impl Workspace {
    pub(crate) fn open_tree_row(
        &mut self,
        snapshot: &Rows,
        index: usize,
        as_log: bool,
        new_tab: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        let Some(desk) = self.tabs.get_mut(shell).and_then(Tab::desk_mut) else {
            return;
        };
        if !desk
            .tree_rows()
            .is_some_and(|rows| Rc::ptr_eq(&rows, snapshot))
        {
            return;
        }
        let Some(row) = snapshot.get(index) else {
            return;
        };
        let host = desk.host.clone();
        let path = row.path();
        let owner = desk.owner();
        if !row.entry().is_dir {
            let size = row.entry().size;
            self.open_listed_file(
                RemoteFile { host, path },
                size,
                owner,
                (as_log, Some(new_tab)),
                cx,
            );
            return;
        }

        let Some(ticket) = desk.tree.toggle(&path) else {
            cx.notify();
            return;
        };
        let binding = desk.bound_project().cloned();
        let target = path.clone();
        let destination = host.clone();
        let scope = binding.clone();
        let waiting = Arc::downgrade(&ticket);
        let response = self
            .jobs
            .file_worker
            .submit(Some(waiting.clone()), move |session| {
                let entries = match scope {
                    Some(scope) => session.project_list(&scope, &target)?,
                    None => session.list(&destination, &target)?,
                };
                Ok(Folder::new(target, entries))
            });
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                if let Some(desk) = self.tabs.get_mut(shell).and_then(Tab::desk_mut) {
                    desk.tree.finish(&path, &ticket, Err(error.clone()));
                }
                self.status = error;
                cx.notify();
                return;
            }
        };
        drop(ticket);
        cx.spawn(async move |this, cx| {
            let result = response
                .recv()
                .await
                .unwrap_or_else(|_| Err("目录读取已中断".into()));
            let Some(ticket) = waiting.upgrade() else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                let Some(desk) = s.tabs.iter_mut().filter_map(Tab::desk_mut).find(|d| {
                    owner.ptr_eq(&d.owner())
                        && d.host == host
                        && d.bound_project() == binding.as_ref()
                }) else {
                    return;
                };
                if let Some(error) = desk.tree.finish(&path, &ticket, result) {
                    s.status = format!("无法展开目录 · {error}");
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Folder, Rc, Tree};

    fn listing(path: &str, names: &[(&str, bool)]) -> Folder {
        Folder::new(
            path.into(),
            names
                .iter()
                .map(|&(name, is_dir)| Entry {
                    name: name.into(),
                    is_dir,
                    size: 0,
                })
                .collect(),
        )
    }

    #[test]
    fn branches_keep_full_paths_sort_and_cache_on_collapse() {
        let root = Rc::new(listing(
            "/project",
            &[("z", true), ("A", true), ("Makefile", false)],
        ));
        let mut tree = Tree::default();
        let first = tree.toggle("/project/A").unwrap();
        tree.finish(
            "/project/A",
            &first,
            Ok(listing(
                "/project/A",
                &[
                    ("Makefile", false),
                    ("z.DTS", false),
                    ("A.dts", false),
                    ("inner", true),
                ],
            )),
        );
        let second = tree.toggle("/project/z").unwrap();
        tree.finish(
            "/project/z",
            &second,
            Ok(listing("/project/z", &[("Makefile", false)])),
        );
        let rows = tree.rows(&root);
        assert_eq!(
            rows.iter().map(|r| r.path()).collect::<Vec<_>>(),
            [
                "/project/A",
                "/project/A/inner",
                "/project/A/A.dts",
                "/project/A/z.DTS",
                "/project/A/Makefile",
                "/project/z",
                "/project/z/Makefile",
                "/project/Makefile",
            ]
        );
        assert!(rows[4].last && rows[4].depth == 1);
        assert!(tree.toggle("/project/A").is_none());
        assert_eq!(tree.rows(&root).len(), 4);
        assert!(tree.toggle("/project/A").is_none());
        assert_eq!(tree.rows(&root).len(), 8);
    }

    #[test]
    fn collapsing_disallows_a_late_read_from_reopening_the_branch() {
        let root = Rc::new(listing("/project", &[("A", true)]));
        let mut tree = Tree::default();
        let original = tree.toggle("/project/A").unwrap();
        tree.toggle("/project/A");
        let current = tree.toggle("/project/A").unwrap();
        tree.finish(
            "/project/A",
            &original,
            Ok(listing("/project/A", &[("old", false)])),
        );
        assert!(tree.rows(&root)[0].loading);
        tree.finish(
            "/project/A",
            &current,
            Ok(listing("/project/A", &[("new", false)])),
        );
        assert_eq!(tree.rows(&root)[1].path(), "/project/A/new");
    }
}
