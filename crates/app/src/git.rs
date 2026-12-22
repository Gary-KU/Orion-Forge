//! Native, read-only project history. GPUI owns the view model. Only validated
//! project identities and typed queries cross the background executor boundary.
use super::*;
use forge_project::lanes::{Layout, Row};
use forge_remote::browser::ProjectRoot;
use forge_remote_agent::{
    git::{self as backend, Commit, Detail, Query, Reply, Status},
    index::Client,
};
use std::{
    cell::RefCell,
    rc::Weak,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

mod actions;
#[cfg(test)]
mod tests;
pub(crate) use actions::Op;
const PAGE: usize = 200;
const WINDOW: usize = 10_000;
const NO_ROOT: &str = "请先打开本地仓库，或在当前 SSH 会话中绑定并授权仓库根目录";
const REVOKED: &str = "项目或连接已变化，请从对应会话重新打开 Git";

// Git shares the index transport. Translate only the client's transport
// diagnostics, never turn a repository or authorization error into a key error.
fn remote_git_error(reason: String) -> String {
    if reason.starts_with("索引代理不可用") {
        "远端 Git 通道不可用。后台 SSH 需已核验的主机密钥和公钥登录，不复用终端密码。请核对连接与 Linux 代理 ~/.local/bin/forge-remote-agent（--index-stdio v2）。".into()
    } else if reason.starts_with("索引代理响应超时") {
        "远端 Git 查询超时，请检查 SSH 连接或缩小查询范围".into()
    } else if reason.starts_with("索引请求或响应无效") {
        "远端 Git 请求或响应无效，请检查项目路径、输入与代理协议（--index-stdio v2）".into()
    } else {
        reason
    }
}

#[derive(Clone)]
enum Source {
    Local(PathBuf),
    Remote(ProjectRoot, Weak<()>, Weak<()>),
}

impl Source {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(a), Self::Local(b)) => a == b,
            (Self::Remote(a, o, g), Self::Remote(b, p, h)) => a == b && o.ptr_eq(p) && g.ptr_eq(h),
            _ => false,
        }
    }
    fn valid(&self, s: &Workspace) -> bool {
        match self {
            Self::Local(root) => root == &s.cwd,
            Self::Remote(root, owner, generation) => s.tabs.iter().any(|t| {
                let Content::Shell(sh) = &t.content else {
                    return false;
                };
                let Some(desk) = &sh.desk else { return false };
                desk.owner().ptr_eq(owner)
                    && desk.index.binding_id().ptr_eq(generation)
                    && desk.bound_project() == Some(root)
                    && !sh.term.exited()
            }),
        }
    }
    fn file(&self, editor: &Editor) -> Option<String> {
        match (self, &editor.origin) {
            (Self::Local(root), Origin::Local(path)) => {
                let path = path.strip_prefix(root).ok()?.to_str()?;
                Some(path.replace(std::path::MAIN_SEPARATOR, "/"))
            }
            (Self::Remote(root, id, _), origin) => {
                let (file, owner) = origin.peer()?;
                if !owner.ptr_eq(id) || root.host() != file.host || !root.contains(&file.path) {
                    return None;
                }
                Some(
                    file.path
                        .strip_prefix(root.path())?
                        .strip_prefix('/')?
                        .to_owned(),
                )
            }
            _ => None,
        }
    }
}
#[derive(Default)]
struct Slot(Option<Arc<AtomicBool>>);
impl Slot {
    fn cancel(&mut self) {
        if let Some(t) = self.0.take() {
            t.store(true, Ordering::Release);
        }
    }
    fn start(&mut self) -> Arc<AtomicBool> {
        self.cancel();
        let token = Arc::new(AtomicBool::new(false));
        self.0 = Some(token.clone());
        token
    }
    fn finish(&mut self, t: &Arc<AtomicBool>) -> bool {
        if self.0.as_ref().is_some_and(|v| Arc::ptr_eq(v, t)) {
            self.0 = None;
            true
        } else {
            false
        }
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.cancel()
    }
}

pub(crate) struct Patch {
    pub path: String,
    pub lines: Vec<String>,
    pub hunks: Vec<usize>,
    pub width: f32,
    pub current: usize,
    pub scroll: UniformListScrollHandle,
}
impl Patch {
    fn new(path: String, text: String) -> Self {
        let mut hunks = vec![];
        let mut width = 0;
        let lines = text
            .lines()
            .enumerate()
            .map(|(i, line)| {
                if line.starts_with("@@ ") || line.starts_with("@@@ ") {
                    hunks.push(i);
                }
                width = width.max(
                    line.bytes()
                        .map(|b| if b == b'\t' { 4usize } else { 1 })
                        .sum::<usize>(),
                );
                line.to_owned()
            })
            .collect();
        Self {
            path,
            lines,
            hunks,
            width: 100. + width as f32 * 9.,
            current: 0,
            scroll: Default::default(),
        }
    }
    fn jump(&mut self, next: bool) {
        if self.hunks.is_empty() {
            return;
        }
        self.current = if next {
            (self.current + 1) % self.hunks.len()
        } else {
            self.current.checked_sub(1).unwrap_or(self.hunks.len() - 1)
        };
        self.scroll
            .scroll_to_item_strict(self.hunks[self.current], ScrollStrategy::Top);
    }
}

#[derive(Default)]
pub(crate) struct Model {
    pub status: Option<Status>,
    pub status_error: Option<String>,
    pub rows: Vec<(Commit, Row)>,
    pub layout: Layout,

    pub skip: usize,
    pub path: Option<String>,
    pub file: Option<String>,
    pub terminal: Option<Weak<()>>,
    pub current_branch: bool,
    pub search: String,
    pub selected: Option<String>,
    pub detail: Option<Detail>,
    pub patch: Option<Patch>,
    pub more: bool,
    pub error: Option<String>,
    log_error: Option<String>,
    pub scroll: UniformListScrollHandle,
    pub revoked: bool,
    jobs: [Slot; 4],
    search_left: usize,
}
const STATUS: usize = 0;
const LOG: usize = 1;
const DETAIL: usize = 2;
const DIFF: usize = 3;
impl Model {
    pub fn loading(&self) -> bool {
        self.jobs[LOG].0.is_some()
    }
    pub fn fetching(&self) -> bool {
        self.jobs[DETAIL].0.is_some() || self.jobs[DIFF].0.is_some()
    }
    pub fn problem(&self) -> Option<&str> {
        self.log_error.as_deref().or(self.error.as_deref())
    }
    pub fn status_action(&self, graph_active: bool) -> (&'static str, Op) {
        if self.status_error.is_some() {
            ("重试", Op::Status)
        } else if graph_active && self.jobs[STATUS].0.is_none() {
            ("刷新", Op::Refresh)
        } else {
            ("刷新", Op::Status)
        }
    }
    pub fn empty_message(&self) -> Option<&'static str> {
        if !self.rows.is_empty() || self.problem().is_some() {
            None
        } else if self.loading() {
            Some("正在读取提交…")
        } else if self.more {
            Some("当前范围未找到匹配")
        } else {
            Some("未找到提交")
        }
    }
    pub fn footer(&self) -> String {
        if self.log_error.is_some() {
            return if self.skip == 0 {
                "提交读取失败".into()
            } else {
                format!("后续读取失败 · 已查 {} 条", self.skip)
            };
        }
        if self.loading() {
            "正在读取…".into()
        } else if self.fetching() {
            "正在读取详情…".into()
        } else if self.search.is_empty() {
            format!("{} 条提交", self.skip)
        } else {
            format!(
                "已查 {} 条   ·   本页 {} 个结果",
                self.skip,
                self.rows.len()
            )
        }
    }
    pub fn page_action(&self) -> Option<(&'static str, Op)> {
        if !self.more || self.loading() || self.revoked {
            None
        } else if self.log_error.is_some() {
            Some((
                "重试",
                if self.skip == 0 {
                    Op::Refresh
                } else {
                    Op::More
                },
            ))
        } else {
            Some(("继续加载", Op::More))
        }
    }
    fn start(&mut self, kind: usize) -> Arc<AtomicBool> {
        match kind {
            STATUS => {
                self.status = None;
                self.status_error = None;
            }
            LOG => self.log_error = None,
            // A later click in the old window takes precedence over a pending
            // window replacement. Regular appends need no cancellation.
            DETAIL | DIFF if self.remaining_rows() < PAGE => self.jobs[LOG].cancel(),
            _ => {}
        }
        self.jobs[kind].start()
    }
    fn fail(&mut self, kind: usize, error: String) {
        match kind {
            STATUS => self.status_error = Some(error),
            LOG => self.log_error = Some(error),
            _ => self.error = Some(error),
        }
    }
    fn remaining_rows(&self) -> usize {
        WINDOW.saturating_sub(self.rows.len())
    }
    pub fn next_on_scroll(&self) -> bool {
        self.more
            && !self.loading()
            && self.problem().is_none()
            && self.remaining_rows() >= PAGE
            && (self.search.is_empty() || self.search_left > 0)
    }
    fn clear_selection(&mut self) {
        self.jobs[DETAIL].cancel();
        self.jobs[DIFF].cancel();
        self.patch = None;
        self.selected = None;
        self.detail = None;
    }
    fn reset(&mut self) {
        self.jobs[LOG].cancel();
        self.clear_selection();
        self.layout = Layout::default();
        self.rows.clear();
        self.skip = 0;
        self.more = true;
        self.error = None;
        self.log_error = None;
        self.search_left = 5;
        self.scroll = Default::default();
    }
    fn append(&mut self, commits: Vec<Commit>, scanned: usize) {
        // Only a validated, current response can replace the visible batch.
        // Searches may return fewer matches than scanned records, so the
        // remaining space need not be a multiple of PAGE. Keep lane continuity.
        if commits.len() > self.remaining_rows() {
            self.rows.clear();
            self.clear_selection();
            self.error = None;
            self.scroll = Default::default();
        }
        self.more = scanned == PAGE;
        self.skip += scanned;
        self.search_left = self.search_left.saturating_sub(1);

        for c in commits {
            // A text query omits arbitrary ancestors. Do not draw through
            // unrelated hits or accumulate unresolved edges indefinitely.
            let parents = if self.search.is_empty() {
                c.parents.as_slice()
            } else {
                &[]
            };
            let row = self.layout.push(&c.sha, parents);
            self.rows.push((c, row));
        }
    }
}
pub(crate) struct Repo {
    source: Source,
    pub title: String,
    pub model: RefCell<Model>,
    client: Arc<Mutex<Client>>,
}
impl Repo {
    fn new(source: Source) -> Self {
        let title = match &source {
            Source::Local(root) => root.display().to_string(),
            Source::Remote(root, ..) => format!("{} · {}", root.host(), root.path()),
        };
        Self {
            source,
            title,
            model: Default::default(),
            client: Default::default(),
        }
    }
    fn check(&self, s: &Workspace) -> bool {
        if self.model.borrow().revoked {
            return false;
        }
        if self.source.valid(s) {
            return true;
        }
        *self.model.borrow_mut() = Model {
            revoked: true,
            error: Some(REVOKED.into()),
            ..Default::default()
        };
        if let Ok(mut c) = self.client.try_lock() {
            c.reset();
        }
        false
    }
    fn request(self: &Rc<Self>, query: Query, cx: &mut Context<Workspace>) {
        let kind = match query {
            Query::Status => STATUS,
            Query::Log { .. } | Query::Search { .. } => LOG,
            Query::Detail { .. } => DETAIL,
            Query::Diff { .. } => DIFF,
        };
        let token = self.model.borrow_mut().start(kind);
        let flag = token.clone();
        let client = self.client.clone();
        let root = match &self.source {
            Source::Local(p) => Ok(p.clone()),
            Source::Remote(r, ..) => Err(r.clone()),
        };
        let file = if let Query::Diff { path, .. } = &query {
            Some(path.clone())
        } else {
            None
        };
        let work = cx.background_executor().spawn(async move {
            let stopped = || flag.load(Ordering::Acquire);
            if stopped() {
                return Err("已取消".into());
            }
            match root {
                Ok(path) => backend::local(&path, &query, stopped),
                Err(project) => {
                    let mut c = client.lock().map_err(|_| "Git 通道不可用")?;
                    if stopped() {
                        return Err("已取消".into());
                    }
                    let result =
                        backend::remote(&mut c, &project, query, stopped).map_err(remote_git_error);
                    if stopped() {
                        c.reset();
                    }
                    result
                }
            }
        });
        let weak = Rc::downgrade(self);
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                let Some(repo) = weak.upgrade() else { return };
                if !repo.check(s) || !repo.model.borrow_mut().jobs[kind].finish(&token) {
                    return;
                }
                let mut m = repo.model.borrow_mut();
                let mut first = None;
                let mut next = false;
                match result {
                    Ok(Reply::Status(v)) => {
                        m.status = Some(v);
                        m.status_error = None;
                    }
                    Ok(result @ (Reply::Log(_) | Reply::Search { .. })) => {
                        match result {
                            Reply::Log(page) => {
                                let count = page.len();
                                m.append(page, count);
                            }
                            Reply::Search { entries, scanned } => m.append(entries, scanned),
                            _ => unreachable!(),
                        }
                        if m.selected.is_none() && m.patch.is_none() && m.jobs[DIFF].0.is_none() {
                            first = m.rows.first().map(|r| r.0.sha.clone());
                        }
                        next = m.rows.is_empty() && m.next_on_scroll();
                    }
                    Ok(Reply::Detail(v)) => m.detail = Some(v),
                    Ok(Reply::Diff(text)) => {
                        m.patch = Some(Patch::new(file.unwrap_or_default(), text))
                    }
                    Err(e) => m.fail(kind, e),
                }
                drop(m);
                if let Some(sha) = first {
                    repo.select(sha, cx);
                }
                if next {
                    repo.more(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn select(self: &Rc<Self>, sha: String, cx: &mut Context<Workspace>) {
        let mut m = self.model.borrow_mut();
        m.clear_selection();
        m.selected = Some(sha.clone());
        m.error = None;
        drop(m);
        self.request(Query::Detail { sha }, cx);
    }
    fn more(self: &Rc<Self>, cx: &mut Context<Workspace>) {
        let m = self.model.borrow();
        if m.loading() || !m.more || m.revoked {
            return;
        }
        let reference = m.current_branch.then(|| "HEAD".into());
        let path = m.path.clone();
        let q = if m.search.is_empty() {
            Query::Log {
                reference,
                path,
                skip: m.skip,
                limit: PAGE,
            }
        } else {
            Query::Search {
                reference,
                path,
                skip: m.skip,
                limit: PAGE,
                search: m.search.clone(),
            }
        };
        drop(m);
        self.request(q, cx);
    }
    fn reload(self: &Rc<Self>, cx: &mut Context<Workspace>) {
        self.model.borrow_mut().reset();
        self.more(cx);
    }
}
