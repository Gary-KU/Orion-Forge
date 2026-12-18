//! The UI owns the queue. A single background job owns its I/O and snapshot.
//! Navigation invalidates reads, but never loses an accepted write.
use super::*;
use crate::picker::{Choices, Picker};
use forge_remote::browser;
use std::{collections::VecDeque, sync::Arc};

const CAPACITY: usize = 16;
const HISTORY: usize = 32;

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
    Local(PathBuf),
    Remote {
        file: RemoteFile,
        original: Arc<str>,
    },
}
impl Origin {
    pub fn language_path(&self) -> PathBuf {
        match self {
            Self::Local(path) => path.clone(),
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
}
impl Upload {
    fn new(source: PathBuf) -> Result<Self, String> {
        let snapshot = browser::UploadSnapshot::prepare(&source)?;
        Ok(Self { source, snapshot })
    }
}
enum TaskKind {
    Download(PathBuf),
    Upload(Upload),
    Publish {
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
    baseline: Arc<str>,
    path: String,
    text: Arc<str>,
    revision: u64,
}
impl Job {
    fn execute(self) -> Result<Option<Published>, String> {
        let RemoteFile { host, path } = self.file;
        match self.kind {
            TaskKind::Download(local) => browser::download(&host, &path, &local)?,
            TaskKind::Upload(source) => {
                source.snapshot.upload(&host, &path)?;
            }
            TaskKind::Publish {
                original,
                edited,
                revision,
            } => {
                let path = browser::publish(&host, &path, &original, &edited)?;
                return Ok(Some(Published {
                    baseline: original,
                    path,
                    text: edited,
                    revision,
                }));
            }
        }
        Ok(None)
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
}
#[derive(Default)]
pub struct Transfers {
    next: u64,
    active: Option<Record>,
    waiting: VecDeque<(Record, Job)>,
    history: VecDeque<Row>,
}
impl Transfers {
    pub fn pending(&self) -> usize {
        self.waiting.len() + usize::from(self.active.is_some())
    }
    fn publishing(&self, file: &RemoteFile) -> bool {
        self.active
            .iter()
            .chain(self.waiting.iter().map(|v| &v.0))
            .any(|r| r.publishing.as_ref() == Some(file))
    }
    fn push(&mut self, job: Job) -> Result<(), String> {
        if self.pending() >= CAPACITY {
            return Err("传输队列已满，本次操作未加入".into());
        }
        let target = job.file.label();
        let (label, publishing) = match &job.kind {
            TaskKind::Download(local) => (format!("下载  {target}  →  {}", local.display()), None),
            TaskKind::Upload(source) => (
                format!("上传  {target}  ←  {}", source.source.display()),
                None,
            ),
            TaskKind::Publish { .. } => {
                if self.publishing(&job.file) {
                    return Err("此文档已有修订在队列中".into());
                }
                (format!("发布  {target}"), Some(job.file.clone()))
            }
        };
        self.next += 1;
        let row = Row {
            id: self.next,
            label,
            state: "等待中",
        };
        self.waiting.push_back((Record { row, publishing }, job));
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
        let Origin::Remote { file, original } = &mut editor.origin else {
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
                colors: Default::default(),
                doc,
                read_id: Rc::new(()),
                top: 0,
                left: 0,
                origin: Origin::Remote {
                    file,
                    original: original.into(),
                },
            })),
        })
    }
}

impl Workspace {
    pub fn show_transfers(&mut self) {
        let rows = self.transfers.rows();
        if rows.is_empty() {
            self.status = "还没有传输记录".into();
            return;
        }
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
        self.status = if self.transfers.cancel(id) {
            "已取消等待中的传输"
        } else {
            "仅可取消尚未开始的任务"
        }
        .into();
        self.refresh_transfers();
    }
    fn enqueue(&mut self, job: Job, cx: &mut Context<Self>) {
        match self.transfers.push(job) {
            Err(e) => self.status = e,
            Ok(()) => {
                self.status = "已加入传输队列".into();
                self.drive(cx);
            }
        }
        cx.notify();
    }
    fn drive(&mut self, cx: &mut Context<Self>) {
        let job = self.transfers.start();
        self.refresh_transfers();
        let Some(job) = job else { return };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { job.execute() })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.finish_transfer(result);
                s.drive(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn finish_transfer(&mut self, result: Result<Option<Published>, String>) {
        let Some(Record {
            mut row,
            publishing,
        }) = self.transfers.active.take()
        else {
            return;
        };
        match result {
            Ok(published) => {
                row.state = "已完成";
                if let (Some(file), Some(published)) = (publishing, published) {
                    row.label = format!("已发布  {}  {}", file.host, published.path);
                    if !self
                        .tabs
                        .iter_mut()
                        .any(|tab| tab.apply_published(&published))
                    {
                        row.label.push_str("  ·  原编辑标签已变化，请检查文件");
                    }
                }
                self.status = format!("完成  {}", row.label);
            }
            Err(e) => {
                row.state = "失败";
                row.label = format!("{e}  ·  {}", row.label);
                self.status = row.label.clone();
            }
        }
        self.transfers.remember(row);
    }
    pub fn is_publishing(&self) -> bool {
        self.tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .is_some_and(|f| self.transfers.publishing(f))
    }
    pub fn save_copy(&mut self, cx: &mut Context<Self>) {
        if self.copying {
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
        self.copying = true;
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
                s.copying = false;
                s.status = status;
                cx.notify();
            });
        })
        .detach();
    }
    pub fn save(&mut self) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        if let Some(file) = e.origin.remote() {
            if self.transfers.publishing(file) {
                self.status = "上次修订尚未完成，请稍后再保存".into();
            } else if !e.doc.dirty() {
                self.status = "远程文档没有修改".into();
            } else {
                self.prompt = Some(Prompt {
                    mode: Mode::Publish,
                    value: file.label(),
                });
            }
        } else {
            self.status = match e.doc.save() {
                Ok(()) => "已保存".into(),
                Err(err) => err,
            };
        }
    }
    pub fn publish(&mut self, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get(self.active)
        else {
            return;
        };
        let Origin::Remote { file, original } = &e.origin else {
            return;
        };
        let edited = match e.doc.export_text() {
            Ok(text) => text.into(),
            Err(err) => {
                self.status = format!("{err}，可用 Ctrl+Shift+S 另存本地副本");
                return;
            }
        };
        let job = Job {
            file: file.clone(),
            kind: TaskKind::Publish {
                original: original.clone(),
                edited,
                revision: e.doc.stamp().0,
            },
        };
        self.enqueue(job, cx);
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
        if self.preparing_upload || self.transfers.pending() >= CAPACITY {
            self.status = "队列已满或上传快照仍在准备，请稍后重试".into();
            return;
        }
        let Some(picker) = self.picker.take() else {
            return;
        };
        self.preparing_upload = true;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let ticket = self.ticket("选择文件并准备本地上传快照…");
        cx.spawn(async move |this, cx| {
            let selected = match paths.await {
                Ok(Ok(Some(mut files))) => files.pop(),
                _ => None,
            };
            let selected = cx
                .background_executor()
                .spawn(async move { selected.map(Upload::new).transpose() })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.preparing_upload = false;
                if ticket.upgrade().is_none() {
                    cx.notify();
                    return;
                }
                s.operation = None;
                s.status.clear();
                match selected {
                    Ok(Some(source)) => {
                        if let Some(name) = source.source.file_name().and_then(|v| v.to_str()) {
                            let file = RemoteFile {
                                host,
                                path: format!("{dir}/{name}"),
                            };
                            let value = format!(
                                "{}  ←  {}  ({} B)",
                                file.label(),
                                source.source.display(),
                                source.snapshot.size()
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
                    Ok(None) => s.picker = Some(picker),
                    Err(err) => {
                        s.picker = Some(picker);
                        s.status = err;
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
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(local))) = chosen.await {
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
            self.status = "远程编辑上限为 1 MiB，可按 Enter 下载".into();
            return;
        }
        let ticket = self.ticket("正在读取远程文本…");
        cx.spawn(async move |this, cx| {
            let target = file.clone();
            let result = cx
                .background_executor()
                .spawn(async move { browser::read_text(&target.host, &target.path) })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
                if let Some(index) = s.tabs.iter().position(|t| t.remote_file() == Some(&file)) {
                    s.select(index);
                    cx.notify();
                    return;
                }
                match result.and_then(|t| Tab::from_remote(file, t)) {
                    Ok(tab) => {
                        s.tabs.push(tab);
                        s.select(s.tabs.len() - 1);
                    }
                    Err(err) => s.status = err,
                }
                cx.notify();
            });
        })
        .detach();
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
}
