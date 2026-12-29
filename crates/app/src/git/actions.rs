use super::*;

#[derive(Clone)]
pub(crate) enum Op {
    Open,
    InspectLink,
    CancelInspect,
    RevokeLink,
    Status,
    IncludeUntracked,
    Refresh,
    Branch,
    Filter(bool),
    Path(Option<String>),
    Select(String),
    Patch(Option<String>, String),
    Back,
    Hunk(bool),
    More,
    AutoPage,
    Copy(String),
    Fill(String),
}

pub(super) fn reference_command(sha: &str) -> Option<String> {
    (sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| ["git", "show", "--no-ext-diff", "--no-textconv", sha, "--"].join(" "))
}

impl Workspace {
    pub(super) fn git_source(&self) -> Option<Source> {
        match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Graph(g)) => g.check(self).then(|| g.source.clone()),
            Some(Content::Shell(sh)) if sh.reconnect.is_some() || sh.desk.is_some() => {
                Source::shell(sh, false).ok()
            }
            Some(Content::Code(ed)) if !matches!(ed.origin, Origin::Local(_)) => {
                let desk = self.desk()?;
                let root = desk.bound_project()?;
                let (file, owner) = ed.origin.peer()?;
                if !owner.ptr_eq(&desk.owner())
                    || root.host() != file.host
                    || !root.contains(&file.path)
                {
                    return None;
                }
                let path = within(root.path(), &file.path).filter(|p| !p.is_empty())?;
                Some(Source::Remote(
                    root.clone(),
                    desk.owner(),
                    desk.index.binding_id(),
                    RemoteLocation::File(path),
                ))
            }
            _ => Some(Source::Local(self.cwd.clone())),
        }
    }
    pub(crate) fn active_git(&self) -> Option<Rc<Repo>> {
        match &self.tabs.get(self.active)?.content {
            Content::Graph(repo) => Some(repo.clone()),
            _ => None,
        }
    }
    fn git_for(&self, source: &Source) -> Option<Rc<Repo>> {
        self.panels
            .git_drawer
            .iter()
            .chain(self.tabs.iter().filter_map(|tab| match &tab.content {
                Content::Graph(repo) => Some(repo),
                _ => None,
            }))
            .find(|r| r.source.same(source) && !r.model.borrow().revoked)
            .cloned()
    }

    pub(crate) fn git_hint(&self) -> &'static str {
        match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Shell(sh)) if sh.desk.is_some() || sh.reconnect.is_some() => {
                Source::shell(sh, false)
                    .err()
                    .unwrap_or("点击读取当前 SSH 仓库")
            }
            _ => NO_ROOT,
        }
    }

    // One SSH-following tab. Local graphs and explicit editor history stay pinned.
    // Neither a terminal title nor a change of active tab grants remote Git access.
    fn sync_ssh_graph(&mut self, cx: &mut Context<Self>) {
        let graph = self
            .tabs
            .iter()
            .position(|t| matches!(&t.content,Content::Graph(g) if g.source.follows()));
        let drawer = self.panels.section == Section::Git && !self.panels.sidebar_hidden;
        if !drawer && graph.is_none() {
            return;
        }
        let old = graph.and_then(|i| match &self.tabs[i].content {
            Content::Graph(g) => Some(g.clone()),
            _ => None,
        });
        let sh = match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Shell(sh)) if sh.desk.is_some() || sh.reconnect.is_some() => sh,
            Some(Content::Graph(g)) if g.source.follows() => {
                let Some(sh) = self.tabs.iter().find_map(|t| match &t.content {
                    Content::Shell(sh) if sh.desk.as_ref().is_some_and(|d| g.can_follow(d)) => {
                        Some(sh)
                    }
                    _ => None,
                }) else {
                    return;
                };
                sh
            }
            _ => return,
        };
        let source = match Source::shell(sh, false) {
            Ok(src) => src,
            Err(reason) => {
                if let Some(repo) = old {
                    let same_desk = sh.desk.as_deref().is_some_and(|d| repo.can_follow(d));
                    if same_desk || (!repo.model.borrow().revoked && !repo.valid(self)) {
                        repo.pause(
                            if same_desk { sh.desk.as_deref() } else { None },
                            if same_desk { reason } else { REVOKED },
                        );
                    }
                }
                return;
            }
        };
        if old
            .as_ref()
            .is_some_and(|g| !g.model.borrow().revoked && g.source.same(&source))
        {
            return;
        }
        let repo = if let Some(current) = self.git_for(&source) {
            current
        } else {
            let repo = Rc::new(Repo::new(source));
            repo.model.borrow_mut().terminal = Some(Rc::downgrade(&sh.id));
            repo.request(Query::Status, cx);
            repo
        };
        if let Some(index) = graph {
            if let Some(prev) = old {
                prev.revoke(REVOKED)
            }
            self.tabs[index].content = Content::Graph(repo.clone());
            repo.reload(cx);
        }
        if drawer {
            self.panels.git_drawer = Some(repo);
        }
    }
    pub(crate) fn sync_git(&mut self, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            if let Content::Shell(sh) = &mut tab.content
                && let Some(d) = sh.desk.as_mut()
                && let Some(grant) = &d.git_link
                && (sh.term.exited() || !grant.current(d))
            {
                d.git_link = None;
            }
        }
        self.sync_ssh_graph(cx);
        for t in &self.tabs {
            if let Content::Graph(g) = &t.content {
                g.check(self);
            }
        }
        if self.panels.section != Section::Git || self.panels.sidebar_hidden {
            self.panels.git_drawer = None;
            return;
        }
        let next = self
            .git_source()
            .filter(|src| src.valid(self))
            .and_then(|src| self.git_for(&src));
        self.panels.git_drawer = next;
    }
    pub(crate) fn show_git_drawer(&mut self, cx: &mut Context<Self>) {
        if let Some(Tab {
            content: Content::Shell(sh),
            ..
        }) = self.tabs.get_mut(self.active)
            && let Ok(Source::Remote(_, _, binding, _)) = Source::shell(sh, true)
            && let Some(d) = sh.desk.as_mut()
        {
            d.git_binding = binding;
        }
        let Some(source) = self.git_source().filter(|src| src.valid(self)) else {
            self.panels.git_drawer = None;
            self.status = self.git_hint().into();
            return;
        };
        let repo = self
            .git_for(&source)
            .unwrap_or_else(|| Rc::new(Repo::new(source)));
        if let Some(Content::Code(e)) = self.tabs.get(self.active).map(|t| &t.content)
            && matches!(repo.source, Source::Local(_))
        {
            repo.model.borrow_mut().file = repo.source.file(e);
        }
        if let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content) {
            repo.model.borrow_mut().terminal = sh.recall_supported().then(|| Rc::downgrade(&sh.id));
        } else if let Some(i) = self.desk_index()
            && let Content::Shell(sh) = &self.tabs[i].content
        {
            repo.model.borrow_mut().terminal = Some(Rc::downgrade(&sh.id));
        }
        repo.request(Query::Status, cx);
        self.panels.git_drawer = Some(repo);
    }
    pub(crate) fn git_tab(&mut self, g: &Rc<Repo>) {
        let index = self
            .tabs
            .iter()
            .position(|t| matches!(&t.content,Content::Graph(v) if Rc::ptr_eq(g,v) || (g.source.follows() && v.source.follows())))
            .unwrap_or_else(|| {
                self.tabs.push(Tab {
                    name: "Git Graph".into(),
                    content: Content::Graph(g.clone()),
                });
                self.tabs.len() - 1
            });
        if let Content::Graph(old) = &self.tabs[index].content
            && !Rc::ptr_eq(old, g)
        {
            old.revoke(REVOKED);
        }
        self.tabs[index].content = Content::Graph(g.clone());
        self.select(index);
        self.reveal_section(Section::Git);
        self.panels.git_drawer = Some(g.clone());
    }
    pub(crate) fn open_git(&mut self, history: bool, cx: &mut Context<Self>) {
        self.show_git_drawer(cx);
        let Some(g) = self.panels.git_drawer.clone() else {
            return;
        };
        let file = g.model.borrow().file.clone();
        let discovering = matches!(g.source, Source::Remote(_, _, _, RemoteLocation::File(_)))
            && g.model.borrow().repository.is_none();
        if history
            && ((file.is_none() && !discovering)
                || !matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                ))
        {
            self.status = "当前文件不在绑定的项目目录中".into();
            return;
        }
        self.git_tab(&g);
        {
            let mut m = g.model.borrow_mut();
            m.review_on_open = g.remote();
            m.waiting_history = history && discovering;
            m.path = if history { file } else { None };
            m.search.clear();
        }
        g.reload(cx);
        cx.notify();
    }
    pub(crate) fn git_filter(&mut self, path: bool, value: String, cx: &mut Context<Self>) {
        let Some(g) = self.active_git().filter(|r| r.check(self)) else {
            return;
        };
        let value = value.trim().to_owned();
        let mut m = g.model.borrow_mut();
        if path {
            let v = value.trim_end_matches('/');
            if value.starts_with('/')
                || value.contains('\\')
                || (!v.is_empty() && v.split('/').any(|p| matches!(p, "" | "." | "..")))
            {
                self.status = "请使用仓库内相对路径".into();
                self.prompt = Some(Prompt {
                    mode: Mode::GitFilter(true),
                    value,
                });
                return;
            }
            m.path = (!v.is_empty()).then(|| v.to_owned());
            m.waiting_history = false;
        } else if value.len() > 256 {
            self.status = "搜索词最多 256 个 UTF-8 字节".into();
            self.prompt = Some(Prompt {
                mode: Mode::GitFilter(false),
                value,
            });
            return;
        } else {
            m.search = value;
        }
        drop(m);
        g.reload(cx);
    }
    pub(crate) fn has_live_git_terminal(&self, repo: &Repo) -> bool {
        let Some(target) = repo.model.borrow().terminal.clone() else {
            return false;
        };
        self.tabs.iter().any(|t| {
            let Content::Shell(sh) = &t.content else {
                return false;
            };
            let same = match &repo.source {
                Source::Remote(_, owner, ..) => {
                    sh.desk.as_ref().is_some_and(|d| owner.ptr_eq(&d.owner()))
                }
                Source::Local(root) => sh.desk.is_none() && sh.local_root.as_ref() == Some(root),
            };
            same && !sh.term.exited() && target.ptr_eq(&Rc::downgrade(&sh.id))
        })
    }
    pub(crate) fn git_op(&mut self, repo: &Rc<Repo>, op: Op, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.picker.is_some() || self.welcome.is_some() {
            return;
        }
        if !self.git_current(repo) {
            self.status = REVOKED.into();
            cx.notify();
            return;
        }
        match op {
            Op::InspectLink => self.inspect_git_link(repo, true, cx),
            Op::CancelInspect => repo.model.borrow_mut().inspection.cancel(),
            Op::RevokeLink => self.revoke_git_link(repo, cx),
            Op::Open => {
                if repo.model.borrow().busy() {
                    return;
                }
                if let Some(root) = repo.model.borrow().suggested_root.clone()
                    && self.prompt_git_repository_root(repo, root, cx)
                {
                    cx.notify();
                    return;
                }
                self.git_tab(repo);
                if repo.model.borrow().blocked {
                    self.inspect_git_link(repo, true, cx);
                } else {
                    let empty = {
                        let mut m = repo.model.borrow_mut();
                        m.error = None;
                        m.log_error = None;
                        let empty = m.rows.is_empty();
                        if empty {
                            m.review_on_open = repo.remote();
                        }
                        empty
                    };
                    if empty {
                        repo.reload(cx);
                    }
                }
            }
            Op::Status => {
                if repo.model.borrow().busy() {
                    return;
                }
                let retry_graph = repo.model.borrow().blocked && self.active_git().is_some();
                repo.request(Query::Status, cx);
                if retry_graph {
                    repo.reload(cx);
                }
            }
            Op::IncludeUntracked => {
                if repo.model.borrow().busy() {
                    return;
                }
                let tracked = repo.model.borrow().tracked_only;
                repo.model.borrow_mut().tracked_only = !tracked;
                repo.request(Query::Status, cx)
            }
            Op::Refresh => {
                if repo.model.borrow().busy() {
                    return;
                }
                repo.request(Query::Status, cx);
                repo.reload(cx);
            }
            Op::Path(path) => {
                let mut model = repo.model.borrow_mut();
                model.waiting_history = false;
                model.path = path;
                drop(model);
                repo.reload(cx);
            }
            Op::Branch => {
                if repo.model.borrow().busy() {
                    return;
                }
                let mut m = repo.model.borrow_mut();
                m.current_branch = !m.current_branch;
                drop(m);
                repo.reload(cx);
            }
            Op::Filter(path) => {
                let m = repo.model.borrow();
                self.prompt = Some(Prompt {
                    mode: Mode::GitFilter(path),
                    value: if path {
                        m.path.clone().unwrap_or_default()
                    } else {
                        m.search.clone()
                    },
                });
            }
            Op::AutoPage => {
                if repo.model.borrow().next_on_scroll() {
                    repo.more(cx)
                }
            }
            Op::More => {
                let mut m = repo.model.borrow_mut();
                if m.loading() || !m.more {
                    return;
                }
                m.search_left = 5;
                drop(m);
                repo.more(cx)
            }
            Op::Select(sha) => repo.select(sha, cx),
            Op::Fill(sha) => {
                let target = repo.model.borrow().terminal.clone();
                let command = reference_command(&sha);
                let ok = self.tabs.iter().enumerate().find_map(|(i, t)| {
                    let Content::Shell(sh) = &t.content else {
                        return None;
                    };
                    let same = match &repo.source {
                        Source::Remote(_, owner, ..) => {
                            sh.desk.as_ref().is_some_and(|d| owner.ptr_eq(&d.owner()))
                        }
                        Source::Local(root) => {
                            sh.desk.is_none() && sh.local_root.as_ref() == Some(root)
                        }
                    };
                    (same
                        && !sh.term.exited()
                        && target
                            .as_ref()
                            .is_some_and(|id| id.ptr_eq(&Rc::downgrade(&sh.id)))
                        && sh.prompt_text().as_deref() == Some(""))
                    .then_some(i)
                });
                if let (Some(i), Some(cmd)) = (ok, command)
                    && repo.model.borrow().selected.as_ref() == Some(&sha)
                    && let Content::Shell(sh) = &mut self.tabs[i].content
                    && sh.term.send(cmd.as_bytes())
                {
                    self.select(i);
                    self.status = "已填入 git show，未发送回车".into();
                } else {
                    self.status = "原终端不可用或提示符非空，未发送。点击短 SHA 可复制".into();
                }
            }
            Op::Copy(sha) => {
                cx.write_to_clipboard(ClipboardItem::new_string(sha));
                self.status = "已复制完整 SHA".into();
            }
            Op::Patch(sha, path) => {
                self.git_tab(repo);
                let mut m = repo.model.borrow_mut();
                let initial = m.skip == 0 && !m.loading();
                if initial {
                    m.reset();
                }
                m.patch = None;
                m.error = None;
                drop(m);
                repo.request(Query::Diff { sha, path }, cx);
                if initial {
                    repo.more(cx);
                }
            }
            Op::Back => {
                let mut m = repo.model.borrow_mut();
                m.jobs[DIFF].cancel();
                m.patch = None;
                m.error = None;
            }
            Op::Hunk(next) => {
                if let Some(p) = repo.model.borrow_mut().patch.as_mut() {
                    p.jump(next);
                    self.show_git_bars(&p.scroll, cx);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn open_git_file(
        &mut self,
        repo: &Rc<Repo>,
        repo_rel: &str,
        cx: &mut Context<Self>,
    ) {
        if !repo.check(self) {
            self.status = REVOKED.into();
            cx.notify();
            return;
        }
        let Some(loc) = repo.file_location(repo_rel) else {
            self.status = "无法解析此文件的有效路径".into();
            cx.notify();
            return;
        };
        match loc {
            FileLocation::Local(path) => {
                if let Some(i) = self
                    .tabs
                    .iter()
                    .position(|t| matches!(&t.content, Content::Code(e) if matches!(&e.origin, Origin::Local(p) if p == &path)))
                {
                    self.select(i);
                    self.reveal_active_file_if_enabled(cx);
                } else {
                    self.open_at(path, None, cx);
                }
            }
            FileLocation::Remote {
                host,
                path,
                project,
                owner,
            } => {
                let file = RemoteFile { host, path: path.clone() };
                if let Some(i) = self
                    .tabs
                    .iter()
                    .position(|t| t.remote_file() == Some(&file))
                {
                    if self.activate_remote(i, Some(owner)) {
                        self.reveal_active_file_if_enabled(cx);
                    }
                    return;
                }
                let expected_repo = repo.clone();
                let target_file = file.clone();
                self.file_request_with_context(
                    crate::files::Request::Read,
                    "正在读取文件…",
                    move |session| session.project_read(&project, &path),
                    move |s, result, cx| {
                        if !expected_repo.valid(s) {
                            s.status = "项目或会话已切换，未打开文件".into();
                            return;
                        }
                        if let Some(i) = s
                            .tabs
                            .iter()
                            .position(|t| t.remote_file() == Some(&target_file))
                        {
                            if s.activate_remote(i, Some(owner)) {
                                s.reveal_active_file_if_enabled(cx);
                            }
                            return;
                        }
                        match result.and_then(|text| Tab::from_remote(target_file, text)) {
                            Ok(tab) => {
                                s.tabs.push(tab);
                                s.activate_remote(s.tabs.len() - 1, Some(owner));
                                s.reveal_active_file_if_enabled(cx);
                            }
                            Err(e) => {
                                s.status = format!("无法打开文件：{e}");
                            }
                        }
                    },
                    cx,
                );
            }
        }
    }
}
