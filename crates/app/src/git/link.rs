//! The desk is the sole owner of a grant. Graphs borrow it weakly; jobs get
//! only the exact pair and a cancellation flag, never a wider project root.
use super::*;
use crate::bridge::Desk;
use backend::External;

pub(super) fn outside(reason: &str) -> bool {
    [
        "Git 元数据超出项目授权",
        "不受支持或越界的 .git 链接",
        "不支持或越界的 .git 链接",
    ]
    .into_iter()
    .any(|prefix| reason.starts_with(prefix))
}

pub(super) struct Permit {
    pub(super) external: External,
    pub(super) cancel: Arc<AtomicBool>,
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

pub(crate) struct SessionLink {
    root: ProjectRoot,
    owner: Weak<()>,
    generation: Weak<()>,
    permit: Rc<Permit>,
}

impl SessionLink {
    pub(super) fn current(&self, d: &Desk) -> bool {
        self.owner.ptr_eq(&d.owner())
            && self.generation.ptr_eq(&d.index.binding_id())
            && d.bound_project() == Some(&self.root)
    }
}

impl Source {
    fn owns(&self, d: &Desk) -> bool {
        matches!(self, Self::Remote(root, owner, generation, _)
            if d.owner().ptr_eq(owner) && d.index.binding_id().ptr_eq(generation)
                && d.bound_project() == Some(root))
    }
    fn permit<'a>(&self, s: &'a Workspace) -> Option<&'a Rc<Permit>> {
        let desk = s.tabs.iter().filter_map(Tab::desk).find(|d| self.owns(d))?;
        let grant = desk.git_link.as_ref()?;
        grant.current(desk).then_some(&grant.permit)
    }
}

// The service validates the candidate too. Only display unambiguous absolute
// paths and never apply an ancestor's grant to a different nested repository.
fn candidate(link: &External, cwd: &str) -> bool {
    let clean = |path: &str| {
        path.split('/').all(|part| !matches!(part, "" | "." | ".."))
            && !path.chars().any(char::is_control)
    };
    (link.repo.is_empty() || (clean(&link.repo) && within(&link.repo, cwd).is_some()))
        && link.metadata.strip_prefix('/').is_some_and(clean)
}

fn details(root: &str, link: &External, replacing: bool) -> String {
    let tree = if link.repo.is_empty() {
        root.to_owned()
    } else {
        format!("{root}/{}", link.repo)
    };
    let note = if replacing {
        "将替换本会话上一次外置授权。"
    } else {
        ""
    };
    format!(
        "工作树：{tree}\nGit 目录：{}\n仅本次 SSH 项目会话只读，不扩大项目范围。{note}",
        link.metadata
    )
}

pub(crate) struct LinkRequest {
    pub(crate) approval: Approval,
    repo: Weak<Repo>,
    active: usize,
    review: Weak<()>,
    host: String,
    external: External,
    previous: Option<Weak<Permit>>,
}
impl LinkRequest {
    pub(crate) fn target(&self) -> String {
        self.host.clone()
    }
}

fn unchanged(previous: &Option<Weak<Permit>>, current: Option<&Rc<Permit>>) -> bool {
    match (previous, current) {
        (None, None) => true,
        (Some(old), Some(now)) => old.ptr_eq(&Rc::downgrade(now)),
        _ => false,
    }
}

impl Repo {
    pub(super) fn link_valid(&self, s: &Workspace) -> bool {
        self.link.as_ref().is_none_or(|weak| {
            self.source
                .permit(s)
                .is_some_and(|p| weak.ptr_eq(&Rc::downgrade(p)))
        })
    }
    pub(super) fn link_failure(&self, reason: &str) -> bool {
        // Preserve independent channels on known size/time limits. Unknown
        // failures on the privileged path must not leave stale history visible.
        outside(reason)
            || reason.starts_with("仓库位置已变化")
            || reason.starts_with("仓库已切换")
            || (self.link.is_some()
                && !["Git 数据超过安全上限", "Git 查询超时", "索引代理响应超时"]
                    .into_iter()
                    .any(|p| reason.starts_with(p)))
    }
    fn successor(&self, link: Option<Weak<Permit>>, error: Option<&str>) -> Rc<Repo> {
        let mut next = Repo::new(self.source.clone());
        next.link = link;
        let m = next.model.get_mut();
        let old = self.model.borrow();
        m.terminal = old.terminal.clone();
        // Re-discover the prefix before sending a file filter. Never carry
        // over a commit, patch, status or manual path from the old target.
        m.waiting_history = old.waiting_history || (old.file.is_some() && old.file == old.path);
        if let Some(error) = error {
            m.review_on_open = old.review_on_open;
            m.blocked = true;
            m.status_error = Some(error.into());
            m.log_error = Some(error.into());
        }
        drop(old);
        self.revoke(REVOKED);
        Rc::new(next)
    }
}

impl Workspace {
    // A graph is not a file browser. Allow only the explicit tools panel
    // to locate its live SSH owner without broadening desk_index().
    pub(crate) fn tool_desk_index(&self) -> Option<usize> {
        let Some(graph) = self.active_git() else {
            return self.desk_index();
        };
        if graph.model.borrow().revoked || !graph.source.valid(self) {
            return None;
        }
        self.tabs
            .iter()
            .position(|t| t.desk().is_some_and(|d| graph.source.owns(d)))
    }

    pub(super) fn git_mounted(&self, repo: &Rc<Repo>) -> bool {
        self.panels
            .git_drawer
            .as_ref()
            .is_some_and(|r| Rc::ptr_eq(r, repo))
            || self
                .tabs
                .iter()
                .any(|t| matches!(&t.content, Content::Graph(g) if Rc::ptr_eq(g, repo)))
    }
    pub(super) fn git_current(&self, repo: &Rc<Repo>) -> bool {
        self.active_git()
            .or_else(|| self.panels.git_drawer.clone())
            .is_some_and(|r| Rc::ptr_eq(&r, repo))
            && repo.check(self)
            && self.git_source().is_some_and(|src| src.same(&repo.source))
    }
    pub(crate) fn has_git_link(&self, repo: &Repo) -> bool {
        repo.source.permit(self).is_some()
    }
    fn replace_graph(&mut self, old: &Rc<Repo>, next: &Rc<Repo>) -> bool {
        let mut graph = false;
        for t in &mut self.tabs {
            if let Content::Graph(g) = &mut t.content
                && Rc::ptr_eq(g, old)
            {
                *g = next.clone();
                graph = true;
            }
        }
        if self
            .panels
            .git_drawer
            .as_ref()
            .is_some_and(|g| Rc::ptr_eq(g, old))
        {
            self.panels.git_drawer = Some(next.clone());
        }
        graph
    }
    fn resume_link(&mut self, repo: &Rc<Repo>, cx: &mut Context<Self>) {
        let Some(permit) = repo.source.permit(self) else {
            return;
        };
        let next = repo.successor(Some(Rc::downgrade(permit)), None);
        let graph = self.replace_graph(repo, &next);
        next.request(Query::Status, cx);
        if graph {
            next.reload(cx);
        }
    }
    fn clear_grant(&mut self, source: &Source, reason: &str) {
        let Some(grant) = source.permit(self).map(Rc::downgrade) else {
            return;
        };
        if let Some(d) = self
            .tabs
            .iter_mut()
            .filter_map(Tab::desk_mut)
            .find(|d| source.owns(d))
        {
            d.git_link = None;
        }
        // Includes pinned editor history and the drawer, even when hidden.
        let mut affected: Vec<Rc<Repo>> = Vec::new();
        for g in self
            .panels
            .git_drawer
            .iter()
            .chain(self.tabs.iter().filter_map(|t| match &t.content {
                Content::Graph(g) => Some(g),
                _ => None,
            }))
        {
            if g.link.as_ref().is_some_and(|l| l.ptr_eq(&grant))
                && !g.model.borrow().revoked
                && !affected.iter().any(|v| Rc::ptr_eq(v, g))
            {
                affected.push(g.clone());
            }
        }
        for old in affected {
            let next = old.successor(None, Some(reason));
            self.replace_graph(&old, &next);
        }
    }
    pub(super) fn revoke_git_link(&mut self, repo: &Repo, cx: &mut Context<Self>) {
        self.clear_grant(&repo.source, "外置 Git 授权已撤销");
        self.status = "已撤销本项目的外置 Git 授权".into();
        cx.notify();
    }
    pub(super) fn stop_git_link(
        &mut self,
        repo: &Rc<Repo>,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        let scope = outside(&reason);
        let error = remote_git_error(reason);
        if repo.link.is_some() {
            self.clear_grant(&repo.source, &format!("外置授权已停止。{error}"));
            return;
        }
        let next = repo.successor(None, Some(&error));
        next.model.borrow_mut().blocked = scope;
        self.replace_graph(repo, &next);
        // Only an explicit Open Graph can raise the first review. Passive
        // cwd following can re-check a known pair, never prompt or grant.
        if scope && next.model.borrow().review_on_open && self.git_current(&next) {
            self.inspect_git_link(&next, true, cx);
        } else if scope
            && let Some(p) = next.source.permit(self)
            && next
                .source
                .location()
                .is_some_and(|loc| candidate(&p.external, loc.cwd()))
        {
            self.inspect_git_link(&next, false, cx);
        }
    }
    pub(super) fn inspect_git_link(
        &mut self,
        repo: &Rc<Repo>,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        let Source::Remote(root, _, _, loc) = &repo.source else {
            return;
        };
        if !repo.model.borrow().blocked {
            return;
        }
        let token = {
            let mut m = repo.model.borrow_mut();
            m.review = None;
            m.review_on_open = false;
            m.inspection.start()
        };
        let active = self.active;
        let previous = repo.source.permit(self).map(Rc::downgrade);
        let cwd = loc.cwd().to_owned();
        let project = root.clone();
        let flag = token.clone();
        let work = cx.background_executor().spawn(async move {
            let stopped = || flag.load(Ordering::Acquire);
            let link = backend::ssh_inspect(&project, &cwd, stopped)?;
            candidate(&link, &cwd)
                .then_some(link)
                .ok_or_else(|| "无效的工作树或 Git 目录".into())
        });
        let weak = Rc::downgrade(repo);
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                let Some(repo) = weak.upgrade() else { return };
                if !repo.model.borrow_mut().inspection.finish(&token) {
                    return;
                }
                cx.notify();
                if !s.git_mounted(&repo)
                    || !repo.check(s)
                    || !unchanged(&previous, repo.source.permit(s))
                    || (explicit
                        && (s.active != active
                            || !s.git_current(&repo)
                            || s.prompt.is_some()
                            || s.picker.is_some()
                            || s.welcome.is_some()))
                {
                    return;
                }
                let link = match result {
                    Ok(link) => link,
                    Err(e) => {
                        let error = remote_git_error(e);
                        let mut m = repo.model.borrow_mut();
                        m.status_error = Some(error.clone());
                        m.log_error = Some(error);
                        return;
                    }
                };
                let existing = repo.source.permit(s);
                if existing.is_some_and(|p| p.external == link) {
                    s.resume_link(&repo, cx);
                    return;
                }
                // A different pointer in the same worktree invalidates old
                // tabs even if the user declines the replacement.
                if existing.is_some_and(|p| p.external.repo == link.repo) {
                    s.clear_grant(&repo.source, "Git 目录已变化，请重新核对");
                }
                if explicit {
                    let previous = repo.source.permit(s).map(Rc::downgrade);
                    let Source::Remote(root, ..) = &repo.source else {
                        return;
                    };
                    let review = Rc::new(());
                    let req = LinkRequest {
                        approval: Approval::new(),
                        repo: weak.clone(),
                        active,
                        review: Rc::downgrade(&review),
                        host: root.host().to_owned(),
                        external: link,
                        previous,
                    };
                    repo.model.borrow_mut().review = Some(review);
                    s.prompt = Some(Prompt {
                        value: details(root.physical(), &req.external, req.previous.is_some()),
                        mode: Mode::GitLink(Box::new(req)),
                    });
                }
            });
        })
        .detach();
    }
    pub(crate) fn confirm_git_link(&mut self, req: LinkRequest, cx: &mut Context<Self>) {
        let Some(repo) = req.repo.upgrade() else {
            self.status = REVOKED.into();
            return;
        };
        if !req.approval.fresh() {
            self.status = "核对已过期，请重新核对此仓库".into();
            return;
        }
        if !unchanged(&req.previous, repo.source.permit(self))
            || self.active != req.active
            || !self.git_current(&repo)
            || !repo
                .model
                .borrow()
                .review
                .as_ref()
                .is_some_and(|r| req.review.ptr_eq(&Rc::downgrade(r)))
        {
            self.status = REVOKED.into();
            return;
        }
        let Source::Remote(root, owner, generation, loc) = &repo.source else {
            return;
        };
        if !candidate(&req.external, loc.cwd()) || req.host != root.host() {
            return;
        }
        self.clear_grant(&repo.source, "外置授权已替换，请重新核对");
        let Some(d) = self
            .tabs
            .iter_mut()
            .filter_map(Tab::desk_mut)
            .find(|d| repo.source.owns(d))
        else {
            return;
        };
        d.git_link = Some(SessionLink {
            root: root.clone(),
            owner: owner.clone(),
            generation: generation.clone(),
            permit: Rc::new(Permit {
                external: req.external,
                cancel: Default::default(),
            }),
        });
        // Every Git exec rechecks this exact pointer before accessing the store.
        self.resume_link(&repo, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{External, Ordering, Permit, Rc, Repo, Source, candidate, details, unchanged};

    fn kernel() -> External {
        serde_json::from_value(serde_json::json!({
            "repo": "", "login": "/home/user",
            "root": "/mnt/storage/user/RK356x/AN14/operation/android/kernel-6.1",
            "metadata": "/mnt/storage/user/RK356x/AN14/operation/.allgitrepositories/android-kernel-6.1.git"
        })).unwrap()
    }

    #[test]
    fn confirmation_shows_physical_tree_and_only_the_exact_candidate() {
        let root = "/mnt/storage/user/RK356x/AN14/operation/android/kernel-6.1";
        let mut link = kernel();
        assert!(candidate(&link, "") && candidate(&link, "drivers/net"));
        let text = details(root, &link, false);
        assert!(text.contains(root) && text.contains(&link.metadata));
        link.repo = "android/kernel-6.1".into();
        assert!(candidate(&link, "android/kernel-6.1/drivers"));
        assert!(!candidate(&link, "android/kernel-6.10"));
        assert!(!candidate(&link, "android"));
        assert!(details("/project", &link, true).contains("/project/android/kernel-6.1"));
        for bad in ["/", "//repo", "../repo", "/x/../repo", "/a\nb", "/repo/"] {
            link.metadata = bad.into();
            assert!(!candidate(&link, "android/kernel-6.1"));
        }
    }

    #[test]
    fn replacing_even_an_identical_grant_stops_workers_and_stale_reviews() {
        let grant = || {
            Rc::new(Permit {
                external: kernel(),
                cancel: Default::default(),
            })
        };
        let first = grant();
        let stop = first.cancel.clone();
        let previous = Some(Rc::downgrade(&first));
        assert!(unchanged(&previous, Some(&first)));
        drop(first);
        assert!(stop.load(Ordering::Acquire));
        assert!(!unchanged(&previous, None));
        assert!(!unchanged(&previous, Some(&grant())));
    }

    #[test]
    fn target_change_clears_all_jobs_and_rediscovers_history() {
        let old = Repo::new(Source::Local("fixture".into()));
        let pending = {
            let mut m = old.model.borrow_mut();
            m.repository = Some("kernel".into());
            m.file = Some("drivers/net.c".into());
            m.path = m.file.clone();
            m.selected = Some("a".repeat(40));
            m.inspection.start()
        };
        let new = old.successor(None, Some("已撤销"));
        assert!(pending.load(Ordering::Acquire));
        assert!(old.model.borrow().revoked);
        let m = new.model.borrow();
        assert!(m.waiting_history && m.blocked);
        assert!(m.path.is_none() && m.repository.is_none() && m.selected.is_none());
        assert_eq!(m.problem(), Some("已撤销"));
    }
}
