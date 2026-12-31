//! The UI owns the queue. A single background job owns its I/O and snapshot.
//! Navigation invalidates reads, but never loses an accepted write.
use super::*;
use crate::picker::{Choices, Picker};
use forge_remote::browser;
use std::{collections::VecDeque, sync::Arc};

mod drop_upload;
pub(crate) use drop_upload::UploadOffer;

const CAPACITY: usize = 16;
const HISTORY: usize = 32;

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else {
        format!("{:.1} GiB", bytes as f64 / GIB)
    }
}

pub(crate) fn state_color(state: &str, p: theme::Palette) -> u32 {
    match state {
        "已完成" | "重连完成" => p.ok,
        "失败" => p.error,
        "传输中" => p.accent,
        _ => p.secondary,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFile {
    pub host: String,
    pub path: String,
}
impl RemoteFile {
    pub fn label(&self) -> String {
        format!("{}  {}", self.host, self.path)
    }
    fn leaf(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }
}

pub enum Origin {
    Log {
        file: RemoteFile,
        owner: Option<std::rc::Weak<()>>,
        root: Option<Box<browser::ProjectRoot>>,
    },
    Local(PathBuf),
    Remote {
        file: RemoteFile,
        original: Arc<str>,
        owner: std::rc::Weak<()>,
    },
}
impl Origin {
    // Metadata only. Never use a remote leaf for local file access.
    pub fn syntax_path(&self) -> &std::path::Path {
        match self {
            Self::Local(path) => path,
            Self::Log { .. } => std::path::Path::new("output.log"),
            Self::Remote { file, .. } => std::path::Path::new(file.leaf()),
        }
    }
    pub fn language_path(&self) -> PathBuf {
        match self {
            Self::Local(path) => path.clone(),
            Self::Log { .. } => PathBuf::from("output.log"),
            // Only extension detection. Do not resolve an untrusted name as a local file.
            Self::Remote { file, .. } => PathBuf::from(file.leaf()),
        }
    }
    pub fn remote(&self) -> Option<&RemoteFile> {
        match self {
            Self::Remote { file, .. } => Some(file),
            _ => None,
        }
    }
}

pub struct Upload {
    source: PathBuf,
    snapshot: browser::UploadSnapshot,
    project: Option<Box<browser::ProjectUpload>>,
}
impl Upload {
    fn new(source: PathBuf) -> Result<Self, String> {
        let snapshot = browser::UploadSnapshot::prepare(&source)?;
        Ok(Self {
            source,
            snapshot,
            project: None,
        })
    }
}
enum TaskKind {
    Download(PathBuf),
    Upload(Upload),
    Publish {
        replace: Option<String>,
        project: Option<Box<browser::ProjectRoot>>,
        original: Arc<str>,
        edited: Arc<str>,
        revision: u64,
    },
}
struct Job {
    file: RemoteFile,
    kind: TaskKind,
}
struct Published {
    // Only the initiating tab owns this allocation, even when another
    // document has the same path, contents and revision number.
    backup: Option<String>,
    baseline: Arc<str>,
    path: String,
    text: Arc<str>,
    revision: u64,
}
enum Completed {
    Download(browser::DownloadReport),
    Upload,
    Publish(Published),
}
impl Job {
    fn publication(review: &review::Review, replace: bool) -> Option<Self> {
        if !review.allowed(replace) {
            return None;
        }
        // A replacement without a verified SFTP login is never a revision.
        let login = if replace {
            Some(review.login.clone()?)
        } else {
            None
        };
        Some(Self {
            file: review.file.clone(),
            kind: TaskKind::Publish {
                replace: login,
                project: review.project.clone().map(Box::new),
                original: review.original.clone(),
                edited: review.edited.clone()?,
                revision: review.revision,
            },
        })
    }
    fn execute(self, sessions: &std::sync::Mutex<TransferSessions>) -> Result<Completed, String> {
        let RemoteFile { host, path } = self.file;
        match self.kind {
            TaskKind::Download(local) => {
                browser::download_with_report(&host, &path, &local).map(Completed::Download)
            }
            TaskKind::Upload(source) => {
                if let Some(proposal) = source.project {
                    if proposal.root().host() != host || proposal.target() != path {
                        return Err("上传目标与单次授权不符，已停止".into());
                    }
                    let mut guard = sessions.lock().unwrap_or_else(|e| e.into_inner());
                    guard.sftp.upload_project(*proposal, source.snapshot)?;
                } else {
                    source.snapshot.upload(&host, &path)?;
                }
                Ok(Completed::Upload)
            }
            TaskKind::Publish {
                project,
                replace,
                original,
                edited,
                revision,
            } => {
                // Bridge smoke is a local PTY/SFTP fixture. Never resolve
                // its synthetic host through the machine's SSH configuration.
                let smoke_bridge = std::env::args_os().nth(1).as_deref()
                    == Some(std::ffi::OsStr::new("--smoke-bridge"));
                let newly_deployed = if !smoke_bridge
                    && replace.is_some()
                    && remote::bootstrap::digest().is_some()
                    && remote::native_ssh::has_live_mux(&host)
                {
                    remote::bootstrap::ensure_installed(&host).unwrap_or(false)
                } else {
                    false
                };
                let mut guard = sessions.lock().unwrap_or_else(|e| e.into_inner());
                if newly_deployed {
                    guard.save.reset();
                }
                #[cfg(all(windows, debug_assertions))]
                let local_probe = guard.probe.clone();
                if smoke_bridge {
                    #[cfg(all(windows, debug_assertions))]
                    let blocked = local_probe.is_none() || host != "fixture" || replace.is_none();
                    #[cfg(not(all(windows, debug_assertions)))]
                    let blocked = true;
                    if blocked {
                        return Err("本地桥接测试已阻止 SSH 写入".into());
                    }
                }
                if let Some(root) = project.as_deref() {
                    if root.host() != host
                        || !root.contains(&path)
                        || guard.sftp.project_read(root, &path)? != original.as_ref()
                    {
                        return Err("挂载项目已变更，未提交".into());
                    }
                } else if path.starts_with('/') {
                    return Err("未确认的挂载目录，未提交".into());
                }
                let (path, backup) = if let Some(login) = replace {
                    let backup = if let Some(root) = project {
                        if root.login() != login {
                            return Err("SFTP 登录目录已变化".into());
                        }
                        guard.save.save_project(
                            &host,
                            || {
                                #[cfg(all(windows, debug_assertions))]
                                if let Some(spawn) = local_probe {
                                    return Ok(spawn(true));
                                }
                                let mut spec =
                                    remote::agent_command(&host, remote::AgentOperation::Save)?;
                                *spec.args.last_mut().ok_or("缺少保存代理参数")? =
                                    forge_remote_agent::save::project_command();
                                let mut command = std::process::Command::new(spec.program);
                                command.args(spec.args);
                                Ok(command)
                            },
                            (&login, root.physical()),
                            &path,
                            &original,
                            &edited,
                        )?
                    } else {
                        guard.save.save(
                            &host,
                            || {
                                #[cfg(all(windows, debug_assertions))]
                                if let Some(spawn) = local_probe {
                                    return Ok(spawn(false));
                                }
                                let spec =
                                    remote::agent_command(&host, remote::AgentOperation::Save)?;
                                let mut command = std::process::Command::new(spec.program);
                                command.args(spec.args);
                                Ok(command)
                            },
                            &login,
                            &path,
                            &original,
                            &edited,
                        )?
                    };
                    (path, Some(backup))
                } else {
                    drop(guard);
                    (browser::publish(&host, &path, &original, &edited)?, None)
                };
                Ok(Completed::Publish(Published {
                    backup,
                    baseline: original,
                    path,
                    text: edited,
                    revision,
                }))
            }
        }
    }
}
#[derive(Clone)]
pub struct Row {
    pub id: u64,
    pub label: String,
    pub state: &'static str,
}
struct Record {
    row: Row,
    publishing: Option<RemoteFile>,
    directory: Option<bridge::Publication>,
}
#[derive(Default)]
struct TransferSessions {
    sftp: browser::ReadSession,
    save: forge_remote_agent::save::SavePool,
    #[cfg(all(windows, debug_assertions))]
    probe: Option<Arc<dyn Fn(bool) -> std::process::Command + Send + Sync>>,
}

#[derive(Default)]
pub struct Transfers {
    next: u64,
    active: Option<Record>,
    waiting: VecDeque<(Record, Job)>,
    history: VecDeque<Row>,
    sessions: Arc<std::sync::Mutex<TransferSessions>>,
}
impl Transfers {
    #[cfg(all(windows, debug_assertions))]
    pub(crate) fn probe_fixture(
        sftp: browser::ReadSession,
        agent: impl Fn(bool) -> std::process::Command + Send + Sync + 'static,
    ) -> Self {
        let queue = Self::default();
        queue.sessions.lock().unwrap().sftp = sftp;
        queue.sessions.lock().unwrap().probe = Some(Arc::new(agent));
        queue
    }

    pub(crate) fn reset_save_pool(&self) {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .save
            .reset();
    }

    pub fn pending(&self) -> usize {
        self.waiting.len() + usize::from(self.active.is_some())
    }
    fn publishing(&self, file: &RemoteFile) -> bool {
        self.active
            .iter()
            .chain(self.waiting.iter().map(|v| &v.0))
            .any(|r| r.publishing.as_ref() == Some(file))
    }
    fn push_fast(&mut self, review: &review::Review) -> Result<(), String> {
        // Do not park a session permit behind unrelated transfers. Once
        // accepted, the caller starts this exact job in the same UI update.
        if self.pending() != 0 {
            return Err("有其他传输正在进行，未提交写入".into());
        }
        self.push(Job::publication(review, true).ok_or("缺少有效的原位保存核对信息")?)
    }
    fn push(&mut self, job: Job) -> Result<(), String> {
        self.push_bound(job, None)
    }
    fn push_bound(
        &mut self,
        job: Job,
        directory: Option<bridge::Publication>,
    ) -> Result<(), String> {
        if self.pending() >= CAPACITY {
            return Err("传输队列已满，本次操作未加入".into());
        }
        let target = job.file.label();
        let (label, publishing) = match &job.kind {
            TaskKind::Download(local) => (format!("下载  {target}  →  {}", local.display()), None),
            TaskKind::Upload(source) => (
                format!(
                    "上传  {target}  ←  {}  ·  {}",
                    source.source.display(),
                    format_bytes(source.snapshot.size())
                ),
                None,
            ),
            TaskKind::Publish { replace, .. } => {
                if self.publishing(&job.file) {
                    return Err("此文档已有修订在队列中".into());
                }
                (
                    format!(
                        "{}  {target}",
                        if replace.is_some() {
                            "原位保存"
                        } else {
                            "发布新修订"
                        }
                    ),
                    Some(job.file.clone()),
                )
            }
        };
        self.next += 1;
        let row = Row {
            id: self.next,
            label,
            state: "等待中",
        };
        self.waiting.push_back((
            Record {
                row,
                publishing,
                directory,
            },
            job,
        ));
        Ok(())
    }
    fn start(&mut self) -> Option<Job> {
        if self.active.is_some() {
            return None;
        }
        let (mut record, job) = self.waiting.pop_front()?;
        record.row.state = "传输中";
        self.active = Some(record);
        Some(job)
    }
    fn remember(&mut self, row: Row) {
        self.history.push_front(row);
        self.history.truncate(HISTORY);
    }
    fn cancel(&mut self, id: u64) -> bool {
        let Some(i) = self.waiting.iter().position(|(r, _)| r.row.id == id) else {
            return false;
        };
        let Some((mut record, _)) = self.waiting.remove(i) else {
            return false;
        };
        record.row.state = "已取消";
        self.remember(record.row);
        true
    }
    fn rows(&self) -> Vec<Row> {
        self.active
            .iter()
            .map(|r| &r.row)
            .chain(self.waiting.iter().map(|(r, _)| &r.row))
            .chain(&self.history)
            .cloned()
            .collect()
    }
}
impl Tab {
    pub fn remote_file(&self) -> Option<&RemoteFile> {
        match &self.content {
            Content::Code(e) => e.origin.remote(),
            _ => None,
        }
    }
    fn apply_published(&mut self, published: &Published) -> bool {
        let Content::Code(editor) = &mut self.content else {
            return false;
        };
        let Origin::Remote { file, original, .. } = &mut editor.origin else {
            return false;
        };
        if !Arc::ptr_eq(original, &published.baseline) {
            return false;
        }
        file.path.clone_from(&published.path);
        *original = published.text.clone();
        editor.doc.mark_published(published.revision);
        self.name = format!("SFTP  {}", file.leaf());
        true
    }
    pub fn from_remote(file: RemoteFile, original: String) -> Result<Self, String> {
        let doc = Document::from_remote(&original)?;
        Ok(Self {
            name: format!("SFTP  {}", file.leaf()),
            content: Content::Code(Box::new(Editor {
                log: Default::default(),
                colors: Default::default(),
                doc,
                folding: Default::default(),
                read_id: Rc::new(()),
                jump_mark: None,
                top: 0,
                left: 0,
                wrap_start: 0,
                wrap_column: 0,
                origin: Origin::Remote {
                    file,
                    original: original.into(),
                    owner: Default::default(),
                },
            })),
        })
    }
}

fn is_error_status(status: &str) -> bool {
    const ERRORS: &[&str] = &[
        "未能保存",
        "保存未写入",
        "未写入",
        "失败",
        "错误",
        "拒绝",
        "缺失",
        "缺少",
        "未就绪",
        "未找到",
        "已阻止",
        "已失效",
        "已断开",
    ];
    ERRORS.iter().any(|needle| status.contains(needle))
}

impl Workspace {
    fn can_set_routine_transfer_status(&self) -> bool {
        self.jobs.operation.is_none() && !is_error_status(&self.status)
    }
    pub fn show_transfers(&mut self) {
        let rows = self.jobs.transfers.rows();
        let selected = self
            .picker
            .as_ref()
            .and_then(|p| match &p.items {
                Choices::Transfers(old) => old.get(p.selected),
                _ => None,
            })
            .and_then(|current| rows.iter().position(|r| r.id == current.id))
            .unwrap_or(0);
        self.picker = Some(Picker {
            items: Choices::Transfers(rows),
            selected,
        });
    }
    fn refresh_transfers(&mut self) {
        if matches!(
            self.picker.as_ref().map(|p| &p.items),
            Some(Choices::Transfers(_))
        ) {
            self.show_transfers();
        }
    }
    pub fn cancel_waiting(&mut self, id: u64) {
        self.status = if self.jobs.transfers.cancel(id) {
            "已取消等待中的传输"
        } else {
            "仅可取消尚未开始的任务"
        }
        .into();
        self.refresh_transfers();
    }
    fn queue_job(&mut self, job: Job) -> Result<(), String> {
        // Capture the originating session before the queue can outlive a
        // tab switch. Its weak identity never crosses into the I/O job.
        let directory = match &job.kind {
            TaskKind::Publish { replace: None, .. } => self
                .desk()
                .and_then(|d| bridge::Publication::capture(d, &job.file)),
            _ => None,
        };
        self.jobs.transfers.push_bound(job, directory)
    }
    fn enqueue(&mut self, job: Job, cx: &mut Context<Self>) {
        match self.queue_job(job) {
            Err(e) => self.status = e,
            Ok(()) => {
                if self.can_set_routine_transfer_status() {
                    self.status = "已加入传输队列".into();
                }
                self.drive(None, cx);
            }
        }
        cx.notify();
    }
    // The isolated bridge fixture simulates only the write acknowledgment.
    // Use the production queue and completion path, never Job::execute or SSH.
    pub(crate) fn smoke_revision_receipt(
        &mut self,
        review: &review::Review,
        response: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        assert_eq!(
            std::env::args_os().nth(1).as_deref(),
            Some(std::ffi::OsStr::new("--smoke-bridge"))
        );
        assert_eq!(review.file.host, "fixture");
        self.queue_job(Job::publication(review, false).unwrap())
            .unwrap();
        let job = self.jobs.transfers.start().unwrap();
        let TaskKind::Publish {
            original,
            edited,
            revision,
            ..
        } = job.kind
        else {
            unreachable!()
        };
        let result = response.map(|path| {
            Completed::Publish(Published {
                backup: None,
                baseline: original,
                path,
                text: edited,
                revision,
            })
        });
        self.finish_transfer(result, None, cx);
    }
    fn drive(&mut self, fast: Option<review::FastSave>, cx: &mut Context<Self>) {
        let job = self.jobs.transfers.start();
        self.refresh_transfers();
        let Some(job) = job else { return };
        let sessions = self.jobs.transfers.sessions.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    use forge_remote::diagnostics::{Operation, Timer};
                    Timer::start(Operation::Transfer).result(job.execute(&sessions))
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.finish_transfer(result, fast, cx);
                s.drive(None, cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn finish_transfer(
        &mut self,
        result: Result<Completed, String>,
        fast: Option<review::FastSave>,
        cx: &mut Context<Self>,
    ) {
        let Some(Record {
            mut row,
            publishing,
            directory,
        }) = self.jobs.transfers.active.take()
        else {
            return;
        };
        match result {
            Ok(completed) => {
                row.state = "已完成";
                if let Completed::Download(info) = &completed {
                    let bytes = info.bytes;
                    if info.reconnected {
                        row.state = "重连完成";
                        row.label = format!(
                            "重连后核对前缀 {}  ·  共 {}  ·  {}",
                            format_bytes(info.verified_prefix),
                            format_bytes(bytes),
                            row.label
                        );
                    } else {
                        row.label.push_str(&format!("  ·  {}", format_bytes(bytes)));
                    }
                }
                if let (Some(file), Completed::Publish(published)) = (publishing, completed) {
                    row.label = if let Some(backup) = &published.backup {
                        format!(
                            "已原位保存  {}  {}  ·  备份  {backup}",
                            file.host, published.path
                        )
                    } else {
                        format!(
                            "已发布新修订 · 原文件未变  {}  {}",
                            file.host, published.path
                        )
                    };
                    if !self
                        .tabs
                        .iter_mut()
                        .any(|tab| tab.apply_published(&published))
                    {
                        row.label.push_str("  ·  原编辑标签已变化，请检查文件");
                    }
                    if published.backup.is_none()
                        && let Some(directory) = directory
                    {
                        self.refresh_publication(
                            directory,
                            &published.path,
                            published.text.len() as u64,
                            cx,
                        );
                    }
                }
                let next_status = if fast.is_some()
                    && row.label.starts_with("已原位保存")
                    && !row.label.contains("原编辑标签已变化")
                {
                    "已原位保存（已备份）".into()
                } else {
                    format!("完成  {}", row.label)
                };
                if fast.is_some() || self.can_set_routine_transfer_status() {
                    self.status = next_status;
                }
            }
            Err(e) => {
                row.state = "失败";
                row.label = format!("{e}  ·  {}", row.label);
                self.status = if row.label.starts_with("传输失败") {
                    row.label.clone()
                } else {
                    format!("传输失败 · {}", row.label)
                };
                if let Some(attempt) = fast {
                    attempt.failed(self, &e);
                }
            }
        }
        self.jobs.transfers.remember(row);
    }
    pub fn is_publishing(&self) -> bool {
        self.is_publishing_at(self.active)
    }
    pub(super) fn is_publishing_at(&self, index: usize) -> bool {
        self.tabs
            .get(index)
            .and_then(Tab::remote_file)
            .is_some_and(|f| self.jobs.transfers.publishing(f))
    }
    pub fn save_copy(&mut self, cx: &mut Context<Self>) {
        if self.jobs.copying {
            self.status = "正在保存上一个副本".into();
            return;
        }
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get(self.active)
        else {
            return;
        };
        let snapshot = match e.doc.copy_snapshot() {
            Ok(snapshot) => snapshot,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        // Never propose a server-supplied path in a local dialog.
        let chosen = cx.prompt_for_new_path(&self.cwd, None);
        self.jobs.copying = true;
        cx.spawn(async move |this, cx| {
            let status = match chosen.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move {
                            match snapshot.write_new(&path) {
                                Ok(()) => {
                                    format!("已另存副本  {}  ·  原文档状态不变", path.display())
                                }
                                Err(e) => e,
                            }
                        })
                        .await
                }
                Ok(Ok(None)) => "已取消另存".into(),
                _ => "无法选择保存位置".into(),
            };
            let _ = this.update(cx, |s, cx| {
                s.jobs.copying = false;
                s.status = status;
                cx.notify();
            });
        })
        .detach();
    }
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        if let Some(file) = e.origin.remote() {
            if self.jobs.transfers.publishing(file) {
                self.status = "正在写入远端，请稍后再保存".into();
            } else if !e.doc.dirty() {
                self.status = "远程文档没有修改".into();
            } else {
                self.start_review(review::Intent::Save, cx);
            }
        } else {
            self.status = match e.doc.save() {
                Ok(()) => "已保存".into(),
                Err(err) if err == forge_editor::LOCAL_SAVE_CONFLICT => self.local_change_notice(),
                Err(err) => err,
            };
        }
    }
    pub(super) fn publish_review(
        &mut self,
        review: review::Review,
        replace: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(job) = Job::publication(&review, replace) {
            self.enqueue(job, cx);
        } else {
            self.status = "缺少完整的核对信息，未提交写入".into();
        }
    }
    pub(super) fn publish_fast(&mut self, attempt: review::FastSave, cx: &mut Context<Self>) {
        match self.jobs.transfers.push_fast(&attempt.review) {
            Ok(()) => {
                self.status = "正在通过 Linux 代理复核原文、备份并原位保存…".into();
                self.drive(Some(attempt), cx);
            }
            Err(error) => attempt.failed(self, &error),
        }
        cx.notify();
    }
    pub fn upload(&mut self, file: RemoteFile, source: Upload, cx: &mut Context<Self>) {
        self.enqueue(
            Job {
                file,
                kind: TaskKind::Upload(source),
            },
            cx,
        );
    }
    pub fn choose_upload(&mut self, host: String, dir: String, cx: &mut Context<Self>) {
        if self.jobs.preparing_upload || self.jobs.transfers.pending() >= CAPACITY {
            self.status = "队列已满或上传快照仍在准备，请稍后重试".into();
            return;
        }
        let Some(picker) = self.picker.take() else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let ticket = self.ticket("选择文件并准备本地上传快照…");
        cx.spawn(async move |this, cx| {
            let selected = match paths.await {
                Ok(Ok(Some(mut files))) => Ok(files.pop()),
                Ok(Ok(None)) => Ok(None),
                Ok(Err(err)) => Err(format!("上传失败 · 无法选择本地文件 · {err}")),
                Err(_) => Err("上传失败 · 无法选择本地文件".into()),
            };
            let path = match selected {
                Ok(Some(path)) => path,
                Ok(None) => {
                    let _ = this.update(cx, |s, cx| {
                        if ticket.upgrade().is_some() {
                            s.jobs.operation = None;
                            s.status.clear();
                            s.picker = Some(picker);
                        }
                        cx.notify();
                    });
                    return;
                }
                Err(err) => {
                    let _ = this.update(cx, |s, cx| {
                        if ticket.upgrade().is_some() {
                            s.jobs.operation = None;
                            s.picker = Some(picker);
                            s.status = err;
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            let preparing = this
                .update(cx, |s, _| {
                    if ticket.upgrade().is_none() || s.jobs.preparing_upload {
                        return false;
                    }
                    s.jobs.preparing_upload = true;
                    true
                })
                .unwrap_or(false);
            if !preparing {
                return;
            }
            let selected = cx
                .background_executor()
                .spawn(async move { Upload::new(path) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.jobs.preparing_upload = false;
                if ticket.upgrade().is_none() {
                    cx.notify();
                    return;
                }
                s.jobs.operation = None;
                s.status.clear();
                match selected {
                    Ok(source) => {
                        if let Some(name) = source.source.file_name().and_then(|v| v.to_str()) {
                            let file = RemoteFile {
                                host,
                                path: format!("{dir}/{name}"),
                            };
                            let value = format!(
                                "{}  ←  {}  ({})",
                                file.label(),
                                source.source.display(),
                                format_bytes(source.snapshot.size())
                            );
                            s.prompt = Some(Prompt {
                                mode: Mode::Upload(file, source, Box::new(picker)),
                                value,
                            });
                        } else {
                            s.picker = Some(picker);
                            s.status = "文件名需要 UTF-8 编码".into();
                        }
                    }
                    Err(err) => {
                        s.picker = Some(picker);
                        s.status = if is_error_status(&err) {
                            err
                        } else {
                            format!("上传失败 · {err}")
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn download(&mut self, host: String, path: String, name: &str, cx: &mut Context<Self>) {
        // Treat the remote name as a hint only if it cannot select a path or device.
        let chosen = cx.prompt_for_new_path(&self.cwd, browser::download_hint(name));
        cx.spawn(async move |this, cx| match chosen.await {
            Ok(Ok(Some(local))) => {
                let _ = this.update(cx, |s, cx| {
                    s.enqueue(
                        Job {
                            file: RemoteFile { host, path },
                            kind: TaskKind::Download(local),
                        },
                        cx,
                    )
                });
            }
            Ok(Ok(None)) => {}
            Ok(Err(err)) => {
                let _ = this.update(cx, |s, cx| {
                    s.status = format!("下载失败 · 无法选择保存位置 · {err}");
                    cx.notify();
                });
            }
            Err(_) => {
                let _ = this.update(cx, |s, cx| {
                    s.status = "下载失败 · 无法选择保存位置".into();
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub fn edit_remote(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Picker {
            items: Choices::Files { host, dir, entries },
            ..
        }) = self.picker.as_ref()
        else {
            return;
        };
        let Some(entry) = index
            .checked_sub(1)
            .and_then(|i| entries.get(i))
            .filter(|v| !v.is_dir)
        else {
            return;
        };
        let file = RemoteFile {
            host: host.clone(),
            path: format!("{dir}/{}", entry.name),
        };
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.remote_file() == Some(&file))
        {
            self.select(index);
            return;
        }
        if entry.size > 1024 * 1024 {
            self.open_log(file, cx);
            return;
        }
        self.read_remote(file, None, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CAPACITY, Content, HISTORY, Job, Origin, Published, RemoteFile, Tab, TaskKind, Transfers,
    };
    fn file(n: usize) -> RemoteFile {
        RemoteFile {
            host: "example".into(),
            path: format!("./{n}.txt"),
        }
    }
    fn publish(n: usize) -> Job {
        Job {
            file: file(n),
            kind: TaskKind::Publish {
                replace: None,
                project: None,
                original: "a".into(),
                edited: "b".into(),
                revision: 1,
            },
        }
    }
    #[test]
    fn no_duplicate_publications_or_silent_evictions() {
        let mut q = Transfers::default();
        q.push(publish(0)).unwrap();
        assert_eq!(q.start().unwrap().file, file(0));
        assert!(q.push(publish(0)).is_err());
        assert!(q.start().is_none());
        for i in 1..CAPACITY {
            q.push(publish(i)).unwrap();
        }
        assert!(q.push(publish(CAPACITY)).is_err());
        assert_eq!(q.pending(), CAPACITY);
        assert!(!q.cancel(1));
        assert!(q.cancel(2));
        assert!(!q.publishing(&file(1)));
        assert!(!q.cancel(2));
        assert!(q.publishing(&file(0)));
        q.active.take();
        assert_eq!(q.start().unwrap().file, file(2));
    }
    #[test]
    fn queue_history_retains_only_latest_labels() {
        let mut q = Transfers::default();
        for i in 0..HISTORY * 3 {
            q.push(publish(i)).unwrap();
            assert!(q.cancel(q.next));
        }
        assert_eq!(q.pending(), 0);
        let rows = q.rows();
        assert_eq!(rows.len(), HISTORY);
        assert_eq!(rows.first().unwrap().id, q.next);
        assert_eq!(rows.last().unwrap().id, q.next - HISTORY as u64 + 1);
    }
    #[test]
    fn published_snapshot_becomes_origin_but_new_input_stays_dirty() {
        let mut tab = Tab::from_remote(file(1), "初始".into()).unwrap();
        let Content::Code(e) = &mut tab.content else {
            unreachable!()
        };
        e.doc.insert("a");
        let revision = e.doc.stamp().0;
        let text = e.doc.export_text().unwrap().into();
        e.doc.insert("b");
        let Origin::Remote { original, .. } = &e.origin else {
            unreachable!()
        };
        let response = Published {
            backup: None,
            baseline: original.clone(),
            path: file(2).path,
            text,
            revision,
        };
        let mut second = Tab::from_remote(file(1), "初始".into()).unwrap();
        let Content::Code(other) = &mut second.content else {
            unreachable!()
        };
        other.doc.insert("x");
        second.apply_published(&response);
        assert!(second.dirty());
        assert_eq!(second.remote_file(), Some(&file(1)));
        tab.apply_published(&response);
        assert_eq!(tab.remote_file(), Some(&file(2)));
        assert!(tab.dirty());
        let Content::Code(e) = &mut tab.content else {
            unreachable!()
        };
        assert!(e.doc.save().is_err());
        let Origin::Remote { original, .. } = &e.origin else {
            unreachable!()
        };
        assert_eq!(&**original, "a初始");
        e.doc.undo();
        assert!(!tab.dirty());
    }

    #[test]
    fn fast_save_dispatches_only_verified_replacement_to_an_idle_queue() {
        use crate::review::{Review, State};
        let mut review = Review::draft(
            RemoteFile {
                host: "fixture".into(),
                path: "./src/a.rs".into(),
            },
            "a\n".into(),
            Some("b\n".into()),
            9,
        );
        let mut queue = Transfers::default();
        assert!(queue.push_fast(&review).is_err());
        review.state = State::Verified;
        assert!(queue.push_fast(&review).is_err());
        assert_eq!(queue.pending(), 0);
        review.login = Some("/home/fixture".into());
        queue.push_fast(&review).unwrap();
        assert!(queue.push_fast(&review).is_err());
        let job = queue.start().unwrap();
        assert_eq!(job.file, review.file);
        assert!(queue.push_fast(&review).is_err());
        let TaskKind::Publish {
            replace: Some(login),
            project: None,
            original,
            edited,
            revision,
        } = job.kind
        else {
            panic!("automatic save must only use the agent replacement path");
        };
        assert_eq!(login, "/home/fixture");
        assert!(std::sync::Arc::ptr_eq(&original, &review.original));
        assert_eq!(edited.as_ref(), "b\n");
        assert_eq!(revision, 9);
        assert_eq!(queue.pending(), 1);
    }

    #[test]
    fn error_status_classifier_matches_transfer_failure_prefix() {
        assert!(super::is_error_status(
            "传输失败 · Permission denied (publickey)  ·  下载  host  a.txt"
        ));
        assert!(super::is_error_status(
            "保存未写入（草稿已保留）· a.rs · timeout"
        ));
        assert!(!super::is_error_status("已加入传输队列"));
        assert!(!super::is_error_status("完成  上传  host  a.txt"));
    }

    #[test]
    fn format_bytes_and_state_colors_use_clean_units_and_semantics() {
        use crate::theme::Theme;
        assert_eq!(super::format_bytes(0), "0 B");
        assert_eq!(super::format_bytes(512), "512 B");
        assert_eq!(super::format_bytes(1023), "1023 B");
        assert_eq!(super::format_bytes(1024), "1.0 KiB");
        assert_eq!(super::format_bytes(1536), "1.5 KiB");
        assert_eq!(super::format_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(super::format_bytes(3 * 1024 * 1024 / 2), "1.5 MiB");
        assert_eq!(super::format_bytes(1024 * 1024 * 1024), "1.0 GiB");
        let p = Theme::ModernDark.palette();
        assert_eq!(super::state_color("已完成", p), p.ok);
        assert_eq!(super::state_color("重连完成", p), p.ok);
        assert_eq!(super::state_color("失败", p), p.error);
        assert_eq!(super::state_color("传输中", p), p.accent);
        assert_eq!(super::state_color("等待中", p), p.secondary);
        assert_eq!(super::state_color("已取消", p), p.secondary);
    }
}
