#![windows_subsystem = "windows"]
// NOTE: `view` (`view.rs`) and `forge-ui` enforce
// `#![cfg_attr(not(test), deny(clippy::unwrap_used))]` with zero production
// `.unwrap()` calls. Crate-wide enforcement is deferred until legacy `.unwrap()`
// calls in non-view infrastructure modules (`ambience.rs`, `appearance/logs.rs`,
// `board/panes.rs`, `drafts/store.rs`, `hosts.rs`, `language.rs`, `restore.rs`,
// plus smoke helpers in `hub/menu.rs`, `transfer.rs`, `config_file/smoke.rs`,
// `language/index/run/{replay,smoke}.rs`, and `smoke/**`) are cleaned up or
// explicitly scoped.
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
mod diag;
mod drafts;
mod explorer_reveal;
mod files;
mod focus;
mod folding_ui;
mod fonts;
mod ft_bootstrap;
mod ft_hosts;
mod git;
mod hosts;
mod hub;
mod icons;
mod input;
mod jump_mark;
mod landscape;
mod language;
mod layout;
mod links;
mod log_view;
mod motion;
mod panel_keys;
mod picker;
mod platform_atlas;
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
    folding: folding_ui::EditorFold,
    read_id: Rc<()>,
    jump_mark: Option<jump_mark::Mark>,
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
    NewRemoteEntry {
        host: String,
        dir: String,
        is_dir: bool,
    },
    NewLocalEntry {
        dir: PathBuf,
        is_dir: bool,
    },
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
    SerialTools(Box<serial_tools::Tools>),
    SerialBaud {
        owner: std::rc::Weak<()>,
        port: String,
        current: u32,
    },
    Search,
    GitFilter(bool),
    Paste(board::Paste),
    EnableFt(std::rc::Weak<()>),
    ConfirmFtProject(Box<bridge::FtProject>),
    ReloadLocal(Box<reload::Target>),
    Discard(std::rc::Weak<()>),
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
    pub show_dev_tools: bool,
    pub code: forge_remote::index_error::ErrorCode,
    pub ctags_module: Option<String>,
    pub is_kernel: bool,
    pub aosp_root: Option<language::index::compdb::AospRoot>,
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
mod workspace_state;
use workspace_state::*;

struct Workspace {
    paint: PaintState,
    panels: Panels,
    jobs: Jobs,
    layout: LayoutState,
    interaction: Interaction,
    minimap: MinimapState,
    client_caption: bool,
    audio: ambience::Audio,
    support: support::Center,
    weather: weather::Weather,
    drafts: drafts::Drafts,
    board: board::Board,
    ft_hosts: ft_hosts::Hosts,
    theme: theme::Theme,
    config_file: config_file::State,
    appearance: appearance::Settings,
    logging: serial_log::Config,
    keys: bindings::Bindings,
    prefs: appearance::Options,
    debugger: debug::Debugger,
    diag: diag::State,
    navigation: language::Navigation,
    welcome: Option<welcome::Guide>,
    powershell: bool,
    picker: Option<picker::Picker>,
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
    prompt: Option<Prompt>,
    status: String,
    grid: (u16, u16),
    origin: Point<Pixels>,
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
    RemoteSearch,
    Switch,
    RemoteIntel(bool),
    Follow,
    Welcome,
    SaveLayout,
    RestoreLayout,
    NewSession,
    Reconnect,
    Disconnect,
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
mod workspace_actions;
mod workspace_files;

fn restored_window_bounds(smoke: bool, cx: &App) -> WindowBounds {
    let default = WindowBounds::Windowed(Bounds::centered(None, size(px(1190.), px(760.)), cx));
    if smoke {
        return default;
    }
    let Some(saved) = layout::read_window_bounds() else {
        return default;
    };
    let mut bounds = Bounds::new(
        point(px(saved.x as f32), px(saved.y as f32)),
        size(px(saved.width as f32), px(saved.height as f32)),
    );
    let displays = cx.displays();
    if !displays.is_empty() {
        let on_screen = displays.iter().any(|display| {
            let db = display.bounds();
            let overlap_x = (f32::from(bounds.right()).min(f32::from(db.right()))
                - f32::from(bounds.left()).max(f32::from(db.left())))
            .max(0.);
            let overlap_y = (f32::from(bounds.bottom()).min(f32::from(db.bottom()))
                - f32::from(bounds.top()).max(f32::from(db.top())))
            .max(0.);
            overlap_x >= 120. && overlap_y >= 60. && bounds.top() >= db.top() - px(16.)
        });
        if !on_screen {
            let Some(primary) = cx.primary_display().or_else(|| displays.into_iter().next()) else {
                return default;
            };
            let db = primary.bounds();
            let width =
                f32::from(bounds.size.width).clamp(660., f32::from(db.size.width).max(660.));
            let height =
                f32::from(bounds.size.height).clamp(420., f32::from(db.size.height).max(420.));
            let max_x = f32::from(db.origin.x) + (f32::from(db.size.width) - width).max(0.);
            let max_y = f32::from(db.origin.y) + (f32::from(db.size.height) - height).max(0.);
            let x = f32::from(bounds.origin.x).clamp(f32::from(db.origin.x), max_x);
            let y = f32::from(bounds.origin.y).clamp(f32::from(db.origin.y), max_y);
            bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
        }
    }
    if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

fn capture_window_bounds(window: &Window) -> Option<layout::SavedWindow> {
    let wb = window.window_bounds();
    let maximized = matches!(wb, WindowBounds::Maximized(_)) || window.is_maximized();
    let b = wb.get_bounds();
    let x = f32::from(b.origin.x).round();
    let y = f32::from(b.origin.y).round();
    let w = f32::from(b.size.width).round();
    let h = f32::from(b.size.height).round();
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w < 660. || h < 420.
    {
        return None;
    }
    Some(layout::SavedWindow {
        x: x as i32,
        y: y as i32,
        width: w as u32,
        height: h as u32,
        maximized,
    })
}

fn main() {
    let started = std::time::Instant::now();
    remote::bootstrap::register(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/forge-remote-agent"
    )));
    let cli_diag = std::env::args_os().skip(1).any(|a| a == "--diag");
    let arg = std::env::args_os().skip(1).find(|a| a != "--diag");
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
            .expect("create bridge probe sandbox");
        // This probe supplies its own remote command, so opt out of ft
        // startup only in the newly allocated disposable profile.
        if std::env::args().skip(1).eq(["--smoke-grid", "--ssh-vim"]) {
            let host = std::env::var("FORGETERM_VIM_HOST").expect("set FORGETERM_VIM_HOST");
            ft_hosts::Hosts::set(&sandbox.path().join("bridge-probe-profile"), &host, false)
                .expect("disable ft startup for ssh-vim probe");
        }
        let exe = std::env::current_exe().expect("resolve current executable");
        let status = std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env("FORGETERM_BRIDGE_PROBE", "1")
            .env_remove("FORGETERM_CONFIG_FILE")
            .env(
                "FORGETERM_CONFIG_DIR",
                sandbox.path().join("bridge-probe-profile"),
            )
            .status()
            .expect("run isolated bridge probe");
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
            let window_bounds = restored_window_bounds(smoke, cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(window_bounds),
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
                        let loaded_prefs = opts.as_ref().copied().unwrap_or_default();
                        let mut panels = Panels {
                            sidebar_hidden: loaded_prefs.hide_sidebar,
                            right_tools: loaded_prefs.right_panel == 2,
                            shortcut_rail: loaded_prefs.right_panel == 1,
                            ..Default::default()
                        };
                        panels.rail.preferred =
                            f32::from(loaded_prefs.sidebar_width.clamp(252, 532));
                        let minimap = MinimapState {
                            hidden: !loaded_prefs.minimap,
                            ..Default::default()
                        };
                        let mut s = Workspace {
                            paint: PaintState::new(window),
                            panels,
                            jobs: Default::default(),
                            layout: Default::default(),
                            interaction: Default::default(),
                            minimap,
                            client_caption,
                            audio: Default::default(),
                            support: Default::default(),
                            weather: Default::default(),
                            drafts: Default::default(),
                            board: Default::default(),
                            ft_hosts: ft_hosts::Hosts::load().unwrap_or_default(),
                            debugger: Default::default(),
                            diag: Default::default(),
                            navigation: Default::default(),
                            theme,
                            config_file: Default::default(),
                            appearance: appearance::Settings::with_options(loaded_prefs),
                            logging: logging.unwrap_or_default(),
                            keys: keymap.unwrap_or_default(),
                            prefs: loaded_prefs,
                            welcome: (launch.show && !workbench).then(|| {
                                welcome::Guide::new(powershell, false)
                                    .with_right(loaded_prefs.right_panel == 2)
                            }),
                            powershell,
                            picker: None,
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
                            prompt: None,
                            status: String::new(),
                            grid: startup::GRID,
                            origin: Point::default(),
                        };
                        if let Some(mut first) = first {
                            s.attach(first.name.into(), first.terminal, cx);
                            s.mark_local(0);
                            first.metrics.attached_us = started.elapsed().as_micros();
                            metrics = Some(first.metrics);
                        }
                        if !smoke {
                            s.start_config_file(cx);
                            s.init_diag(cli_diag, cx);
                            match ambience::Preferences::read() {
                                Ok(prefs) => {
                                    s.appearance.audio = prefs;
                                    s.audio.start(window, prefs, cx);
                                }
                                Err(e) => {
                                    s.appearance.audio = Default::default();
                                    s.audio.start(window, Default::default(), cx);
                                    s.status = e;
                                }
                            }
                            cx.observe_window_activation(window, |s, w, _| {
                                if !w.is_window_active() {
                                    s.paint.bars.hide();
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
                    window.on_window_should_close(cx, move |window, cx| {
                        let allow = weak
                            .update(cx, |s, cx| s.allow_window_close(smoke, cx))
                            .unwrap_or(true);
                        if allow {
                            let _ = weak.update(cx, |s, _| s.stop_diag_server());
                        }
                        if allow
                            && !smoke
                            && let Some(saved) = capture_window_bounds(window)
                            && let Err(err) = layout::save_window_bounds(saved)
                        {
                            eprintln!("未能保存窗口位置与尺寸 · {err}");
                        }
                        allow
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
