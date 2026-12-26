//! Updates after a confirmed SFTP publication. This is not navigation: do not
//! replace a user's read ticket, switch tabs, open a directory or change scope.
use super::*;
use forge_remote::browser::{self, ProjectRoot};
use std::sync::Arc;

pub(crate) struct Publication {
    owner: Weak<()>,
    host: String,
    parent: String,
    scope: Option<String>,
    root: Option<ProjectRoot>,
}

impl Publication {
    pub(crate) fn capture(desk: &Desk, file: &RemoteFile) -> Option<Self> {
        let (parent, _) = file.path.rsplit_once('/')?;
        let target = Self {
            owner: desk.owner(),
            host: file.host.clone(),
            parent: parent.to_owned(),
            scope: desk.scope.as_ref().map(|s| s.root().to_owned()),
            root: desk.bound_project().cloned(),
        };
        (target.current(desk) && target.leaf(&file.path).is_some()).then_some(target)
    }

    fn current(&self, desk: &Desk) -> bool {
        self.owner.ptr_eq(&desk.owner())
            && self.host == desk.host
            && desk.folder.as_ref().is_some_and(|f| f.path == self.parent)
            && self.scope.as_deref() == desk.scope.as_ref().map(|s| s.root())
            && self.root.as_ref() == desk.bound_project()
    }

    fn leaf<'a>(&self, path: &'a str) -> Option<&'a str> {
        let (parent, name) = path.rsplit_once('/')?;
        if parent != self.parent || path.contains(':') {
            return None;
        }
        let allowed = match &self.root {
            Some(root) => root.host() == self.host && root.contains(path),
            None => browser::validate_hint_file(path).is_ok(),
        };
        allowed.then_some(name)
    }

    fn desk<'a>(&self, tabs: &'a mut [Tab]) -> Option<&'a mut Desk> {
        tabs.iter_mut()
            .filter_map(Tab::desk_mut)
            .find(|d| self.current(d))
    }
}

impl Desk {
    /// A successful publish creates a new regular file and keeps the source.
    /// Use the acknowledged name and exact payload size even when the read
    /// channel expired. Never synthesize a file after an uncertain result.
    fn add_revision(&mut self, name: &str, size: u64) {
        let Some(current) = self.folder.as_mut() else {
            return;
        };
        let entries = &current.entries;
        let idx = entries.partition_point(|e| e.is_dir || e.name.as_str() < name);
        if entries.len() >= browser::MAX_ENTRIES
            || entries.get(idx).is_some_and(|e| e.name == name)
            || entries
                .iter()
                .take_while(|e| e.is_dir)
                .any(|e| e.name == name)
        {
            return;
        }
        Rc::make_mut(current).entries.insert(
            idx,
            Entry {
                name: name.to_owned(),
                size,
                is_dir: false,
            },
        );
    }
}

impl Workspace {
    pub(crate) fn refresh_publication(
        &mut self,
        target: Publication,
        path: &str,
        size: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = target.leaf(path) else {
            return;
        };
        let Some(desk) = target.desk(&mut self.tabs) else {
            return;
        };
        desk.add_revision(name, size);
        let Some(snapshot) = desk.folder.as_ref().map(Rc::downgrade) else {
            return;
        };
        // One live refresh per desk. A second receipt supersedes the read
        // but keeps both names. Closing the owner cancels a queued read.
        let ticket = Arc::downgrade(desk.revision_read.insert(Arc::new(())));
        let (root, host, parent) = (
            target.root.clone(),
            target.host.clone(),
            target.parent.clone(),
        );
        let Ok(rx) =
            self.jobs
                .file_worker
                .submit(Some(ticket.clone()), move |session| match root {
                    Some(root) => session.project_list_connected(&root, &parent),
                    None => session.list_connected(&host, &parent),
                })
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let Ok(Ok(entries)) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if ticket.upgrade().is_none() {
                    return;
                }
                let Some(desk) = target.desk(&mut s.tabs) else {
                    return;
                };
                desk.revision_read = None;
                if let Some(folder) = desk.folder.as_mut()
                    && snapshot.ptr_eq(&Rc::downgrade(folder))
                    && folder.entries != entries
                {
                    Rc::make_mut(folder).entries = entries;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Desk, Entry, Folder, Publication, Rc, RemoteFile};

    fn desk() -> Desk {
        let mut d = Desk::new("fixture".into());
        d.folder = Some(Rc::new(Folder {
            path: "./src".into(),
            entries: vec![
                Entry {
                    name: "z".into(),
                    is_dir: true,
                    size: 0,
                },
                Entry {
                    name: "a.rs".into(),
                    is_dir: false,
                    size: 7,
                },
            ],
        }));
        d
    }

    #[test]
    fn publication_matches_the_original_owner_and_exact_folder_only() {
        let mut first = desk();
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./src/a.rs".into(),
        };
        let receipt = Publication::capture(&first, &file).unwrap();
        assert!(!receipt.current(&desk()));
        assert!(receipt.leaf("./src2/f.rs").is_none());
        assert!(receipt.leaf("./src/sub/f.rs").is_none());
        assert!(receipt.leaf("./src/..").is_none());
        assert!(receipt.leaf("./src/b\nf").is_none());
        Rc::make_mut(first.folder.as_mut().unwrap()).path = "./other".into();
        assert!(!receipt.current(&first));
        drop(first);
        assert!(receipt.owner.upgrade().is_none());
    }

    #[test]
    fn published_names_are_sorted_unique_and_do_not_mutate_old_click_snapshots() {
        let mut d = desk();
        let before = d.folder.clone().unwrap();
        d.add_revision("a.ft-rev-c.rs", 15);
        let pending = Rc::downgrade(d.folder.as_ref().unwrap());
        d.add_revision("a.ft-rev-b.rs", 19);
        d.add_revision("a.ft-rev-c.rs", 15);
        d.add_revision("z", 9);
        let current = d.folder.as_ref().unwrap();
        assert!(!pending.ptr_eq(&Rc::downgrade(current)));
        assert_eq!(before.entries.len(), 2);
        assert_eq!(
            current
                .entries
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["z", "a.ft-rev-b.rs", "a.ft-rev-c.rs", "a.rs"]
        );
        assert!(current.entries[0].is_dir);
        assert_eq!(current.entries[1].size, 19);
    }
}
