//! One selected local source line, one authorized program, one owner of the
//! blocking adapter. The UI never waits for the debuggee or reads its paths.
use super::*;
use forge_tools::debug::{Launch, Outcome, Pause, Session as Dap};
use std::{
    rc::Weak,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
};

#[derive(Clone)]
struct Breakpoint {
    document: Weak<()>,
    revision: u64,
    source: PathBuf,
    line: u32,
}
impl Breakpoint {
    fn at(tab: &Tab) -> Result<Self, String> {
        let Content::Code(editor) = &tab.content else {
            return Err("请先打开本地源码文件".into());
        };
        let Origin::Local(path) = &editor.origin else {
            return Err("远程快照不能作为本机调试目标".into());
        };
        if editor.doc.dirty() || editor.doc.page().is_some() {
            return Err("请保存完整源码，重新编译带调试符号的可执行文件".into());
        }
        Ok(Self {
            document: Rc::downgrade(&editor.read_id),
            revision: editor.doc.stamp().0,
            source: path.clone(),
            line: u32::try_from(editor.doc.cursor().0 + 1).map_err(|_| "行号超出范围")?,
        })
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
}

pub struct Confirm {
    target: Breakpoint,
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
                self.target.line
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
    breakpoint: Option<Breakpoint>,
    run: Option<Active>,
}
impl Debugger {
    pub fn active(&self) -> bool {
        self.run.is_some()
    }
    pub fn paused(&self) -> Option<&Pause> {
        self.run.as_ref()?.paused.as_ref()
    }
    pub fn line(&self, editor: &Editor) -> Option<u32> {
        self.breakpoint
            .as_ref()
            .filter(|b| b.matches(editor))
            .map(|b| b.line)
    }
    pub fn description(&self) -> Option<String> {
        let b = self.breakpoint.as_ref()?;
        b.document.upgrade()?;
        let name = b.source.file_name()?.to_string_lossy();
        Some(format!("断点   {name}  ·  {}", b.line))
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
        if self.debugger.active() {
            self.status = "请先停止当前调试".into();
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        match Breakpoint::at(tab) {
            Err(err) => self.status = err,
            Ok(at) => {
                if self
                    .debugger
                    .breakpoint
                    .as_ref()
                    .is_some_and(|b| b.current(&self.tabs, self.active) && at.line == b.line)
                {
                    self.debugger.breakpoint = None;
                    self.status = "已清除断点".into();
                } else {
                    self.status = format!("已设断点   行 {}    F5 选择待调试程序", at.line);
                    self.debugger.breakpoint = Some(at);
                }
            }
        }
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
            .breakpoint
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
                s.operation = None;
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
        target: Breakpoint,
        adapter: PathBuf,
        program: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let launch = Launch {
            adapter,
            program,
            source: target.source.clone(),
            line: target.line,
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
                s.operation = None;
                match result {
                    Ok(launch) if target.current(&s.tabs, s.active) => {
                        s.status = "请核对程序路径，默认取消".into();
                        s.picker = Some(picker::Picker::new(picker::Choices::Launch(Confirm {
                            target,
                            launch,
                        })));
                    }
                    Ok(_) => s.status = "源码已经变化，请重新选择断点".into(),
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
        let target = self.debugger.breakpoint.clone().expect("F9 fixture");
        self.confirm_debug(target, adapter, program, cx);
    }
    pub fn start_debug(&mut self, request: Confirm, cx: &mut Context<Self>) {
        if self.debugger.active() || !request.target.current(&self.tabs, self.active) {
            self.status = "源码已变化或调试正在进行，请重新检查".into();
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
        self.project.show_tree = false;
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
                                ed.reveal(s.grid);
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
    use super::{Breakpoint, Content, Document, Tab};
    #[test]
    fn breakpoint_rejects_modified_or_reopened_source() {
        let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/debug.rs");
        let open = || Tab::local_document(source.clone(), Document::open(&source).unwrap());
        let mut tabs = [open(), open()];
        let b = Breakpoint::at(&tabs[0]).unwrap();
        assert_eq!(b.line, 1);
        assert!(b.current(&tabs, 0));
        assert!(!b.current(&tabs, 1));
        if let Content::Code(e) = &mut tabs[0].content {
            e.doc.insert("// edit");
        }
        assert!(!b.current(&tabs, 0));
        assert!(Breakpoint::at(&tabs[0]).is_err());
    }
}
