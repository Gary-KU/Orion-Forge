#![windows_subsystem = "windows"]
mod agent;
mod ambience;
mod appearance;
mod backdrop;
mod bindings;
mod board;
mod bridge;
mod commands;
mod completion;
mod config_file;
mod connect;
mod debug;
mod devices;
mod drafts;
mod files;
mod fonts;
mod ft_bootstrap;
mod ft_hosts;
mod git;
mod hosts;
mod hub;
mod icons;
mod input;
mod focus;
mod landscape;
mod language;
mod layout;
mod links;
mod log_view;
mod motion;
mod picker;
mod profile_tree;
mod project;
mod project_grants;
mod quick;
mod recent;
mod reload;
mod restore;
mod review;
mod serial_log;
mod serial_tools;
mod session_dialog;
mod smoke;
mod startup;
mod support;
mod syntax;
mod theme;
mod tiles;
#[cfg(windows)]
mod timing;
mod transfer;
mod updates;
mod view;
mod weather;
mod welcome;
#[cfg(windows)]
mod win_paint;
mod wrapped;
use forge_editor::Document;
use forge_remote::{self as remote, CommandSpec};
use forge_terminal::{Frame, Terminal};
use gpui::{prelude::*, *};
use std::{path::PathBuf, rc::Rc};
use transfer::{Origin, RemoteFile, Transfers, Upload};

#[derive(Clone)]
struct Connection {
    command: CommandSpec,
    destination: String,
    term: String,
}
struct Session {
    hex: serial_tools::History,
    recall: commands::Recall,
    timing: completion::Monitor,
    id: Rc<()>,
    log_pending: bool,
    log_path: Option<PathBuf>,
    diagnostic: Option<(usize, String)>,
    local_root: Option<PathBuf>,
    desk: Option<Box<bridge::Desk>>,
    reconnect: Option<Connection>,
    term: Terminal,
    frame: Rc<Frame>,
}
struct Editor {
    log: log_view::LogView,
    colors: syntax::Coloring,
    doc: Document,
    read_id: Rc<()>,
    origin: Origin,
    wrap_start: usize,
    wrap_column: usize,
    top: usize,
    left: usize,
}
enum Content {
    Shell(Box<Session>),
    Code(Box<Editor>),
    Graph(Rc<git::Repo>),
}
struct Tab {
    name: String,
    content: Content,
}
impl Tab {
    fn writing_log(&self) -> bool {
        matches!(&self.content, Content::Shell(sh) if sh.log_pending || sh.term.session_log().is_some_and(|log| log.writing()))
    }
    fn dirty(&self) -> bool {
        matches!(&self.content, Content::Code(e) if e.doc.dirty())
    }
}
enum Mode {
    Hub,
    Appearance,
    Keys,
    Switch(usize),
    Quick(quick::Files),
    SerialLog(Box<serial_log::Panel>),
    AgentSearch(Box<agent::Search>),
    Mkdir(Box<picker::Picker>),
    Restore(Box<layout::Layout>),
    Upload(RemoteFile, Upload, Box<picker::Picker>),
    DropUpload(Box<transfer::UploadOffer>),
    Publish(Box<review::Review>),
    Replace(Box<review::Review>),
    Intel(Box<language::RemoteRequest>),
    Index(Box<language::index::Request>),
    DevTools,
    GitLink(Box<git::LinkRequest>),
    AddSftp,
    DeleteProfile,
    FilterProfiles,
    Browse,
    ConfirmFollow,
    RemoteDirectory {
        host: String,
        reported: bool,
    },
    Connect(Box<session_dialog::Form>),
    Sftp,
    Hex {
        owner: std::rc::Weak<()>,
        generation: Option<u64>,
        error: Option<String>,
    },
    SerialTools(std::rc::Weak<()>),
    Search,
    GitFilter(bool),
    Paste(board::Paste),
    EnableFt(std::rc::Weak<()>),
    ConfirmFtProject(Box<bridge::FtProject>),
    ReloadLocal(Box<reload::Target>),
    Discard,
}
// A rendered button may outlive its prompt. Compare the identity of the
// concrete request, not its kind, label, address or a recycled widget ID.
#[derive(Clone)]
struct Approval(Rc<std::time::Instant>);
impl Approval {
    fn new() -> Self {
        Self(Rc::new(
            std::time::Instant::now() + std::time::Duration::from_secs(120),
        ))
    }
    fn fresh(&self) -> bool {
        std::time::Instant::now() < *self.0
    }
}
impl PartialEq for Approval {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
#[derive(Clone)]
pub(crate) struct JumpHint {
    pub message: String,
    pub symbol: Option<String>,
    pub show_compile_cmd: bool,
    pub show_dev_tools: bool,
    pub legacy_agent: bool,
    pub ctags_module: Option<String>,
}
struct Prompt {
    mode: Mode,
    value: String,
}
// The declaration order also drives keyboard-independent drawer transitions.
macro_rules! activity_catalog {
    ($first:ident => $data:expr, $($id:ident => $item:expr),+ $(,)?) => {
        #[derive(Clone, Copy, Default, PartialEq, Eq)]
        enum Section { #[default] $first, $($id),+ }
        impl Section {
            const ORDER: &'static [Self] = &[Self::$first, $(Self::$id),+];
            fn info(self) -> (&'static str, &'static str, &'static str) {
                match self { Self::$first => $data, $(Self::$id => $item),+ }
            }
            fn visible(self, remote:bool) -> bool { self != Self::Remote || remote }
        }
    };
}
activity_catalog! {
    Sessions => ("server","会话","会话管理"),
    Remote => ("cloud","远程文件","远程文件浏览器"),
    Project => ("folder","项目","项目资源管理器"),
    Tools => ("bolt","工具","开发与连接工具"),
    Git => ("git","源代码管理","源代码管理"),
}
struct Workspace {
    client_caption: bool,
    #[cfg(windows)]
    output_paint: win_paint::OutputPaint,
    git_drawer: Option<Rc<git::Repo>>,
    audio: ambience::Audio,
    support: support::Center,
    weather: weather::Weather,
    drafts: drafts::Drafts,
    board: board::Board,
    bars: view::Scrollbars,
    ft_hosts: ft_hosts::Hosts,
    motion: motion::Motion,
    tab_names: view::Captions,
    shapes: view::Shapes,
    grid_batches: view::Grids,
    theme: theme::Theme,
    saving_theme: bool,
    config_file: config_file::State,
    appearance: appearance::Settings,
    logging: serial_log::Config,
    keys: bindings::Bindings,
    prefs: appearance::Options,
    section: Section,
    sidebar_hidden: bool,
    rail: view::Rail,
    right_tools: bool,
    shortcut_rail: bool,
    shortcut_list: std::cell::RefCell<Option<Entity<commands::ShortcutList>>>,
    zen_restore: Option<(bool, bool, bool)>,
    broadcast_input: bool,
    term_search: view::TermSearch,
    file_worker: files::Worker,
    debugger: debug::Debugger,
    language_worker: language::Worker,
    navigation: language::Navigation,
    welcome: Option<welcome::Guide>,
    powershell: bool,
    restoring: bool,
    reveal_layout: bool,
    visible_editors: Option<[Option<usize>; 4]>,
    saving_layout: bool,
    syntax_jobs: usize,
    preparing_upload: bool,
    copying: bool,
    transfers: Transfers,
    picker: Option<picker::Picker>,
    operation: Option<std::sync::Arc<()>>,
    tool_change: bool,
    focus: FocusHandle,
    cwd: PathBuf,
    tabs: Vec<Tab>,
    active: usize,
    split: Option<tiles::Tree>,
    project: project::Project,
    hub: hub::Hub,
    recents: recent::Recents,
    saved: profile_tree::Tree,
    devices: devices::Library,
    device_deleting: bool,
    maximized: bool,
    divider_drag: Option<tiles::Drag>,
    prompt: Option<Prompt>,
    marked: String,
    status: String,
    grid: (u16, u16),
    ime: Bounds<Pixels>,
    origin: Point<Pixels>,
    link_hover: Option<links::Link>,
    terminal_drag: bool,
    edit_drag: Option<input::EditDrag>,
    minimap_drag: bool,
    minimap_hover: bool,
    minimap_hidden: bool,
    split_faces: [Option<appearance::Face>; 2],
    split_zoom_manual: [bool; 2],
    minimap_grab: Option<f32>,
    minimap_rect: Rc<std::cell::Cell<Option<[f32; 4]>>>,
    minimap_layout: Rc<std::cell::Cell<Option<view::minimap::Layout>>>,
    minimap_cache: Rc<view::minimap::MinimapCache>,
    crumb_menu: bool,
    copied_path: Option<String>,
    jump_hint: Option<JumpHint>,
    selection: Option<((usize, usize), (usize, usize))>,
}
#[derive(Clone)]
enum Action {
    Support,
    SerialLog,
    RememberBoard,
    RestoreBoard,
    Breakpoint,
    ClearBreakpoints,
    Debug,
    Step,
    EndDebug,
    RemoteParent,
    OpenRemote,
    SwitchPeer,
    PairPeer,
    RemoteSearch,
    Switch,
    RemoteIntel(bool),
    Follow,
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
    PreferredShell,
    Cmd,
    PowerShell,
    Ssh,
    ShellDialog,
    Sftp,
    Adb,
    Git,
    GitGraph,
    DevTools,
    GitHistory,
    Folder,
    Search,
    Hit(usize),
    Split,
    Serial,
    Telnet,
    Hex,
    Open,
    Save,
    ReviewRemote,
    SaveCopy,
    Find,
    Close,
    Select(usize),
    Host(String, String),
    Copy,
}
impl Workspace {
    pub(crate) fn apply_history(&self) {
        for t in &self.tabs {
            if let Content::Shell(s) = &t.content {
                s.term.set_history(self.prefs.history)
            }
        }
    }
    pub(crate) fn integration_status(&self) -> &'static str {
        if let Some(idx) = self.desk_index()
            && let Content::Shell(sh) = &self.tabs[idx].content
        {
            if sh.frame.exited {
                return "SSH 已结束";
            }
            if sh.term.working_directory().is_some() {
                return "已检测到目录报告 · ft 需确认项目";
            }
            return "SSH 未收到目录报告";
        }
        "请在 SSH 终端中启用"
    }
    fn reveal_unsaved(&mut self, index: usize, cx: &mut Context<Self>) {
        // Cancel any outstanding picker without undoing saved preferences.
        if self.appearance_open() {
            self.close_settings(cx);
        }
        self.welcome = None;
        self.select(index);
    }
    fn select(&mut self, index: usize) {
        if index != self.active {
            self.stop_tail();
            self.dismiss_autocomplete();
        }
        self.board.scroll = None;
        self.bars.hide();
        self.pick_tile(index);
        if index != self.active
            && let Some(Tab {
                content: Content::Shell(sh),
                ..
            }) = self.tabs.get(index)
        {
            // Never replay an OSC sent while this PTY was in the background.
            sh.term.take_open_target();
        }
        self.link_hover = None;
        self.terminal_drag = false;
        self.edit_drag = None;
        self.minimap_drag = false;
        self.minimap_hover = false;
        self.minimap_grab = None;
        self.crumb_menu = false;
        self.jump_hint = None;
        self.active = index;
        if !self.sidebar_hidden && self.active_git().is_some() {
            self.reveal_section(Section::Git);
        }
        self.reveal_layout = true;
        self.track_peer();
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
        self.focus_local(row.map(|r| project::LocalPosition::caret(r, 0)), None);
    }
    fn focus_local(&mut self, position: Option<project::LocalPosition>, link: Option<usize>) {
        if let Some(shell) = link {
            self.show_pair(shell);
        }
        self.reveal_layout = true;
        if let Some(position) = position
            && let Content::Code(e) = &mut self.tabs[self.active].content
            && !position.reveal(e, self.grid, &self.prefs)
        {
            self.status = "搜索结果与当前文档不符，请重新搜索".into();
        }
    }
    fn open_at(&mut self, path: PathBuf, row: Option<usize>, cx: &mut Context<Self>) {
        self.open_checked(
            path,
            row.map(|r| project::LocalPosition::caret(r, 0)),
            None,
            cx,
        );
    }
    fn open_checked(
        &mut self,
        path: PathBuf,
        position: Option<project::LocalPosition>,
        project: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.load_position(path, position, project, None, cx)
    }
    fn open_local_position(
        &mut self,
        path: PathBuf,
        line: Option<usize>,
        col: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Content::Shell(sh) = &self.tabs[self.active].content else {
            return;
        };
        let Some(root) = sh.local_root.clone() else {
            return;
        };
        self.load_position(
            path,
            line.map(|n| {
                project::LocalPosition::caret(
                    n.saturating_sub(1),
                    col.unwrap_or(1).saturating_sub(1),
                )
            }),
            None,
            Some(root),
            cx,
        )
    }
    fn load_position(
        &mut self,
        path: PathBuf,
        position: Option<project::LocalPosition>,
        project: Option<PathBuf>,
        linked: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let link = linked.is_some().then_some(self.active);
        let path = if path.is_absolute() {
            path
        } else {
            std::path::absolute(&path).unwrap_or(path)
        };
        let key = layout::local_key(&path);
        if linked.is_none()
            && let Some(i) = self
                .tabs
                .iter()
                .position(|t| t.local_key().as_ref() == Some(&key))
        {
            self.remember_location();
            self.select(i);
            self.focus_local(position, link);
            self.recents.file(&path);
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
                    if let Some(root) = linked {
                        links::load_local(&root, &p)
                    } else {
                        Document::open(&p)
                    }
                })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
                match loaded {
                    Ok(doc) => {
                        // Never derive home shortcuts from PTY-reported paths.
                        if link.is_none() {
                            s.recents.file(&path);
                        }
                        let i = s
                            .tabs
                            .iter()
                            .position(|t| t.local_key().as_ref() == Some(&key))
                            .unwrap_or_else(|| {
                                s.tabs.push(Tab::local_document(path, doc));
                                s.tabs.len() - 1
                            });
                        s.remember_location();
                        s.select(i);
                        s.focus_local(position, link);
                    }
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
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
            Mode::Hub => {
                self.prompt = Some(Prompt { mode, value });
                self.accept_hub(cx);
            }
            Mode::AgentSearch(panel) => self.search_remote(*panel, value, cx),
            Mode::Mkdir(picker) => self.create_directory(*picker, value, cx),
            Mode::Restore(snapshot) => self.restore_layout(*snapshot, cx),
            Mode::Keys | Mode::Appearance => self.close_settings(cx),
            Mode::Switch(index) => self.commit_switcher(&value, index, cx),
            Mode::Publish(review) => self.accept_review(*review, false, cx),
            Mode::Replace(review) => {
                if value == "SAVE" {
                    self.accept_review(*review, true, cx);
                } else {
                    self.status = "未输入 SAVE，未写入远端".into();
                }
            }
            Mode::Intel(request) => self.request_intel(*request, cx),
            Mode::Index(request) => self.run_index(*request, value, cx),
            Mode::GitLink(request) => self.confirm_git_link(*request, cx),
            Mode::DevTools => self.ask(Mode::DevTools),
            Mode::DropUpload(offer) => self.confirm_drop(offer, value, cx),
            Mode::Upload(file, source, picker) => {
                self.picker = Some(*picker);
                self.upload(file, source, cx);
            }
            Mode::AddSftp => self.store_sftp_profile(&value),
            Mode::DeleteProfile => self.profile_list(remote::profiles::remove(&value)),
            Mode::FilterProfiles => self.saved.set_filter(value),
            Mode::ConfirmFollow => self.enable_follow(),
            Mode::RemoteDirectory { host, .. } => self.select_directory(host, value, cx),
            Mode::Browse => self.browse(value, ".".into(), cx),
            Mode::Connect(form) => {
                let save_only = form.save_on_enter();
                self.submit_session(form, value, save_only, cx)
            }
            Mode::Hex {
                owner, generation, ..
            } => self.send_hex(owner, generation, value),
            Mode::SerialTools(_) => {}
            Mode::Search => self.search(value, cx),
            Mode::GitFilter(path) => self.git_filter(path, value, cx),
            Mode::Sftp => self.launch_session(
                format!("SFTP  {value}"),
                remote::sftp(&value),
                Some((value, bridge::Protocol::Sftp)),
                cx,
            ),
            Mode::EnableFt(id) => self.start_ft(id),
            Mode::ConfirmFtProject(request) => self.confirm_ft_project(*request, cx),
            Mode::ReloadLocal(target) => self.reload_local(*target, cx),
            Mode::Paste(paste) => self.confirm_paste(paste, &value),
            Mode::Quick(files) => self.open_quick(files, &value, cx),
            Mode::SerialLog(_) => {}
            Mode::Discard => self.remove(),
        }
    }
    fn remove(&mut self) {
        if !self.tabs.is_empty() {
            self.tab_names
                .groups
                .remember(self.active, self.split.as_ref());
            self.tab_names.groups.close(self.active);
            self.tabs.remove(self.active);
        }
        if self.split.is_some() {
            self.detach_pane(true);
        } else {
            self.select(self.active.min(self.tabs.len().saturating_sub(1)));
        }
    }
    pub(crate) fn zoom_pane(&mut self, index: usize, delta: i8, reset: bool) {
        let editor = matches!(
            self.tabs.get(index).map(|t| &t.content),
            Some(Content::Code(_))
        );
        let role = usize::from(editor);
        let base = if reset { None } else { self.split_faces[role] };
        let target = if editor {
            &mut self.prefs.ty.editor
        } else {
            &mut self.prefs.ty.terminal
        };
        if reset {
            target.reset_zoom(editor);
        } else {
            if let Some(fitted) = base {
                *target = fitted;
            }
            target.zoom(delta);
        }
        let size = target.size;
        if self.split.is_some() && !self.maximized {
            self.split_zoom_manual[role] = true;
            self.split_faces[role] = None;
        }
        self.reveal_layout = true;
        self.status = if reset {
            format!(
                "{}字号已还原 ({size})",
                if editor { "代码" } else { "终端" }
            )
        } else {
            format!("{}字号 {size}", if editor { "代码" } else { "终端" })
        };
    }

    pub(crate) fn toggle_minimap(&mut self, cx: &mut Context<Self>) {
        self.minimap_hidden = !self.minimap_hidden;
        if self.minimap_hidden {
            self.minimap_drag = false;
            self.minimap_hover = false;
            self.minimap_grab = None;
            self.minimap_rect.set(None);
            self.minimap_layout.set(None);
            self.minimap_cache.clear();
            self.status = "已隐藏代码缩略图 · 按 Ctrl+Shift+M 或点右侧按钮恢复".into();
        } else {
            self.status = "已显示代码缩略图".into();
        }
        cx.notify();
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
            Action::OpenRemote => self.remote_prompt(cx),
            Action::SwitchPeer => self.switch_peer(cx),
            Action::PairPeer => self.pair_peer(),
            Action::Follow => self.ask_follow(),
            Action::Switch => {
                if self.tabs.is_empty() {
                    self.status = "还没有打开的标签".into();
                } else {
                    self.ask(Mode::Switch(0));
                }
            }
            Action::RemoteIntel(definition) => self.ask_intel(definition, cx),
            Action::RemoteSearch => self.directory_search(),
            Action::RemoteParent => {
                if self.section == Section::Remote
                    && let Some(d) = self.desk()
                    && let Some(f) = &d.folder
                {
                    if f.path.starts_with('/') {
                        self.status =
                            "挂载项目请在远程侧栏打开文件，暂不支持在此目录批量传输".into();
                    } else {
                        self.browse(d.host.clone(), f.path.clone(), cx);
                    }
                } else if let Some(file) = self.tabs.get(self.active).and_then(Tab::remote_file) {
                    let dir = file.path.rsplit_once('/').map_or(".", |(d, _)| d);
                    if dir.starts_with('/') {
                        self.status =
                            "挂载项目请在远程侧栏打开文件，暂不支持在此目录批量传输".into();
                    } else {
                        self.browse(file.host.clone(), dir.to_owned(), cx);
                    }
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
                    self.welcome = Some(
                        welcome::Guide::new(self.powershell, true).with_right(self.right_tools),
                    );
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
                    let protocol = if s.desk.is_some() {
                        bridge::Protocol::Ssh
                    } else {
                        bridge::Protocol::Sftp
                    };
                    self.launch_session_with_term(
                        name.clone(),
                        Ok(spec.command),
                        Some((spec.destination, protocol)),
                        &spec.term,
                        cx,
                    );
                } else {
                    self.status = "仅已断开的 SSH 或 SFTP 标签可重新连接".into();
                }
            }
            Action::Favorites => self.profile_list(remote::profiles::load()),
            Action::AddSsh => self.new_ssh_favorite(None, cx),
            Action::AddSftp => self.begin_sftp_profile(None),
            Action::Browse => {
                // Keep the original destination (including aliases and custom ports).
                // Never derive a connection from the terminal title, prompt, or OSC.
                let host = self.tabs.get(self.active).and_then(|t| match &t.content {
                    Content::Shell(s) => s.reconnect.as_ref().map(|c| c.destination.clone()),
                    Content::Graph(_) => None,
                    Content::Code(_) => t.remote_file().map(|file| file.host.clone()),
                });
                self.prompt = Some(Prompt {
                    mode: Mode::Browse,
                    value: host.unwrap_or_default(),
                });
            }
            Action::Complete => self.language(None, cx),
            Action::Definition
                if self
                    .tabs
                    .get(self.active)
                    .and_then(Tab::remote_file)
                    .is_some() =>
            {
                self.ask_intel(true, cx);
            }
            Action::Definition => {
                self.language(Some(forge_tools::workspace::Feature::Definition), cx)
            }
            Action::References
                if self
                    .tabs
                    .get(self.active)
                    .and_then(Tab::remote_file)
                    .is_some() =>
            {
                self.ask_index(language::index::Op::References, cx)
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
                    self.status = "正在写入远端。请等待完成，或在传输队列取消等待项。".into();
                } else if self.tabs.get(self.active).is_some_and(Tab::writing_log) {
                    self.status = "请按 Ctrl+Alt+L 停止会话记录，并等待写入完成".into();
                } else if self.tabs.get(self.active).is_some_and(Tab::dirty) {
                    self.ask(Mode::Discard)
                } else {
                    self.remove()
                }
            }
            Action::PreferredShell => {
                if let Some((name, cmd)) = startup::extra_shell(self.prefs.shell) {
                    self.launch_local(name, cmd, cx)
                } else {
                    self.status = "未检测到所选 Shell，请在设置中更换".into()
                }
            }
            Action::Cmd | Action::PowerShell => {
                let (name, spec) = startup::shell(matches!(action, Action::PowerShell));
                self.launch_local(name, spec, cx);
            }
            Action::Ssh => self.new_session(session_dialog::Kind::Ssh, cx),
            Action::ShellDialog => self.new_session(session_dialog::Kind::Shell, cx),
            Action::Sftp => self.ask(Mode::Sftp),
            Action::Host(label, host) => self.launch_session(
                label,
                remote::ssh(&host),
                Some((host, bridge::Protocol::Ssh)),
                cx,
            ),
            Action::GitGraph => self.open_current_git(cx),
            Action::DevTools => self.open_dev_tools(cx),
            Action::GitHistory => self.open_git(true, cx),
            Action::Git => self.launch("Git status".into(), Ok(remote::git_status()), cx),
            Action::Adb => self.launch("ADB".into(), Ok(remote::adb_shell()), cx),
            Action::Split => {
                if self.split.is_some() {
                    self.single();
                } else {
                    if self.tabs.len() == 1 {
                        self.act(self.new_terminal(), cx);
                    }
                    self.split_here(false);
                }
            }
            Action::Telnet => self.new_session(session_dialog::Kind::Telnet, cx),
            Action::Hex => self.open_hex(),
            Action::Support => {
                self.open_appearance(cx);
                if self.appearance_open() {
                    self.appearance.page = 6;
                }
            }
            Action::SerialLog => self.open_serial_log(),
            Action::RememberBoard => self.board_snapshot(true, cx),
            Action::RestoreBoard => self.board_snapshot(false, cx),
            Action::Serial => self.new_session(session_dialog::Kind::Serial, cx),
            Action::Search => self.ask(Mode::Search),
            Action::Hit(i) => {
                if let Some(hit) = self.project.hits.get(i) {
                    self.open_checked(
                        hit.path.clone(),
                        Some(hit.position.clone()),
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
            Action::Save => self.save(cx),
            Action::ReviewRemote => self.start_review(review::Intent::Inspect, cx),
            Action::SaveCopy => self.save_copy(cx),
            Action::Find => {
                if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                ) {
                    self.editor_prompt(Some(false), cx);
                }
            }
            Action::Copy => self.copy(cx),
        }
        cx.notify();
    }
}
impl Workspace {
    // Native close events and Linux client-side controls must run identical guards.
    fn allow_window_close(&mut self, smoke: bool, cx: &mut Context<Self>) -> bool {
        let s = self;
        if s.session_saving() || s.device_deleting {
            s.status = "正在更新会话配置，请稍候".into();
            cx.notify();
            false
        } else if s.appearance.saving || s.saving_theme {
            s.status = "正在保存外观设置，请稍候".into();
            cx.notify();
            false
        } else if s.tool_change {
            s.status = "请等待托管工具操作结束".into();
            cx.notify();
            false
        } else if s.saving_layout {
            s.status = "请等待布局保存完成".into();
            cx.notify();
            false
        } else if s.support.downloading() {
            s.status = "更新包正在写入，请稍候".into();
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
        } else if let Some(i) = s.tabs.iter().position(Tab::writing_log) {
            s.reveal_unsaved(i, cx);
            s.status = "会话日志正在写入 · Ctrl+Alt+L 停止记录并等待写入完成".into();
            cx.notify();
            false
        } else if s.transfers.pending() > 0 {
            s.status = "尚有传输未完成，可在传输队列中取消等待项。".into();
            cx.notify();
            false
        } else if let Some(i) = s.tabs.iter().position(Tab::dirty) {
            s.reveal_unsaved(i, cx);
            s.status = format!(
                "还有未保存的修改。{} 保存，或 {} 后确认放弃。",
                s.keys.hint("Ctrl+S"),
                s.keys.hint("Ctrl+Shift+W")
            );
            cx.notify();
            false
        } else {
            if !smoke && !s.close_drafts(cx) {
                return false;
            }
            if !smoke
                && s.prefs.restore
                && !s.appearance_open()
                && !s.restoring
                && let Err(err) = s.save_resume()
            {
                s.status = format!("自动保存布局失败，原布局已保留。{err}");
                eprintln!("{}", s.status);
            }
            if !smoke && let Err(err) = s.recents.save() {
                eprintln!("未能保存最近记录 · {err}");
            }
            s.audio.shutdown();
            true
        }
    }
}
fn main() {
    let started = std::time::Instant::now();
    remote::bootstrap::register(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/forge-remote-agent"
    )));
    let arg = std::env::args_os().nth(1);
    if matches!(
        arg.as_ref().and_then(|arg| arg.to_str()),
        Some(
            "--smoke-bridge"
                | "--smoke-appearance"
                | "--smoke-editor"
                | "--smoke-motion"
                | "--smoke-config"
                | "--smoke-grid"
        )
    ) && std::env::var_os("FORGETERM_BRIDGE_PROBE").is_none()
    {
        // Isolate simulated grants and automatically saved UI smoke preferences.
        let sandbox = tempfile::Builder::new()
            .prefix("bridge-probe-")
            .tempdir()
            .unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(std::env::args_os().skip(1))
            .env("FORGETERM_BRIDGE_PROBE", "1")
            .env_remove("FORGETERM_CONFIG_FILE")
            .env(
                "FORGETERM_CONFIG_DIR",
                sandbox.path().join("bridge-probe-profile"),
            )
            .status()
            .unwrap();
        drop(sandbox);
        std::process::exit(status.code().unwrap_or(1));
    }
    let serial = arg.as_deref() == Some(std::ffi::OsStr::new("--measure-serial"));
    let measure = serial || arg.as_deref() == Some(std::ffi::OsStr::new("--measure"));
    let smoke = measure
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-config"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-navigation"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-lsp"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-backdrop"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-appearance"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-motion"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-grid"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-settings"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-editor"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-hosts"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-intel"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-bridge"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-sftp"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-agent"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-dap"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-clang"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-workspace"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-css"))
        || arg.as_deref() == Some(std::ffi::OsStr::new("--smoke-test"));
    let right_tools = welcome::right_default();
    let launch = welcome::Launch::from_args(arg.as_deref(), layout::preferred_powershell);
    // Show onboarding only before the first explicit startup choice.
    let workbench = arg.is_none() && !launch.show;
    let theme = theme::Theme::read();
    let powershell = launch.powershell;
    let startup =
        (!launch.show && !workbench).then(|| startup::Startup::begin(started, !serial, powershell));
    Application::new()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            #[cfg(target_os = "linux")]
            fonts::init_linux(cx);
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
                    #[cfg(target_os = "linux")]
                    window_decorations: Some(WindowDecorations::Client),
                    #[cfg(windows)]
                    show: !smoke || measure || std::env::args_os().any(|a| a == "--inspect"),
                    focus: !smoke || measure,
                    // The single tab row doubles as the caption and hosts the drag
                    // region and the native min / max / close hit areas.
                    titlebar: Some(TitlebarOptions {
                        title: Some(concat!("ForgeTerm ", env!("CARGO_PKG_VERSION")).into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    #[cfg(target_os = "linux")]
                    let client_caption = view::caption::configure(window, cx.compositor_name());
                    #[cfg(not(target_os = "linux"))]
                    let client_caption = true;
                    let first = startup.map(|startup| startup.finish(app_us));
                    let mut metrics = None;
                    let view = cx.new(|cx| {
                        cx.on_release(|s: &mut Workspace, cx| s.weather.release(cx))
                            .detach();
                        let focus = cx.focus_handle();
                        window.focus(&focus);
                        let opts = if smoke {
                            Ok(appearance::Options::default())
                        } else {
                            appearance::Options::read()
                        };
                        let keymap = if smoke {
                            Ok(bindings::Bindings::default())
                        } else {
                            bindings::Bindings::read()
                        };
                        let logging = serial_log::Config::read(smoke);
                        let recents = if smoke {
                            Ok(recent::Recents::default())
                        } else {
                            recent::Recents::load()
                        };
                        let settings_warning = opts
                            .as_ref()
                            .err()
                            .or(keymap.as_ref().err())
                            .or(logging.as_ref().err())
                            .or(recents.as_ref().err())
                            .cloned();
                        let mut s = Workspace {
                            client_caption,
                            #[cfg(windows)]
                            output_paint: win_paint::OutputPaint::new(window),
                            audio: Default::default(),
                            support: Default::default(),
                            weather: Default::default(),
                            drafts: Default::default(),
                            board: Default::default(),
                            bars: Default::default(),
                            ft_hosts: ft_hosts::Hosts::load().unwrap_or_default(),
                            motion: Default::default(),
                            tab_names: Default::default(),
                            shapes: Default::default(),
                            grid_batches: Default::default(),
                            file_worker: Default::default(),
                            debugger: Default::default(),
                            language_worker: Default::default(),
                            navigation: Default::default(),
                            theme,
                            saving_theme: false,
                            config_file: Default::default(),
                            appearance: appearance::Settings::with_options(
                                opts.as_ref().copied().unwrap_or_default(),
                            ),
                            logging: logging.unwrap_or_default(),
                            keys: keymap.unwrap_or_default(),
                            prefs: opts.unwrap_or_default(),
                            section: Section::default(),
                            sidebar_hidden: false,
                            rail: view::Rail::default(),
                            right_tools,
                            shortcut_rail: !right_tools,
                            shortcut_list: Default::default(),
                            zen_restore: None,
                            broadcast_input: false,
                            term_search: view::TermSearch::default(),
                            welcome: (launch.show && !workbench).then(|| {
                                welcome::Guide::new(powershell, false).with_right(right_tools)
                            }),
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
                            tool_change: false,
                            focus,
                            cwd: first
                                .as_ref()
                                .map(|f| f.cwd.clone())
                                .unwrap_or_else(|| std::env::current_dir().unwrap_or_default()),
                            tabs: vec![],
                            active: 0,
                            split: None,
                            project: project::Project::default(),
                            hub: Default::default(),
                            recents: recents.unwrap_or_default(),
                            saved: Default::default(),
                            devices: devices::Library::load(),
                            device_deleting: false,
                            maximized: false,
                            divider_drag: None,
                            prompt: None,
                            marked: String::new(),
                            status: String::new(),
                            grid: startup::GRID,
                            ime: Bounds::default(),
                            origin: Point::default(),
                            link_hover: None,
                            git_drawer: None,
                            terminal_drag: false,
                            edit_drag: None,
                            minimap_drag: false,
                            minimap_hover: false,
                            minimap_hidden: false,
                            split_faces: [None, None],
                            split_zoom_manual: [false, false],
                            minimap_grab: None,
                            minimap_rect: Rc::new(std::cell::Cell::new(None)),
                            minimap_layout: Rc::new(std::cell::Cell::new(None)),
                            minimap_cache: Rc::new(view::minimap::MinimapCache::default()),
                            crumb_menu: false,
                            copied_path: None,
                            jump_hint: None,
                            selection: None,
                        };
                        if let Some(mut first) = first {
                            s.attach(first.name.into(), first.terminal, cx);
                            s.mark_local(0);
                            first.metrics.attached_us = started.elapsed().as_micros();
                            metrics = Some(first.metrics);
                        }
                        if !smoke {
                            s.start_config_file(cx);
                            match ambience::Preferences::read() {
                                Ok(prefs) => s.audio.start(window, prefs, cx),
                                Err(e) => {
                                    s.audio.start(window, Default::default(), cx);
                                    s.status = e;
                                }
                            }
                            cx.observe_window_activation(window, |s, w, _| {
                                if !w.is_window_active() {
                                    s.bars.hide();
                                    s.dismiss_autocomplete();
                                }
                            })
                            .detach();
                            Workspace::observe_local_changes(window, cx);
                            s.start_drafts(cx);
                            s.start_updates(cx);
                            s.restore_background(cx);
                            s.load_hosts(cx);
                            s.load_profiles(cx);
                            if workbench && s.prefs.restore {
                                s.auto_restore(cx);
                            }
                            if let Some(warning) = settings_warning {
                                s.status = warning;
                            }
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
                        weak.update(cx, |s, cx| s.allow_window_close(smoke, cx))
                            .unwrap_or(true)
                    });
                    view
                },
            )
            .expect("无法创建 GPUI 窗口");
            if !smoke || measure {
                cx.activate(true);
            }
        });
}
