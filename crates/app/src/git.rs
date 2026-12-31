//! Native, read-only project history. GPUI owns the view model. Only validated
//! project identities and typed queries cross the background executor boundary.
use super::*;
use forge_project::lanes::{Layout, Row};
use forge_remote::browser::ProjectRoot;
use forge_remote_agent::git::{self as backend, Commit, Detail, Query, Reply, Status};
use std::{
    cell::RefCell,
    rc::Weak,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

mod actions;
mod link;
mod navigation;
pub(crate) use link::{LinkRequest, SessionLink};
#[cfg(test)]
mod tests;
pub(crate) use actions::Op;
const PAGE: usize = 200;
const SSH_FIRST_PAGE: usize = 30;
const NO_CWD: &str = "SSH 尚未报告目录，请先启用 ft 集成";
const OUTSIDE: &str = "当前 SSH 目录超出项目授权，请按 Ctrl+Shift+G 核对新项目";
const NEED_GIT: &str = "请在当前 SSH 会话点击「读取当前项目」启用 Git";
fn within(root: &str, cwd: &str) -> Option<String> {
    let suffix = cwd.strip_prefix(root)?;
    if suffix.is_empty() {
        return Some(String::new());
    }
    suffix.strip_prefix('/').map(str::to_owned)
}
const WINDOW: usize = 10_000;
const NO_ROOT: &str = "请先打开本地仓库，或在当前 SSH 会话中绑定并授权仓库根目录";
const REVOKED: &str = "项目或连接已变化，请从对应会话重新打开 Git";

// Git uses its own SSH exec channel, independent of the developer tools.
fn remote_git_error(reason: String) -> String {
    if reason.starts_with("Git 元数据超出项目授权") {
        "Git 元数据超出项目授权，已停止读取。可单独核对此仓库的 Git 目录。".into()
    } else if link::outside(&reason) {
        "不支持或越界的 .git 链接，已停止读取。请核对仓库布局。".into()
    } else {
        reason
    }
}

#[derive(Clone)]
enum Source {
    Local(PathBuf),
    Remote(ProjectRoot, Weak<()>, Weak<()>, RemoteLocation),
}

// Paths in this type are always relative to the project grant. Git filters,
// in contrast, are relative to the nearest repository returned by GitAt.
#[derive(Clone, PartialEq, Eq)]
enum RemoteLocation {
    Shell(String),
    File(String),
}

impl RemoteLocation {
    fn cwd(&self) -> &str {
        match self {
            Self::Shell(cwd) => cwd,
            Self::File(file) => file.rsplit_once('/').map_or("", |(dir, _)| dir),
        }
    }
    fn file_in(&self, repo: &str) -> Option<String> {
        let Self::File(file) = self else { return None };
        if repo.is_empty() {
            Some(file.clone())
        } else {
            within(repo, file).filter(|path| !path.is_empty())
        }
    }
}

impl Source {
    fn shell(sh: &Session, explicit: bool) -> Result<Self, &'static str> {
        let d = sh.desk.as_ref().ok_or(NO_ROOT)?;
        if sh.term.exited() {
            return Err(REVOKED);
        }
        let root = d.bound_project().ok_or(NO_ROOT)?;
        let reported = sh.term.working_directory().ok_or(NO_CWD)?;
        let cwd = within(root.physical(), &reported).ok_or(OUTSIDE)?;
        let bound = d
            .scope
            .as_ref()
            .and_then(|s| s.resolve_ft(&reported))
            .ok_or(OUTSIDE)?;
        if !root.contains(&bound) {
            return Err(OUTSIDE);
        }
        let binding = d.index.binding_id();
        if !explicit && !d.git_binding.ptr_eq(&binding) {
            return Err(NEED_GIT);
        }
        Ok(Self::Remote(
            root.clone(),
            d.owner(),
            binding,
            RemoteLocation::Shell(cwd),
        ))
    }
    fn follows(&self) -> bool {
        matches!(self, Self::Remote(_, _, _, RemoteLocation::Shell(_)))
    }
    fn follows_binding(&self, desk: &crate::bridge::Desk) -> bool {
        matches!(self, Self::Remote(_, owner, generation, RemoteLocation::Shell(_))
            if desk.owner().ptr_eq(owner) && desk.index.binding_id().ptr_eq(generation))
    }
    fn location(&self) -> Option<&RemoteLocation> {
        match self {
            Self::Local(_) => None,
            Self::Remote(_, _, _, location) => Some(location),
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(a), Self::Local(b)) => a == b,
            (Self::Remote(a, o, g, x), Self::Remote(b, p, h, y)) => {
                x == y && a == b && o.ptr_eq(p) && g.ptr_eq(h)
            }
            _ => false,
        }
    }
    fn valid(&self, s: &Workspace) -> bool {
        match self {
            Self::Local(root) => root == &s.cwd,
            Self::Remote(root, owner, generation, cwd) => s.tabs.iter().any(|t| {
                let Content::Shell(sh) = &t.content else {
                    return false;
                };
                let Some(desk) = &sh.desk else { return false };
                desk.owner().ptr_eq(owner)
                    && desk.index.binding_id().ptr_eq(generation)
                    && desk.bound_project() == Some(root)
                    && !sh.term.exited()
                    && match cwd {
                        RemoteLocation::File(_) => true,
                        RemoteLocation::Shell(rel) => {
                            sh.term
                                .working_directory()
                                .and_then(|v| within(root.physical(), &v))
                                .as_ref()
                                == Some(rel)
                        }
                    }
            }),
        }
    }
    fn file(&self, editor: &Editor) -> Option<String> {
        match (self, &editor.origin) {
            (Self::Local(root), Origin::Local(path)) => {
                let path = path.strip_prefix(root).ok()?.to_str()?;
                Some(path.replace(std::path::MAIN_SEPARATOR, "/"))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    /// File headers (`diff --git`, `index`, `---`, `+++`, `\ No newline`).
    Meta,
    Hunk,
    Add,
    Del,
    Context,
}

/// Classification and real old/new line numbers for one rendered diff line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineInfo {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
}

/// `-a,b` / `+c,d` from a unified hunk header; a missing count means 1.
fn hunk_range(token: Option<&str>, sign: char) -> Option<(u32, u32)> {
    let body = token?.strip_prefix(sign)?;
    let (start, len) = body.split_once(',').unwrap_or((body, "1"));
    Some((start.parse().ok()?, len.parse().ok()?))
}

fn classify(lines: &[String]) -> Vec<LineInfo> {
    let (mut old, mut new, mut old_left, mut new_left) = (0u32, 0u32, 0u32, 0u32);
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let first = line.as_bytes().first().copied();
        if old_left > 0 || new_left > 0 {
            let info = match first {
                Some(b'+') => {
                    new_left = new_left.saturating_sub(1);
                    new += 1;
                    Some((LineKind::Add, None, Some(new - 1)))
                }
                Some(b'-') => {
                    old_left = old_left.saturating_sub(1);
                    old += 1;
                    Some((LineKind::Del, Some(old - 1), None))
                }
                Some(b' ') | None => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    old += 1;
                    new += 1;
                    Some((LineKind::Context, Some(old - 1), Some(new - 1)))
                }
                Some(b'\\') => Some((LineKind::Meta, None, None)),
                _ => {
                    old_left = 0;
                    new_left = 0;
                    None
                }
            };
            if let Some((kind, old, new)) = info {
                out.push(LineInfo { kind, old, new });
                continue;
            }
        }
        let kind = if line.starts_with("@@ ") {
            let mut parts = line.split_whitespace().skip(1);
            if let (Some((a, b)), Some((c, d))) =
                (hunk_range(parts.next(), '-'), hunk_range(parts.next(), '+'))
            {
                (old, old_left, new, new_left) = (a, b, c, d);
            }
            LineKind::Hunk
        } else if line.starts_with("@@@ ") {
            LineKind::Hunk
        } else if line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("diff ")
            || line.starts_with("index ")
            || line.starts_with("\\ ")
        {
            LineKind::Meta
        } else {
            // Bare fragments without hunk headers (or combined diffs) keep
            // their sign colouring but have no reliable line numbers.
            match first {
                Some(b'+') => LineKind::Add,
                Some(b'-') => LineKind::Del,
                Some(b' ') => LineKind::Context,
                _ => LineKind::Meta,
            }
        };
        out.push(LineInfo {
            kind,
            old: None,
            new: None,
        });
    }
    out
}

#[cfg(test)]
mod classify_tests {
    use super::{LineKind::*, classify};
    #[test]
    fn headers_are_meta_and_numbers_follow_hunk_ranges() {
        let text = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -3,3 +3,3 @@\n ctx\n---- removed dashes\n++++ added pluses\n ctx\n\\ No newline at end of file";
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let info = classify(&lines);
        let kinds: Vec<_> = info.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            [
                Meta, Meta, Meta, Meta, Hunk, Context, Del, Add, Context, Meta
            ]
        );
        assert_eq!((info[5].old, info[5].new), (Some(3), Some(3)));
        assert_eq!((info[6].old, info[6].new), (Some(4), None));
        assert_eq!((info[7].old, info[7].new), (None, Some(4)));
        assert_eq!((info[8].old, info[8].new), (Some(5), Some(5)));
        let bare = classify(&["+line".to_owned()]);
        assert_eq!(bare[0].kind, Add);
    }
}

pub(crate) struct Patch {
    pub path: String,
    pub lines: Vec<String>,
    pub info: Vec<LineInfo>,
    pub hunks: Vec<usize>,
    pub width: f32,
    pub current: usize,
    pub scroll: UniformListScrollHandle,
}
impl Patch {
    fn new(path: String, text: String) -> Self {
        let mut hunks = vec![];
        let mut width = 0;
        let lines: Vec<String> = text
            .lines()
            .enumerate()
            .map(|(i, line)| {
                if line.starts_with("@@ ") || line.starts_with("@@@ ") {
                    hunks.push(i);
                }
                width = width.max(
                    line.chars()
                        .map(|c| if c == '\t' { 4 } else { input::cell_width(c) })
                        .sum::<usize>(),
                );
                line.to_owned()
            })
            .collect();
        let info = classify(&lines);
        Self {
            path,
            lines,
            info,
            hunks,
            // Diff text uses a 13 px monospace face, with a fixed
            // old/new number gutter and a pinned sign column.
            width: 128. + width as f32 * 8.,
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
    pub repository: Option<String>,
    pub tracked_only: bool,
    pub status_error: Option<String>,
    pub rows: Vec<(Commit, Row)>,
    pub layout: Layout,

    pub skip: usize,
    pub path: Option<String>,
    pub file: Option<String>,
    // File history waits for the repository prefix before sending any path.
    waiting_history: bool,
    pub terminal: Option<Weak<()>>,
    pub current_branch: bool,
    pub search: String,
    pub selected: Option<String>,
    pub detail: Option<Detail>,
    pub file_cursor: Option<usize>,
    pub file_scroll: UniformListScrollHandle,
    pub info_scroll: ScrollHandle,
    pub patch: Option<Patch>,
    pub more: bool,
    pub error: Option<String>,
    log_error: Option<String>,
    pub scroll: UniformListScrollHandle,
    pub revoked: bool,
    // A different, unconfirmed SSH tab must not fall back to the old owner
    // when the user next selects the empty graph.
    detached: bool,
    jobs: [Slot; 4],
    inspection: Slot,
    discovery: Slot,
    review: Option<Rc<()>>,
    pub blocked: bool,
    pub suggested_root: Option<String>,
    discovery_done: bool,
    review_on_open: bool,
    search_left: usize,
}
const STATUS: usize = 0;
const LOG: usize = 1;
const DETAIL: usize = 2;
const DIFF: usize = 3;
impl Model {
    pub(crate) fn can_back(&self) -> bool {
        !self.revoked && (self.patch.is_some() || self.jobs[DIFF].0.is_some())
    }
    fn bind_repo(
        &mut self,
        dir: String,
        location: Option<&RemoteLocation>,
    ) -> Result<bool, String> {
        if self.repository.as_ref().is_some_and(|p| p != &dir) {
            return Err("仓库已切换，请重新打开 Git Graph".into());
        }
        if let Some(location @ RemoteLocation::File(_)) = location {
            let file = location.file_in(&dir).ok_or("当前文件不在返回的仓库内")?;
            if self.waiting_history {
                // Status may have resolved the prefix first. A late discovery
                // reply must never replace or append to the file history.
                self.jobs[LOG].cancel();
                self.path = Some(file.clone());
            }
            self.file = Some(file);
        } else if self.waiting_history {
            return Err("文件与仓库的绑定已失效，请重新打开文件历史".into());
        }
        self.review_on_open = false;
        self.repository = Some(dir);
        Ok(std::mem::take(&mut self.waiting_history))
    }

    pub fn inspecting(&self) -> bool {
        self.inspection.0.is_some()
    }
    pub fn loading(&self) -> bool {
        self.jobs[LOG].0.is_some()
    }
    pub fn status_loading(&self) -> bool {
        self.jobs[STATUS].0.is_some()
    }
    pub fn busy(&self) -> bool {
        self.loading() || self.status_loading()
    }
    pub fn fetching(&self) -> bool {
        self.jobs[DETAIL].0.is_some() || self.jobs[DIFF].0.is_some()
    }
    pub fn problem(&self) -> Option<&str> {
        self.log_error
            .as_deref()
            .or(self.error.as_deref())
            .or_else(|| {
                self.status_error
                    .as_deref()
                    .filter(|_| self.waiting_history && !self.loading())
            })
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
        self.inspection.cancel();
        self.review = None;
        self.blocked = false;
        match kind {
            STATUS => {
                self.status = None;
                self.status_error = None;
                self.suggested_root = None;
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
    fn next_query(&self, remote: bool) -> Option<Query> {
        if self.loading() || !self.more || self.revoked {
            return None;
        }
        if self.waiting_history {
            // GitAt reports the nearest repository on every successful query.
            // Use the independent log channel when status is slow or oversized.
            return Some(Query::Log {
                reference: None,
                path: None,
                skip: 0,
                limit: 1,
            });
        }
        let reference = self.current_branch.then(|| "HEAD".into());
        let path = self.path.clone();
        Some(if self.search.is_empty() {
            Query::Log {
                reference,
                path,
                skip: self.skip,
                limit: if remote && self.skip == 0 {
                    SSH_FIRST_PAGE
                } else {
                    PAGE
                },
            }
        } else {
            Query::Search {
                reference,
                path,
                skip: self.skip,
                limit: PAGE,
                search: self.search.clone(),
            }
        })
    }
    pub fn next_on_scroll(&self) -> bool {
        self.more
            && !self.loading()
            && self.log_error.is_none()
            && self.remaining_rows() >= PAGE
            && (self.search.is_empty() || self.search_left > 0)
    }
    fn clear_selection(&mut self) {
        self.jobs[DETAIL].cancel();
        self.jobs[DIFF].cancel();
        self.patch = None;
        self.selected = None;
        self.detail = None;
        self.file_cursor = None;
        self.file_scroll = Default::default();
        self.info_scroll = Default::default();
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
        self.suggested_root = None;
        self.discovery_done = false;
        self.discovery.cancel();
        self.search_left = 5;
        self.scroll = Default::default();
    }
    fn append(&mut self, commits: Vec<Commit>, scanned: usize, requested: usize) {
        // Only a validated, current response can replace the visible batch.
        // Searches may return fewer matches than scanned records, so the
        // remaining space need not be a multiple of PAGE. Keep lane continuity.
        if commits.len() > self.remaining_rows() {
            self.rows.clear();
            self.clear_selection();
            self.error = None;
            self.scroll = Default::default();
        }
        self.more = scanned == requested;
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
pub(crate) enum FileLocation {
    Local(PathBuf),
    Remote {
        host: String,
        path: String,
        project: ProjectRoot,
        owner: Weak<()>,
    },
}

fn safe_rel_path(rel: &str) -> Option<&str> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel.split('/').any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    Some(rel)
}

pub(crate) struct Repo {
    source: Source,
    link: Option<Weak<link::Permit>>,
    pub title: String,
    pub model: RefCell<Model>,
}
impl Repo {
    fn new(source: Source) -> Self {
        let title = match &source {
            Source::Local(root) => root.display().to_string(),
            Source::Remote(root, _, _, location) if !location.cwd().is_empty() => {
                format!("{} · {}/{}", root.host(), root.path(), location.cwd())
            }
            Source::Remote(root, ..) => format!("{} · {}", root.host(), root.path()),
        };
        let tracked_only = matches!(source, Source::Remote(..));
        Self {
            source,
            link: None,
            title,
            model: RefCell::new(Model {
                tracked_only,
                ..Default::default()
            }),
        }
    }
    pub fn remote(&self) -> bool {
        matches!(self.source, Source::Remote(..))
    }
    pub fn has_link(&self) -> bool {
        self.link.is_some()
    }
    pub(crate) fn file_location(&self, repo_rel: &str) -> Option<FileLocation> {
        let rel = safe_rel_path(repo_rel)?;
        let m = self.model.borrow();
        if m.revoked {
            return None;
        }
        match &self.source {
            Source::Local(root) => {
                let mut full = root.clone();
                for part in rel.split('/') {
                    full.push(part);
                }
                Some(FileLocation::Local(full))
            }
            Source::Remote(project, owner, _, location) => {
                let repo_prefix = m.repository.as_deref().unwrap_or_else(|| location.cwd());
                let base = project.path().trim_end_matches('/');
                let full = if repo_prefix.is_empty() {
                    format!("{base}/{rel}")
                } else {
                    format!("{base}/{}/{rel}", repo_prefix.trim_matches('/'))
                };
                if !project.contains(&full) {
                    return None;
                }
                Some(FileLocation::Remote {
                    host: project.host().to_owned(),
                    path: full,
                    project: project.clone(),
                    owner: owner.clone(),
                })
            }
        }
    }
    pub(crate) fn file_abs_path(&self, repo_rel: &str) -> Option<String> {
        match self.file_location(repo_rel)? {
            FileLocation::Local(path) => Some(path.to_string_lossy().into_owned()),
            FileLocation::Remote { path, .. } => Some(path),
        }
    }
    pub fn caption(&self) -> String {
        let m = self.model.borrow();
        if m.revoked {
            return "SSH · 未绑定仓库".into();
        }
        if let Source::Remote(root, _, _, location) = &self.source {
            let rel = m.repository.as_deref().unwrap_or_else(|| location.cwd());
            let path = if rel.is_empty() {
                root.path().to_owned()
            } else {
                format!("{}/{rel}", root.path())
            };
            let name = path.rsplit('/').next().unwrap_or_default();
            return format!("{name}    ·    {}    ·    {path}", root.host());
        }
        self.title.clone()
    }
    fn valid(&self, s: &Workspace) -> bool {
        self.source.valid(s) && self.link_valid(s)
    }
    fn check(&self, s: &Workspace) -> bool {
        if self.model.borrow().revoked {
            return false;
        }
        if self.valid(s) {
            return true;
        }
        self.revoke(REVOKED);
        false
    }
    fn can_follow(&self, desk: &crate::bridge::Desk) -> bool {
        // A late RPC may already have revoked the old rows after a cwd change.
        // Only the owner and binding can carry over, never a result or grant.
        !self.model.borrow().detached && self.source.follows_binding(desk)
    }
    fn pause(&self, desk: Option<&crate::bridge::Desk>, reason: &str) {
        self.revoke(reason);
        self.model.borrow_mut().detached = !desk.is_some_and(|d| self.source.follows_binding(d));
    }
    fn revoke(&self, reason: &str) {
        if self.model.borrow().revoked && self.model.borrow().error.as_deref() == Some(reason) {
            return;
        }
        *self.model.borrow_mut() = Model {
            revoked: true,
            error: Some(reason.into()),
            ..Default::default()
        };
    }
    fn discover_root(self: &Rc<Self>, cx: &mut Context<Workspace>) {
        let Source::Remote(project, ..) = &self.source else {
            return;
        };
        let token = {
            let mut m = self.model.borrow_mut();
            if m.discovery_done {
                return;
            }
            m.discovery_done = true;
            m.discovery.start()
        };
        let project = project.clone();
        let flag = token.clone();
        let weak = Rc::downgrade(self);
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(
                    async move { backend::ssh_discover(&project, || flag.load(Ordering::Acquire)) },
                )
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(repo) = weak.upgrade() else {
                    return;
                };
                if !repo.model.borrow_mut().discovery.finish(&token) {
                    return;
                }
                if let Ok(Some(root)) = result {
                    repo.model.borrow_mut().suggested_root = Some(root.clone());
                    let review = repo.model.borrow().review_on_open;
                    let current = s.active_git().is_some_and(|g| Rc::ptr_eq(&g, &repo));
                    if review && current {
                        s.prompt_git_repository_root(&repo, root, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn request(self: &Rc<Self>, query: Query, cx: &mut Context<Workspace>) {
        let grant = match &self.link {
            Some(weak) => {
                let Some(permit) = weak.upgrade() else {
                    self.revoke(REVOKED);
                    return;
                };
                Some((permit.external.clone(), permit.cancel.clone()))
            }
            None => None,
        };
        let kind = match query {
            Query::Status => STATUS,
            Query::Log { .. } | Query::Search { .. } => LOG,
            Query::Detail { .. } => DETAIL,
            Query::Diff { .. } => DIFF,
        };
        let token = self.model.borrow_mut().start(kind);
        let flag = token.clone();
        // Only debounce passive cwd following, not an explicit open or paging.
        let passive = !self.model.borrow().review_on_open;
        let target = if let Source::Remote(_, _, _, location) = &self.source {
            let m = self.model.borrow();
            Some(backend::Target {
                cwd: location.cwd().to_owned(),
                expected: m
                    .repository
                    .clone()
                    .or_else(|| grant.as_ref().map(|(l, _)| l.repo.clone())),
                tracked_only: m.tracked_only,
            })
        } else {
            None
        };
        let count_limit = match &query {
            Query::Log { limit, .. } | Query::Search { limit, .. } => *limit,
            _ => 0,
        };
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
            // Coalesce bursts of OSC cwd reports. A superseded model drops the
            // slot tokens before we start another pair of SSH processes.
            if passive && target.as_ref().is_some_and(|t| t.expected.is_none()) {
                gpui::Timer::after(std::time::Duration::from_millis(100)).await;
            }
            let stopped = || {
                flag.load(Ordering::Acquire)
                    || grant
                        .as_ref()
                        .is_some_and(|(_, stop)| stop.load(Ordering::Acquire))
            };
            if stopped() {
                return Err("已取消".into());
            }
            match root {
                Ok(path) => {
                    backend::local(&path, &query, stopped).map(|data| (String::new(), data))
                }
                Err(project) => backend::ssh_at(
                    &project,
                    target.as_ref().ok_or(REVOKED)?,
                    &query,
                    grant.as_ref().map(|(link, _)| link),
                    stopped,
                ),
            }
        });
        let weak = Rc::downgrade(self);
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                let Some(repo) = weak.upgrade() else { return };
                if !s.git_mounted(&repo)
                    || !repo.check(s)
                    || !repo.model.borrow_mut().jobs[kind].finish(&token)
                {
                    return;
                }
                let mut m = repo.model.borrow_mut();
                let mut first = None;
                let mut next = false;
                let result = result.and_then(|(dir, reply)| {
                    next = m.bind_repo(dir, repo.source.location())?;
                    Ok(reply)
                });
                match result {
                    // The unfiltered row is only a probe. Do not count it,
                    // select it or ask for its details. 'next' issues the
                    // first real page with the validated repository prefix.
                    Ok(Reply::Log(_)) if next => {}
                    Ok(Reply::Status(v)) => {
                        m.status = Some(v);
                        m.status_error = None;
                    }
                    Ok(result @ (Reply::Log(_) | Reply::Search { .. })) => {
                        match result {
                            Reply::Log(page) => {
                                let count = page.len();
                                m.append(page, count, count_limit);
                            }
                            Reply::Search { entries, scanned } => {
                                m.append(entries, scanned, count_limit)
                            }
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
                    Err(e) if repo.remote() && repo.link_failure(&e) => {
                        drop(m);
                        s.stop_git_link(&repo, e, cx);
                        cx.notify();
                        return;
                    }
                    Err(e)
                        if repo.remote() && e.starts_with("当前目录在授权范围内没有 Git 仓库") =>
                    {
                        m.fail(kind, remote_git_error(e));
                        drop(m);
                        repo.discover_root(cx);
                        cx.notify();
                        return;
                    }
                    Err(e) if repo.remote() => m.fail(kind, remote_git_error(e)),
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
        let query = self.model.borrow().next_query(self.remote());
        if let Some(q) = query {
            self.request(q, cx);
        }
    }
    fn reload(self: &Rc<Self>, cx: &mut Context<Workspace>) {
        self.model.borrow_mut().reset();
        self.more(cx);
    }
}
