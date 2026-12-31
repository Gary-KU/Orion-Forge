//! Remote directory prompting, authorization, listing, entry opening,
//! and directory search.
use super::*;
use crate::picker::{Choices, Picker};

impl Workspace {
    pub(crate) fn remote_prompt(&mut self, cx: &mut Context<Self>) {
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
    pub(crate) fn authorize_parent_directory(
        &mut self,
        host: String,
        parent: String,
        cx: &mut Context<Self>,
    ) {
        self.authorize_project_ancestor(host, parent, cx);
    }

    /// Breadcrumb clicks can jump several levels at once. The click itself is
    /// the explicit consent to resolve and authorize that ancestor directory.
    pub(crate) fn authorize_project_ancestor(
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

    pub(crate) fn select_directory(&mut self, host: String, value: String, cx: &mut Context<Self>) {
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
    pub(crate) fn open_entry(&mut self, folder: &Rc<Folder>, idx: usize, cx: &mut Context<Self>) {
        self.open_entry_as(folder, idx, false, cx);
    }
    pub(crate) fn open_entry_as(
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

    pub(super) fn open_listed_file(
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
    pub(crate) fn directory_search(&mut self) {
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
    pub(crate) fn directory_search_prefill(&mut self, query: String) {
        self.directory_search();
        if let Some(prompt) = self.prompt.as_mut()
            && matches!(prompt.mode, Mode::AgentSearch(_))
        {
            prompt.value = query;
        }
    }
}
