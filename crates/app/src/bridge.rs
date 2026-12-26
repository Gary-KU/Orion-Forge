//! Bind an editor to a PTY by identity. A label, host or tab number is not
//! unique: the same login often has several independent build shells.
use super::*;
mod follow;
mod open;
mod revisions;
use crate::files::Request;
use crate::picker::{Choices, Picker};
use forge_remote::browser::Entry;
pub(super) use open::FtProject;
pub(crate) use revisions::Publication;
use std::rc::Weak;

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
    revision_read: Option<std::sync::Arc<()>>,
    last: Weak<()>,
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
            revision_read: None,
            last: Weak::new(),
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
    pub fn owner(&self) -> Weak<()> {
        Rc::downgrade(&self.id)
    }
    fn owns(&self, file: &RemoteFile, owner: &Weak<()>) -> bool {
        file.host == self.host && self.owner().ptr_eq(owner)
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
    pub(super) fn desk_index(&self) -> Option<usize> {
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
    pub(super) fn activate_remote(&mut self, i: usize, link: Option<Weak<()>>) -> bool {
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
        if self.active != i {
            self.remember_location();
        }
        self.select(i);
        true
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
            }
        }
    }
    pub(super) fn peer_index(&self) -> Option<usize> {
        let shell = self.desk_index()?;
        if shell != self.active {
            return Some(shell);
        }
        let desk = self.tabs[shell].desk()?;
        let mut fallback = None;
        for (i, t) in self.tabs.iter().enumerate() {
            if let Content::Code(e) = &t.content
                && let Some((file, owner)) = e.origin.peer()
                && desk.owns(file, owner)
            {
                if desk.last.ptr_eq(&Rc::downgrade(&e.read_id)) {
                    return Some(i);
                }
                fallback = Some(i);
            }
        }
        fallback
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
        if self.visible_all()[2].is_some() {
            self.next_tile(false);
        } else if let Some(peer) = self.peer_index() {
            self.select(peer);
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
    pub(super) fn pair_peer(&mut self) {
        if let Some(peer) = self.peer_index() {
            self.forget_ft_pair();
            if self.other() == Some(peer) {
                self.single();
            } else {
                self.layout.maximized = false;
                self.split = Some(tiles::Tree::pair(
                    self.active,
                    peer,
                    false,
                    self.board.percent(),
                ));
            }
            self.layout.reveal_layout = true;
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
        let hint = (!s.frame.exited)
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

    pub(super) fn open_directory(&mut self, host: String, value: String, cx: &mut Context<Self>) {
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
        self.file_request(
            Request::Read,
            "正在核对远程目录…   Esc 取消",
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
                Ok(Folder { path, entries })
            },
            move |s, result| {
                let Some(i) = s.desk_index() else { return };
                let Some(d) = s.tabs[i].desk_mut() else {
                    return;
                };
                if !owner.ptr_eq(&d.owner()) || d.host != host {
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
                        }
                        d.folder = Some(Rc::new(folder));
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
        let path = format!("{}/{}", folder.path, entry.name);
        if entry.is_dir {
            self.open_directory(host, path, cx);
            return;
        }
        let file = RemoteFile { host, path };
        if as_log || entry.size > 1024 * 1024 {
            self.open_log(file, cx);
        } else if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.remote_file() == Some(&file))
        {
            self.activate_remote(i, Some(d.owner()));
        } else {
            self.read_remote(file, None, cx);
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
    use super::{Desk, RemoteFile};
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
}
