//! A lazy worker owns each window's language processes. Project navigation
//! rechecks the active document and the selected target before moving the caret.
use super::*;
#[allow(dead_code)]
pub(crate) mod android_bp;
#[allow(dead_code)]
pub(crate) mod call_hierarchy;
#[allow(dead_code)]
mod clangd_cache;
#[allow(dead_code)]
mod clangd_download;
#[allow(dead_code)]
mod clangd_zip;
#[allow(dead_code)]
pub(crate) mod diagnostics;
#[allow(dead_code)]
pub(crate) mod ftcz_deflate;
#[allow(dead_code)]
pub(crate) mod glibc_check;
#[allow(dead_code)]
pub(crate) mod hover;
pub(crate) mod index;
#[allow(dead_code)]
pub(crate) mod java_hints;
#[allow(dead_code)]
pub(crate) mod jdtls_download;
#[allow(dead_code)]
pub(crate) mod jdtls_kit;
#[allow(dead_code)]
pub(crate) mod jump_history;
#[allow(dead_code)]
pub(crate) mod lsp_actions;
#[cfg(test)]
mod lsp_wiring_tests;
mod remote_intel;
mod source;
use forge_editor::SyntaxInput;
use forge_project::css::{self, Definition};
use forge_tools::desktop::{self, CssSession};
use forge_tools::workspace::{self, Feature, Session};
pub(super) use remote_intel::RemoteRequest;
use std::{
    collections::VecDeque,
    path::Path,
    rc::Weak,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

type Stamp = (u64, usize, usize);
type Reply = Result<Response, String>;
const IDLE: Duration = Duration::from_secs(60);
const STALE: &str = "文档或目标已变化，请重新查找";

struct Query {
    path: PathBuf,
    input: SyntaxInput,
    stamp: Stamp,
    feature: Option<Feature>,
    remote: bool,
    project: Option<Project>,
    access: Option<source::Access>,
}

struct Project {
    root: PathBuf,
    open: Vec<(PathBuf, Option<SyntaxInput>)>,
}

enum Response {
    Items(usize, Vec<String>),
    Local(usize, usize),
    Permission(source::Access, Feature),
    Project(Kind, Vec<Definition>),
}

enum Kind {
    Variable(String, Feature),
    Code(source::ResultSet),
}
impl Kind {
    fn feature(&self) -> Feature {
        match self {
            Self::Variable(_, feature) => *feature,
            Self::Code(set) => set.feature,
        }
    }
    fn noun(&self) -> &'static str {
        match self.feature() {
            Feature::Definition => "定义",
            Feature::References => "引用",
        }
    }
}

struct Job {
    query: Query,
    cancel: Arc<AtomicBool>,
    reply: async_channel::Sender<Reply>,
}

#[derive(Default)]
struct Mailbox {
    pending: Option<Job>,
    running: Option<Arc<AtomicBool>>,
    closed: bool,
}

impl Mailbox {
    fn cancel(&mut self) -> Option<Job> {
        if let Some(running) = &self.running {
            running.store(true, Ordering::Release);
        }
        let old = self.pending.take();
        if let Some(job) = &old {
            job.cancel.store(true, Ordering::Release);
        }
        old
    }
}

type Queue = Arc<(Mutex<Mailbox>, Condvar)>;

#[derive(Default)]
pub struct Worker {
    queue: Option<Queue>,
}

fn stop(queue: &Queue, close: bool) {
    let mut slot = queue.0.lock().unwrap();
    slot.closed |= close;
    let old = slot.cancel();
    drop(slot);
    if close {
        queue.1.notify_one();
    }
    // Drop snapshots and close their reply channels outside the critical section.
    drop(old);
}

// Closing on unwind also disconnects the pending reply if a language worker dies.
struct Consumer(Queue);
impl Drop for Consumer {
    fn drop(&mut self) {
        stop(&self.0, true);
    }
}

impl Consumer {
    fn serve(self, idle: Duration, mut dispatch: impl FnMut(Option<Job>)) {
        let (lock, ready) = &*self.0;
        let waiting = |s: &mut Mailbox| !s.closed && s.pending.is_none();
        let mut warm = false;
        loop {
            let mut slot = lock.lock().unwrap();
            slot.running = None;
            slot = if warm {
                ready.wait_timeout_while(slot, idle, waiting).unwrap().0
            } else {
                // After reclaiming the servers, sleep indefinitely until new work.
                ready.wait_while(slot, waiting).unwrap()
            };
            if slot.closed {
                break;
            }
            let job = slot.pending.take();
            slot.running = job.as_ref().map(|j| j.cancel.clone());
            drop(slot);
            warm = job.is_some();
            dispatch(job);
        }
        if warm {
            dispatch(None);
        }
    }
}

impl Worker {
    pub fn cancel(&mut self) {
        if let Some(queue) = &self.queue {
            stop(queue, false);
        }
    }

    fn start(&mut self, query: Query) -> Result<async_channel::Receiver<Reply>, String> {
        if self.queue.is_none() {
            let queue = Queue::default();
            let consumer = Consumer(queue.clone());
            std::thread::Builder::new()
                .name("language-worker".into())
                .spawn(move || {
                    let mut session = CssSession::default();
                    let mut code = Session::default();
                    consumer.serve(IDLE, |job| match job {
                        Some(job) if !job.cancel.load(Ordering::Acquire) => {
                            let response = job.query.run(&mut session, &mut code, &job.cancel);
                            if !job.cancel.load(Ordering::Acquire) {
                                let _ = job.reply.try_send(response);
                            }
                        }
                        Some(_) => {}
                        None => {
                            session.reset();
                            code.reset();
                        }
                    });
                })
                .map_err(|e| e.to_string())?;
            self.queue = Some(queue);
        }
        let queue = self.queue.as_ref().unwrap();
        let (reply, rx) = async_channel::bounded(1);
        let job = Job {
            query,
            reply,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let mut slot = queue.0.lock().unwrap();
        if slot.closed {
            drop(slot);
            self.queue = None;
            return Err("语言服务线程已退出，请重试".into());
        }
        let old = slot.cancel();
        slot.pending = Some(job);
        drop(slot);
        queue.1.notify_one();
        drop(old);
        Ok(rx)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(queue) = &self.queue {
            stop(queue, true);
        }
    }
}

impl Query {
    fn run(self, session: &mut CssSession, code: &mut Session, cancel: &AtomicBool) -> Reply {
        if !css_path(&self.path) {
            return source::query(self, code, cancel);
        }
        let (_, row, col) = self.stamp;
        let text = self.input.into_text();
        if let Some(feature) = self.feature
            && let Some(project) = self.project
            && let Some(name) = css::variable_at(&text, row, col)
            && css::allowed(&project.root, &self.path)
        {
            let entries = project.find(&name, feature, cancel)?;
            return Ok(Response::Project(Kind::Variable(name, feature), entries));
        }
        if self.feature == Some(Feature::References) {
            return Err("请先打开本地项目，再在 CSS 自定义属性上查找引用".into());
        }
        // Never mix remote documents (or their server-side state) into a local session.
        let mut isolated = CssSession::default();
        let service = if self.remote { &mut isolated } else { session };
        if self.feature.is_some() {
            let (path, line, utf16) = service.definition(&self.path, &text, row, col)?;
            if path != self.path {
                return Err("语言服务返回了其他文档".into());
            }
            Ok(Response::Local(line, utf16))
        } else {
            let prefix = desktop::prefix_len(text.split('\n').nth(row).unwrap_or_default(), col);
            service
                .complete(&self.path, &text, row, col)
                .map(|items| Response::Items(prefix, items))
        }
    }
}

fn css_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["css", "scss", "less"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

impl Project {
    fn capture(root: &Path, tabs: &[Tab]) -> Result<Self, String> {
        let mut open = Vec::new();
        let root_key = layout::local_key(root);
        for tab in tabs {
            if let Content::Code(editor) = &tab.content
                && let Origin::Local(path) = &editor.origin
                && css_path(path)
                && layout::local_key(path).starts_with(&root_key)
            {
                if open.len() >= 64 {
                    return Err("打开的样式表超过 64 份，请先关闭部分文件".into());
                }
                open.push((path.clone(), editor.doc.syntax_input()));
            }
        }
        Ok(Self {
            root: root.to_owned(),
            open,
        })
    }

    fn find(
        self,
        name: &str,
        feature: Feature,
        cancel: &AtomicBool,
    ) -> Result<Vec<Definition>, String> {
        let mut entries = match feature {
            Feature::Definition => css::definitions(&self.root, name, cancel)?,
            Feature::References => css::references(&self.root, name, cancel)?,
        };
        // Open buffers supersede disk matches, including removal of a declaration.
        for (path, input) in self.open {
            if cancel.load(Ordering::Acquire) {
                return Ok(Vec::new());
            }
            let key = layout::local_key(&path);
            entries.retain(|e| layout::local_key(&e.path) != key);
            if let Some(input) = input
                && css::allowed(&self.root, &path)
            {
                for (row, column) in matches_in(&input.into_text(), name, feature)? {
                    if entries.len() >= 100 {
                        return Err("结果超过 100 处，请缩小项目范围".into());
                    }
                    entries.push(Definition {
                        path: path.clone(),
                        row,
                        column,
                    });
                }
            }
        }
        entries
            .sort_unstable_by(|a, b| (&a.path, a.row, a.column).cmp(&(&b.path, b.row, b.column)));
        Ok(entries)
    }
}

fn matches_in(text: &str, name: &str, feature: Feature) -> Result<Vec<(usize, usize)>, String> {
    match feature {
        Feature::Definition => css::in_text(text, name),
        Feature::References => css::references_in_text(text, name),
    }
}

#[derive(Clone)]
pub(crate) struct Place {
    id: Weak<()>,
    stamp: Stamp,
}

impl Place {
    pub(crate) fn at(e: &Editor) -> Self {
        Self {
            id: Rc::downgrade(&e.read_id),
            stamp: e.doc.stamp(),
        }
    }
    fn matches(&self, tab: &Tab) -> bool {
        matches!(&tab.content, Content::Code(e) if self.id.ptr_eq(&Rc::downgrade(&e.read_id))
            && self.stamp == e.doc.stamp())
    }
}

#[derive(Default)]
pub struct Navigation {
    root: Option<PathBuf>,
    access: Option<source::Access>,
    history: VecDeque<Place>,
    future: VecDeque<Place>,
}
impl Navigation {
    pub fn set_root(&mut self, root: PathBuf) {
        self.history.clear();
        self.future.clear();
        self.access = None;
        self.root = Some(root);
    }
    pub(crate) fn record(&mut self, origin: Place) {
        self.future.clear();
        if self
            .history
            .back()
            .is_some_and(|old| old.id.ptr_eq(&origin.id) && old.stamp == origin.stamp)
        {
            return;
        }
        if self.history.len() == 64 {
            self.history.pop_front();
        }
        self.history.push_back(origin);
    }
}

pub struct Permission {
    origin: Place,
    access: source::Access,
    feature: Feature,
}

impl Permission {
    pub fn title(&self) -> String {
        format!(
            "{} 服务可读取文件、执行项目代码。仅允许可信项目",
            self.access.language
        )
    }
    pub fn paths(&self) -> [String; 2] {
        [
            self.access.server.display().to_string(),
            self.access.root.display().to_string(),
        ]
    }
    pub fn label(&self, n: usize) -> (String, String) {
        if n == 0 {
            ("取消".into(), "Esc".into())
        } else {
            ("信任此项目并允许当前窗口使用".into(), "Enter".into())
        }
    }
    pub fn allow(self, s: &mut Workspace, cx: &mut Context<Workspace>) {
        if s.navigation.root.as_ref() != Some(&self.access.root)
            || !s.tabs.get(s.active).is_some_and(|t| self.origin.matches(t))
        {
            s.status = STALE.into();
            return;
        }
        s.navigation.access = Some(self.access);
        s.language(Some(self.feature), cx);
    }
}

pub struct Targets {
    origin: Place,
    root: PathBuf,
    kind: Kind,
    pub entries: Vec<Definition>,
}

impl Targets {
    pub fn title(&self) -> String {
        let name = match &self.kind {
            Kind::Variable(name, _) => name.as_str(),
            Kind::Code(set) => set.language,
        };
        format!(
            "{name}   ·   {} 处{}，Enter 跳转",
            self.entries.len(),
            self.kind.noun()
        )
    }
    pub fn label(&self, n: usize) -> (String, String) {
        let hit = &self.entries[n];
        let path = hit.path.strip_prefix(&self.root).unwrap_or(&hit.path);
        (
            path.display().to_string(),
            format!("{}:{}", hit.row + 1, hit.column + 1),
        )
    }
}

impl Workspace {
    pub fn language(&mut self, feature: Option<Feature>, cx: &mut Context<Self>) {
        if let Err(error) = self.begin_query(feature, cx) {
            self.jobs.operation = None;
            self.status = error;
        }
    }

    fn begin_query(
        &mut self,
        feature: Option<Feature>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get(self.active)
        else {
            return Ok(());
        };
        let path = e.origin.language_path();
        if !css_path(&path) && feature.is_none() {
            return Err("补全目前支持 CSS、SCSS 和 Less".into());
        }
        if !css_path(&path) && workspace::language(&path).is_none() {
            return Err("当前语言尚未接入项目导航".into());
        }
        let input = e
            .doc
            .syntax_input()
            .ok_or("语言服务仅支持 1 MiB 以内的完整文档")?;
        let origin = Place::at(e);
        let remote = e.origin.remote().is_some();
        let project = if !css_path(&path) {
            if remote {
                return Err("远程快照不会交给本地项目语言服务".into());
            }
            let root = self
                .navigation
                .root
                .clone()
                .ok_or("请先打开源码所在的项目目录")?;
            Some(Project {
                root,
                open: Vec::new(),
            })
        } else if feature.is_some() && !remote {
            self.navigation
                .root
                .as_ref()
                .map(|root| Project::capture(root, &self.tabs))
                .transpose()?
        } else {
            None
        };
        let query = Query {
            path,
            input,
            stamp: origin.stamp,
            feature,
            access: self.navigation.access.clone(),
            remote,
            project,
        };
        let ticket = self.ticket("正在查找语言信息…    Esc 取消");
        let receiver = self.jobs.language_worker.start(query)?;
        cx.spawn(async move |this, cx| {
            let response = receiver
                .recv()
                .await
                .unwrap_or_else(|_| Err("语言服务已中断".into()));
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                s.status.clear();
                if s.tabs.get(s.active).is_some_and(|tab| origin.matches(tab)) {
                    s.apply_query(origin, response, cx);
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn apply_query(&mut self, origin: Place, response: Reply, cx: &mut Context<Self>) {
        match response {
            Ok(Response::Items(prefix, items)) if !items.is_empty() => {
                self.status = "选择建议，Esc 取消".into();
                self.picker = Some(picker::Picker::new(picker::Choices::Completions {
                    stamp: origin.stamp,
                    prefix,
                    items,
                }));
            }
            Ok(Response::Items(..)) => self.status = "没有合适的补全项".into(),
            Ok(Response::Local(row, col)) => {
                let Content::Code(e) = &mut self.tabs[self.active].content else {
                    return;
                };
                self.status = match e.doc.jump_utf16(row, col) {
                    Ok(()) => {
                        e.mark_definition(None);
                        e.reveal(self.grid, &self.prefs);
                        self.navigation.record(origin);
                        format!("已定位定义   行 {}   列 {}", row + 1, e.doc.cursor().1 + 1)
                    }
                    Err(err) => err,
                };
            }
            Ok(Response::Permission(access, feature)) => {
                self.picker = Some(picker::Picker::new(picker::Choices::Trust(Permission {
                    origin,
                    access,
                    feature,
                })));
            }
            Ok(Response::Project(kind, entries)) => {
                let Some(root) = self.navigation.root.clone() else {
                    return;
                };
                let targets = Targets {
                    origin,
                    root,
                    kind,
                    entries,
                };
                match targets.entries.len() {
                    0 => self.status = format!("项目内未找到可用的{}", targets.kind.noun()),
                    1 if targets.kind.feature() == Feature::Definition => {
                        self.jump_to_target(targets, 0, cx)
                    }
                    _ => {
                        self.picker =
                            Some(picker::Picker::new(picker::Choices::Definitions(targets)))
                    }
                }
            }
            Err(err) => self.status = err,
        }
    }

    fn location(&self) -> Option<Place> {
        match &self.tabs.get(self.active)?.content {
            Content::Shell(sh) => Some(Place {
                id: Rc::downgrade(&sh.id),
                stamp: (0, 0, 0),
            }),
            Content::Graph(_) => None,
            Content::Code(e) => Some(Place::at(e)),
        }
    }
    pub(crate) fn current_jump_point(&self) -> Option<jump_history::JumpPoint> {
        let Content::Code(e) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let target = match &e.origin {
            Origin::Remote { file, .. } | Origin::Log { file, .. } => {
                jump_history::JumpTarget::Remote {
                    host: file.host.clone(),
                    path: file.path.clone(),
                }
            }
            Origin::Local(path) => jump_history::JumpTarget::Local { path: path.clone() },
        };
        let (_, line, col) = e.doc.stamp();
        Some(jump_history::JumpPoint { target, line, col })
    }
    pub(crate) fn remember_location(&mut self) {
        if let Some(origin) = self.location() {
            self.navigation.record(origin);
        }
        if let Some(point) = self.current_jump_point() {
            self.interaction.jump_history.push(point);
        }
    }
    pub(crate) fn can_navigate(&self, forward: bool) -> bool {
        let current = self.location();
        let stack = if forward {
            &self.navigation.future
        } else {
            &self.navigation.history
        };
        stack.iter().any(|place| {
            if place.id.strong_count() == 0 {
                return false;
            }
            if current
                .as_ref()
                .is_some_and(|p| p.id.ptr_eq(&place.id) && p.stamp == place.stamp)
            {
                return false;
            }
            self.tabs.iter().any(|t| match &t.content {
                Content::Shell(sh) => place.id.ptr_eq(&Rc::downgrade(&sh.id)),
                Content::Graph(_) => false,
                Content::Code(e) => place.id.ptr_eq(&Rc::downgrade(&e.read_id)),
            })
        })
    }
    pub fn navigate_back(&mut self) {
        self.travel(false);
    }
    pub(crate) fn travel(&mut self, forward: bool) {
        let _ = self.travel_inner(forward);
    }
    pub(crate) fn travel_and_reveal(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.travel_inner(forward) {
            self.reveal_active_file_if_enabled(cx);
        }
    }
    fn travel_inner(&mut self, forward: bool) -> bool {
        let current = self.location();
        while let Some(place) = (if forward {
            &mut self.navigation.future
        } else {
            &mut self.navigation.history
        })
        .pop_back()
        {
            if current
                .as_ref()
                .is_some_and(|p| p.id.ptr_eq(&place.id) && p.stamp == place.stamp)
            {
                continue;
            }
            let Some(index) = self.tabs.iter().position(|t| match &t.content {
                Content::Shell(sh) => place.id.ptr_eq(&Rc::downgrade(&sh.id)),
                Content::Graph(_) => false,
                Content::Code(e) => place.id.ptr_eq(&Rc::downgrade(&e.read_id)),
            }) else {
                continue;
            };
            if let Some(now) = current {
                let dest = if forward {
                    &mut self.navigation.history
                } else {
                    &mut self.navigation.future
                };
                if dest.len() >= 64 {
                    dest.pop_front();
                }
                dest.push_back(now);
            }
            self.select(index);
            if let Content::Code(e) = &mut self.tabs[index].content {
                e.doc.set_cursor(place.stamp.1, place.stamp.2);
                e.reveal(self.grid, &self.prefs);
            }
            return true;
        }
        self.status = "没有更多有效跳转位置".into();
        false
    }

    pub fn jump_to_target(&mut self, targets: Targets, index: usize, cx: &mut Context<Self>) {
        let Targets {
            origin,
            root,
            kind,
            mut entries,
        } = targets;
        if self.navigation.root.as_ref() != Some(&root)
            || index >= entries.len()
            || !self
                .tabs
                .get(self.active)
                .is_some_and(|t| origin.matches(t))
        {
            self.status = STALE.into();
            return;
        }
        let hit = entries.swap_remove(index);
        let key = layout::local_key(&hit.path);
        let existing = self
            .tabs
            .iter()
            .find(|t| t.local_key().as_ref() == Some(&key));
        let (opened, snapshot) = match existing.map(|t| &t.content) {
            Some(Content::Code(e)) => (Some(Place::at(e)), e.doc.syntax_input()),
            _ => (None, None),
        };
        let definition = kind.feature() == Feature::Definition;
        let noun = kind.noun();
        let ticket = self.ticket("正在核对目标…");
        let was_open = opened.is_some();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { validate_target(&root, hit, &kind, was_open, snapshot) })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                s.status.clear();
                cx.notify();
                if !s.tabs.get(s.active).is_some_and(|t| origin.matches(t)) {
                    return;
                }
                let (hit, doc) = match result {
                    Ok(it) => it,
                    Err(err) => {
                        s.status = err;
                        return;
                    }
                };
                let i = match (
                    s.tabs
                        .iter()
                        .position(|t| t.local_key().as_ref() == Some(&key)),
                    opened,
                    doc,
                ) {
                    (Some(i), Some(place), None) if place.matches(&s.tabs[i]) => i,
                    (None, None, Some(doc)) => {
                        s.tabs.push(Tab::local_document(hit.path, doc));
                        s.tabs.len() - 1
                    }
                    _ => {
                        s.status = STALE.into();
                        return;
                    }
                };
                s.navigation.record(origin);
                s.select(i);
                s.reveal_active_file_if_enabled(cx);
                if let Content::Code(e) = &mut s.tabs[i].content {
                    e.doc.set_cursor(hit.row, hit.column);
                    if definition {
                        e.mark_definition(None);
                    }
                    e.reveal(s.grid, &s.prefs);
                    s.status = format!(
                        "已定位{noun}   行 {}   列 {}    Alt ← 返回",
                        hit.row + 1,
                        hit.column + 1
                    );
                }
            });
        })
        .detach();
    }
}

fn validate_target(
    root: &Path,
    hit: Definition,
    kind: &Kind,
    was_open: bool,
    snapshot: Option<SyntaxInput>,
) -> Result<(Definition, Option<Document>), String> {
    let allowed = |path: &Path| match kind {
        Kind::Variable(..) => css::allowed(root, path),
        Kind::Code(_) => css::allowed_source(root, path),
    };
    if !allowed(&hit.path) {
        return Err(STALE.into());
    }
    let doc = if was_open {
        None
    } else {
        Some(Document::open(&hit.path)?)
    };
    let text = snapshot
        .or_else(|| doc.as_ref()?.syntax_input())
        .ok_or(STALE)?
        .into_text();
    let valid = match kind {
        Kind::Variable(name, feature) => {
            matches_in(&text, name, *feature)?.contains(&(hit.row, hit.column))
        }
        Kind::Code(set) => set.matches(&hit.path, &text),
    };
    if !valid || !allowed(&hit.path) {
        return Err(STALE.into());
    }
    Ok((hit, doc))
}

#[cfg(test)]
mod tests {
    use super::{Definition, Feature, Kind, Navigation, Place, Project, validate_target};
    use crate::{Document, Tab};
    use std::{path::PathBuf, rc::Rc, sync::atomic::AtomicBool};

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/navigation")
    }

    fn request(id: u64) -> super::Query {
        let path = fixtures().join("tokens.css");
        super::Query {
            input: Document::open(&path).unwrap().syntax_input().unwrap(),
            path,
            stamp: (id, 0, 0),
            feature: None,
            remote: false,
            project: None,
            access: None,
        }
    }

    #[test]
    fn latest_wins_while_running_and_resets_only_after_idle() {
        use std::{
            sync::{atomic::Ordering, mpsc},
            time::Duration,
        };
        let queue = super::Queue::default();
        let mut worker = super::Worker {
            queue: Some(queue.clone()),
        };
        let (send, events) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        let idle = Duration::from_millis(25);
        let handle = std::thread::spawn(move || {
            super::Consumer(queue).serve(idle, |job| {
                let Some(job) = job else {
                    send.send(0).unwrap();
                    return;
                };
                send.send(job.query.stamp.0).unwrap();
                if job.query.stamp.0 == 1 {
                    gate.recv_timeout(timeout).unwrap();
                    assert!(job.cancel.load(Ordering::Acquire));
                } else {
                    let _ = job.reply.try_send(Ok(super::Response::Local(4, 0)));
                }
            });
        });
        let a = worker.start(request(1)).unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), 1);
        let b = worker.start(request(2)).unwrap();
        let flag = worker
            .queue
            .as_ref()
            .unwrap()
            .0
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .cancel
            .clone();
        let c = worker.start(request(3)).unwrap();
        let d = worker.start(request(4)).unwrap();
        assert!(flag.load(Ordering::Acquire));
        assert!(b.is_closed() && c.is_closed());
        release.send(()).unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), 4);
        assert!(a.is_closed());
        assert_eq!(events.recv_timeout(timeout).unwrap(), 0);
        assert!(matches!(d.try_recv(), Ok(Ok(super::Response::Local(4, 0)))));
        assert!(matches!(
            events.recv_timeout(idle * 2),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let _next = worker.start(request(5)).unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), 5);
        drop(worker);
        handle.join().unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), 0);
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn cancel_and_drop_disconnect_pending_replies() {
        let queue = super::Queue::default();
        let mut worker = super::Worker {
            queue: Some(queue.clone()),
        };
        let a = worker.start(request(1)).unwrap();
        worker.cancel();
        assert!(a.is_closed());
        let b = worker.start(request(2)).unwrap();
        drop(worker);
        assert!(b.is_closed());
        assert!(queue.0.lock().unwrap().closed);
    }

    #[test]
    fn open_snapshot_removes_the_disk_match() {
        let root = fixtures();
        let path = root.join("tokens.css");
        let mut doc = Document::open(&path).unwrap();
        doc.set_cursor(1, 4);
        doc.insert("other-");
        let tab = Tab::local_document(path, doc);
        let project = Project::capture(&root, &[tab]).unwrap();
        assert!(
            project
                .find("--accent", Feature::Definition, &AtomicBool::new(false))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn reject_moved_targets_and_missing_snapshots() {
        let root = fixtures();
        let mut hit = Definition {
            path: root.join("tokens.css"),
            row: 1,
            column: 2,
        };
        let kind = Kind::Variable("--accent".into(), Feature::Definition);
        assert!(validate_target(&root, hit.clone(), &kind, false, None).is_ok());
        assert!(validate_target(&root, hit.clone(), &kind, true, None).is_err());
        hit.column += 1;
        assert!(validate_target(&root, hit, &kind, false, None).is_err());
    }

    #[test]
    fn history_is_bounded_and_does_not_retain_tabs() {
        let mut nav = Navigation::default();
        let id = Rc::new(());
        for line in 0..70 {
            nav.record(Place {
                id: Rc::downgrade(&id),
                stamp: (0, line, 0),
            });
        }
        drop(id);
        assert_eq!(nav.history.len(), 64);
        assert_eq!(nav.history[0].stamp.1, 6);
        assert!(nav.history[0].id.upgrade().is_none());
        nav.set_root(fixtures());
        assert!(nav.history.is_empty());
    }
}
