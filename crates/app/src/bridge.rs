//! Bind an editor to a PTY by identity. A label, host or tab number is not
//! unique: the same login often has several independent build shells.
use super::*;
mod closing;
mod directory;
mod follow;
mod open;
mod peers;
mod refresh;
mod revisions;
mod tree;
mod tree_open;
use crate::files::Request;
use forge_remote::browser::Entry;
pub(super) use open::FtProject;
pub(crate) use revisions::Publication;
use std::rc::Weak;
pub(crate) use tree::{GUIDE_LEVELS, TreeRow};
pub(crate) use tree_open::TreeOpen;

#[derive(Clone, Copy)]
pub(super) enum Protocol {
    Ssh,
    Sftp,
}

#[derive(Clone)]
pub(super) struct Folder {
    pub path: String,
    pub entries: Vec<Entry>,
}

impl Folder {
    pub(crate) fn new(path: String, mut entries: Vec<Entry>) -> Self {
        Self::sort_entries(&mut entries);
        Self { path, entries }
    }

    fn extension(entry: &Entry) -> Option<&str> {
        if entry.is_dir {
            return None;
        }
        let (stem, suffix) = entry.name.rsplit_once('.')?;
        (!stem.is_empty() && !suffix.is_empty()).then_some(suffix)
    }

    fn group_key(entry: &Entry) -> (u8, String) {
        if entry.is_dir {
            (0, String::new())
        } else if let Some(extension) = Self::extension(entry) {
            (1, extension.to_lowercase())
        } else {
            (2, String::new())
        }
    }

    fn sort_entries(entries: &mut [Entry]) {
        // Fold names once per listing instead of allocating on each comparison.
        entries.sort_by_cached_key(|entry| {
            (
                Self::group_key(entry),
                entry.name.to_lowercase(),
                entry.name.clone(),
            )
        });
    }

    #[cfg(test)]
    pub(super) fn group_label(&self, index: usize) -> Option<String> {
        let entry = self.entries.get(index)?;
        let group = Self::group_key(entry);
        if index > 0 && Self::group_key(&self.entries[index - 1]) == group {
            return None;
        }
        Some(match group.0 {
            0 => "文件夹".into(),
            1 => format!(".{}", group.1),
            _ => "无扩展名".into(),
        })
    }
}

pub(super) struct Desk {
    id: Rc<()>,
    fast_save: bool,
    pub ft_seen: bool,
    pub missing_ft: bool,
    pub retry_ft: bool,
    pub clangd: forge_remote_agent::intel::ClangdState,
    pub index: language::index::State,
    pub git_binding: Weak<()>,
    pub git_link: Option<crate::git::SessionLink>,
    pub host: String,
    pub folder: Option<Rc<Folder>>,
    tree: tree::Tree,
    revision_read: Option<std::sync::Arc<()>>,
    last: Weak<()>,
    // Only ungrouped background projects need a layout. The active project
    // uses Workspace::split, and manual tab groups own their own trees.
    pub(super) parked: Option<tiles::Tree>,
    compile_return: Weak<()>,
    tree_open: Option<Rc<TreeOpen>>,
    pub(super) terminal_pinned: bool,
    // Only an untouched split created by ft is temporary. Tab indices can
    // change or be recycled, so compare the editor identity as well.
    ft_pair: Option<(Weak<()>, u8)>,
    returned_by_escape: bool,
    pub scope: Option<follow::Scope>,
}

impl Desk {
    pub fn new(host: String) -> Self {
        Self {
            host,
            id: Rc::new(()),
            fast_save: true,
            ft_seen: false,
            missing_ft: false,
            retry_ft: false,
            clangd: Default::default(),
            index: Default::default(),
            git_binding: Weak::new(),
            git_link: None,
            folder: None,
            tree: Default::default(),
            revision_read: None,
            last: Weak::new(),
            parked: None,
            compile_return: Weak::new(),
            tree_open: None,
            terminal_pinned: false,
            ft_pair: None,
            returned_by_escape: false,
            scope: None,
        }
    }
    #[cfg(all(windows, debug_assertions))]
    pub(crate) fn probe_project(&mut self, root: forge_remote::browser::ProjectRoot) {
        assert_eq!(self.host, "fixture");
        assert_eq!(root.host(), self.host);
        self.scope = Some(follow::Scope::bound(root));
    }
    pub(crate) fn bound_project(&self) -> Option<&forge_remote::browser::ProjectRoot> {
        self.scope
            .as_ref()?
            .binding
            .as_ref()
            .filter(|p| p.host() == self.host)
    }
    pub(crate) fn rebind_scope(&mut self, root: forge_remote::browser::ProjectRoot) {
        self.index = Default::default();
        self.scope = Some(follow::Scope::bound(root));
    }
    pub fn owner(&self) -> Weak<()> {
        Rc::downgrade(&self.id)
    }
    pub(crate) fn set_fast_save(&mut self, enabled: bool) {
        self.fast_save = enabled;
    }
    pub(crate) fn has_expanded(&self) -> bool {
        self.tree_rows()
            .is_some_and(|rows| rows.iter().any(|row| row.expanded))
    }
    pub(crate) fn collapse_all(&mut self) -> bool {
        if !self.has_expanded() {
            return false;
        }
        self.tree = tree::Tree::default();
        true
    }
    fn owns(&self, file: &RemoteFile, owner: &Weak<()>) -> bool {
        file.host == self.host && self.owner().ptr_eq(owner)
    }
    fn editor<'a>(&self, tab: &'a Tab) -> Option<&'a Editor> {
        let Content::Code(editor) = &tab.content else {
            return None;
        };
        let (file, owner) = editor.origin.peer()?;
        self.owns(file, owner).then_some(editor)
    }
}
impl Tab {
    pub(crate) fn desk(&self) -> Option<&Desk> {
        match &self.content {
            Content::Shell(s) => s.desk.as_deref(),
            _ => None,
        }
    }
    pub(crate) fn desk_mut(&mut self) -> Option<&mut Desk> {
        match &mut self.content {
            Content::Shell(s) => s.desk.as_deref_mut(),
            _ => None,
        }
    }
}

impl Workspace {
    pub(crate) fn set_clangd(&mut self, state: forge_remote_agent::intel::ClangdState) {
        if let Some(i) = self.desk_index()
            && let Some(d) = self.tabs[i].desk_mut()
        {
            d.clangd = state;
        }
    }
    pub(crate) fn fast_save_enabled(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|tab| {
            matches!(&tab.content, Content::Shell(sh)
            if !sh.term.exited() && sh.desk.as_ref().is_some_and(|d| d.fast_save))
        })
    }
    pub(crate) fn apply_fast_save(&mut self, owner: &Weak<()>, enabled: bool) {
        for tab in &mut self.tabs {
            if let Content::Shell(sh) = &mut tab.content
                && let Some(d) = sh.desk.as_mut()
                && d.owner().ptr_eq(owner)
            {
                d.fast_save = enabled && !sh.term.exited();
                break;
            }
        }
    }
    pub(crate) fn desk_index(&self) -> Option<usize> {
        match &self.tabs.get(self.active)?.content {
            Content::Shell(s) => s.desk.as_ref().map(|_| self.active),
            Content::Graph(_) => None,
            Content::Code(editor) => {
                let (file, owner) = editor.origin.peer()?;
                // Unbound and detached editors cannot have a live desk. This
                // path also runs while computing sidebar and status labels.
                if owner.strong_count() == 0 {
                    return None;
                }
                self.tabs
                    .iter()
                    .position(|t| t.desk().is_some_and(|d| d.owns(file, owner)))
            }
        }
    }
    pub(super) fn desk(&self) -> Option<&Desk> {
        self.tabs.get(self.desk_index()?)?.desk()
    }
    pub(super) fn remote_owner(&self, host: &str) -> Option<Weak<()>> {
        self.desk().filter(|d| d.host == host).map(Desk::owner)
    }
    pub(crate) fn collapse_all(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        let Some(desk) = self.tabs.get_mut(shell).and_then(Tab::desk_mut) else {
            return;
        };
        if desk.collapse_all() {
            self.interaction.crumb_menu = false;
            self.panels.keyboard.reset_index();
            self.panels
                .keyboard
                .remote
                .scroll_to_item(0, ScrollStrategy::Top);
            self.status = "已折叠全部目录".into();
        } else {
            self.status = "当前没有已展开的目录".into();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Desk, Entry, Folder, RemoteFile};

    #[test]
    fn same_host_different_shells_never_alias() {
        let a = Desk::new("dev".into());
        let b = Desk::new("dev".into());
        let link = a.owner();
        let file = RemoteFile {
            host: "dev".into(),
            path: "./src/main.rs".into(),
        };
        assert!(a.owns(&file, &link));
        assert!(!b.owns(&file, &link));
        drop(a);
        assert!(link.upgrade().is_none());
        assert!(!Desk::new("dev".into()).owns(&file, &link));
    }

    #[test]
    fn collapse_all_reports_false_without_expanded_branches() {
        let mut desk = Desk::new("dev".into());
        assert!(!desk.has_expanded());
        assert!(!desk.collapse_all());
        desk.install_folder(Some(Folder::new(
            "/project".into(),
            vec![Entry {
                name: "src".into(),
                is_dir: true,
                size: 0,
            }],
        )));
        assert!(!desk.has_expanded());
        assert!(!desk.collapse_all());
    }
}
