//! Bind an editor to a PTY by identity. A label, host or tab number is not
//! unique: the same login often has several independent build shells.
use super::*;
mod closing;
mod follow;
mod open;
mod revisions;
mod tree;
use crate::files::Request;
use crate::picker::{Choices, Picker};
use forge_remote::browser::Entry;
pub(super) use open::FtProject;
pub(crate) use revisions::Publication;
use std::rc::Weak;
pub(crate) use tree::{GUIDE_LEVELS, TreeRow};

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

pub(super) struct TreeOpen {
    file: RemoteFile,
    anchor: Option<Weak<()>>,
    // A fast read may finish between the two clicks. Retain one clean
    // predecessor for this gesture so a double click can restore its tab.
    replaced: std::cell::RefCell<Option<(Weak<()>, Tab)>>,
    new_tab: std::cell::Cell<bool>,
    pub ticket: std::cell::RefCell<std::sync::Weak<()>>,
}

impl TreeOpen {
    fn matches_anchor(&self, editor: &Editor) -> bool {
        self.anchor
            .as_ref()
            .is_some_and(|id| id.ptr_eq(&Rc::downgrade(&editor.read_id)))
    }

    // Closing an editor while its terminal has focus need not change the
    // active tab or cancel the SSH request. Never reuse a recycled slot.
    pub(super) fn still_current(&self, workspace: &Workspace) -> bool {
        let Some(desk) = workspace.desk() else {
            return false;
        };
        desk.tree_open
            .as_deref()
            .is_some_and(|current| std::ptr::eq(current, self))
            && (self.anchor.is_none()
                || workspace.visible_all().into_iter().flatten().any(|i| {
                    desk.editor(&workspace.tabs[i])
                        .is_some_and(|ed| self.matches_anchor(ed))
                }))
    }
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
    fn bind_remote_editor(&mut self, i: usize, link: Option<Weak<()>>) -> bool {
        if let Some(link) = link
            && let Some(Tab {
                content: Content::Code(editor),
                ..
            }) = self.tabs.get_mut(i)
            && let Origin::Remote { owner, .. } = &mut editor.origin
        {
            if owner.upgrade().is_some() && !owner.ptr_eq(&link) {
                self.status = open::CONFLICT.into();
                return false;
            }
            *owner = link;
        }
        true
    }

    pub(super) fn activate_remote(&mut self, i: usize, link: Option<Weak<()>>) -> bool {
        if !self.bind_remote_editor(i, link) {
            return false;
        }
        if self.active != i {
            self.remember_location();
        }
        self.select(i);
        true
    }

    fn tree_open_intent(&mut self, file: RemoteFile, new_tab: bool) -> Option<Rc<TreeOpen>> {
        let shell = self.desk_index()?;
        let desk = self.tabs[shell].desk()?;
        if new_tab
            && let Some(open) = &desk.tree_open
            && open.file == file
            && (self.tabs[self.active].remote_file() == Some(&file)
                || self.jobs.operation.as_ref().is_some_and(|ticket| {
                    open.ticket
                        .borrow()
                        .ptr_eq(&std::sync::Arc::downgrade(ticket))
                }))
        {
            open.new_tab.set(true);
            return Some(open.clone());
        }
        // The last editor can have been closed or moved behind a different
        // tab while the terminal kept focus. Anchor only to a visible pane.
        let anchor = self
            .visible_all()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                let ed = desk.editor(&self.tabs[i])?;
                let id = Rc::downgrade(&ed.read_id);
                Some(((i == self.active, desk.last.ptr_eq(&id)), id))
            })
            .max_by_key(|(priority, _)| *priority)
            .map(|(_, id)| id);
        let open = Rc::new(TreeOpen {
            file,
            anchor,
            replaced: Default::default(),
            new_tab: std::cell::Cell::new(new_tab),
            ticket: Default::default(),
        });
        self.tabs[shell].desk_mut()?.tree_open = Some(open.clone());
        Some(open)
    }

    pub(super) fn install_tree_editor(&mut self, mut tab: Tab, owner: Weak<()>, open: &TreeOpen) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        let Some(desk) = self.tabs[shell].desk() else {
            return;
        };
        let anchor = self.visible_all().into_iter().flatten().find(|&i| {
            desk.editor(&self.tabs[i])
                .is_some_and(|ed| open.matches_anchor(ed))
        });
        if !open.new_tab.get()
            && let Some(i) = anchor
            && self.tabs[i].remote_file().is_some()
            && !self.tabs[i].dirty()
            && !self.is_publishing_at(i)
            && let Content::Code(next) = &mut tab.content
            && let Origin::Remote { owner: link, .. } = &mut next.origin
        {
            *link = owner;
            let id = Rc::downgrade(&next.read_id);
            self.remember_location();
            self.dismiss_autocomplete();
            self.clear_jump_mark();
            let old = std::mem::replace(&mut self.tabs[i], tab);
            *open.replaced.borrow_mut() = Some((id, old));
            self.pin_project_session(shell);
            self.select(i);
            return;
        }
        self.tabs.push(tab);
        self.show_tree_editor(self.tabs.len() - 1, owner, open);
    }

    pub(super) fn show_tree_editor(&mut self, mut index: usize, owner: Weak<()>, open: &TreeOpen) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        if !self.bind_remote_editor(index, Some(owner)) {
            return;
        }
        if open.new_tab.get()
            && self.active == index
            && let Some((id, old)) = open.replaced.take()
            && matches!(&self.tabs[index].content, Content::Code(ed)
                if id.ptr_eq(&Rc::downgrade(&ed.read_id)))
            && !self
                .tabs
                .iter()
                .any(|tab| tab.remote_file() == old.remote_file())
        {
            let target = std::mem::replace(&mut self.tabs[index], old);
            index = self.tabs.len();
            self.tabs.push(target);
        }
        let active = self.active;
        let panes = self.visible_all();
        let anchor = self.tabs.iter().position(|tab| {
            self.tabs[shell]
                .desk()
                .and_then(|desk| desk.editor(tab))
                .is_some_and(|ed| open.matches_anchor(ed))
        });
        let anchor = anchor.filter(|&i| i != index);
        let move_shell = active == shell && self.project_terminal() != Some(shell);
        let mut tree = self.split.clone().or(Some(tiles::Tree::Leaf(active)));
        if move_shell {
            tree = tree.and_then(|tree| tree.remap(&|i| (i != shell).then_some(i)));
        }

        // Both gestures use the same pane. Only the tab lifetime differs.
        if let Some(layout) = &mut tree {
            if let Some(anchor) = anchor
                && layout.contains(anchor)
                && !layout.contains(index)
            {
                *layout = layout
                    .remap(&|i| Some(if i == anchor { index } else { i }))
                    .expect("all panes retained");
            }
            if move_shell && !layout.contains(index) {
                // A previously arranged terminal leaves a slot for the editor.
                tree = self
                    .split
                    .as_ref()
                    .and_then(|tree| tree.remap(&|i| Some(if i == shell { index } else { i })));
            }
        }
        self.pin_project_session(shell);
        if let Some(layout) = tree {
            if layout.contains(index) {
                self.split = matches!(layout, tiles::Tree::Cut { .. }).then_some(layout);
            }
        } else {
            self.split = None;
        }
        if move_shell || panes[1].is_none() {
            self.layout.maximized = false;
        }
        self.remember_location();
        self.select(index);
    }

    pub(super) fn track_peer(&mut self) {
        let Some(shell) = self.desk_index() else {
            if self.panels.section == Section::Remote {
                self.panels.section = Section::Sessions;
            }
            return;
        };
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i != shell
                && let Some(desk) = tab.desk_mut()
            {
                desk.index.revoke();
            }
        }
        if let Content::Code(editor) = &self.tabs[self.active].content {
            let id = Rc::downgrade(&editor.read_id);
            if let Some(d) = self.tabs[shell].desk_mut() {
                d.last = id;
                d.compile_return = Weak::new();
            }
        }
    }
    pub(super) fn peer_index(&self) -> Option<usize> {
        let shell = self.desk_index()?;
        if shell != self.active {
            return Some(shell);
        }
        self.last_editor(shell)
    }
    fn last_editor(&self, shell: usize) -> Option<usize> {
        let desk = self.tabs.get(shell)?.desk()?;
        // A newer tab can be hidden. After closing the focused editor,
        // prefer a surviving pane before choosing a background document.
        let layout = self
            .split
            .as_ref()
            .filter(|tree| tree.contains(shell))
            .or(desk.parked.as_ref());
        let mut visible = None;
        let mut fallback = None;
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(e) = desk.editor(t) {
                let last = desk.last.ptr_eq(&Rc::downgrade(&e.read_id));
                if layout.is_some_and(|tree| tree.contains(i)) {
                    if last {
                        return Some(i);
                    }
                    visible.get_or_insert(i);
                } else if last || fallback.is_none() {
                    fallback = Some(i);
                }
                if last && layout.is_none() {
                    return Some(i);
                }
            }
        }
        visible.or(fallback)
    }

    // Session rows return to the project. Explicit tab selection, Esc and
    // compile shortcuts must still be able to target the PTY directly.
    pub(crate) fn select_session(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.project_terminal() != Some(index)
            && self.paint.tab_names.groups.group(index).is_none()
            && let Some(editor) = self.last_editor(index)
        {
            self.pin_project_session(index);
            self.select(editor);
        } else {
            self.select(index);
        }
    }

    pub(super) fn park_other_project(&mut self, target: usize) -> bool {
        let Some(shell) = self.project_terminal() else {
            return false;
        };
        let (Some(desk), Some(tab)) = (self.tabs[shell].desk(), self.tabs.get(target)) else {
            return false;
        };
        // Local files and Git views must not replace the pinned PTY either.
        if desk.editor(tab).is_some() {
            return false;
        }
        let parked = self.split.as_ref().and_then(|tree| {
            tree.remap(&|i| (i == shell || desk.editor(self.tabs.get(i)?).is_some()).then_some(i))
        });
        if let Some(desk) = self.tabs[shell].desk_mut() {
            desk.parked = parked.filter(|t| matches!(t, tiles::Tree::Cut { .. }));
        }
        true
    }
    fn is_ft_pair(&self, shell: usize) -> bool {
        let [Some(left), Some(right), None, None] = self.visible() else {
            return false;
        };
        left == shell
            && !self.stack()
            && self.tabs[shell]
                .desk()
                .and_then(|d| d.ft_pair.as_ref())
                .is_some_and(|(id, pct)| {
                    self.split_ratio() == *pct
                        && matches!(self.tabs.get(right).map(|t| &t.content),
                        Some(Content::Code(e)) if id.ptr_eq(&Rc::downgrade(&e.read_id)))
                })
    }
    pub(crate) fn forget_ft_pair(&mut self) {
        if let Some(i) = self.desk_index()
            && let Some(d) = self.tabs[i].desk_mut()
        {
            d.ft_pair = None;
        }
    }
    /// A key repeat after a focus change still belongs to the editor.
    /// A fresh press in the SSH shell always follows normal PTY routing.
    pub(super) fn returning_escape(&mut self, held: bool) -> bool {
        let Some(desk) = self.tabs.get_mut(self.active).and_then(Tab::desk_mut) else {
            return false;
        };
        if !held {
            desk.returned_by_escape = false;
        }
        desk.returned_by_escape
    }
    pub(super) fn escape_to_ssh(&mut self) -> bool {
        let Some(Content::Code(e)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return false;
        };
        if e.doc.selection().is_some() || e.doc.secondary_selections().next().is_some() {
            return false;
        }
        let Some(shell) = self.desk_index() else {
            return false;
        };
        if !matches!(&self.tabs[shell].content, Content::Shell(sh) if !sh.term.exited()) {
            return false;
        }
        let temporary = self.is_ft_pair(shell);
        if temporary {
            self.single();
        } else {
            self.forget_ft_pair();
        }
        self.select(shell);
        if let Some(desk) = self.tabs[shell].desk_mut() {
            desk.returned_by_escape = true;
        }
        true
    }
    pub(super) fn switch_peer(&mut self, cx: &mut Context<Self>) {
        if let Some(peer) = self.peer_index() {
            self.focus_compile_peer(peer);
        } else if self.visible_all()[2].is_some() {
            self.next_tile(false);
        } else if self.desk().is_some() {
            if self.desk().is_some_and(|d| d.folder.is_some()) {
                self.reveal_section(Section::Remote);
                self.status = "选择一个远程文件开始编辑".into();
            } else {
                self.remote_prompt(cx);
            }
        } else {
            self.status = "没有关联的 SSH 终端。请从 SSH 标签打开远程项目".into();
        }
    }
    fn focus_compile_peer(&mut self, peer: usize) {
        let active = self.active;
        if self.visible_all().contains(&Some(peer)) {
            self.select(peer);
            return;
        }

        if let Content::Code(editor) = &self.tabs[active].content {
            let editor_id = Rc::downgrade(&editor.read_id);
            if self.swap_compile_pane(peer)
                && let Some(desk) = self.tabs[peer].desk_mut()
            {
                desk.compile_return = editor_id;
            }
        } else if self.tabs[active].desk().is_some_and(|desk| {
            matches!(&self.tabs[peer].content, Content::Code(editor)
                if desk.compile_return.ptr_eq(&Rc::downgrade(&editor.read_id)))
        }) {
            self.swap_compile_pane(peer);
        } else {
            self.select(peer);
        }
    }

    // A hidden shell borrows the focused editor's pane. Restore that same
    // pane on return, leaving the other editors and their splits in place.
    pub(super) fn swap_compile_pane(&mut self, peer: usize) -> bool {
        let Some(tree) = &self.split else {
            self.select(peer);
            return false;
        };
        self.split = tree.remap(&|i| Some(if i == self.active { peer } else { i }));
        self.select(peer);
        true
    }

    pub(super) fn project_terminal(&self) -> Option<usize> {
        let Some(tiles::Tree::Cut {
            down: true,
            children,
            ..
        }) = &self.split
        else {
            return None;
        };
        let tiles::Tree::Leaf(shell) = children[1] else {
            return None;
        };
        self.tabs
            .get(shell)?
            .desk()?
            .terminal_pinned
            .then_some(shell)
    }

    pub(super) fn pin_project_session(&mut self, shell: usize) {
        if let Some(desk) = self.tabs[shell].desk_mut() {
            desk.terminal_pinned = true;
        }
        self.paint.tab_names.groups.extract(shell);
    }

    pub(super) fn keep_project_terminal(&mut self) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        if !self.tabs[shell]
            .desk()
            .is_some_and(|desk| desk.terminal_pinned)
        {
            return;
        }
        if self.project_terminal() == Some(shell) {
            self.layout.maximized = false;
            return;
        }
        // Explicit manual terminal groups and full four-pane groups take
        // precedence. Never evict a member to manufacture a fifth pane.
        let groups = &self.paint.tab_names.groups;
        if groups.group(shell).is_some()
            || groups
                .group(self.active)
                .is_some_and(|tree| tree.leaves()[3].is_some())
            || (shell == self.active && self.split.is_some())
        {
            return;
        }
        let previous_editor = self.last_editor(shell);
        let parked = self.tabs[shell].desk_mut().and_then(|d| d.parked.take());
        if let Some(mut tree) = parked
            && tree.valid(shell, self.tabs.len())
            && groups.group(self.active).is_none()
            && tree
                .leaves()
                .into_iter()
                .flatten()
                .all(|i| groups.group(i).is_none())
        {
            // Clicking a hidden file of a parked session changes only its
            // formerly focused pane. Keep sibling panes and divider ratios.
            if !tree.contains(self.active)
                && let Some(old) = previous_editor
                && tree.contains(old)
                && let Some(updated) = tree.remap(&|i| Some(if i == old { self.active } else { i }))
            {
                tree = updated;
            }
            if tree.contains(self.active) {
                self.split = Some(tree);
                self.layout.maximized = false;
                return;
            }
        }
        if shell == self.active {
            // Direct terminal shortcuts still focus the PTY, but a pinned
            // shell cannot be left full-screen with no visible active tab.
            if let Some(editor) = previous_editor {
                self.split = Some(tiles::Tree::pair(editor, shell, true, 70));
                self.layout.maximized = false;
            }
            return;
        }
        let previous = self.project_terminal();
        let mut upper = self
            .split
            .as_ref()
            .and_then(|tree| tree.remap(&|i| (i != shell && Some(i) != previous).then_some(i)))
            .unwrap_or(tiles::Tree::Leaf(self.active));
        if let Some(last) = upper.leaves()[3] {
            let spare = if last == self.active {
                upper.leaves()[2].unwrap_or(last)
            } else {
                last
            };
            upper = upper
                .remap(&|i| (i != spare).then_some(i))
                .expect("three panes retained");
        }
        self.split = Some(tiles::Tree::branch(
            upper,
            tiles::Tree::Leaf(shell),
            true,
            70,
        ));
        self.layout.maximized = false;
    }

    pub(super) fn tab_strip_entries(&self) -> Vec<usize> {
        let groups = &self.paint.tab_names.groups;
        // An inactive project's terminal remains represented by its editor
        // tabs. Session identity distinguishes two connections to one host.
        let owners: std::collections::HashSet<_> = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let Content::Code(ed) = &tab.content else {
                    return None;
                };
                let (file, owner) = ed.origin.peer()?;
                Some((file.host.as_str(), owner.as_ptr()))
            })
            .collect();
        (0..groups.count(self.tabs.len()))
            .map(|slot| groups.at(slot))
            .filter(|&i| {
                !self.tabs[i].desk().is_some_and(|desk| {
                    groups.group(i).is_none()
                        && desk.terminal_pinned
                        && owners.contains(&(desk.host.as_str(), Rc::as_ptr(&desk.id)))
                })
            })
            .collect()
    }

    pub(super) fn tab_strip_active(&self) -> usize {
        let groups = &self.paint.tab_names.groups;
        if groups.group(self.active).is_none()
            && self
                .tabs
                .get(self.active)
                .and_then(Tab::desk)
                .is_some_and(|desk| desk.terminal_pinned)
            && let Some(editor) = self.peer_index()
        {
            groups.at(groups.slot(editor))
        } else {
            self.active
        }
    }

    pub(super) fn remote_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.desk_index() else {
            self.act(Action::Browse, cx);
            return;
        };
        let Content::Shell(s) = &self.tabs[i].content else {
            return;
        };
        let Some(d) = s.desk.as_deref() else {
            return;
        };
        let hint = (!s.frame.exited && !s.term.exited())
            .then(|| s.term.working_directory())
            .flatten();
        let mode = Mode::RemoteDirectory {
            host: d.host.clone(),
            reported: hint.is_some(),
        };
        let value = hint.unwrap_or_else(|| {
            d.folder
                .as_ref()
                .map_or_else(String::new, |f| f.path.clone())
        });
        self.prompt = Some(Prompt { mode, value });
    }
    /// Going above the remote tree's project floor is an explicit click on
    /// the Up control, so verify and re-authorize that parent immediately
    /// without adding another confirmation dialog.
    pub(super) fn authorize_parent_directory(
        &mut self,
        host: String,
        parent: String,
        cx: &mut Context<Self>,
    ) {
        self.authorize_project_ancestor(host, parent, cx);
    }

    /// Breadcrumb clicks can jump several levels at once. The click itself is
    /// the explicit consent to resolve and authorize that ancestor directory.
    pub(super) fn authorize_project_ancestor(
        &mut self,
        host: String,
        path: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.desk_index()
            && index != self.active
        {
            self.select(index);
        }
        self.select_directory_with(host, path, true, cx);
    }

    pub(super) fn select_directory(&mut self, host: String, value: String, cx: &mut Context<Self>) {
        self.select_directory_with(host, value, false, cx);
    }

    fn select_directory_with(
        &mut self,
        host: String,
        value: String,
        explicit_parent: bool,
        cx: &mut Context<Self>,
    ) {
        let hint = value.trim_end_matches('/').to_owned();
        if matches!(value.as_str(), "" | "." | "~" | "~/") {
            self.open_directory(host, ".".into(), cx);
            return;
        }
        let Some(owner) = self.remote_owner(&host) else {
            return;
        };
        let dest = host.clone();
        let cwd = self.reported();
        let reported = cwd.as_ref() == Some(&hint);
        let manual = hint.clone();
        self.file_request_with_context(
            Request::Read,
            "正在解析实际项目目录…   Esc 取消",
            move |session| {
                if hint.starts_with('/')
                    && session.resolve_directory(&dest, &hint).as_deref() == Ok(".")
                {
                    return Ok(None);
                }
                session.resolve_project(&dest, &hint).map(Some)
            },
            move |s, result, cx| {
                if !s.remote_owner(&host).is_some_and(|o| o.ptr_eq(&owner)) || cwd != s.reported() {
                    s.status = "SSH 标签或工作目录已变化，请重新确认".into();
                    return;
                }
                match result {
                    Err(e) => s.status = e,
                    Ok(None) => s.open_directory(host, ".".into(), cx),
                    Ok(Some(root)) => {
                        if let Some(index) = s.desk_index()
                            && index != s.active
                        {
                            s.select(index)
                        }
                        let exact = explicit_parent || (reported && root.physical() == manual);
                        s.offer_resolved_project(root, exact, cx);
                    }
                }
            },
            cx,
        )
    }

    pub(crate) fn project_for(
        &self,
        file: &RemoteFile,
    ) -> Option<forge_remote::browser::ProjectRoot> {
        let d = self.desk()?;
        let root = d.scope.as_ref()?.binding.as_ref()?;
        (file.host == d.host && root.host() == file.host && root.contains(&file.path))
            .then(|| root.clone())
    }

    pub(crate) fn open_directory(&mut self, host: String, value: String, cx: &mut Context<Self>) {
        self.open_directory_guarded(host, value, None, cx);
    }

    pub(crate) fn open_directory_guarded(
        &mut self,
        host: String,
        value: String,
        guard: Option<(Weak<()>, String, bool)>,
        cx: &mut Context<Self>,
    ) {
        const VERIFY_STATUS: &str = "正在核对远程目录…   Esc 取消";
        let Some(owner) = self.remote_owner(&host) else {
            self.status = "原 SSH 标签已关闭，未发起连接".into();
            return;
        };
        let dest = host.clone();
        let root = self
            .desk()
            .and_then(|d| d.scope.as_ref()?.binding.clone())
            .filter(|r| r.host() == dest && r.contains(&value));
        let within = root.is_some();
        let reported = self.reported().filter(|p| p == &value);
        let disable_follow = guard.is_some();
        self.file_request(
            Request::Read,
            VERIFY_STATUS,
            move |session| {
                let path = if within {
                    value
                } else {
                    session.resolve_directory(&dest, &value)?
                };
                let entries = match root {
                    Some(r) => session.project_list(&r, &path)?,
                    None => session.list(&dest, &path)?,
                };
                Ok(Folder::new(path, entries))
            },
            move |s, result| {
                let clear_status = |s: &mut Workspace| {
                    if s.status == VERIFY_STATUS {
                        s.status.clear();
                    }
                };
                if let Some((editor_id, expected_path, must_be_active)) = guard {
                    let matches_target = |tab: &Tab| match &tab.content {
                        Content::Code(ed) => {
                            editor_id.ptr_eq(&Rc::downgrade(&ed.read_id))
                                && matches!(
                                    &ed.origin,
                                    Origin::Remote { file, .. } | Origin::Log { file, .. }
                                        if file.host == host && file.path == expected_path
                                )
                        }
                        _ => false,
                    };
                    let still_valid = if must_be_active {
                        s.tabs.get(s.active).is_some_and(matches_target)
                    } else {
                        s.tabs.iter().any(matches_target)
                    };
                    if !still_valid {
                        clear_status(s);
                        return;
                    }
                }
                let Some(i) = s.desk_index() else {
                    clear_status(s);
                    return;
                };
                let Some(d) = s.tabs[i].desk_mut() else {
                    clear_status(s);
                    return;
                };
                if !owner.ptr_eq(&d.owner()) || d.host != host {
                    clear_status(s);
                    return;
                }
                match result {
                    Err(e) => s.status = e,
                    Ok(folder) => {
                        let count = folder.entries.len();
                        if !within {
                            d.index = Default::default();
                            d.scope = reported
                                .filter(|_| folder.path != ".")
                                .map(|p| follow::Scope::new(p, folder.path.clone()));
                        } else if disable_follow
                            && let Some(scope) = d.scope.as_mut()
                        {
                            scope.enabled = false;
                        }
                        d.install_folder(Some(folder));
                        s.panels.keyboard.reset_index();
                        s.panels
                            .keyboard
                            .remote
                            .scroll_to_item(0, ScrollStrategy::Top);
                        s.reveal_section(Section::Remote);
                        s.status = format!("已打开远程目录  ·  {count} 项");
                    }
                }
            },
            cx,
        )
    }
    pub(super) fn open_entry(&mut self, folder: &Rc<Folder>, idx: usize, cx: &mut Context<Self>) {
        self.open_entry_as(folder, idx, false, cx);
    }
    pub(super) fn open_entry_as(
        &mut self,
        folder: &Rc<Folder>,
        idx: usize,
        as_log: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.desk() else {
            return;
        };
        if !d
            .folder
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, folder))
        {
            return;
        }
        let Some(entry) = folder.entries.get(idx) else {
            return;
        };
        let host = d.host.clone();
        let path = folder.child_path(&entry.name);
        if entry.is_dir {
            self.open_directory(host, path, cx);
            return;
        }
        self.open_listed_file(
            RemoteFile { host, path },
            entry.size,
            d.owner(),
            (as_log, None),
            cx,
        );
    }
}

fn normalize_remote_dir(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed == "/" {
        "/".to_owned()
    } else {
        let stripped = trimmed.trim_end_matches('/');
        if stripped.is_empty() && trimmed.starts_with('/') {
            "/".to_owned()
        } else {
            stripped.to_owned()
        }
    }
}

fn bridge_ancestor_plan(
    root: Option<&str>,
    dir: &str,
    mut has_child: impl FnMut(&str, &str) -> bool,
    mut is_cached: impl FnMut(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    let Some(root) = root else {
        return (Vec::new(), Vec::new());
    };
    let Some(between) = explorer_reveal::remote_ancestors(root, dir) else {
        return (Vec::new(), Vec::new());
    };
    let dir_norm = normalize_remote_dir(dir);
    let mut chain = Vec::with_capacity(between.len() + 1);
    chain.push(normalize_remote_dir(root));
    chain.extend(between.iter().cloned());
    let mut to_fetch = Vec::new();
    for (idx, anc) in chain.iter().enumerate() {
        let next_path = chain
            .get(idx + 1)
            .map_or(dir_norm.as_str(), String::as_str);
        let next_name = next_path.rsplit('/').next().unwrap_or("");
        if !is_cached(anc) || (!next_name.is_empty() && !has_child(anc, next_name)) {
            to_fetch.push(anc.clone());
        }
    }
    (to_fetch, between)
}

impl Desk {
    fn listing_at_normalized(&self, path: &str) -> Option<&Rc<Folder>> {
        if let Some(folder) = self.folder.as_ref()
            && normalize_remote_dir(&folder.path) == path
        {
            return Some(folder);
        }
        self.listing_at(path)
    }

    fn apply_refreshed_listing(&mut self, path: &str, folder: Folder) {
        if let Some(root_path) = self
            .folder
            .as_ref()
            .filter(|f| normalize_remote_dir(&f.path) == path)
            .map(|f| f.path.clone())
        {
            if let Some(slot) = self.listing_at_mut(&root_path) {
                *slot = Rc::new(folder);
            }
            return;
        }
        let (_, ticket) = self.expand_tree_branch(path);
        if let Some(ticket) = ticket {
            let _ = self.finish_tree_branch(path, &ticket, Ok(folder));
        } else if let Some(slot) = self.listing_at_mut(path) {
            *slot = Rc::new(folder);
        }
    }
}

struct RefreshOutcome {
    ancestors: Vec<(String, Folder)>,
    target: Folder,
    nested: Vec<(String, Folder)>,
    partial_error: Option<(String, String)>,
}

impl Workspace {
    pub(crate) fn refresh_remote_dir(
        &mut self,
        dir: String,
        open_after: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let dir = normalize_remote_dir(&dir);
        if dir.is_empty() {
            self.status = "刷新远程目录失败 · 目录路径为空".into();
            return;
        }
        let open_after = open_after.filter(|p| !p.trim().is_empty());
        let Some(shell) = self.desk_index() else {
            return;
        };
        let Some(desk) = self.tabs.get(shell).and_then(Tab::desk) else {
            return;
        };
        let host = desk.host.clone();
        let owner = desk.owner();
        let binding = desk.bound_project().cloned();
        let root_pair = desk
            .folder
            .as_ref()
            .map(|f| (normalize_remote_dir(&f.path), f.path.clone()));
        let is_root = root_pair.as_ref().is_some_and(|(norm, _)| norm == &dir);
        let (fetch_ancestors, expand_ancestors) = bridge_ancestor_plan(
            root_pair.as_ref().map(|(norm, _)| norm.as_str()),
            &dir,
            |parent, child_name| {
                desk.listing_at_normalized(parent).is_some_and(|f| {
                    f.entries.iter().any(|e| e.is_dir && e.name == child_name)
                })
            },
            |path| desk.listing_at_normalized(path).is_some(),
        );
        let nested_dirs = open_after
            .as_deref()
            .and_then(|file_path| explorer_reveal::remote_ancestors(&dir, file_path))
            .unwrap_or_default();

        const REFRESH_STATUS: &str = "正在刷新远程目录…";
        let preserved_status = self.status.clone();
        let dest = host.clone();
        let target = dir.clone();
        let scope = binding.clone();
        let root_pair_bg = root_pair.clone();
        self.file_request_with_context(
            Request::Read,
            REFRESH_STATUS,
            move |session| {
                let list_dir = |session: &mut forge_remote::browser::ReadSession,
                                path: &str,
                                store_path: String|
                 -> Result<Folder, String> {
                    let entries = match scope
                        .as_ref()
                        .filter(|r| r.host() == dest && r.contains(path))
                    {
                        Some(r) => session.project_list(r, path)?,
                        None => session.list(&dest, path)?,
                    };
                    Ok(Folder::new(store_path, entries))
                };
                let mut partial_error = None;
                let mut ancestors = Vec::with_capacity(fetch_ancestors.len());
                for anc in fetch_ancestors {
                    let store_path = root_pair_bg
                        .as_ref()
                        .filter(|(norm, _)| norm == &anc)
                        .map_or_else(|| anc.clone(), |(_, raw)| raw.clone());
                    match list_dir(session, &anc, store_path) {
                        Ok(folder) => ancestors.push((anc, folder)),
                        Err(err) => {
                            if partial_error.is_none() {
                                partial_error = Some((anc, err));
                            }
                            break;
                        }
                    }
                }
                let target_store = if is_root {
                    root_pair_bg
                        .as_ref()
                        .map_or_else(|| target.clone(), |(_, raw)| raw.clone())
                } else {
                    target.clone()
                };
                let target_folder = list_dir(session, &target, target_store)?;
                let mut nested = Vec::with_capacity(nested_dirs.len());
                for sub in nested_dirs {
                    match list_dir(session, &sub, sub.clone()) {
                        Ok(folder) => nested.push((sub, folder)),
                        Err(err) => {
                            if partial_error.is_none() {
                                partial_error = Some((sub, err));
                            }
                            break;
                        }
                    }
                }
                Ok(RefreshOutcome {
                    ancestors,
                    target: target_folder,
                    nested,
                    partial_error,
                })
            },
            move |s, result, cx| {
                let clear_status = |s: &mut Workspace| {
                    if s.status == REFRESH_STATUS {
                        s.status.clear();
                    }
                };
                let Some(shell) = s.desk_index() else {
                    clear_status(s);
                    return;
                };
                let Some(d) = s.tabs.get_mut(shell).and_then(Tab::desk_mut) else {
                    clear_status(s);
                    return;
                };
                if !owner.ptr_eq(&d.owner())
                    || d.host != host
                    || d.bound_project() != binding.as_ref()
                {
                    clear_status(s);
                    return;
                }
                match result {
                    Err(err) => {
                        s.status = format!("刷新远程目录失败 · {err}");
                    }
                    Ok(outcome) => {
                        let count = outcome.target.entries.len();
                        let current_root_matches = root_pair
                            .as_ref()
                            .zip(d.folder.as_ref())
                            .is_some_and(|((expected, _), cur)| {
                                *expected == normalize_remote_dir(&cur.path)
                            });
                        let mut scroll_idx = None;
                        if current_root_matches {
                            for (anc, folder) in outcome.ancestors {
                                d.apply_refreshed_listing(&anc, folder);
                            }
                            for anc in expand_ancestors {
                                if d.listing_at_normalized(&anc).is_some() {
                                    let _ = d.expand_tree_branch(&anc);
                                }
                            }
                            d.apply_refreshed_listing(&dir, outcome.target);
                            for (sub, folder) in outcome.nested {
                                d.apply_refreshed_listing(&sub, folder);
                            }
                            let scroll_target = open_after.as_deref().unwrap_or(&dir);
                            let scroll_norm = normalize_remote_dir(scroll_target);
                            scroll_idx = d.tree_rows().and_then(|rows| {
                                rows.iter()
                                    .position(|r| normalize_remote_dir(&r.path()) == scroll_norm)
                            });
                        }
                        let file_size = open_after.as_deref().map_or(0, |path| {
                            let parent = normalize_remote_dir(
                                explorer_reveal::remote_parent(path)
                                    .as_deref()
                                    .unwrap_or(&dir),
                            );
                            let name = path.rsplit('/').next().unwrap_or("");
                            d.listing_at_normalized(&parent)
                                .and_then(|f| f.entries.iter().find(|e| e.name == name))
                                .map_or(0, |e| e.size)
                        });
                        let _ = d;
                        if let Some(idx) = scroll_idx {
                            s.panels
                                .keyboard
                                .remote
                                .scroll_to_item(idx, ScrollStrategy::Center);
                        }
                        s.reveal_section(Section::Remote);
                        if let Some((failed_dir, err)) = outcome.partial_error {
                            s.status = format!("刷新远程目录部分失败 ({failed_dir}) · {err}");
                            return;
                        }
                        if s.status == REFRESH_STATUS {
                            if !preserved_status.is_empty() {
                                s.status = preserved_status;
                            } else {
                                s.status = format!("已刷新远程目录  ·  {count} 项");
                            }
                        }
                        if let Some(file_path) = open_after {
                            s.open_listed_file(
                                RemoteFile {
                                    host,
                                    path: file_path,
                                },
                                file_size,
                                owner,
                                (false, Some(true)),
                                cx,
                            );
                        }
                    }
                }
            },
            cx,
        );
    }

    fn open_listed_file(
        &mut self,
        file: RemoteFile,
        size: u64,
        owner: Weak<()>,
        (as_log, new_tab): (bool, Option<bool>),
        cx: &mut Context<Self>,
    ) {
        if as_log || size > 1024 * 1024 {
            self.open_log(file, cx);
        } else {
            let open = new_tab.and_then(|new_tab| self.tree_open_intent(file.clone(), new_tab));
            if let Some(i) = self
                .tabs
                .iter()
                .position(|t| t.remote_file() == Some(&file))
            {
                if let Some(open) = open {
                    self.show_tree_editor(i, owner, &open);
                } else {
                    self.activate_remote(i, Some(owner));
                }
            } else {
                self.read_remote_as(file, None, open, cx);
            }
        }
    }
    pub(super) fn directory_search(&mut self) {
        let Some(d) = self.desk() else { return };
        let Some(f) = d.folder.as_ref() else {
            self.status = "请先打开远程项目目录".into();
            return;
        };
        if f.path == "." {
            self.status = "请先进入项目子目录再搜索".into();
            return;
        }
        if f.path.starts_with('/') {
            if let Some(request) = agent::Search::mounted(d, f) {
                self.ask(Mode::AgentSearch(Box::new(request)));
            } else {
                self.status = "请先按 Ctrl+Shift+E 确认此挂载项目再搜索".into();
            }
            return;
        }
        let panel = Picker::new(Choices::Files {
            host: d.host.clone(),
            dir: f.path.clone(),
            entries: f.entries.clone(),
        });
        self.ask(Mode::AgentSearch(Box::new(agent::Search::Files(panel))));
    }
    pub(super) fn directory_search_prefill(&mut self, query: String) {
        self.directory_search();
        if let Some(prompt) = self.prompt.as_mut()
            && matches!(prompt.mode, Mode::AgentSearch(_))
        {
            prompt.value = query;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Desk, Entry, Folder, RemoteFile, bridge_ancestor_plan, normalize_remote_dir};

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            is_dir,
            size: 0,
        }
    }

    #[test]
    fn refresh_preserves_siblings_and_expands_nested_branches() {
        let mut desk = Desk::new("dev".into());
        desk.install_folder(Some(Folder::new(
            "/a".into(),
            vec![entry("sibling", true), entry("b", true)],
        )));
        desk.apply_refreshed_listing("/a/sibling", Folder::new("/a/sibling".into(), vec![entry("keep.rs", false)]));
        desk.apply_refreshed_listing("/a/b", Folder::new("/a/b".into(), vec![entry("c", true)]));
        desk.apply_refreshed_listing("/a/b/c", Folder::new("/a/b/c".into(), vec![entry("d", true)]));
        desk.apply_refreshed_listing("/a/b/c/d", Folder::new("/a/b/c/d".into(), vec![entry("new.rs", false)]));

        // Refreshing root in place must keep sibling and nested branches expanded.
        desk.apply_refreshed_listing(
            "/a",
            Folder::new("/a".into(), vec![entry("sibling", true), entry("b", true), entry("extra.rs", false)]),
        );
        let paths: Vec<String> = desk
            .tree_rows()
            .unwrap()
            .iter()
            .map(|r| r.path())
            .collect();
        assert!(paths.contains(&"/a/sibling/keep.rs".to_owned()));
        assert!(paths.contains(&"/a/b/c/d/new.rs".to_owned()));
        assert!(paths.contains(&"/a/extra.rs".to_owned()));
    }

    #[test]
    fn bridge_ancestor_plan_refreshes_uncached_or_stale_intermediates() {
        assert_eq!(normalize_remote_dir("/a/b/"), "/a/b");
        assert_eq!(normalize_remote_dir("/"), "/");
        let (fetch, expand) = bridge_ancestor_plan(
            Some("/a"),
            "/a/b/c",
            |parent, child| parent == "/a" && child == "b",
            |path| path == "/a",
        );
        assert_eq!(fetch, vec!["/a/b".to_owned()]);
        assert_eq!(expand, vec!["/a/b".to_owned()]);

        let (fetch_stale, expand_stale) = bridge_ancestor_plan(
            Some("/a"),
            "/a/b/c",
            |_parent, _child| false,
            |path| path == "/a" || path == "/a/b",
        );
        assert_eq!(fetch_stale, vec!["/a".to_owned(), "/a/b".to_owned()]);
        assert_eq!(expand_stale, vec!["/a/b".to_owned()]);

        let (fetch_outside, expand_outside) = bridge_ancestor_plan(
            Some("/a"),
            "/other/x",
            |_parent, _child| false,
            |_path| false,
        );
        assert!(fetch_outside.is_empty());
        assert!(expand_outside.is_empty());
    }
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
