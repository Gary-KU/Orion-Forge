//! ft can request navigation. Authority comes from a user-confirmed Desk,
//! never the PTY, even when another shell has the same SSH destination.
use super::*;
use crate::Approval;
use crate::git::Repo;
use forge_remote::browser::ProjectRoot;
use forge_terminal::{OpenKind, OpenTarget};

const OUTSIDE: &str = "ft 目标不在已确认的项目内，请按 Ctrl+Shift+E 核对目录";
const STALE: &str = "SSH 会话、目录或 ft 请求已变化，未授权。请重新运行 ft";
const GIT_STALE: &str = "SSH 会话、目录或项目授权已变化或请求已过期，请重新按 Ctrl+Shift+G";
pub(super) const CONFLICT: &str = "此文件已在另一个会话中打开，请手动切换到原标签";

fn public(path: &str) -> bool {
    path.split('/')
        .skip(1)
        .all(|part| part.split(':').all(forge_project::public_name))
}

impl follow::Scope {
    pub(super) fn resolve_target(&self, target: &OpenTarget) -> Result<String, &'static str> {
        let path = if target.kind == OpenKind::File {
            self.resolve_file(&target.path).filter(|p| p != self.root())
        } else {
            self.resolve_ft(&target.path)
        }
        .ok_or(OUTSIDE)?;
        public(&path)
            .then_some(path)
            .ok_or("ft 无法打开受保护的路径")
    }
}

// Only an explicit UI action can continue to Git. An identical ft directory
// hint carries no such intent, even on the same terminal.
struct GitIntent {
    session: Weak<()>,
    binding: Weak<()>,
    approval: Approval,
}

/// The prompt is descriptive only. Nothing, including the destination,
/// is reconstructed from its displayed value or taken from an OSC host.
pub(crate) struct FtProject {
    host: String,
    owner: Weak<()>,
    pub(super) cwd: String,
    pub(super) target: OpenTarget,
    conflict: bool,
    reported: Option<String>,
    prior: Option<String>,
    selected: Option<ProjectRoot>,
    grant: Option<project_grants::Grant>,
    git: Option<GitIntent>,
}

impl FtProject {
    pub fn host(&self) -> &str {
        &self.host
    }

    pub(crate) fn for_git(&self) -> bool {
        self.git.is_some()
    }

    pub(crate) fn approval(&self) -> Option<Approval> {
        self.git.as_ref().map(|git| git.approval.clone())
    }

    fn git_request(desk: &Desk, session: &Rc<()>, cwd: String) -> Option<Self> {
        if !forge_remote::browser::valid_project_directory(&cwd) {
            return None;
        }
        Some(Self {
            host: desk.host.clone(),
            owner: desk.owner(),
            prior: desk.scope.as_ref().map(|s| s.root().to_owned()),
            reported: Some(cwd.clone()),
            cwd: cwd.clone(),
            target: OpenTarget {
                kind: OpenKind::Directory,
                path: cwd,
                line: None,
                col: None,
            },
            conflict: false,
            selected: None,
            grant: None,
            git: Some(GitIntent {
                session: Rc::downgrade(session),
                binding: desk.index.binding_id(),
                approval: Approval::new(),
            }),
        })
    }

    fn git_root_request(
        desk: &Desk,
        session: &Rc<()>,
        terminal_cwd: String,
        root: String,
    ) -> Option<Self> {
        let mut request = Self::git_request(desk, session, terminal_cwd)?;
        request.cwd = root.clone();
        request.target.path = root;
        Some(request)
    }

    fn saved_grant(&self) -> Option<project_grants::Grant> {
        project_grants::find(&self.host, &self.cwd, &self.target.path).unwrap_or_default()
    }

    fn candidate(cwd: &str, target: &OpenTarget) -> bool {
        // A lexical rejection before showing the prompt. The actual login
        // root and remote path are still checked by SFTP after consent.
        if !cwd.starts_with('/') || cwd.ends_with('/') || !public(&target.path) {
            return false;
        }
        let Some(tail) = target.path.strip_prefix(cwd) else {
            return false;
        };
        if tail.is_empty() {
            return target.kind != OpenKind::File;
        }
        if !tail.starts_with('/') || target.kind == OpenKind::Focus {
            return false;
        }
        let path = format!(".{tail}");
        match target.kind {
            OpenKind::File => forge_remote::browser::validate_hint_file(&path).is_ok(),
            _ => forge_remote::browser::validate_directory(&path).is_ok(),
        }
    }

    fn describe(&self) -> String {
        if self.for_git() {
            return format!("项目目录   {}", self.cwd);
        }
        let action = if self.target.kind == OpenKind::File {
            "打开文件"
        } else {
            "打开目录"
        };
        let mut text = if self.selected.is_some() {
            format!("实际项目目录   {}", self.cwd)
        } else {
            format!("项目目录   {}\n{action}   {}", self.cwd, self.target.path)
        };
        if let Some(line) = self.target.line {
            text.push_str(&format!("   ·   行 {line}"));
        }
        if let Some(col) = self.target.col {
            text.push_str(&format!("   ·   列 {col}"));
        }
        text
    }

    fn matches(&self, desk: &Desk, cwd: Option<&str>) -> bool {
        !self.conflict
            && self.git.as_ref().is_none_or(|git| {
                git.binding.ptr_eq(&desk.index.binding_id()) && git.approval.fresh()
            })
            && desk.scope.as_ref().map(|s| s.root()) == self.prior.as_deref()
            && desk.host == self.host
            && desk.owner().ptr_eq(&self.owner)
            && cwd == self.reported.as_deref()
    }

    pub(super) fn check(
        &self,
        s: &Workspace,
        root: Option<&ProjectRoot>,
    ) -> Result<(), &'static str> {
        let stale = if self.for_git() { GIT_STALE } else { STALE };
        let desk = s.tabs.get(s.active).and_then(Tab::desk).ok_or(stale)?;
        if !s.ready_shell() || !self.matches(desk, s.reported().as_deref()) {
            return Err(stale);
        }
        if let Some(git) = &self.git {
            if !matches!(&s.tabs[s.active].content, Content::Shell(sh)
                if git.session.ptr_eq(&Rc::downgrade(&sh.id)))
            {
                return Err(GIT_STALE);
            }
            // The stored grant may have been revoked or replaced during SFTP.
            if root.is_some() && self.grant.is_some() && self.saved_grant() != self.grant {
                return Err(GIT_STALE);
            }
        }
        if let Some(root) = root
            && self.target.kind == OpenKind::File
        {
            let scope = follow::Scope::bound(root.clone());
            let file = RemoteFile {
                host: self.host.clone(),
                path: scope.resolve_target(&self.target)?,
            };
            if s.tabs
                .iter()
                .any(|tab| tab.remote_file() == Some(&file) && !owns_tab(desk, tab, &file))
            {
                return Err(CONFLICT);
            }
        }
        Ok(())
    }
}

fn owns_tab(desk: &Desk, tab: &Tab, file: &RemoteFile) -> bool {
    matches!(&tab.content, Content::Code(e)
        if matches!(&e.origin, Origin::Remote { owner, .. } if desk.owns(file, owner)))
}

impl Workspace {
    pub(crate) fn open_current_git(&mut self, cx: &mut Context<Self>) {
        // Editors (including SSH peers), local terminals and existing graphs
        // keep their own Git source. Never infer a shell from an editor.
        let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return self.open_git(false, cx);
        };
        let Some(desk) = sh.desk.as_deref() else {
            return self.open_git(false, cx);
        };
        if sh.frame.exited || sh.term.exited() {
            self.status = "SSH 会话已结束，请重新连接".into();
            return;
        }
        let Some(cwd) = sh.term.working_directory() else {
            self.status = "SSH 尚未报告当前目录，请先启用目录集成再按 Ctrl+Shift+G".into();
            return;
        };
        if desk.bound_project().is_some()
            && desk
                .scope
                .as_ref()
                .and_then(|s| s.resolve_ft(&cwd))
                .is_some()
        {
            return self.open_git(false, cx);
        }
        if !self.ready_shell() {
            self.status = "请先完成当前操作，再按 Ctrl+Shift+G".into();
            return;
        }
        let Some(mut request) = FtProject::git_request(desk, &sh.id, cwd) else {
            self.status = "请进入具体的非敏感项目目录，再按 Ctrl+Shift+G".into();
            return;
        };
        // Only an existing, matching grant can cover a parent. Never derive
        // one from a previous folder, repository discovery or a common prefix.
        request.grant = request.saved_grant();
        if request.grant.is_some() {
            self.authorize_project(request, cx);
        } else {
            self.prompt_project(request);
        }
        cx.notify();
    }

    /// Ask for explicit consent to widen the current session grant to the
    /// repository root discovered above it. The graph is reopened from the
    /// associated shell only after the normal SFTP project checks pass.
    pub(crate) fn prompt_git_repository_root(
        &mut self,
        repo: &Rc<Repo>,
        root: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(term) = repo.model.borrow().terminal.clone() else {
            return false;
        };
        let Some(index) = self.tabs.iter().position(
            |t| matches!(&t.content, Content::Shell(sh) if Rc::downgrade(&sh.id).ptr_eq(&term)),
        ) else {
            return false;
        };
        if index != self.active {
            self.select(index);
        }
        if !self.ready_shell() {
            return false;
        }
        let Some(Content::Shell(sh)) = self.tabs.get(index).map(|t| &t.content) else {
            return false;
        };
        let Some(desk) = sh.desk.as_deref() else {
            return false;
        };
        let Some(cwd) = sh.term.working_directory() else {
            return false;
        };
        if !forge_remote::browser::valid_project_directory(&root)
            || !(cwd == root || cwd.strip_prefix(&root).is_some_and(|p| p.starts_with('/')))
        {
            return false;
        }
        let Some(mut request) = FtProject::git_root_request(desk, &sh.id, cwd, root) else {
            return false;
        };
        request.grant = request.saved_grant();
        if request.grant.is_some() {
            self.authorize_project(request, cx);
        } else {
            self.prompt_project(request);
        }
        true
    }

    fn prompt_project(&mut self, request: FtProject) {
        self.prompt = Some(Prompt {
            value: request.describe(),
            mode: Mode::ConfirmFtProject(Box::new(request)),
        });
    }

    /// A stored grant only permits reconnecting to this host to compare the
    /// SFTP login and physical root. Recheck both before listing any entry.
    fn authorize_project(&mut self, request: FtProject, cx: &mut Context<Self>) {
        if let Err(e) = request.check(self, None) {
            self.status = e.into();
            return;
        }
        let dest = request.host.clone();
        let hint = request
            .grant
            .as_ref()
            .map_or_else(|| request.cwd.clone(), |g| g.physical.clone());
        let target = request.target.clone();
        let saved = request.grant.clone();
        let selected = request.selected.clone();
        let git = request.for_git();
        self.file_request_with_context(
            Request::Read,
            "正在核对远程项目…   Esc 取消",
            move |session| {
                let root = if let Some(root) = selected {
                    root
                } else {
                    session.resolve_project(&dest, &hint)?
                };
                if root.host() != dest
                    || root.physical() != hint
                    || saved.as_ref().is_some_and(|g| g.login != root.login())
                {
                    return Err("项目路径或登录目录已变更，请按 Ctrl+Shift+E 重新确认".into());
                }
                let scope = follow::Scope::bound(root.clone());
                let path = scope.resolve_target(&target)?;
                if git {
                    // resolve_project already checked the physical root and its
                    // parents. For a remembered ancestor, verify the reported
                    // child too. Neither case needs a directory enumeration.
                    if path != root.path() {
                        let current = session.resolve_project(&dest, &target.path)?;
                        if current.login() != root.login()
                            || current.physical() != target.path
                            || current.path() != path
                        {
                            return Err(GIT_STALE.into());
                        }
                    }
                    return Ok((root, None));
                }
                let dir = if target.kind == OpenKind::File {
                    path.rsplit_once('/').ok_or(OUTSIDE)?.0.to_owned()
                } else {
                    path
                };
                let entries = session.project_list(&root, &dir)?;
                Ok((root, Some(Folder { path: dir, entries })))
            },
            move |s, result, cx| {
                if let Err(e) = request.check(s, result.as_ref().ok().map(|(root, _)| root)) {
                    s.status = e.into();
                    return;
                }
                let (root, folder) = match result {
                    Ok(result) => result,
                    Err(error) => {
                        s.status = error;
                        return;
                    }
                };
                let save_error = if request.grant.is_none() {
                    project_grants::remember(root.host(), root.physical(), root.login()).err()
                } else {
                    None
                };
                // The PTY may report a new cwd while the grant store is locked.
                if request.for_git() && request.reported != s.reported() {
                    s.status = GIT_STALE.into();
                    return;
                }
                let Some(d) = s.tabs[s.active].desk_mut() else {
                    return;
                };
                d.index = Default::default();
                d.scope = Some(follow::Scope::bound(root));
                d.index.offer_after_open =
                    request.target.kind == OpenKind::File && save_error.is_none();
                d.folder = folder.map(Rc::new);
                if request.for_git() {
                    s.status.clear();
                    s.open_git(false, cx);
                } else {
                    let count = d.folder.as_ref().map_or(0, |f| f.entries.len());
                    s.reveal_section(Section::Remote);
                    s.status = format!("已打开远程目录  ·  {count} 项");
                    if request.target.kind == OpenKind::File {
                        s.open_hint(request.target, cx);
                    } else if save_error.is_none() {
                        s.offer_project_tools(cx);
                    }
                }
                if let Some(reason) = save_error {
                    s.status = format!("仅本次授权 · 未记住此项目 · {reason}");
                }
            },
            cx,
        );
    }

    pub(crate) fn confirm_ft_project(&mut self, request: FtProject, cx: &mut Context<Self>) {
        self.authorize_project(request, cx);
    }

    pub(super) fn offer_resolved_project(
        &mut self,
        root: ProjectRoot,
        exact: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.desk() else { return };
        if root.host() != d.host || !self.ready_shell() {
            self.status = STALE.into();
            return;
        }
        let cwd = root.physical().to_owned();
        let request = FtProject {
            host: d.host.clone(),
            owner: d.owner(),
            cwd: cwd.clone(),
            reported: self.reported(),
            prior: d.scope.as_ref().map(|s| s.root().to_owned()),
            target: OpenTarget {
                kind: OpenKind::Directory,
                path: cwd,
                line: None,
                col: None,
            },
            selected: Some(root),
            grant: None,
            git: None,
            conflict: false,
        };
        if exact {
            self.authorize_project(request, cx);
        } else {
            self.prompt_project(request);
        }
        cx.notify();
    }

    fn ready_shell(&self) -> bool {
        self.prompt.is_none()
            && self.picker.is_none()
            && self.operation.is_none()
            && self.welcome.is_none()
            && matches!(self.tabs.get(self.active).map(|t| &t.content), Some(Content::Shell(sh)) if !sh.frame.exited && !sh.term.exited() && sh.desk.is_some())
    }
    fn show_code(&mut self, index: usize, target: &OpenTarget) {
        let shell = self.active;
        let temporary = self.split.is_none() || self.is_ft_pair(shell);
        self.forget_ft_pair();
        self.remember_location();
        self.select(index);
        // Selecting a tab already places it in the current layout. Never
        // replace an existing user split just to implement an ft round trip.
        if temporary {
            self.show_pair(shell);
            if self.split.is_some()
                && let Content::Code(e) = &self.tabs[index].content
            {
                let pair = (Rc::downgrade(&e.read_id), self.split_ratio());
                if let Some(d) = self.tabs[shell].desk_mut() {
                    d.ft_pair = Some(pair);
                }
            }
        }
        if let Content::Code(ed) = &mut self.tabs[index].content
            && let Some(line) = target.line
        {
            ed.doc.set_cursor(
                line.saturating_sub(1),
                target.col.unwrap_or(1).saturating_sub(1),
            );
            ed.reveal(self.grid, &self.prefs);
        }
        self.reveal_layout = true;
    }
    pub(crate) fn open_hint(&mut self, target: OpenTarget, cx: &mut Context<Self>) {
        if let Some(Mode::ConfirmFtProject(request)) = self.prompt.as_mut().map(|p| &mut p.mode) {
            if request.target != target {
                request.conflict = true;
                self.status = if request.for_git() { GIT_STALE } else { STALE }.into();
            }
            return;
        }
        if !self.ready_shell() {
            if self.operation.is_some() {
                self.status = "当前正在处理远程操作，完成后请再运行 ft".into();
            }
            return;
        }
        if target.kind == OpenKind::Focus
            && let Some(i) = self.peer_index()
        {
            self.show_code(i, &target);
            return;
        }
        let Some(d) = self.tabs[self.active].desk() else {
            return;
        };
        // A fresh cwd can select a different project. Never infer a broader
        // grant from "ft ..", a sibling spelling or a terminal-supplied host.
        let resolved = d.scope.as_ref().map(|s| s.resolve_target(&target));
        if !matches!(resolved, Some(Ok(_))) {
            let Some(cwd) = self.reported() else {
                self.status = "未取得 SSH 当前目录，按 Ctrl+Shift+E 核对项目".into();
                return;
            };
            // A saved scope may contain both a nested cwd and a sibling path.
            // Without it, never offer an implicit grant above the reported cwd.
            let grant = project_grants::find(&d.host, &cwd, &target.path).unwrap_or_default();
            if grant.is_none() && !FtProject::candidate(&cwd, &target) {
                let reason = resolved.and_then(Result::err).unwrap_or(OUTSIDE);
                self.status = if target.kind != OpenKind::File {
                    format!(
                        "ft 目标超出当前项目授权目录；请先在远程文件面板点「上级」授权，或按 Ctrl+Shift+E 选择目录（{reason}）"
                    )
                } else {
                    reason.into()
                };
                return;
            }
            let request = FtProject {
                host: d.host.clone(),
                owner: d.owner(),
                reported: Some(cwd.clone()),
                cwd,
                target,
                prior: d.scope.as_ref().map(|s| s.root().to_owned()),
                conflict: false,
                grant,
                selected: None,
                git: None,
            };
            if request.grant.is_some() {
                self.authorize_project(request, cx)
            } else {
                self.prompt_project(request)
            }
            return;
        }
        let (Some(scope), Some(Ok(path))) = (&d.scope, resolved) else {
            return;
        };
        let binding = scope.binding.clone();
        let host = d.host.clone();
        let owner = d.owner();
        let expected_host = host.clone();
        let expected_root = scope.root().to_owned();
        let current = move |s: &Self| {
            s.ready_shell()
                && s.tabs[s.active].desk().is_some_and(|d| {
                    d.owner().ptr_eq(&owner)
                        && d.host == expected_host
                        && d.scope
                            .as_ref()
                            .is_some_and(|scope| scope.root() == expected_root)
                })
        };
        let dest = host.clone();
        if target.kind != OpenKind::File {
            self.file_request(
                Request::Read,
                "ft 正在列目录…   Esc 取消",
                move |session| {
                    let entries = match binding {
                        Some(root) => session.project_list(&root, &path)?,
                        None => session.list_connected(&dest, &path)?,
                    };
                    Ok(Folder { path, entries })
                },
                move |s, result| {
                    if !current(s) {
                        return;
                    }
                    match result {
                        Ok(folder) => {
                            if let Some(d) = s.tabs[s.active].desk_mut() {
                                if let Some(scope) = &mut d.scope {
                                    scope.enabled = false;
                                }
                                s.status = format!("远程目录   {}", folder.path);
                                d.folder = Some(Rc::new(folder));
                                s.reveal_section(Section::Remote);
                            }
                        }
                        Err(e) => s.status = format!("ft 列目录失败 · {e}   Ctrl+Shift+E 重新连接"),
                    }
                },
                cx,
            );
            return;
        }
        let file = RemoteFile {
            host,
            path: path.clone(),
        };
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.remote_file() == Some(&file))
        {
            if owns_tab(d, &self.tabs[i], &file) {
                self.show_code(i, &target);
                self.offer_after_ft_file(cx);
            } else {
                self.status = CONFLICT.into();
            }
            return;
        }
        self.file_request_with_context(
            Request::Read,
            "ft 正在读取文本…   Esc 取消",
            move |session| {
                let text = match binding {
                    Some(root) => session.project_read(&root, &path)?,
                    None => session.read_connected(&dest, &path)?,
                };
                if forge_project::binary_or_private(text.as_bytes()) {
                    return Err("受保护的文件或二进制内容".into());
                }
                Ok(text)
            },
            move |s, result, cx| {
                if !current(s) || s.tabs.iter().any(|t| t.remote_file() == Some(&file)) {
                    return;
                }
                match result.and_then(|text| Tab::from_remote(file, text)) {
                    Ok(mut tab) => {
                        if let Content::Code(e) = &mut tab.content
                            && let Origin::Remote { owner, .. } = &mut e.origin
                            && let Some(d) = s.desk()
                        {
                            *owner = d.owner();
                        }
                        s.tabs.push(tab);
                        s.show_code(s.tabs.len() - 1, &target);
                        s.offer_after_ft_file(cx);
                    }
                    Err(e) => s.status = format!("ft 读取失败 · {e}   Ctrl+Shift+E 核对连接"),
                }
            },
            cx,
        )
    }
    fn offer_after_ft_file(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.desk_index()
            && let Some(d) = self.tabs[i].desk_mut()
            && std::mem::take(&mut d.index.offer_after_open)
        {
            self.offer_project_tools(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Desk, FtProject, OpenKind, OpenTarget, follow::Scope};
    use std::{rc::Rc, time::Instant};

    const CWD: &str = "/home/a/proj";

    fn target(kind: OpenKind, path: &str) -> OpenTarget {
        OpenTarget {
            path: path.into(),
            kind,
            line: None,
            col: None,
        }
    }

    #[test]
    fn first_ft_refuses_escape_and_protected_components_before_consent() {
        for path in [
            "/home/a/project/f",
            "/home/a/proj/../f",
            "/home/a/proj/.ssh/config",
            "/home/a/proj/key.pem:7",
            "/home/a/proj",
            "/home/a/proj//f",
        ] {
            assert!(
                !FtProject::candidate(CWD, &target(OpenKind::File, path)),
                "{path}"
            );
        }
        assert!(!FtProject::candidate(
            "/",
            &target(OpenKind::Directory, "/")
        ));
        assert!(FtProject::candidate(CWD, &target(OpenKind::Focus, CWD)));
        assert!(FtProject::candidate(
            CWD,
            &target(OpenKind::Directory, "/home/a/proj/src")
        ));
        let file = target(OpenKind::File, "/home/a/proj/src/f:2");
        assert!(FtProject::candidate(CWD, &file));
        assert!(
            Scope::new(CWD.into(), ".".into())
                .resolve_target(&file)
                .is_err()
        );
        let scope = Scope::new(CWD.into(), "./proj".into());
        assert_eq!(scope.resolve_target(&file).unwrap(), "./proj/src/f:2");
    }

    #[test]
    fn git_consent_uses_only_the_reported_directory_not_a_previous_scope() {
        let session = Rc::new(());
        let mut desk = Desk::new("dev@fixture:2222".into());
        desk.scope = Some(Scope::new(CWD.into(), "./proj".into()));
        let path = "/mnt/storage/user/RK356x/AN14/operation/android/kernel-6.1";
        let request = FtProject::git_request(&desk, &session, path.into()).unwrap();
        assert!(request.for_git());
        assert_eq!(request.host(), "dev@fixture:2222");
        assert_eq!(request.cwd, path);
        assert_eq!(request.target, target(OpenKind::Directory, path));
        assert!(request.grant.is_none() && request.selected.is_none());
        assert_eq!(request.describe(), format!("项目目录   {path}"));
        assert!(request.matches(&desk, Some(path)));
        assert!(!request.matches(&desk, Some(CWD)));
        assert!(!request.matches(&desk, None));
        for invalid in [
            "/",
            "/mnt",
            "./proj",
            "/home/a/../proj",
            "/home/a//proj",
            "/home/a/.ssh",
            "/home/a/proj/.git",
            "/etc/ssh",
        ] {
            assert!(FtProject::git_request(&desk, &session, invalid.into()).is_none());
        }
    }

    #[test]
    fn git_consent_expires_on_rebind_even_with_no_prior_scope() {
        let session = Rc::new(());
        let mut desk = Desk::new("same".into());
        let request = FtProject::git_request(&desk, &session, CWD.into()).unwrap();
        assert!(request.matches(&desk, Some(CWD)));
        assert!(!request.matches(&Desk::new("same".into()), Some(CWD)));
        desk.index = Default::default();
        assert!(!request.matches(&desk, Some(CWD)));
        let mut expired = FtProject::git_request(&desk, &session, CWD.into()).unwrap();
        expired.git.as_mut().unwrap().approval = crate::Approval(Rc::new(Instant::now()));
        assert!(!expired.matches(&desk, Some(CWD)));
    }

    #[test]
    fn consent_is_bound_to_unchanged_owner_host_and_reported_directory() {
        let mut desk = Desk::new("same".into());
        let mut request = FtProject {
            host: desk.host.clone(),
            owner: desk.owner(),
            cwd: CWD.into(),
            reported: Some(CWD.into()),
            prior: None,
            selected: None,
            grant: None,
            git: None,
            target: target(OpenKind::Directory, CWD),
            conflict: false,
        };
        assert!(!request.for_git());
        assert!(request.matches(&desk, Some(CWD)));
        assert!(!request.matches(&Desk::new("same".into()), Some(CWD)));
        assert!(!request.matches(&desk, Some("/home/a/other")));
        assert!(!request.matches(&desk, None));
        desk.host = "other".into();
        assert!(!request.matches(&desk, Some(CWD)));
        desk.host = "same".into();
        desk.scope = Some(Scope::new(CWD.into(), "./proj".into()));
        assert!(!request.matches(&desk, Some(CWD)));
        desk.scope = None;
        request.conflict = true;
        assert!(!request.matches(&desk, Some(CWD)));
    }
}
