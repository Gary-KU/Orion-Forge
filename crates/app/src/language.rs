//! A window owns one lazy CSS worker. Only explicit local projects use the
//! project resolver. No path supplied by a language server is opened.
use super::*;
use forge_editor::SyntaxInput;
use forge_project::css::{self, Definition};
use forge_tools::desktop::{self, CssSession};
use std::{
    collections::VecDeque,
    path::Path,
    rc::Weak,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    time::Duration,
};

type Stamp = (u64, usize, usize);
type Reply = Result<Response, String>;
const IDLE: Duration = Duration::from_secs(60);
const STALE: &str = "定义已变化，请重新按 F12";

struct Query {
    path: PathBuf,
    input: SyntaxInput,
    stamp: Stamp,
    definition: bool,
    remote: bool,
    project: Option<Project>,
}

struct Project {
    root: PathBuf,
    open: Vec<(PathBuf, Option<SyntaxInput>)>,
}

enum Response {
    Items(usize, Vec<String>),
    Local(usize, usize),
    Project(String, Vec<Definition>),
}

struct Job {
    query: Query,
    cancel: Arc<AtomicBool>,
    reply: async_channel::Sender<Reply>,
}

#[derive(Default)]
pub struct Worker {
    queue: Option<SyncSender<Job>>,
    current: Option<Arc<AtomicBool>>,
}

impl Worker {
    pub fn cancel(&mut self) {
        if let Some(job) = self.current.take() {
            job.store(true, Ordering::Release);
        }
    }

    fn start(&mut self, query: Query) -> Result<async_channel::Receiver<Reply>, String> {
        self.cancel();
        if self.queue.is_none() {
            let (tx, rx) = mpsc::sync_channel::<Job>(1);
            std::thread::Builder::new()
                .name("css-worker".into())
                .spawn(move || {
                    let mut session = CssSession::default();
                    loop {
                        match rx.recv_timeout(IDLE) {
                            Ok(job) if !job.cancel.load(Ordering::Acquire) => {
                                let response = job.query.run(&mut session, &job.cancel);
                                let _ = job.reply.try_send(response);
                            }
                            Ok(_) => {}
                            Err(RecvTimeoutError::Timeout) => session.reset(),
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    session.reset();
                })
                .map_err(|e| e.to_string())?;
            self.queue = Some(tx);
        }
        let (reply, rx) = async_channel::bounded(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            query,
            reply,
            cancel: cancel.clone(),
        };
        match self.queue.as_ref().unwrap().try_send(job) {
            Ok(()) => {
                self.current = Some(cancel);
                Ok(rx)
            }
            Err(mpsc::TrySendError::Full(_)) => Err("语言服务忙，请稍后重试".into()),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.queue = None;
                Err("语言服务线程已退出，请重试".into())
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Query {
    fn run(self, session: &mut CssSession, cancel: &AtomicBool) -> Reply {
        let (_, row, col) = self.stamp;
        let text = self.input.into_text();
        if self.definition
            && let Some(project) = self.project
            && let Some(name) = css::variable_at(&text, row, col)
            && css::allowed(&project.root, &self.path)
        {
            let entries = project.find(&name, cancel)?;
            return Ok(Response::Project(name, entries));
        }
        // Never mix remote documents (or their server-side state) into a local session.
        let mut isolated = CssSession::default();
        let service = if self.remote { &mut isolated } else { session };
        if self.definition {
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

    fn find(self, name: &str, cancel: &AtomicBool) -> Result<Vec<Definition>, String> {
        let mut entries = css::definitions(&self.root, name, cancel)?;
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
                for (row, column) in css::in_text(&input.into_text(), name)? {
                    if entries.len() >= 100 {
                        return Err("定义超过 100 处，请缩小项目范围".into());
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

#[derive(Clone)]
struct Place {
    id: Weak<()>,
    stamp: Stamp,
}

impl Place {
    fn at(e: &Editor) -> Self {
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
    history: VecDeque<Place>,
}
impl Navigation {
    pub fn set_root(&mut self, root: PathBuf) {
        self.history.clear();
        self.root = Some(root);
    }
    fn record(&mut self, origin: Place) {
        if self.history.len() == 64 {
            self.history.pop_front();
        }
        self.history.push_back(origin);
    }
}

pub struct Targets {
    origin: Place,
    root: PathBuf,
    pub name: String,
    pub entries: Vec<Definition>,
}

impl Targets {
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
    pub fn language(&mut self, definition: bool, cx: &mut Context<Self>) {
        if let Err(error) = self.begin_query(definition, cx) {
            self.operation = None;
            self.status = error;
        }
    }

    fn begin_query(&mut self, definition: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get(self.active)
        else {
            return Ok(());
        };
        let path = e.origin.language_path();
        if !css_path(&path) {
            return Err("语言服务目前支持 CSS、SCSS 和 Less".into());
        }
        let input = e
            .doc
            .syntax_input()
            .ok_or("语言服务仅支持 1 MiB 以内的完整文档")?;
        let origin = Place::at(e);
        let remote = e.origin.remote().is_some();
        let project = if definition && !remote {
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
            definition,
            remote,
            project,
        };
        let ticket = self.ticket("正在查找语言信息…    Esc 取消");
        let receiver = self.language_worker.start(query)?;
        cx.spawn(async move |this, cx| {
            let response = receiver
                .recv()
                .await
                .unwrap_or_else(|_| Err("语言服务已中断".into()));
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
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
                        e.reveal(self.grid);
                        self.navigation.record(origin);
                        format!("已定位定义   行 {}   列 {}", row + 1, e.doc.cursor().1 + 1)
                    }
                    Err(err) => err,
                };
            }
            Ok(Response::Project(name, entries)) => {
                let Some(root) = self.navigation.root.clone() else {
                    return;
                };
                let targets = Targets {
                    origin,
                    root,
                    name,
                    entries,
                };
                match targets.entries.len() {
                    0 => self.status = "项目内未找到此 CSS 自定义属性的声明".into(),
                    1 => self.jump_to_target(targets, 0, cx),
                    _ => {
                        self.picker =
                            Some(picker::Picker::new(picker::Choices::Definitions(targets)))
                    }
                }
            }
            Err(err) => self.status = err,
        }
    }

    pub fn navigate_back(&mut self) {
        while let Some(place) = self.navigation.history.pop_back() {
            let Some(index) = self.tabs.iter().position(|t| {
                matches!(&t.content,Content::Code(e)
                if place.id.ptr_eq(&Rc::downgrade(&e.read_id)) && e.doc.stamp().0 == place.stamp.0)
            }) else {
                continue;
            };
            self.select(index);
            if let Content::Code(e) = &mut self.tabs[index].content {
                e.doc.set_cursor(place.stamp.1, place.stamp.2);
                e.reveal(self.grid);
            }
            return;
        }
        self.status = "没有可返回的有效位置".into();
    }

    pub fn jump_to_target(&mut self, targets: Targets, index: usize, cx: &mut Context<Self>) {
        let Targets {
            origin,
            root,
            name,
            mut entries,
        } = targets;
        if index >= entries.len()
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
        let ticket = self.ticket("正在核对定义…");
        let was_open = opened.is_some();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { validate_target(&root, hit, &name, was_open, snapshot) })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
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
                if let Content::Code(e) = &mut s.tabs[i].content {
                    e.doc.set_cursor(hit.row, hit.column);
                    e.reveal(s.grid);
                    s.status = format!(
                        "已定位定义   行 {}   列 {}    Alt ← 返回",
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
    name: &str,
    was_open: bool,
    snapshot: Option<SyntaxInput>,
) -> Result<(Definition, Option<Document>), String> {
    if !css::allowed(root, &hit.path) {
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
    if !css::in_text(&text, name)?.contains(&(hit.row, hit.column))
        || !css::allowed(root, &hit.path)
    {
        return Err(STALE.into());
    }
    Ok((hit, doc))
}

#[cfg(test)]
mod tests {
    use super::{Definition, Navigation, Place, Project, validate_target};
    use crate::{Document, Tab};
    use std::{path::PathBuf, rc::Rc, sync::atomic::AtomicBool};

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/navigation")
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
                .find("--accent", &AtomicBool::new(false))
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
        assert!(validate_target(&root, hit.clone(), "--accent", false, None).is_ok());
        assert!(validate_target(&root, hit.clone(), "--accent", true, None).is_err());
        hit.column += 1;
        assert!(validate_target(&root, hit, "--accent", false, None).is_err());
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
