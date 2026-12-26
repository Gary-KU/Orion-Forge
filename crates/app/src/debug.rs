//! One saved source document, one authorized program, one owner of the
//! blocking adapter. The UI never waits for the debuggee or reads its paths.
use super::*;
use forge_tools::debug::{Launch, MAX_BREAKPOINTS, Outcome, Pause, Session as Dap};
use std::{
    rc::Weak,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
};

#[derive(Clone)]
struct Breakpoints {
    document: Weak<()>,
    revision: u64,
    source: PathBuf,
    // Sorted and unique. The running session never observes editor mutations.
    lines: Vec<u32>,
}
impl Breakpoints {
    fn at(tab: &Tab) -> Result<(Self, u32), String> {
        let Content::Code(editor) = &tab.content else {
            return Err("请先打开本地源码文件".into());
        };
        let Origin::Local(path) = &editor.origin else {
            return Err("远程快照不能作为本机调试目标".into());
        };
        if editor.doc.dirty() || editor.doc.page().is_some() {
            return Err("请保存完整源码，重新编译带调试符号的可执行文件".into());
        }
        let line = i32::try_from(editor.doc.cursor().0 + 1).map_err(|_| "行号超出范围")? as u32;
        Ok((
            Self {
                document: Rc::downgrade(&editor.read_id),
                revision: editor.doc.stamp().0,
                source: path.clone(),
                lines: Vec::new(),
            },
            line,
        ))
    }
    fn matches(&self, editor: &Editor) -> bool {
        self.document.ptr_eq(&Rc::downgrade(&editor.read_id))
            && self.revision == editor.doc.stamp().0
            && !editor.doc.dirty()
            && matches!(&editor.origin,Origin::Local(path) if path == &self.source)
    }
    fn current(&self, tabs: &[Tab], active: usize) -> bool {
        matches!(tabs.get(active),Some(Tab{content:Content::Code(ed),..}) if self.matches(ed))
    }
    fn line_list(&self) -> String {
        self.lines
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub struct Confirm {
    target: Breakpoints,
    launch: Launch,
}
impl Confirm {
    pub fn paths(&self) -> [String; 3] {
        [
            self.launch.adapter.display().to_string(),
            self.launch.program.display().to_string(),
            format!(
                "{}  ·  行 {}",
                self.target.source.display(),
                self.target.line_list()
            ),
        ]
    }
}
struct Active {
    cancel: Arc<AtomicBool>,
    commands: Option<SyncSender<bool>>,
    paused: Option<Pause>,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
#[derive(Default)]
pub struct Debugger {
    breakpoints: Option<Breakpoints>,
    run: Option<Active>,
}
impl Debugger {
    pub fn active(&self) -> bool {
        self.run.is_some()
    }
    pub fn paused(&self) -> Option<&Pause> {
        self.run.as_ref()?.paused.as_ref()
    }
    pub fn lines(&self, editor: &Editor) -> &[u32] {
        self.breakpoints
            .as_ref()
            .filter(|b| b.matches(editor))
            .map_or(&[], |b| &b.lines)
    }
    pub fn description(&self) -> Option<String> {
        let b = self.breakpoints.as_ref()?;
        let name = b.source.file_name()?.to_string_lossy();
        Some(format!(
            "断点 {}   {name}  ·  {}",
            b.lines.len(),
            b.line_list()
        ))
    }
    fn toggle(&mut self, tab: &Tab) -> String {
        if self.active() {
            return "请先停止当前调试".into();
        }
        let (new, line) = match Breakpoints::at(tab) {
            Ok(at) => at,
            Err(message) => return message,
        };
        let same = self
            .breakpoints
            .as_ref()
            .is_some_and(|b| matches!(&tab.content, Content::Code(ed) if b.matches(ed)));
        let replaced = !same && self.breakpoints.is_some();
        if !same {
            self.breakpoints = Some(new);
        }
        let points = &mut self.breakpoints.as_mut().expect("active document").lines;
        match points.binary_search(&line) {
            Ok(idx) => {
                points.remove(idx);
                let count = points.len();
                if count == 0 {
                    self.breakpoints = None;
                }
                format!("已清除第 {line} 行断点   剩余 {count} 个")
            }
            Err(_) if points.len() >= MAX_BREAKPOINTS => {
                format!("每份源码最多 {MAX_BREAKPOINTS} 个断点")
            }
            Err(idx) => {
                points.insert(idx, line);
                let action = if replaced {
                    "已替换旧断点组"
                } else {
                    "已设断点"
                };
                format!(
                    "{action}   第 {line} 行   共 {} 个   F5 选择待调试程序",
                    points.len()
                )
            }
        }
    }
    fn clear(&mut self) -> String {
        if self.active() {
            return "请先停止当前调试".into();
        }
        if self.breakpoints.take().is_some() {
            "已清除全部断点".into()
        } else {
            "当前没有断点".into()
        }
    }
}

fn drive(
    launch: Launch,
    cancel: Arc<AtomicBool>,
    commands: mpsc::Receiver<bool>,
    events: &async_channel::Sender<Result<Outcome, String>>,
) -> Result<(), String> {
    let (mut session, mut state) = Dap::start_cancellable(launch, cancel.clone())?;
    while let Outcome::Paused(pause) = state {
        if events.send_blocking(Ok(Outcome::Paused(pause))).is_err() {
            return session.stop();
        }
        let Ok(step) = commands.recv() else {
            return session.stop();
        };
        if cancel.load(Ordering::Acquire) {
            return session.stop();
        }
        state = session.resume(step)?;
    }
    Ok(())
}

impl Workspace {
    pub fn toggle_breakpoint(&mut self) {
        if let Some(tab) = self.tabs.get(self.active) {
            self.status = self.debugger.toggle(tab);
        }
    }

    pub fn clear_breakpoints(&mut self) {
        self.status = self.debugger.clear();
    }

    // The source and breakpoint set must still match what the user reviewed.
    fn valid_debug_target(&self, target: &Breakpoints) -> bool {
        target.current(&self.tabs, self.active)
            && self
                .debugger
                .breakpoints
                .as_ref()
                .is_some_and(|b| b.lines == target.lines && b.current(&self.tabs, self.active))
    }

    pub fn debug_command(&mut self, step: bool, cx: &mut Context<Self>) {
        if let Some(run) = &mut self.debugger.run {
            if run.paused.is_none() || run.commands.is_none() {
                self.status = "正在调试   Shift+F5 停止".into();
            } else if run
                .commands
                .as_ref()
                .is_some_and(|tx| tx.try_send(step).is_ok())
            {
                run.paused = None;
                self.status = if step {
                    "正在单步执行…"
                } else {
                    "继续运行…   Shift+F5 停止"
                }
                .into();
            }
            return;
        }
        if step {
            self.status = "命中断点后可用 F10 单步执行".into();
            return;
        }
        let Some(target) = self
            .debugger
            .breakpoints
            .clone()
            .filter(|b| b.current(&self.tabs, self.active))
        else {
            self.status = "请在已保存的源码行按 F9 设置断点".into();
            return;
        };
        let Some(adapter) = std::env::var_os("FORGETERM_LLDB_DAP")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        else {
            self.status = "请设置 FORGETERM_LLDB_DAP 为可信 lldb-dap 的绝对路径".into();
            return;
        };
        let ticket = self.ticket("选择与当前源码匹配、含调试符号的本地程序");
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let program = dialog
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut paths| paths.pop());
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                s.status.clear();
                if let Some(program) = program {
                    s.confirm_debug(target, adapter, program, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn confirm_debug(
        &mut self,
        target: Breakpoints,
        adapter: PathBuf,
        program: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let launch = Launch {
            adapter,
            program,
            source: target.source.clone(),
            lines: target.lines.clone(),
        };
        let ticket = self.ticket("正在检查调试器和程序…");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { launch.validate().map(|()| launch) })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                match result {
                    Ok(launch) if s.valid_debug_target(&target) => {
                        s.status = "请核对程序路径，默认取消".into();
                        s.picker = Some(picker::Picker::new(picker::Choices::Launch(Confirm {
                            target,
                            launch,
                        })));
                    }
                    Ok(_) => s.status = "源码或断点已经变化，请重新确认".into(),
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn confirm_debug_fixture(
        &mut self,
        adapter: PathBuf,
        program: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let target = self.debugger.breakpoints.clone().expect("F9 fixture");
        self.confirm_debug(target, adapter, program, cx);
    }
    pub fn start_debug(&mut self, request: Confirm, cx: &mut Context<Self>) {
        if self.debugger.active() || !self.valid_debug_target(&request.target) {
            self.status = "源码或断点已变化，或调试正在进行，请重新检查".into();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(1);
        let (send, events) = async_channel::bounded(1);
        let token = cancel.clone();
        let launch = request.launch;
        if let Err(e) = std::thread::Builder::new()
            .name("debug-adapter".into())
            .spawn(move || {
                let done = drive(launch, token, rx, &send).map(|()| Outcome::Exited);
                let _ = send.send_blocking(done);
            })
        {
            self.status = e.to_string();
            return;
        }
        self.debugger.run = Some(Active {
            cancel,
            commands: Some(tx),
            paused: None,
        });
        self.reveal_section(Section::Tools);
        self.status = "正在调试   Shift+F5 停止".into();
        cx.spawn(async move |this, cx| {
            loop {
                let event = events
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("调试进程意外结束".into()));
                let done = !matches!(event, Ok(Outcome::Paused(_)));
                if this
                    .update(cx, |s, cx| {
                        if done {
                            let stopping = s
                                .debugger
                                .run
                                .take()
                                .is_some_and(|run| run.commands.is_none());
                            s.status = match event {
                                Err(err) if !stopping => err,
                                _ if stopping => "已停止调试".into(),
                                _ => "调试程序已结束".into(),
                            };
                        } else if let Ok(Outcome::Paused(pause)) = event
                            && let Some(run) =
                                s.debugger.run.as_mut().filter(|run| run.commands.is_some())
                        {
                            // Never follow arbitrary source paths supplied by an adapter.
                            if pause.line > 0
                                && pause.source.as_ref().is_some_and(|p| {
                                    layout::local_key(p)
                                        == layout::local_key(&request.target.source)
                                })
                                && request.target.current(&s.tabs, s.active)
                                && let Content::Code(ed) = &mut s.tabs[s.active].content
                                && pause.line as usize <= ed.doc.line_count()
                            {
                                ed.doc.set_cursor(pause.line as usize - 1, 0);
                                ed.reveal(s.grid, &s.prefs);
                            }
                            s.status = format!(
                                "暂停   {}   行 {}    F10 单步    F5 继续    Shift+F5 停止",
                                pause.reason, pause.line
                            );
                            run.paused = Some(pause);
                        }
                        cx.notify();
                    })
                    .is_err()
                    || done
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn end_debug(&mut self) {
        if let Some(run) = &mut self.debugger.run {
            run.cancel.store(true, Ordering::Release);
            run.commands = None;
            self.status = "正在停止调试…".into();
        } else {
            self.status = "当前没有调试会话".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Breakpoints, Content, Debugger, Document, Editor, MAX_BREAKPOINTS, Tab};
    fn open() -> Tab {
        let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/debug.rs");
        Tab::local_document(source.clone(), Document::open(&source).unwrap())
    }
    fn editor(tab: &mut Tab) -> &mut Editor {
        let Content::Code(ed) = &mut tab.content else {
            unreachable!()
        };
        ed
    }
    #[test]
    fn breakpoint_rejects_modified_or_reopened_source() {
        let mut tabs = [open(), open()];
        let (b, line) = Breakpoints::at(&tabs[0]).unwrap();
        assert_eq!(line, 1);
        assert!(b.current(&tabs, 0));
        assert!(!b.current(&tabs, 1));
        if let Content::Code(e) = &mut tabs[0].content {
            e.doc.insert("// edit");
        }
        assert!(!b.current(&tabs, 0));
        assert!(Breakpoints::at(&tabs[0]).is_err());
    }

    #[test]
    fn toggles_are_sorted_scoped_to_one_document_and_clearable() {
        let mut d = Debugger::default();
        let (mut first, mut other) = (open(), open());
        for line in [41, 12, 21, 21] {
            editor(&mut first).doc.set_cursor(line - 1, 0);
            d.toggle(&first);
        }
        assert_eq!(d.lines(editor(&mut first)), &[12, 41]);
        assert!(d.lines(editor(&mut other)).is_empty());
        d.toggle(&other);
        assert_eq!(d.lines(editor(&mut other)), &[1]);
        assert!(d.lines(editor(&mut first)).is_empty());
        d.toggle(&other);
        assert!(d.breakpoints.is_none());
        d.toggle(&first);
        editor(&mut first).doc.insert("modified");
        assert!(d.lines(editor(&mut first)).is_empty());
        d.clear();
        assert!(d.breakpoints.is_none());
    }

    #[test]
    fn capacity_still_allows_removing_a_breakpoint() {
        let mut d = Debugger::default();
        let mut tab = open();
        for row in 0..=MAX_BREAKPOINTS {
            editor(&mut tab).doc.set_cursor(row, 0);
            d.toggle(&tab);
        }
        assert_eq!(d.lines(editor(&mut tab)).len(), MAX_BREAKPOINTS);
        editor(&mut tab).doc.set_cursor(0, 0);
        d.toggle(&tab);
        assert_eq!(d.lines(editor(&mut tab)).len(), MAX_BREAKPOINTS - 1);
    }
}
