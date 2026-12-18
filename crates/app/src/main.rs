#![windows_subsystem = "windows"]
mod agent;
mod connect;
mod debug;
mod files;
mod input;
mod language;
mod layout;
mod picker;
mod project;
mod restore;
mod smoke;
mod startup;
mod syntax;
mod transfer;
mod view;
mod welcome;
use forge_editor::Document;
use forge_remote::{self as remote, CommandSpec};
use forge_terminal::{Frame, Terminal};
use gpui::{prelude::*, *};
use std::{path::PathBuf, rc::Rc};
use transfer::{Origin, RemoteFile, Transfers, Upload};

struct Session {
    reconnect: Option<CommandSpec>,
    term: Terminal,
    frame: Rc<Frame>,
}
struct Editor {
    colors: syntax::Coloring,
    doc: Document,
    read_id: Rc<()>,
    origin: Origin,
    top: usize,
    left: usize,
}
enum Content {
    Shell(Session),
    Code(Box<Editor>),
}
struct Tab {
    name: String,
    content: Content,
}
impl Tab {
    fn dirty(&self) -> bool {
        matches!(&self.content, Content::Code(e) if e.doc.dirty())
    }
}
enum Mode {
    AgentSearch(Box<picker::Picker>),
    Mkdir(Box<picker::Picker>),
    Restore(Box<layout::Layout>),
    Upload(RemoteFile, Upload, Box<picker::Picker>),
    Publish,
    AddSsh,
    AddSftp,
    DeleteProfile,
    Browse,
    Ssh,
    Sftp,
    Find,
    Serial,
    Telnet,
    Hex,
    Search,
    Paste,
    Discard,
}
struct Prompt {
    mode: Mode,
    value: String,
}
struct Workspace {
    file_worker: files::Worker,
    debugger: debug::Debugger,
    language_worker: language::Worker,
    navigation: language::Navigation,
    welcome: Option<welcome::Guide>,
    powershell: bool,
    restoring: bool,
    reveal_layout: bool,
    visible_editors: Option<(usize, Option<usize>)>,
    saving_layout: bool,
    syntax_jobs: usize,
    preparing_upload: bool,
    copying: bool,
    transfers: Transfers,
    picker: Option<picker::Picker>,
    operation: Option<std::sync::Arc<()>>,
    focus: FocusHandle,
    cwd: PathBuf,
    tabs: Vec<Tab>,
    active: usize,
    split: Option<usize>,
    project: project::Project,
    aliases: Vec<String>,
    prompt: Option<Prompt>,
    marked: String,
    status: String,
    grid: (u16, u16),
    ime: Bounds<Pixels>,
    origin: Point<Pixels>,
    selection: Option<((usize, usize), (usize, usize))>,
}
#[derive(Clone)]
enum Action {
    Breakpoint,
    ClearBreakpoints,
    Debug,
    Step,
    EndDebug,
    RemoteParent,
    Welcome,
    SaveLayout,
    RestoreLayout,
    Reconnect,
    Favorites,
    AddSsh,
    AddSftp,
    Browse,
    Complete,
    Definition,
    References,
    Back,
    Transfers,
    NewWindow,
    Cmd,
    PowerShell,
    Ssh,
    Sftp,
    Adb,
    Git,
    Folder,
    Search,
    Hit(usize),
    Split,
    Serial,
    Telnet,
    Hex,
    Open,
    Save,
    SaveCopy,
    Find,
    Close,
    Select(usize),
    Host(String),
    Copy,
}
impl Workspace {
    fn select(&mut self, index: usize) {
        if self.split == Some(index) {
            self.split = Some(self.active);
        }
        self.active = index;
        self.dismiss();
        self.selection = None;
        self.prompt = None;
        self.marked.clear();
        self.status.clear();
    }
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_at(path, None, cx);
    }
    fn goto(&mut self, row: Option<usize>) {
        if let Some(r) = row
            && let Content::Code(e) = &mut self.tabs[self.active].content
        {
            e.doc.set_cursor(r, 0);
            e.reveal(self.grid);
        }
    }
    fn open_at(&mut self, path: PathBuf, row: Option<usize>, cx: &mut Context<Self>) {
        self.open_checked(path, row, None, cx);
    }
    fn open_checked(
        &mut self,
        path: PathBuf,
        row: Option<usize>,
        project: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let path = if path.is_absolute() {
            path
        } else {
            std::path::absolute(&path).unwrap_or(path)
        };
        let key = layout::local_key(&path);
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.local_key().as_ref() == Some(&key))
        {
            self.select(i);
            self.goto(row);
            return;
        }
        let ticket = self.ticket("正在读取文件…");
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    if let Some(root) = &project {
                        forge_project::tree::check_file(root, &p)?;
                    }
                    Document::open(&p)
                })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
                match loaded {
                    Ok(doc) => {
                        let i = s
                            .tabs
                            .iter()
                            .position(|t| t.local_key().as_ref() == Some(&key))
                            .unwrap_or_else(|| {
                                s.tabs.push(Tab::local_document(path, doc));
                                s.tabs.len() - 1
                            });
                        s.select(i);
                        s.goto(row);
                    }
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn launch(&mut self, name: String, spec: Result<CommandSpec, String>, cx: &mut Context<Self>) {
        self.launch_session(name, spec, false, cx);
    }
    fn launch_session(
        &mut self,
        name: String,
        spec: Result<CommandSpec, String>,
        remember: bool,
        cx: &mut Context<Self>,
    ) {
        let reconnect = if remember {
            spec.as_ref().ok().cloned()
        } else {
            None
        };
        let result = spec.and_then(|cmd| {
            Terminal::spawn(&cmd.program, &cmd.args, &self.cwd, self.grid.0, self.grid.1)
        });
        let before = self.tabs.len();
        self.attach(name, result, cx);
        if let Some(Tab {
            content: Content::Shell(session),
            ..
        }) = self.tabs.get_mut(before)
        {
            session.reconnect = reconnect;
        }
    }
    fn attach(&mut self, name: String, result: Result<Terminal, String>, cx: &mut Context<Self>) {
        match result {
            Err(e) => self.status = e,
            Ok(term) => {
                let wakeups = term.wakeups();
                let frame = Rc::new(term.snapshot());
                self.tabs.push(Tab {
                    name,
                    content: Content::Shell(Session {
                        term,
                        frame,
                        reconnect: None,
                    }),
                });
                self.select(self.tabs.len() - 1);
                cx.spawn(async move |this, cx| {
                    while wakeups.recv().await.is_ok() {
                        // Drain coalesced PTY notifications; GPUI schedules the actual presentation.
                        while wakeups.try_recv().is_ok() {}
                        if this
                            .update(cx, |s, cx| {
                                for i in [Some(s.active), s.split].into_iter().flatten() {
                                    if let Some(Tab {
                                        content: Content::Shell(sess),
                                        ..
                                    }) = s.tabs.get_mut(i)
                                        && wakeups.same_channel(&sess.term.wakeups())
                                        && sess.term.is_dirty()
                                    {
                                        if sess.term.changed() {
                                            sess.term.update_frame(Rc::make_mut(&mut sess.frame));
                                        }
                                        if let Some(error) = sess.term.take_io_error() {
                                            s.status = error;
                                        }
                                        cx.notify();
                                        break;
                                    }
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
        }
    }
    fn ask(&mut self, mode: Mode) {
        self.prompt = Some(Prompt {
            mode,
            value: String::new(),
        });
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(Prompt { mode, value }) = self.prompt.take() else {
            return;
        };
        match mode {
            Mode::AgentSearch(panel) => self.search_remote(*panel, value, cx),
            Mode::Mkdir(picker) => self.create_directory(*picker, value, cx),
            Mode::Restore(snapshot) => self.restore_layout(*snapshot, cx),
            Mode::Publish => self.publish(cx),
            Mode::Upload(file, source, picker) => {
                self.picker = Some(*picker);
                self.upload(file, source, cx);
            }
            Mode::AddSsh => self.store_profile(&value, false),
            Mode::AddSftp => self.store_profile(&value, true),
            Mode::DeleteProfile => self.profile_list(remote::profiles::remove(&value)),
            Mode::Browse => self.browse(value, ".".into(), cx),
            Mode::Telnet => self.connect_telnet(value, cx),
            Mode::Hex => self.send_hex(&value),
            Mode::Search => self.search(value, cx),
            Mode::Serial => {
                let parsed = value
                    .trim()
                    .split_once(' ')
                    .and_then(|(port, n)| n.trim().parse::<u32>().ok().map(|baud| (port, baud)));
                if let Some((port, baud)) = parsed {
                    let result = Terminal::serial(port, baud, self.grid.0, self.grid.1);
                    self.attach(value, result, cx);
                } else {
                    self.status = "格式示例  COM3 115200".into();
                }
            }
            Mode::Ssh => {
                self.launch_session(format!("SSH  {value}"), remote::ssh(&value), true, cx)
            }
            Mode::Sftp => {
                self.launch_session(format!("SFTP  {value}"), remote::sftp(&value), true, cx)
            }
            Mode::Find => {
                if let Some(Tab {
                    content: Content::Code(ed),
                    ..
                }) = self.tabs.get_mut(self.active)
                {
                    if !ed.doc.find_next(&value) {
                        self.status = "未找到匹配项".into();
                    } else {
                        ed.reveal(self.grid);
                    }
                }
            }
            Mode::Paste => self.insert(&value),
            Mode::Discard => self.remove(),
        }
    }
    fn remove(&mut self) {
        if !self.tabs.is_empty() {
            self.tabs.remove(self.active);
        }
        self.split = None;
        self.select(self.active.min(self.tabs.len().saturating_sub(1)));
    }
    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if !matches!(action, Action::Welcome) {
            self.status.clear();
            self.prompt = None;
            self.dismiss();
        }
        match action {
            Action::Breakpoint => self.toggle_breakpoint(),
            Action::ClearBreakpoints => self.clear_breakpoints(),
            Action::Debug => self.debug_command(false, cx),
            Action::Step => self.debug_command(true, cx),
            Action::EndDebug => self.end_debug(),
            Action::RemoteParent => {
                if let Some(file) = self.tabs.get(self.active).and_then(Tab::remote_file) {
                    let dir = file.path.rsplit_once('/').map_or(".", |(d, _)| d);
                    self.browse(file.host.clone(), dir.to_owned(), cx);
                }
            }
            Action::Welcome => {
                if self.prompt.is_some()
                    || self.debugger.active()
                    || self.picker.is_some()
                    || self.operation.is_some()
                    || self.restoring
                    || self.saving_layout
                    || self.copying
                    || self.preparing_upload
                    || self.transfers.pending() > 0
                {
                    self.status = "请先完成当前操作，再打开欢迎页".into();
                } else {
                    self.marked.clear();
                    self.welcome = Some(welcome::Guide::new(self.powershell, true));
                }
            }
            Action::SaveLayout => self.save_layout(cx),
            Action::RestoreLayout => self.review_layout(cx),
            Action::Reconnect => {
                if let Some(Tab {
                    name,
                    content: Content::Shell(s),
                }) = self.tabs.get(self.active)
                    && s.frame.exited
                    && let Some(spec) = s.reconnect.clone()
                {
                    self.launch_session(name.clone(), Ok(spec), true, cx);
                } else {
                    self.status = "仅已断开的 SSH 或 SFTP 标签可重新连接".into();
                }
            }
            Action::Favorites => self.profile_list(remote::profiles::load()),
            Action::AddSsh => self.ask(Mode::AddSsh),
            Action::AddSftp => self.ask(Mode::AddSftp),
            Action::Browse => self.ask(Mode::Browse),
            Action::Complete => self.language(None, cx),
            Action::Definition => {
                self.language(Some(forge_tools::workspace::Feature::Definition), cx)
            }
            Action::References => {
                self.language(Some(forge_tools::workspace::Feature::References), cx)
            }
            Action::Back => self.navigate_back(),
            Action::Transfers => self.show_transfers(),
            Action::NewWindow => {
                let opened = std::env::current_exe().and_then(|exe| {
                    std::process::Command::new(exe)
                        .current_dir(&self.cwd)
                        .spawn()
                });
                match opened {
                    Err(err) => self.status = err.to_string(),
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                }
            }
            Action::Select(i) => {
                if i < self.tabs.len() {
                    self.select(i);
                }
            }
            Action::Close => {
                if self.is_publishing() {
                    self.status = "修订正在发布。请等待完成，或在传输队列取消等待项。".into();
                } else if self.tabs.get(self.active).is_some_and(Tab::dirty) {
                    self.ask(Mode::Discard)
                } else {
                    self.remove()
                }
            }
            Action::Cmd | Action::PowerShell => {
                let (name, spec) = startup::shell(matches!(action, Action::PowerShell));
                self.launch(name.into(), Ok(spec), cx);
            }
            Action::Ssh => self.ask(Mode::Ssh),
            Action::Sftp => self.ask(Mode::Sftp),
            Action::Host(host) => {
                self.launch_session(format!("SSH  {host}"), remote::ssh(&host), true, cx)
            }
            Action::Git => self.launch("Git status".into(), Ok(remote::git_status()), cx),
            Action::Adb => self.launch("ADB".into(), Ok(remote::adb_shell()), cx),
            Action::Split => {
                if self.split.is_some() {
                    self.split = None;
                } else if self.tabs.len() >= 2 {
                    self.split = Some((self.active + 1) % self.tabs.len());
                } else if self.tabs.len() == 1 {
                    self.act(self.new_terminal(), cx);
                    if self.tabs.len() == 2 {
                        self.split = Some(0);
                    }
                }
            }
            Action::Telnet => self.ask(Mode::Telnet),
            Action::Hex => self.ask(Mode::Hex),
            Action::Serial => self.ask(Mode::Serial),
            Action::Search => self.ask(Mode::Search),
            Action::Hit(i) => {
                if let Some(hit) = self.project.hits.get(i) {
                    self.open_checked(
                        hit.path.clone(),
                        Some(hit.row),
                        self.project.has_tree.then(|| self.cwd.clone()),
                        cx,
                    );
                }
            }
            Action::Folder | Action::Open => {
                let folder = matches!(action, Action::Folder);
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: !folder,
                    directories: folder,
                    multiple: false,
                    prompt: None,
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(mut paths))) = paths.await
                        && let Some(path) = paths.pop()
                    {
                        let _ = this.update(cx, |s, cx| {
                            if folder {
                                s.open_project(path, cx);
                            } else {
                                s.open(path, cx);
                            }
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            Action::Save => self.save(),
            Action::SaveCopy => self.save_copy(cx),
            Action::Find => {
                if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                ) {
                    self.ask(Mode::Find);
                }
            }
            Action::Copy => self.copy(cx),
        }
        cx.notify();
    }
}
fn main() {
    let started = std::time::Instant::now();
    let arg = std::env::args_os().nth(1);
    let serial = arg.as_deref() == Some(std::ffi::OsStr::new("--measure-serial"));
    let measure = serial || arg.as_deref() == Some(std::ffi::OsStr::new("--measure"));
    let smoke = measure
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-navigation"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-lsp"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-sftp"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-agent"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-dap"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-clang"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-workspace"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-css"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-test"));
    let launch = welcome::Launch::from_args(arg.as_deref(), layout::preferred_powershell);
    let powershell = launch.powershell;
    let startup = (!launch.show).then(|| startup::Startup::begin(started, !serial, powershell));
    Application::new().run(move |cx: &mut App| {
        let app_us = started.elapsed().as_micros();
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1190.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(660.), px(420.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(
                        concat!(
                            "ForgeTerm   /   ",
                            env!("CARGO_PKG_VERSION"),
                            "    ·    Native workspace"
                        )
                        .into(),
                    ),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let first = startup.map(|startup| startup.finish(app_us));
                let mut metrics = None;
                let view = cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus);
                    let mut s = Workspace {
                        file_worker: Default::default(),
                        debugger: Default::default(),
                        language_worker: Default::default(),
                        navigation: Default::default(),
                        welcome: launch.show.then(|| welcome::Guide::new(powershell, false)),
                        powershell,
                        syntax_jobs: 0,
                        restoring: false,
                        reveal_layout: false,
                        visible_editors: None,
                        saving_layout: false,
                        preparing_upload: false,
                        copying: false,
                        transfers: Transfers::default(),
                        picker: None,
                        operation: None,
                        focus,
                        cwd: first
                            .as_ref()
                            .map(|f| f.cwd.clone())
                            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default()),
                        tabs: vec![],
                        active: 0,
                        split: None,
                        project: project::Project::default(),
                        aliases: vec![],
                        prompt: None,
                        marked: String::new(),
                        status: String::new(),
                        grid: startup::GRID,
                        ime: Bounds::default(),
                        origin: Point::default(),
                        selection: None,
                    };
                    if let Some(mut first) = first {
                        s.attach(first.name.into(), first.terminal, cx);
                        first.metrics.attached_us = started.elapsed().as_micros();
                        metrics = Some(first.metrics);
                    }
                    if !smoke {
                        cx.spawn(async move |this, cx| {
                            let aliases = cx
                                .background_executor()
                                .spawn(async { remote::aliases() })
                                .await;
                            if !aliases.is_empty() {
                                let _ = this.update(cx, |s, cx| {
                                    s.aliases = aliases;
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    }
                    if !smoke
                        && !launch.show
                        && let Some(arg) = arg
                    {
                        let file = PathBuf::from(arg);
                        if file.is_file() {
                            s.open(file, cx);
                        }
                    }
                    s
                });
                if smoke {
                    smoke::run(
                        window.window_handle(),
                        view.clone(),
                        cx,
                        metrics.expect("smoke starts with a PTY"),
                        measure,
                    );
                }
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, |s, cx| {
                        if s.saving_layout {
                            s.status = "请等待布局保存完成".into();
                            cx.notify();
                            false
                        } else if s.preparing_upload {
                            s.status = "正在创建上传快照，请等待完成".into();
                            cx.notify();
                            false
                        } else if s.copying {
                            s.status = "正在另存本地副本，请等待完成".into();
                            cx.notify();
                            false
                        } else if s.transfers.pending() > 0 {
                            s.status = "尚有传输未完成，可在传输队列中取消等待项。".into();
                            cx.notify();
                            false
                        } else if let Some(i) = s.tabs.iter().position(Tab::dirty) {
                            s.welcome = None;
                            s.select(i);
                            s.status =
                                "还有未保存的修改。Ctrl+S 保存，或 Ctrl+W 后确认放弃。".into();
                            cx.notify();
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(true)
                });
                view
            },
        )
        .expect("无法创建 GPUI 窗口");
        cx.activate(true);
    });
}
