//! Read-only, explicit log views. One bounded read at a time, owned by
//! the current tab. Even a cross-page search yields the SFTP queue on
//! each window. A timer exists only while tailing the focused document.
use super::*;
use crate::files::Request;
use forge_editor::pages::{CHUNK, LogQuery, log_range, page_index};
use forge_remote::browser::{ProjectRoot, ReadSession};
use std::{
    io::{Read as _, Seek, SeekFrom},
    sync::{Arc, Weak},
    time::Duration,
};

const STALE: &str = "项目或会话已变化，已停止读取日志";
const PAUSED_TAIL: &str = "追踪已暂停 · 按 F4 恢复";
const ERRORS: &[&str] = &[
    "error",
    "failed",
    "failure",
    "kernel panic",
    "oops:",
    "fatal:",
    "undefined reference",
    "make: ***",
];

#[derive(Default)]
pub(super) struct LogView {
    follow: Option<Arc<()>>,
    paused: bool,
    paused_notice: bool,
    last: Option<(String, bool)>,
}

impl LogView {
    pub fn following(&self) -> bool {
        self.follow.is_some()
    }

    pub fn paused(&self) -> bool {
        self.paused
    }
}

impl Origin {
    pub(crate) fn peer(&self) -> Option<(&RemoteFile, &std::rc::Weak<()>)> {
        match self {
            Self::Remote { file, owner, .. }
            | Self::Log {
                file,
                owner: Some(owner),
                ..
            } => Some((file, owner)),
            _ => None,
        }
    }
}

#[derive(Clone)]
enum Source {
    Local(PathBuf),
    Remote(RemoteFile, Option<Box<ProjectRoot>>),
}

struct Chunk {
    index: u64,
    len: u64,
    data: Vec<u8>,
}

impl Source {
    fn read(
        &self,
        session: Option<&mut ReadSession>,
        index: u64,
        passive: bool,
    ) -> Result<Chunk, String> {
        let (len, data) = match self {
            Self::Local(path) => {
                let load = || -> std::io::Result<_> {
                    let meta = path.symlink_metadata()?;
                    if !meta.file_type().is_file() {
                        return Err(std::io::Error::other("请选择本地普通文件"));
                    }
                    let mut file = std::fs::File::open(path)?;
                    let len = file.metadata()?.len();
                    let range = log_range(index, len);
                    file.seek(SeekFrom::Start(range.start))?;
                    let mut data = vec![0; (range.end - range.start) as usize];
                    file.read_exact(&mut data)?;
                    Ok((len, data))
                };
                load().map_err(|e| e.to_string())?
            }
            Self::Remote(file, root) => session.ok_or(STALE)?.log_window(
                &file.host,
                root.as_deref(),
                &file.path,
                passive,
                |len| log_range(index, len),
            )?,
        };
        Ok(Chunk {
            index: page_index(index, len),
            len,
            data,
        })
    }
}

#[derive(Clone)]
struct Scan {
    text: Option<(String, bool)>,
    backwards: bool,
    from: Option<usize>,
    last_page: u64,
}

impl Scan {
    fn next(&mut self, page: u64, len: u64) -> Option<u64> {
        self.from = None;
        if self.backwards {
            page.checked_sub(1)
        } else {
            let next = page + 1;
            (next <= self.last_page && next < len.div_ceil(CHUNK)).then_some(next)
        }
    }
}

impl Chunk {
    fn doc(&self, scan: Option<&Scan>) -> Result<Option<Document>, String> {
        let needle = [scan
            .and_then(|s| s.text.as_ref())
            .map_or("", |v| v.0.as_str())];
        Document::log_page(
            self.index,
            self.len,
            &self.data,
            scan.map(|s| LogQuery {
                terms: if s.text.is_some() { &needle } else { ERRORS },
                sensitive: s.text.as_ref().is_some_and(|t| t.1),
                backward: s.backwards,
                from: s.from,
            }),
        )
    }
}

struct Read {
    index: u64,
    scan: Option<Scan>,
    follow: bool,
}

impl Workspace {
    fn log_editor(&mut self) -> Option<&mut Editor> {
        match &mut self.tabs.get_mut(self.active)?.content {
            Content::Code(e) if e.doc.page().is_some() => Some(e),
            _ => None,
        }
    }

    pub(super) fn paged(&self) -> bool {
        matches!(self.tabs.get(self.active).map(|t|&t.content), Some(Content::Code(e)) if e.doc.page().is_some())
    }

    pub(super) fn stop_tail(&mut self) {
        if let Some(e) = self.log_editor() {
            if e.log.follow.take().is_some() {
                e.log.paused = true;
                e.log.paused_notice = true;
            } else if e.log.paused {
                e.log.paused_notice = true;
            }
        }
    }

    fn clear_tail(&mut self) {
        if let Some(e) = self.log_editor() {
            e.log.follow = None;
            e.log.paused = false;
            e.log.paused_notice = false;
        }
    }

    pub(crate) fn sync_log_pause_status(&mut self) {
        if !self.status.is_empty() {
            return;
        }
        let show = self.log_editor().is_some_and(|e| {
            !e.log.following() && e.log.paused() && std::mem::take(&mut e.log.paused_notice)
        });
        if show {
            self.status = PAUSED_TAIL.into();
        }
    }

    fn log_bound(
        &self,
        file: &RemoteFile,
        owner: Option<&std::rc::Weak<()>>,
        root: Option<&ProjectRoot>,
    ) -> bool {
        match owner {
            None => root.is_none(),
            Some(owner) => {
                self.remote_owner(&file.host)
                    .is_some_and(|current| current.ptr_eq(owner))
                    && self.project_for(file).as_ref() == root
            }
        }
    }

    pub(super) fn open_log(&mut self, file: RemoteFile, cx: &mut Context<Self>) {
        let root = self.project_for(&file).map(Box::new);
        let owner = self.remote_owner(&file.host);
        if let Some(i) = self.tabs.iter().position(|t| {
            let Content::Code(e) = &t.content else {
                return false;
            };
            let Origin::Log {
                file: f,
                root: r,
                owner: o,
            } = &e.origin
            else {
                return false;
            };
            f == &file
                && r == &root
                && match (o.as_ref(), owner.as_ref()) {
                    (Some(x), Some(y)) => x.ptr_eq(y),
                    (None, None) => true,
                    _ => false,
                }
        }) {
            self.select(i);
            self.sync_log_pause_status();
            return;
        }
        let source = Source::Remote(file.clone(), root.clone());
        self.file_request(
            Request::Read,
            "正在加载日志首块 · Esc 取消",
            move |session| {
                source
                    .read(Some(session), 0, false)?
                    .doc(None)?
                    .ok_or_else(|| STALE.to_owned())
            },
            move |s, result| {
                if !s.log_bound(&file, owner.as_ref(), root.as_deref()) {
                    s.status = STALE.into();
                    return;
                }
                match result {
                    Ok(doc) => {
                        let name =
                            format!("日志  {}", file.path.rsplit('/').next().unwrap_or_default());
                        s.tabs.push(Tab {
                            name,
                            content: Content::Code(Box::new(Editor {
                                log: LogView::default(),
                                colors: Default::default(),
                                doc,
                                folding: Default::default(),
                                read_id: Rc::new(()),
                                jump_mark: None,
                                origin: Origin::Log { file, owner, root },
                                top: 0,
                                left: 0,
                                wrap_start: 0,
                                wrap_column: 0,
                            })),
                        });
                        s.select(s.tabs.len() - 1);
                        let f8 = s.keys.hint("F8");
                        let err_hint = if f8 == "未设置" {
                            String::new()
                        } else {
                            format!(" · {f8} 错误")
                        };
                        s.status = format!("只读日志 · Ctrl+F 跨块查找 · F4 追踪{err_hint}");
                    }
                    Err(err) => s.status = err,
                }
            },
            cx,
        )
    }

    pub(super) fn log_key(&mut self, key: &str, backwards: bool, cx: &mut Context<Self>) {
        let Some(e) = self.log_editor() else { return };
        if key == "f4" {
            if e.log.follow.take().is_some() {
                e.log.paused = false;
                e.log.paused_notice = false;
                self.status = "已停止追踪日志".into();
            } else {
                self.read_log(
                    Read {
                        index: u64::MAX,
                        scan: None,
                        follow: true,
                    },
                    cx,
                );
            }
            return;
        }
        let text = if key == "f3" {
            let Some(last) = e.log.last.clone() else {
                self.editor_prompt(Some(false), cx);
                return;
            };
            Some(last)
        } else {
            None
        };
        self.scan_log(text, backwards, cx);
    }

    pub(super) fn search_log(
        &mut self,
        text: String,
        case: bool,
        backwards: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = self.log_editor() else { return };
        e.log.last = Some((text.clone(), case));
        self.scan_log(Some((text, case)), backwards, cx);
    }

    fn scan_log(&mut self, text: Option<(String, bool)>, backwards: bool, cx: &mut Context<Self>) {
        let Some(e) = self.log_editor() else { return };
        let Some((index, count)) = e.doc.page() else {
            return;
        };
        let scan = Scan {
            text,
            backwards,
            from: Some(e.doc.log_offset(backwards)),
            last_page: count - 1,
        };
        self.read_log(
            Read {
                index,
                scan: Some(scan),
                follow: false,
            },
            cx,
        )
    }

    pub(super) fn page_log(&mut self, index: u64, cx: &mut Context<Self>) {
        self.read_log(
            Read {
                index,
                scan: None,
                follow: false,
            },
            cx,
        )
    }

    fn log_source(&self) -> Option<Source> {
        let Content::Code(e) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        e.doc.page()?;
        match &e.origin {
            Origin::Local(path) => Some(Source::Local(path.clone())),
            Origin::Log { file, owner, root }
                if self.log_bound(file, owner.as_ref(), root.as_deref()) =>
            {
                Some(Source::Remote(file.clone(), root.clone()))
            }
            _ => None,
        }
    }

    fn read_log(&mut self, mut read: Read, cx: &mut Context<Self>) {
        self.clear_tail();
        let Some(source) = self.log_source() else {
            self.status = STALE.into();
            return;
        };
        let ticket = if read.follow {
            self.dismiss();
            let token = Arc::new(());
            let weak = Arc::downgrade(&token);
            let Some(e) = self.log_editor() else { return };
            e.log.follow = Some(token);
            self.status = "正在追踪日志 · F4 停止".into();
            weak
        } else {
            self.ticket("读取日志中 · Esc 取消")
        };
        let Some(e) = self.log_editor() else { return };
        let id = Rc::downgrade(&e.read_id);
        cx.spawn(async move |this, cx| {
            let mut previous = None;
            while ticket.upgrade().is_some() && id.upgrade().is_some() {
                let index = read.index;
                let follow = read.follow;
                let window = match source.clone() {
                    Source::Local(path) => {
                        cx.background_executor()
                            .spawn(async move { Source::Local(path).read(None, index, false) })
                            .await
                    }
                    src => {
                        let Ok(rx) = this.update(cx, |s, _| {
                            if s.log_source().is_none() {
                                return Err(STALE.to_owned());
                            }
                            s.jobs
                                .file_worker
                                .submit(Some(ticket.clone()), move |session| {
                                    src.read(Some(session), index, follow)
                                })
                        }) else {
                            return;
                        };
                        match rx {
                            Ok(rx) => rx.recv().await.unwrap_or(Err(STALE.into())),
                            Err(err) => Err(err),
                        }
                    }
                };
                if ticket.upgrade().is_none() || id.upgrade().is_none() {
                    return;
                }
                let scan = read.scan.clone();
                let result = match window {
                    Ok(chunk)
                        if previous.as_ref().is_some_and(|p: &Chunk| {
                            p.len == chunk.len && p.data == chunk.data
                        }) =>
                    {
                        Ok(None)
                    }
                    Ok(chunk) => {
                        let (chunk, doc) = cx
                            .background_executor()
                            .spawn(async move {
                                let doc = chunk.doc(scan.as_ref());
                                (chunk, doc)
                            })
                            .await;
                        match doc {
                            Ok(None) => {
                                if let Some(next) = read
                                    .scan
                                    .as_mut()
                                    .and_then(|q| q.next(chunk.index, chunk.len))
                                {
                                    read.index = next;
                                    continue;
                                }
                                Err("当前方向已查到日志边界，未找到匹配项".into())
                            }
                            Ok(Some(doc)) => {
                                if follow {
                                    previous = Some(chunk);
                                }
                                Ok(Some(doc))
                            }
                            Err(err) => Err(err),
                        }
                    }
                    Err(err) => Err(err),
                };
                let live = this.update(cx, |s, cx| s.finish_log(&ticket, &id, &read, result, cx));
                if !matches!(live, Ok(true)) {
                    return;
                }
                Timer::after(Duration::from_millis(1500)).await;
            }
        })
        .detach();
    }

    fn finish_log(
        &mut self,
        ticket: &Weak<()>,
        id: &std::rc::Weak<()>,
        read: &Read,
        result: Result<Option<Document>, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if ticket.upgrade().is_none() || id.upgrade().is_none() {
            return false;
        }
        if !read.follow {
            self.jobs.operation = None;
        }
        if self.log_source().is_none() {
            self.clear_tail();
            self.status = STALE.into();
            cx.notify();
            return false;
        }
        let grid = self.grid;
        let prefs = self.prefs;
        let Some(e) = self.log_editor() else {
            return false;
        };
        if !id.ptr_eq(&Rc::downgrade(&e.read_id)) {
            return false;
        }
        match result {
            Err(err) => {
                e.log.follow = None;
                e.log.paused = false;
                e.log.paused_notice = false;
                self.status = err;
                cx.notify();
                return false;
            }
            Ok(Some(mut doc)) => {
                if read.index == u64::MAX {
                    doc.set_cursor(usize::MAX, usize::MAX);
                }
                e.doc = doc;
                e.folding.clear();
                e.top = 0;
                e.left = 0;
                e.wrap_column = 0;
                e.wrap_start = 0;
                e.colors = Default::default();
                e.reveal(grid, &prefs);
                self.paint.bars.reset_grid(self.active);
                if !read.follow {
                    self.status = if read.scan.is_some() {
                        let f8 = self.keys.hint("F8");
                        let err_hint = if f8 == "未设置" {
                            String::new()
                        } else {
                            format!(" · {f8} 错误")
                        };
                        format!("F3 下一项 · Shift+F3 上一项{err_hint}")
                    } else {
                        String::new()
                    };
                }
                cx.notify();
            }
            Ok(None) => {}
        }
        read.follow
    }
}
