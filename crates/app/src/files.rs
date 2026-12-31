//! One lazy command queue per window. All subsystem I/O, including teardown,
//! stays on its owning thread. Accepted directory creation is never replayed.
use super::*;
use crate::picker::{Choices, Picker};
use forge_remote::browser::{self, Entry, ReadSession};
use std::{
    path::Path,
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender, TrySendError},
    },
};

const BUSY: &str = "远程文件请求正在排队，请稍后再试";
const STOPPED: &str = "远程文件服务已中断，请重新打开目录并核对远端状态";

type Job = Box<dyn FnOnce(&mut ReadSession, &AtomicU64) + Send>;
type Reply<T> = Result<T, String>;

#[derive(Clone, Copy, Default)]
enum Sort {
    #[default]
    Name,
    Largest,
}

impl Sort {
    fn list(self, session: &mut ReadSession, host: &str, dir: &str) -> Reply<Vec<Entry>> {
        let mut entries = session.list(host, dir)?;
        // The subsystem returns directories first, already in name order.
        if matches!(self, Self::Largest) {
            self.apply(&mut entries);
        }
        Ok(entries)
    }

    fn apply(self, entries: &mut [Entry]) {
        entries.sort_unstable_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| match self {
                    Self::Largest if !a.is_dir => b.size.cmp(&a.size),
                    _ => std::cmp::Ordering::Equal,
                })
                .then_with(|| a.name.cmp(&b.name))
        });
    }
}

#[derive(Default)]
pub struct Worker {
    queue: Option<SyncSender<Job>>,
    connections: Arc<AtomicU64>,
    sort: Sort,
}

impl Worker {
    /// The GPUI fixture uses the local subsystem directly, never a network host.
    pub fn local_fixture(server: &Path, root: &Path) -> Reply<Self> {
        let mut worker = Self::default();
        worker.start(ReadSession::local_fixture(server, root)?)?;
        Ok(worker)
    }

    #[cfg(all(windows, debug_assertions))]
    pub(crate) fn probe_fixture(
        server: impl Fn() -> std::process::Command + Send + Sync + 'static,
    ) -> Reply<Self> {
        let mut worker = Self::default();
        worker.start(ReadSession::probe_fixture(server))?;
        Ok(worker)
    }

    pub fn connections(&self) -> u64 {
        self.connections.load(Ordering::Acquire)
    }

    pub fn sort_label(&self) -> &'static str {
        match self.sort {
            Sort::Name => "名称 S",
            Sort::Largest => "大小 S",
        }
    }

    pub fn toggle_sort(&mut self, panel: &mut Picker) -> &'static str {
        let Choices::Files { entries, .. } = &mut panel.items else {
            return "";
        };
        self.sort = match self.sort {
            Sort::Name => Sort::Largest,
            Sort::Largest => Sort::Name,
        };
        let selected = panel
            .selected
            .checked_sub(1)
            .and_then(|i| entries.get(i))
            .map(|entry| entry.name.clone());
        self.sort.apply(entries);
        panel.selected = selected
            .and_then(|name| entries.iter().position(|e| e.name == name))
            .map_or(0, |i| i + 1);
        match self.sort {
            Sort::Name => "目录优先，按名称升序排列",
            Sort::Largest => "目录优先，文件按大小降序排列",
        }
    }

    fn start(&mut self, mut session: ReadSession) -> Reply<()> {
        // One running job and at most one waiting. A stalled host never makes
        // GPUI wait for a permit or accumulate an unbounded backlog.
        let (tx, rx) = mpsc::sync_channel::<Job>(1);
        let count = self.connections.clone();
        std::thread::Builder::new()
            .name("sftp-browser".into())
            .spawn(move || {
                // Wake for the oldest idle host only. New work on one server
                // must not extend any other server's lifetime.
                loop {
                    let job = match session.idle_timeout() {
                        Some(wait) => match rx.recv_timeout(wait) {
                            Ok(job) => job,
                            Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => break,
                        },
                        None => match rx.recv() {
                            Ok(job) => job,
                            Err(_) => break,
                        },
                    };
                    job(&mut session, &count);
                }
            })
            .map_err(|e| e.to_string())?;
        self.queue = Some(tx);
        Ok(())
    }

    pub(super) fn submit<T: Send + 'static>(
        &mut self,
        cancel_if_stale: Option<Weak<()>>,
        work: impl FnOnce(&mut ReadSession) -> Reply<T> + Send + 'static,
    ) -> Reply<async_channel::Receiver<Reply<T>>> {
        if self.queue.is_none() {
            self.start(ReadSession::default())?;
        }
        let (reply, rx) = async_channel::bounded(1);
        let job: Job = Box::new(move |session, count| {
            if cancel_if_stale.is_some_and(|ticket| ticket.upgrade().is_none()) {
                return;
            }
            let result = work(session);
            count.store(session.connections(), Ordering::Release);
            let _ = reply.try_send(result);
        });
        match self.queue.as_ref().ok_or(STOPPED)?.try_send(job) {
            Ok(()) => Ok(rx),
            Err(TrySendError::Full(_)) => Err(BUSY.into()),
            Err(TrySendError::Disconnected(_)) => {
                // Recreate on the next explicit request. Never replay this job.
                self.queue = None;
                Err(STOPPED.into())
            }
        }
    }
}

pub(super) enum Request {
    Read,
    Commit,
}

fn new_path(dir: &str, name: &str, entries: &[Entry]) -> Reply<String> {
    let path = browser::directory_path(dir, name)?;
    if entries.iter().any(|e| e.name == name) {
        return Err("已存在同名文件或目录，请更换名称".into());
    }
    Ok(path)
}

fn validate_path_component(seg: &str) -> Reply<()> {
    let direction_control = |c| {
        matches!(
            c,
            '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
    };
    if seg.is_empty() {
        return Err("路径不能包含空段或连续斜杠 //".into());
    }
    if matches!(seg, "." | "..") {
        return Err("路径不能包含 . 或 ..".into());
    }
    if seg.len() > 255 {
        return Err("单级名称过长（最多 255 字节）".into());
    }
    if seg.contains(':') {
        return Err("路径不能包含冒号 :".into());
    }
    if seg.contains('\\') {
        return Err("路径不能包含反斜杠 \\，请使用 / 分隔".into());
    }
    if seg.chars().any(char::is_control) {
        return Err("路径不能包含控制字符或空字符".into());
    }
    if seg.trim() != seg || seg.ends_with([' ', '.']) {
        return Err("路径段不能包含首尾空格或以点结尾".into());
    }
    if seg.starts_with('~') {
        return Err("路径段不能以 ~ 开头".into());
    }
    if seg.contains(['*', '?', '[', ']', '{', '}', '"', '\'', '\u{fffd}']) {
        return Err("路径段不能包含通配符、引号或无效字符".into());
    }
    if seg.chars().any(direction_control) {
        return Err("路径段不能包含方向控制字符".into());
    }
    if browser::download_hint(seg).is_none() {
        return Err("路径段含系统保留名或不安全字符".into());
    }
    Ok(())
}

fn validate_nested_relative_path(raw: &str) -> Reply<String> {
    let rel = raw.trim();
    if rel.is_empty() {
        return Err("名称或路径不能为空".into());
    }
    if rel.starts_with('/') {
        return Err("路径不能以 / 开头，请使用相对路径".into());
    }
    if rel.ends_with('/') {
        return Err("路径不能以 / 结尾".into());
    }
    if rel.contains('\\') {
        return Err("路径不能包含反斜杠 \\，请使用 / 分隔".into());
    }
    if rel.contains('\0') || rel.chars().any(char::is_control) {
        return Err("路径不能包含控制字符或空字符".into());
    }
    if rel.contains(':') {
        return Err("路径不能包含冒号 :".into());
    }
    if rel.contains("//") {
        return Err("路径不能包含连续斜杠 //".into());
    }
    let mut count = 0usize;
    for seg in rel.split('/') {
        count += 1;
        if count > 48 {
            return Err("路径层级过深（最多 48 级）".into());
        }
        validate_path_component(seg)?;
    }
    Ok(rel.to_owned())
}

fn validate_base_dir(dir: &str) -> Reply<String> {
    if dir.is_empty() {
        return Err("目标目录不能为空".into());
    }
    if dir.contains('\\') {
        return Err("目标目录不能包含反斜杠 \\".into());
    }
    if dir.contains('\0') || dir.chars().any(char::is_control) {
        return Err("目标目录不能包含控制字符或空字符".into());
    }
    if dir.contains(':') {
        return Err("目标目录不能包含冒号 :".into());
    }
    if dir == "/" {
        return Ok("/".into());
    }
    if dir == "." {
        return Ok(".".into());
    }
    let (prefix, rest) = if let Some(rest) = dir.strip_prefix('/') {
        ("/", rest.strip_suffix('/').unwrap_or(rest))
    } else if let Some(rest) = dir.strip_prefix("./") {
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.is_empty() {
            return Ok(".".into());
        }
        ("./", rest)
    } else {
        return Err("目标目录必须是绝对路径或以 ./ 开头的相对路径".into());
    };
    if rest.is_empty() || rest.contains("//") {
        return Err("目标目录不能包含连续斜杠 //".into());
    }
    for seg in rest.split('/') {
        if seg.is_empty()
            || matches!(seg, "." | "..")
            || seg.len() > 255
            || seg.starts_with('~')
            || seg.contains(['*', '?', '[', ']', '{', '}', '"', '\'', '\u{fffd}'])
            || seg.chars().any(|c| {
                matches!(
                    c,
                    '\u{061c}'
                        | '\u{200e}'..='\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
            })
        {
            return Err("目标目录包含不安全的路径段".into());
        }
    }
    Ok(format!("{prefix}{rest}"))
}

fn normalize_remote_target_dir(dir: &str) -> String {
    if dir == "/" {
        "/".to_owned()
    } else {
        let trimmed = dir.trim_end_matches('/');
        if trimmed.is_empty() && dir.starts_with('/') {
            "/".to_owned()
        } else {
            trimmed.to_owned()
        }
    }
}

fn remote_entry_path(dir: &str, raw: &str) -> Reply<String> {
    let base = validate_base_dir(dir)?;
    let rel = validate_nested_relative_path(raw)?;
    let path = if base == "/" {
        format!("/{rel}")
    } else {
        format!("{base}/{rel}")
    };
    if path.len() > 1024 {
        return Err("完整路径过长（最多 1024 字节）".into());
    }
    Ok(path)
}

impl Workspace {
    pub(super) fn file_request<T: Send + 'static>(
        &mut self,
        kind: Request,
        status: &str,
        work: impl FnOnce(&mut ReadSession) -> Reply<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Reply<T>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.file_request_with_context(kind, status, work, move |s, result, _| done(s, result), cx);
    }

    pub(super) fn file_request_with_context<T: Send + 'static>(
        &mut self,
        kind: Request,
        status: &str,
        work: impl FnOnce(&mut ReadSession) -> Reply<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Reply<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let ticket = self.ticket(status);
        // Navigation can skip a queued read. Once a write or a disconnect is
        // accepted, Esc hides its result without revoking the operation.
        let cancel = matches!(kind, Request::Read).then(|| ticket.clone());
        let rx = match self.jobs.file_worker.submit(cancel, work) {
            Ok(rx) => rx,
            Err(err) => {
                self.jobs.operation = None;
                done(self, Err(err), cx);
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or_else(|_| Err(STOPPED.into()));
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                done(s, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn browse(&mut self, host: String, dir: String, cx: &mut Context<Self>) {
        let order = self.jobs.file_worker.sort;
        self.file_request(
            Request::Read,
            "正在读取远程目录…",
            move |session| {
                let entries = order.list(session, &host, &dir)?;
                Ok((host, dir, entries))
            },
            |s, result| match result {
                Ok((host, dir, entries)) => {
                    s.status = format!(
                        "{} 项  ·  Enter 下载或进入目录    E 编辑    L 日志    N 新建    S 排序    D 断开",
                        entries.len()
                    );
                    s.picker = Some(Picker::new(Choices::Files { host, dir, entries }));
                }
                Err(err) => s.status = err,
            },
            cx,
        );
    }

    pub fn read_remote(
        &mut self,
        file: RemoteFile,
        location: Option<agent::RemoteLocation>,
        cx: &mut Context<Self>,
    ) {
        self.read_remote_as(file, location, None, cx);
    }

    pub(super) fn read_remote_as(
        &mut self,
        file: RemoteFile,
        location: Option<agent::RemoteLocation>,
        tree_open: Option<Rc<crate::bridge::TreeOpen>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &tree_open
            && self
                .jobs
                .operation
                .as_ref()
                .is_some_and(|ticket| open.ticket.borrow().ptr_eq(&Arc::downgrade(ticket)))
        {
            return;
        }
        let finish_intent = tree_open.clone();
        let owner = self.remote_owner(&file.host);
        let root = self.project_for(&file);
        let expected = root.clone();
        let target = file.clone();
        self.file_request_with_context(
            Request::Read,
            "正在读取远程文本…",
            move |session| match root {
                Some(r) => session.project_read(&r, &target.path),
                None => session.read_text(&target.host, &target.path),
            },
            move |s, result, cx| {
                if finish_intent
                    .as_ref()
                    .is_some_and(|open| !open.still_current(s))
                {
                    if s.status == "正在读取远程文本…" {
                        s.status.clear();
                    }
                    return;
                }
                if (expected.is_some() || finish_intent.is_some())
                    && (s.project_for(&file) != expected
                        || !s.remote_owner(&file.host).is_some_and(|current| {
                            owner.as_ref().is_some_and(|o| current.ptr_eq(o))
                        }))
                {
                    s.status = "项目或会话已切换，未打开文件".into();
                    return;
                }
                if let Some(i) = s.tabs.iter().position(|t| t.remote_file() == Some(&file)) {
                    if let (Some(open), Some(owner)) = (finish_intent, owner.as_ref()) {
                        s.show_tree_editor(i, owner.clone(), &open);
                    } else if s.activate_remote(i, owner) {
                        s.reveal_remote_match(location);
                        s.reveal_active_file_if_enabled(cx);
                    }
                    return;
                }
                match result.and_then(|text| Tab::from_remote(file, text)) {
                    Ok(tab) => {
                        if let (Some(open), Some(owner)) = (finish_intent, owner.as_ref()) {
                            s.install_tree_editor(tab, owner.clone(), &open);
                        } else {
                            s.tabs.push(tab);
                            s.activate_remote(s.tabs.len() - 1, owner);
                            s.reveal_remote_match(location);
                            s.reveal_active_file_if_enabled(cx);
                        }
                    }
                    Err(err) => s.status = err,
                }
            },
            cx,
        );
        if let (Some(open), Some(ticket)) = (tree_open, &self.jobs.operation) {
            *open.ticket.borrow_mut() = Arc::downgrade(ticket);
        }
    }

    pub fn disconnect_files(&mut self, cx: &mut Context<Self>) {
        self.disable_all_follow();
        self.file_request(
            Request::Commit,
            "正在断开远程文件连接…",
            |session| {
                session.reset();
                Ok(())
            },
            |s, result| {
                s.status = match result {
                    Ok(()) => "已断开远程文件连接，独立传输和终端不受影响".into(),
                    Err(err) => err,
                }
            },
            cx,
        );
    }

    pub fn create_directory(&mut self, mut panel: Picker, name: String, cx: &mut Context<Self>) {
        let Choices::Files { host, dir, entries } = &panel.items else {
            return;
        };
        let path = match new_path(dir, &name, entries) {
            Ok(path) => path,
            Err(err) => {
                self.status = err;
                self.prompt = Some(Prompt {
                    mode: Mode::Mkdir(Box::new(panel)),
                    value: name,
                });
                return;
            }
        };
        let (host, dir) = (host.clone(), dir.clone());
        let order = self.jobs.file_worker.sort;
        self.file_request(
            Request::Commit,
            "正在新建远程目录…  Esc 仅隐藏进度",
            move |session| {
                session.mkdir(&host, &path)?;
                // Listing may be retried independently. Never repeat the mkdir.
                order
                    .list(session, &host, &dir)
                    .map_err(|e| format!("目录已创建，刷新失败，请按 R 重试。{e}"))
            },
            move |s, result| {
                match result {
                    Ok(fresh) => {
                        panel.selected = fresh
                            .iter()
                            .position(|e| e.is_dir && e.name == name)
                            .map_or(0, |i| i + 1);
                        if let Choices::Files { entries, .. } = &mut panel.items {
                            *entries = fresh;
                        }
                        s.status = format!("已创建远程目录  {name}");
                    }
                    Err(err) => s.status = err,
                }
                s.picker = Some(panel);
            },
            cx,
        );
    }

    pub(crate) fn start_new_remote_entry(
        &mut self,
        dir: String,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.desk().map(|d| d.host.clone()) else {
            self.status = "没有活动的远程连接，请先打开远程目录".into();
            cx.notify();
            return;
        };
        self.status.clear();
        let target_dir = normalize_remote_target_dir(&dir);
        let to_expand = self.desk().and_then(|d| {
            let is_root = d
                .folder
                .as_ref()
                .is_some_and(|f| normalize_remote_target_dir(&f.path) == target_dir);
            if is_root {
                return None;
            }
            d.tree_rows().and_then(|rows| {
                let idx = rows.iter().position(|r| {
                    r.entry().is_dir && normalize_remote_target_dir(&r.path()) == target_dir
                })?;
                let row = rows.get(idx)?;
                (!row.expanded && !row.loading).then_some((rows, idx))
            })
        });
        if let Some((rows, idx)) = to_expand {
            self.open_tree_row(&rows, idx, false, false, cx);
        }
        self.interaction.crumb_menu = false;
        self.prompt = Some(Prompt {
            mode: Mode::NewRemoteEntry {
                host,
                dir: target_dir,
                is_dir,
            },
            value: String::new(),
        });
        cx.notify();
    }

    pub(crate) fn create_remote_entry(
        &mut self,
        host: String,
        dir: String,
        name: String,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        let trimmed = name.trim().to_owned();
        let path = match remote_entry_path(&dir, &trimmed) {
            Ok(path) => path,
            Err(err) => {
                self.status = err;
                self.prompt = Some(Prompt {
                    mode: Mode::NewRemoteEntry { host, dir, is_dir },
                    value: name,
                });
                cx.notify();
                return;
            }
        };
        let Some(owner) = self.remote_owner(&host) else {
            self.status = "原 SSH 标签已关闭，未创建远程项目".into();
            cx.notify();
            return;
        };
        let dir_clean = normalize_remote_target_dir(&dir);
        let progress = if is_dir {
            "正在新建远程文件夹…  Esc 仅隐藏进度"
        } else {
            "正在新建远程文件…  Esc 仅隐藏进度"
        };
        let req_host = host.clone();
        let req_path = path.clone();
        self.file_request_with_context(
            Request::Commit,
            progress,
            move |session| {
                if is_dir {
                    session.mkdir_p(&req_host, &req_path)
                } else {
                    session.create_file_p(&req_host, &req_path)
                }
            },
            move |s, result, cx| match result {
                Ok(()) => {
                    s.status = if is_dir {
                        format!("已创建远程文件夹 {trimmed}")
                    } else {
                        format!("已创建远程文件 {trimmed}")
                    };
                    if s.remote_owner(&host)
                        .is_some_and(|current| current.ptr_eq(&owner))
                    {
                        s.refresh_remote_dir(dir_clean, (!is_dir).then_some(path), cx);
                    }
                }
                Err(err) => {
                    s.status = if is_dir {
                        format!("创建远程文件夹失败 · {err}")
                    } else {
                        format!("创建远程文件失败 · {err}")
                    };
                }
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BUSY, Choices, Entry, Picker, Sort, Worker, new_path, normalize_remote_target_dir,
        remote_entry_path,
    };
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };

    fn rows() -> Vec<Entry> {
        let mut entries = vec![
            Entry {
                name: "src".into(),
                is_dir: true,
                size: 16,
            },
            Entry {
                name: "doc".into(),
                is_dir: true,
                size: 0,
            },
            Entry {
                name: "a.rs".into(),
                is_dir: false,
                size: 3,
            },
            Entry {
                name: "c.rs".into(),
                is_dir: false,
                size: 9,
            },
            Entry {
                name: "b.rs".into(),
                is_dir: false,
                size: 9,
            },
        ];
        Sort::Name.apply(&mut entries);
        entries
    }

    #[test]
    fn sorting_keeps_selection_and_parent_and_orders_ties_by_name() {
        let mut worker = Worker::default();
        let mut panel = Picker::new(Choices::Files {
            host: "test".into(),
            dir: "./subdir".into(),
            entries: rows(),
        });
        panel.selected = 3;
        assert_eq!(panel.label(panel.selected).0, "a.rs");
        worker.toggle_sort(&mut panel);
        assert_eq!(panel.selected, 5);
        assert_eq!(panel.label(0).0, "上级目录");
        let names: Vec<_> = (1..panel.len()).map(|i| panel.label(i).0).collect();
        assert_eq!(names, ["doc/", "src/", "b.rs", "c.rs", "a.rs"]);
        panel.selected = 0;
        worker.toggle_sort(&mut panel);
        assert_eq!(panel.selected, 0);
        assert_eq!(panel.label(3).0, "a.rs");
        assert!(worker.queue.is_none());
    }

    #[test]
    fn directory_preflight_rejects_occupied_names_and_escapes() {
        let entries = rows();
        for name in ["", "..", "../logs", "a.rs", "doc", "nested/logs", "x\\y"] {
            assert!(new_path("./dir", name, &entries).is_err(), "{name:?}");
        }
        assert_eq!(
            new_path("./dir", "新目录", &entries).unwrap(),
            "./dir/新目录"
        );
    }

    #[test]
    fn normalize_remote_target_dir_preserves_root_and_strips_trailing_slashes() {
        assert_eq!(normalize_remote_target_dir("/"), "/");
        assert_eq!(normalize_remote_target_dir("///"), "/");
        assert_eq!(normalize_remote_target_dir("/srv/app"), "/srv/app");
        assert_eq!(normalize_remote_target_dir("/srv/app/"), "/srv/app");
        assert_eq!(normalize_remote_target_dir("/srv/app///"), "/srv/app");
        assert_eq!(normalize_remote_target_dir("."), ".");
        assert_eq!(normalize_remote_target_dir("./"), ".");
        assert_eq!(normalize_remote_target_dir("./src/"), "./src");
        assert_eq!(normalize_remote_target_dir("./src//"), "./src");
        assert_eq!(normalize_remote_target_dir(""), "");
    }

    #[test]
    fn remote_entry_path_rejects_unsafe_names_and_builds_clean_paths() {
        for bad in [
            "",
            "   ",
            ".",
            "..",
            "/abs/file.c",
            "trailing/",
            "a//b",
            "a/./b",
            "a/../b",
            "../escape",
            "./leading",
            "a\\b",
            "foo/bar\\baz",
            "foo\0",
            "a\nb",
            "foo:bar",
            "a/b:c",
            "*.rs",
            "a/b*.c",
            "~root/a",
            "foo /bar",
            "foo/bar.",
            "foo/ bar",
        ] {
            assert!(remote_entry_path("./dir", bad).is_err(), "{bad:?}");
        }
        // Invalid base directories
        for bad_dir in ["", "relative", "./a/../b", "/a//b", "/a\\b", "/a:b", "/a\0b"] {
            assert!(remote_entry_path(bad_dir, "ok.c").is_err(), "{bad_dir:?}");
        }
        // Relative base with single and multi-segment paths
        assert_eq!(remote_entry_path(".", "main.rs").unwrap(), "./main.rs");
        assert_eq!(remote_entry_path("./", "main.rs").unwrap(), "./main.rs");
        assert_eq!(
            remote_entry_path("./src/", " 新文件.rs ").unwrap(),
            "./src/新文件.rs"
        );
        assert_eq!(
            remote_entry_path(".", "foo/bar/baz.c").unwrap(),
            "./foo/bar/baz.c"
        );
        assert_eq!(
            remote_entry_path("./kernel", "drivers/panel/new_panel").unwrap(),
            "./kernel/drivers/panel/new_panel"
        );
        assert_eq!(
            remote_entry_path("./src", ".gitignore").unwrap(),
            "./src/.gitignore"
        );
        // Absolute POSIX base paths (single and multi-segment)
        let lcm = "/mnt/vd2_hdd30t_raid5/guhuanfa/Y24T/operation/alps/vendor/mediatek/proprietary/bootable/bootloader/lk/dev/lcm";
        assert_eq!(
            remote_entry_path(lcm, "test_9981").unwrap(),
            format!("{lcm}/test_9981")
        );
        assert_eq!(
            remote_entry_path(&format!("{lcm}/"), "drivers/panel/new_panel.c").unwrap(),
            format!("{lcm}/drivers/panel/new_panel.c")
        );
        assert_eq!(
            remote_entry_path("/", "tmp/hello.c").unwrap(),
            "/tmp/hello.c"
        );
        // Depth > 48 rejected
        let too_deep = vec!["d"; 49].join("/");
        assert!(remote_entry_path("./root", &too_deep).is_err());
        // Exact depth 48 accepted
        let max_depth = vec!["d"; 48].join("/");
        assert!(remote_entry_path("./root", &max_depth).is_ok());
    }

    #[test]
    fn occupied_worker_rejects_overflow_and_discards_stale_waiting_read() {
        let mut worker = Worker::default();
        let (entered, ready) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let wait = Duration::from_secs(5);
        let first = worker
            .submit(None, move |_| {
                entered.send(()).unwrap();
                gate.recv_timeout(wait).map_err(|e| e.to_string())
            })
            .unwrap();
        ready.recv_timeout(wait).unwrap();
        let token = Arc::new(());
        let second = worker
            .submit(Some(Arc::downgrade(&token)), |_| Ok(1))
            .unwrap();
        assert!(matches!(worker.submit(None, |_| Ok(())),Err(err) if err==BUSY));
        drop(token);
        release.send(()).unwrap();
        first.recv_blocking().unwrap().unwrap();
        assert!(second.recv_blocking().is_err());
        assert_eq!(
            worker
                .submit(None, |_| Ok(3))
                .unwrap()
                .recv_blocking()
                .unwrap()
                .unwrap(),
            3
        );
    }

    #[test]
    fn failed_worker_is_replaced_only_on_the_next_request() {
        let (tx, rx) = mpsc::sync_channel(1);
        drop(rx);
        let mut worker = Worker {
            queue: Some(tx),
            ..Worker::default()
        };
        assert!(
            worker
                .submit(None, |_| -> Result<(), String> {
                    panic!("unexpected replay")
                })
                .is_err()
        );
        assert!(worker.queue.is_none());
        assert_eq!(
            worker
                .submit(None, |_| Ok(42))
                .unwrap()
                .recv_blocking()
                .unwrap()
                .unwrap(),
            42
        );
    }

    #[test]
    fn accepted_command_runs_even_when_the_panel_closes() {
        let mut worker = Worker::default();
        let (sent, received) = mpsc::channel();
        let wait = Duration::from_secs(5);
        let (release, gate) = mpsc::channel();
        let reply = worker
            .submit(None, move |_| {
                gate.recv_timeout(wait).map_err(|e| e.to_string())?;
                sent.send(()).map_err(|e| e.to_string())
            })
            .unwrap();
        drop(reply);
        drop(worker);
        release.send(()).unwrap();
        received.recv_timeout(wait).unwrap();
        assert_eq!(
            received.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
