//! Application-owned SSH entries and workbench menus. System SSH files are
//! discovery inputs only. A failed write never advances the visible model.
use super::*;
use crate::icons::icon;
use hosts::{HostBook, HostEntry};

pub(crate) mod field;
mod guide;
mod history;
mod query;
mod shortcuts;
pub(crate) use query::SearchAction;
mod menu;
mod panel;
mod rows;
pub(crate) use rows::{HostDrag, server_of};

#[derive(Default)]
pub(crate) struct Hub {
    filled: std::rc::Weak<()>,
    shortcuts: shortcuts::Panel,
    book: HostBook,
    aliases: Vec<String>,
    pub(crate) entries: Vec<HostEntry>,
    pub(crate) busy: bool,
    save_gen: u64,
    collapsed: bool,
    /// Server groups the user has opened in the host list (session only).
    pub(crate) expanded: std::collections::BTreeSet<String>,
    groups_initialized: bool,
    host_list: rows::HostList,
    drawer: field::Drawer,
    last_connection_click: Option<(std::time::Instant, Point<Pixels>)>,
    page: Page,
    error: String,
    caret: usize,
    selected: bool,
    menu_index: usize,
    menu_scroll: ScrollHandle,
    guide_scroll: ScrollHandle,
    directory_scroll: ScrollHandle,
    directory_id: Option<String>,
    entrance: Option<std::time::Instant>,
    pub(crate) progress: f32,
}

impl Hub {
    pub(crate) fn accepts_text_input(&self) -> bool {
        if self.busy {
            return false;
        }
        !matches!(
            self.page,
            Page::Hidden
                | Page::Guide
                | Page::Confirm(_)
                | Page::Menu {
                    kind: Menu::Surface(_)
                        | Menu::Minimap
                        | Menu::Host(_)
                        | Menu::Device(_, _)
                        | Menu::RemoteFolder { .. }
                        | Menu::RemoteFile { .. }
                        | Menu::LocalFolder { .. }
                        | Menu::LocalFile { .. }
                        | Menu::GitFile { .. }
                        | Menu::Tab(_)
                        | Menu::SerialBaud(_),
                    ..
                }
        )
    }
}

#[derive(Clone, Default)]
pub(crate) enum Page {
    #[default]
    Hosts,
    Hidden,
    Commands,
    History(history::Search),
    Guide,
    Edit {
        original: Option<HostEntry>,
        other: String,
        address: bool,
    },
    Goto,
    Query {
        replace: bool,
        address: bool,
        other: String,
        case: bool,
    },
    Confirm(HostEntry),
    Menu {
        kind: Menu,
        at: Point<Pixels>,
    },
}
#[derive(Clone)]
pub(crate) enum Menu {
    // Keep the original scalar hit inside a selection for symbol actions.
    // Copy, cut, paste and cancel must still see the entire selection.
    Surface(Option<(usize, usize)>),
    Minimap,
    Bar(usize),
    Host(HostEntry),
    Device(devices::Device, bool),
    RemoteFolder {
        host: String,
        path: String,
        name: String,
    },
    RemoteFile {
        host: String,
        path: String,
        parent: String,
        name: String,
    },
    LocalFolder {
        relative: PathBuf,
        name: String,
    },
    LocalFile {
        relative: PathBuf,
        parent: PathBuf,
        name: String,
    },
    GitFile {
        repo: Rc<git::Repo>,
        sha: Option<String>,
        path: String,
        name: String,
        deleted: bool,
    },
    Tab(usize),
    SerialBaud(usize),
}
#[derive(Clone)]
pub(crate) enum Op {
    Command(crate::bindings::CommandId),
    Action(Action),
    Symbol(language::index::Op),
    IndexSettings,
    EditDevice(devices::Device),
    ConfirmDeviceRemoval(devices::Device),
    RemoveDevice(devices::Device),
    RefreshDevices,
    Edit(Option<HostEntry>),
    Remove(HostEntry),
    Restore(String),
    Reset(String),
    Directory(bool),
    Reload,
    ReloadLocal,
    Submit,
    Cancel,
    Paste,
    Clear,
    Broadcast,
    FindOutput,
    Cut,
    SelectText,
    GotoLine,
    Field(bool),
    Search(SearchAction),
    Settings,
    Guide,
    Commands,
    RightTools,
    ShortcutRail,
    EnableFt,
    AutoFt,
    ForgetProjects(String),
    HostFt(HostEntry, bool),
    Split(bool),
    Divide(bool),
    Maximize,
    Detach,
    Preset(bool),
    Single,
    FocusPeer,
    SerialControls,
    SerialBaudMenu(usize),
    SerialBaud(u32),
    SerialBaudCustom,
    Region(crate::focus::Region),
    Cycle(bool),
    Files(String),
    Move(String, bool),
    SetRemoteRoot { host: String, path: String },
    NewRemoteEntry { dir: String, is_dir: bool },
    SetLocalRoot(PathBuf),
    NewLocalEntry { dir: PathBuf, is_dir: bool },
    CopyPath(String),
    CopyRelPath(String),
    CopyName(String),
    Git(Rc<git::Repo>, git::Op),
    OpenGitFile(Rc<git::Repo>, String),
    PlatformHints,
    NewSession,
    DisconnectTab(usize),
    ReconnectTab(usize),
    RevealTab(usize),
    CloseTab(usize),
}

impl Workspace {
    pub(crate) fn hub_route(&self) -> crate::focus::Route {
        use crate::focus::Route;
        match self.hub.page {
            Page::Query { .. } | Page::Goto => Route::EditorTool,
            Page::Menu { .. } => Route::Menu,
            _ => Route::Hub,
        }
    }

    pub(crate) fn hub_open(&self) -> bool {
        matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Hub))
    }
    pub(crate) fn load_hosts(&mut self, cx: &mut Context<Self>) {
        if self.hub.busy {
            return;
        }
        self.hub.busy = true;
        cx.spawn(async move |this, cx| {
            let (aliases, book) = cx
                .background_executor()
                .spawn(async { (remote::aliases(), HostBook::load()) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.hub.busy = false;
                match book {
                    Ok(book) => {
                        s.set_host_book(aliases, book);
                        s.hub.error.clear();
                    }
                    Err(e) => {
                        s.status = e.clone();
                        s.hub.error = e;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn set_host_book(&mut self, aliases: Vec<String>, book: HostBook) {
        self.hub.entries = book.entries(&aliases);
        self.hub.refresh_groups(self.recents.ssh_id());
        self.hub.book = book;
        self.hub.aliases = aliases;
    }
    pub(crate) fn show_hub(&mut self, page: Page, value: String, cx: &mut Context<Self>) {
        if self.hub.busy && self.hub_open() {
            return;
        }
        if self.picker.is_some() || (self.prompt.is_some() && !self.hub_open()) {
            return;
        }
        self.hub.save_gen = self.hub.save_gen.wrapping_add(1);
        self.hub.caret = value.len();
        self.hub.selected = false;
        self.hub.menu_index = 0;
        self.hub.directory_id = None;
        if matches!(page, Page::Guide) {
            self.hub.guide_scroll = ScrollHandle::default();
        }
        let switch_heading = self.hub_open()
            && matches!(
                self.hub.page,
                Page::Menu {
                    kind: Menu::Bar(_),
                    ..
                }
            )
            && matches!(
                page,
                Page::Menu {
                    kind: Menu::Bar(_),
                    ..
                }
            );
        if !switch_heading {
            self.hub.entrance =
                (!matches!(page, Page::Query { .. } | Page::Goto)).then(std::time::Instant::now);
        }
        self.hub.page = page;
        self.hub.error.clear();
        self.interaction.marked.clear();
        self.interaction.terminal_drag = false;
        self.interaction.edit_drag = None;
        self.stop_drag_autoscroll();
        if !matches!(self.hub.page, Page::Menu { .. }) {
            self.clear_terminal_selection();
        }
        self.prompt = Some(Prompt {
            mode: Mode::Hub,
            value,
        });
        cx.notify()
    }
    pub(crate) fn advance_hub(&mut self, window: &mut Window) {
        self.hub.progress = 1.;
        let Some(start) = self.hub.entrance else {
            return;
        };
        let t = crate::motion::entrance(start.elapsed().as_secs_f32(), self.prefs.rich_motion);
        if !self.hub_open() || self.prefs.reduce_motion || t >= 1. {
            self.hub.entrance = None;
            return;
        }
        self.hub.progress = 0.45 + 0.55 * t;
        window.request_animation_frame();
    }

    fn close_hub(&mut self) {
        self.hub.save_gen = self.hub.save_gen.wrapping_add(1);
        if self.hub_open() {
            self.prompt = None;
        }
        self.interaction.marked.clear();
        self.hub.page = Page::Hosts;
        self.hub.error.clear();
    }
    fn save_hosts(
        &mut self,
        book: HostBook,
        note: &'static str,
        close: bool,
        cx: &mut Context<Self>,
    ) {
        if self.hub.busy {
            return;
        }
        self.hub.busy = true;
        self.hub.error.clear();
        let save_gen = self.hub.save_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { book.save().map(|_| book) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.hub.busy = false;
                let current = s.hub.save_gen == save_gen;
                match result {
                    Ok(book) => {
                        s.hub.entries = book.entries(&s.hub.aliases);
                        s.hub.refresh_groups(s.recents.ssh_id());
                        s.hub.book = book;
                        if close && current {
                            s.close_hub();
                        }
                        s.status = note.into();
                    }
                    Err(err) => {
                        let msg = format!("{err}，请刷新主机列表");
                        if current {
                            s.host_error(msg);
                        } else {
                            s.status = msg;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn host_error(&mut self, e: String) {
        self.hub.error = e.clone();
        self.status = e;
    }
    pub(crate) fn move_host(&mut self, source: &str, target: &str, cx: &mut Context<Self>) {
        if self.hub.busy || source == target {
            return;
        }
        let mut ids: Vec<_> = self
            .hub
            .entries
            .iter()
            .filter(|h| !h.hidden)
            .map(|h| h.id.clone())
            .collect();
        let (Some(src), Some(dst)) = (
            ids.iter().position(|i| i == source),
            ids.iter().position(|i| i == target),
        ) else {
            return;
        };
        let id = ids.remove(src);
        ids.insert(dst, id);
        let mut next = self.hub.book.clone();
        match next.reorder(&ids, &self.hub.aliases) {
            Ok(()) => self.save_hosts(next, "已保存 SSH 主机顺序", false, cx),
            Err(e) => self.host_error(e),
        }
        cx.notify();
    }

    pub(crate) fn accept_hub(&mut self, cx: &mut Context<Self>) {
        if self.hub.busy || !self.interaction.marked.is_empty() {
            return;
        }
        let Some(prompt) = &self.prompt else { return };
        let mut next = self.hub.book.clone();
        let (result, note) = match &self.hub.page {
            Page::Edit {
                original,
                other,
                address,
            } => {
                let (label, addr) = if *address {
                    (other, &prompt.value)
                } else {
                    (&prompt.value, other)
                };
                if addr.trim().is_empty() && !*address {
                    self.hub_action(Op::Field(true), cx);
                    return;
                }
                (
                    next.upsert(
                        original.as_ref().map(|h| h.id.as_str()),
                        label.trim(),
                        addr.trim(),
                        &self.hub.aliases,
                    ),
                    "已保存 SSH 主机",
                )
            }
            Page::Confirm(h) => (
                next.remove(&h.id, &self.hub.aliases),
                if h.imported {
                    "已从 ForgeTerm 移除，可在主机管理中恢复"
                } else {
                    "已删除本地主机"
                },
            ),
            Page::Menu { kind, .. } => {
                if let Some(item) = self.menu_items(kind).get(self.hub.menu_index)
                    && item.enabled
                {
                    self.hub_action(item.op.clone(), cx);
                }
                return;
            }
            Page::Goto | Page::Query { .. } => {
                self.search_action(SearchAction::Next, cx);
                cx.notify();
                return;
            }
            Page::Hosts | Page::Hidden | Page::Guide | Page::Commands | Page::History(_) => return,
        };
        match result {
            Ok(()) => {
                self.hub.collapsed = false;
                self.save_hosts(next, note, true, cx);
            }
            Err(e) => self.host_error(e),
        }
        cx.notify();
    }
    pub(crate) fn cycle_tab(&mut self, previous: bool) {
        // A docked terminal shares the selected editor's position in the
        // strip. Walk the same visible cards as mouse and F6 navigation.
        let entries = self.tab_strip_entries();
        let n = entries.len();
        if n < 2 {
            return;
        }
        let groups = &self.paint.tab_names.groups;
        let active = groups.slot(self.tab_strip_active());
        if let Some(pos) = entries.iter().position(|&i| groups.slot(i) == active) {
            self.select(entries[(pos + if previous { n - 1 } else { 1 }) % n]);
        }
    }

    pub(crate) fn hub_action(&mut self, op: Op, cx: &mut Context<Self>) {
        if self.hub.busy
            && !matches!(
                op,
                Op::Cancel
                    | Op::Action(_)
                    | Op::Settings
                    | Op::Guide
                    | Op::Command(_)
                    | Op::Cycle(_)
                    | Op::FocusPeer
                    | Op::Split(_)
            )
        {
            return;
        }
        if matches!(
            op,
            Op::Action(Action::Definition | Action::References) | Op::Symbol(_)
        ) && self.hub_open()
            && let Page::Menu {
                kind: Menu::Surface(Some(pos)),
                ..
            } = self.hub.page
            && let Some(Content::Code(ed)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
            && ed.doc.selection().is_some_and(|(a, b)| a <= pos && pos < b)
        {
            ed.doc.set_cursor(pos.0, pos.1);
        }
        match op {
            Op::EditDevice(device) => {
                self.close_hub();
                self.edit_device(device, cx);
            }
            Op::RefreshDevices => {
                self.close_hub();
                self.refresh_devices();
            }
            Op::ConfirmDeviceRemoval(device) => {
                if let Page::Menu {
                    kind: Menu::Device(current, false),
                    at,
                } = &self.hub.page
                    && current == &device
                {
                    self.open_menu(Menu::Device(device, true), *at, cx);
                }
            }
            Op::RemoveDevice(device) => {
                if matches!(
                    &self.hub.page,
                    Page::Menu { kind: Menu::Device(current, true), .. } if current == &device
                ) {
                    self.close_hub();
                    self.remove_saved_device(device, cx);
                }
            }
            Op::Edit(original) => {
                let value = original
                    .as_ref()
                    .map(|h| h.label.clone())
                    .unwrap_or_default();
                let other = original
                    .as_ref()
                    .map(|h| h.destination.clone())
                    .unwrap_or_default();
                self.show_hub(
                    Page::Edit {
                        original,
                        other,
                        address: false,
                    },
                    value,
                    cx,
                )
            }
            Op::Directory(hidden) => self.show_hub(
                if hidden { Page::Hidden } else { Page::Hosts },
                String::new(),
                cx,
            ),
            Op::Reload => self.load_hosts(cx),
            Op::ReloadLocal => {
                self.close_hub();
                self.request_reload(cx);
            }
            Op::Cancel => self.close_hub(),
            Op::Search(a) => self.search_action(a, cx),
            Op::Field(to_address) => {
                if self.interaction.marked.is_empty()
                    && let Page::Edit { address, other, .. }
                    | Page::Query {
                        address,
                        other,
                        replace: true,
                        ..
                    } = &mut self.hub.page
                    && let Some(p) = &mut self.prompt
                    && *address != to_address
                {
                    std::mem::swap(other, &mut p.value);
                    *address = to_address;
                    self.hub.caret = p.value.len();
                    self.hub.selected = false;
                }
            }
            Op::Submit => self.accept_hub(cx),
            Op::Remove(h) => self.show_hub(Page::Confirm(h), String::new(), cx),
            Op::Move(id, down) => {
                let ids: Vec<_> = self
                    .hub
                    .entries
                    .iter()
                    .filter(|h| !h.hidden)
                    .map(|h| h.id.clone())
                    .collect();
                if let Some(i) = ids.iter().position(|s| s == &id)
                    && let Some(dst) = i
                        .checked_add_signed(if down { 1 } else { -1 })
                        .and_then(|n| ids.get(n))
                {
                    self.close_hub();
                    self.move_host(&id, dst, cx);
                }
            }
            Op::Restore(_) | Op::Reset(_) => {
                let mut next = self.hub.book.clone();
                let result = match op {
                    Op::Restore(id) => next.restore(&id, &self.hub.aliases),
                    Op::Reset(id) => next.reset(&id, &self.hub.aliases),
                    _ => unreachable!(),
                };
                match result {
                    Ok(()) => self.save_hosts(
                        next,
                        "已恢复 SSH 主机",
                        matches!(self.hub.page, Page::Menu { .. }),
                        cx,
                    ),
                    Err(e) => self.host_error(e),
                }
            }
            Op::Command(id) => {
                if self.command_enabled(id) {
                    self.close_hub();
                    self.execute_command(id, cx);
                }
            }
            Op::Action(action) => {
                self.close_hub();
                self.act(action, cx);
            }
            Op::Symbol(action) => {
                self.close_hub();
                self.ask_index(action, cx);
            }
            Op::IndexSettings => {
                self.close_hub();
                self.open_dev_tools(cx);
            }
            Op::GotoLine => {
                self.close_hub();
                self.execute_command(crate::bindings::CommandId::Goto, cx);
            }
            Op::Cut => {
                self.close_hub();
                self.copy_code(true, cx);
            }
            Op::SelectText => {
                self.close_hub();
                if let Content::Code(e) = &mut self.tabs[self.active].content {
                    e.doc.select_all();
                    e.reveal(self.grid, &self.prefs);
                }
            }
            Op::Clear => {
                self.close_hub();
                self.board.scroll = None;
                self.interaction.terminal_drag = false;
                if let Content::Shell(sh) = &self.tabs[self.active].content {
                    self.interaction.selection = None;
                    self.interaction.link_hover = None;
                    self.status = if sh.term.clear_view() {
                        "已清屏 · 回滚记录仍可用"
                    } else {
                        "全屏终端程序运行中，未清屏"
                    }
                    .into();
                }
            }
            Op::FindOutput => {
                self.close_hub();
                self.open_term_search(cx);
            }
            Op::Broadcast => {
                self.close_hub();
                self.toggle_broadcast(cx);
            }
            Op::Paste => {
                self.close_hub();
                self.paste(cx);
            }
            Op::Files(destination) => {
                self.close_hub();
                self.ask(Mode::Browse);
                if let Some(p) = &mut self.prompt {
                    p.value = destination;
                }
            }
            Op::Commands => {
                self.close_hub();
                self.show_commands(cx);
            }
            Op::RightTools => {
                self.close_hub();
                let hide =
                    self.panels.right_tools && self.right_expanded() && !self.panels.shortcut_rail;
                self.set_right_panel((!hide).then_some(crate::commands::RightPanel::Sessions), cx);
            }
            Op::ShortcutRail => {
                self.close_hub();
                self.toggle_shortcut_rail(cx);
            }
            Op::HostFt(entry, enable) => {
                self.close_hub();
                self.set_auto_ft(entry.destination, enable, enable.then_some(entry.label), cx);
            }
            Op::ForgetProjects(host) => {
                self.close_hub();
                self.status = match project_grants::forget(&host) {
                    Ok(()) => {
                        for tab in &mut self.tabs {
                            if let Some(d) = tab.desk_mut()
                                && d.host == host
                            {
                                d.index = Default::default();
                                d.scope = None;
                                d.folder = None;
                            }
                        }
                        self.dismiss();
                        format!("{host} · 已撤销项目授权，已打开的草稿仍保留")
                    }
                    Err(e) => e,
                };
            }
            Op::AutoFt => {
                self.close_hub();
                self.toggle_auto_ft(false, cx);
            }
            Op::EnableFt => {
                self.close_hub();
                self.confirm_ft(cx);
            }
            Op::Guide => {
                self.close_hub();
                self.show_hub(Page::Guide, String::new(), cx);
            }
            Op::Settings => {
                self.close_hub();
                self.execute_command(crate::bindings::CommandId::Settings, cx);
            }
            Op::Split(stack) => {
                self.close_hub();
                if self.split.is_none() {
                    self.act(Action::Split, cx);
                }
                let pinned = self.project_terminal().is_some();
                let target = match &mut self.split {
                    Some(tiles::Tree::Cut { children, .. }) if pinned => Some(&mut children[0]),
                    tree => tree.as_mut(),
                };
                if let Some(tiles::Tree::Cut { down, .. }) = target {
                    *down = stack;
                } else if pinned {
                    self.status = "请先双击文件打开独立标签，再使用拆分窗格命令".into();
                }
                self.layout.reveal_layout = true;
            }
            Op::Divide(down) => {
                self.close_hub();
                self.split_here(down);
            }
            Op::Maximize => {
                self.close_hub();
                self.toggle_max();
            }
            Op::Single => {
                self.close_hub();
                if self.project_terminal().is_some() {
                    self.act(Action::Split, cx);
                } else {
                    self.single();
                }
            }
            Op::Detach => {
                self.close_hub();
                self.detach_pane();
            }
            Op::Preset(triple) => {
                self.close_hub();
                self.preset(triple);
            }
            Op::SerialControls => {
                self.close_hub();
                self.open_serial_tools();
            }
            Op::SerialBaudMenu(index) => {
                let at = match &self.hub.page {
                    Page::Menu { at, .. } => *at,
                    _ => point(px(48.), px(36.)),
                };
                if self.tabs.get(index).is_some_and(
                    |t| matches!(&t.content, Content::Shell(sh) if sh.term.serial_config().is_some()),
                ) {
                    self.open_menu(Menu::SerialBaud(index), at, cx);
                }
            }
            Op::SerialBaud(baud) => {
                let target = self.serial_baud_target();
                self.close_hub();
                self.apply_serial_baud(target, baud);
            }
            Op::SerialBaudCustom => {
                let target = self.serial_baud_target();
                self.close_hub();
                self.open_serial_baud_custom(target, cx);
            }
            Op::Region(region) => {
                self.close_hub();
                self.focus_region(region, cx);
            }
            Op::FocusPeer => {
                self.close_hub();
                self.next_tile(false);
            }
            Op::Cycle(prev) => {
                self.close_hub();
                self.cycle_tab(prev);
                self.reveal_active_file_if_enabled(cx);
            }
            Op::SetRemoteRoot { host, path } => {
                self.close_hub();
                if let Some(d) = self.desk_index().and_then(|i| self.tabs[i].desk_mut())
                    && d.host == host
                    && let Some(scope) = d.scope.as_mut()
                {
                    scope.enabled = false;
                }
                self.open_directory(host, path, cx);
            }
            Op::NewRemoteEntry { dir, is_dir } => {
                self.close_hub();
                self.start_new_remote_entry(dir, is_dir, cx);
            }
            Op::SetLocalRoot(relative) => {
                self.close_hub();
                let target = self.cwd.join(relative);
                self.open_project(target, cx);
            }
            Op::NewLocalEntry { dir, is_dir } => {
                self.close_hub();
                self.start_new_local_entry(dir, is_dir, cx);
            }
            Op::CopyPath(path) => {
                self.close_hub();
                cx.write_to_clipboard(ClipboardItem::new_string(path));
                self.status = "已复制路径".into();
            }
            Op::CopyRelPath(path) => {
                self.close_hub();
                cx.write_to_clipboard(ClipboardItem::new_string(path));
                self.status = "已复制相对路径".into();
            }
            Op::CopyName(name) => {
                self.close_hub();
                cx.write_to_clipboard(ClipboardItem::new_string(name));
                self.status = "已复制文件名".into();
            }
            Op::Git(repo, op) => {
                self.close_hub();
                if matches!(op, git::Op::Path(Some(_))) {
                    self.git_tab(&repo);
                }
                self.git_op(&repo, op, cx);
            }
            Op::OpenGitFile(repo, path) => {
                self.close_hub();
                self.open_git_file(&repo, &path, cx);
            }
            Op::PlatformHints => {
                self.close_hub();
                self.prefs.platform_hints = !self.prefs.platform_hints;
                self.persist_options_toggle(cx);
                self.status = if self.prefs.platform_hints {
                    "已开启 AOSP / MTK / RK 路径提示（Ctrl+K 或设置可随时关闭）".into()
                } else {
                    "已关闭 AOSP / MTK / RK 路径提示".into()
                };
            }
            Op::NewSession => {
                self.close_hub();
                self.act(Action::NewSession, cx);
            }
            Op::DisconnectTab(index) => {
                self.close_hub();
                self.disconnect_session(index, cx);
            }
            Op::ReconnectTab(index) => {
                self.close_hub();
                self.reconnect_session(index, cx);
            }
            Op::RevealTab(index) => {
                self.close_hub();
                self.reveal_tab_in_explorer(index, true, true, cx);
            }
            Op::CloseTab(index) => {
                self.close_hub();
                if index < self.tabs.len() {
                    self.close_tab(index, cx);
                }
            }
        }
        cx.notify();
    }

    fn serial_baud_target(&self) -> usize {
        match &self.hub.page {
            Page::Menu {
                kind: Menu::SerialBaud(index) | Menu::Tab(index),
                ..
            } => *index,
            _ => self.active,
        }
    }

    fn apply_serial_baud(&mut self, index: usize, baud: u32) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let Content::Shell(sh) = &tab.content else {
            return;
        };
        let Some(before) = sh.term.serial_config() else {
            self.status = "当前标签不是串口".into();
            return;
        };
        match sh
            .term
            .serial_control(forge_terminal::SerialControl::Baud(baud))
        {
            Ok(()) => {
                let port = sh
                    .term
                    .serial_config()
                    .map(|c| c.port)
                    .unwrap_or(before.port);
                tab.name = format!("{port} {baud}");
                self.status = format!("{port} · 波特率已切换为 {baud}");
            }
            Err(err) => {
                self.status = err;
            }
        }
    }

    fn open_serial_baud_custom(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((owner, cfg)) = self.tabs.get(index).and_then(|t| match &t.content {
            Content::Shell(sh) => Some((Rc::downgrade(&sh.id), sh.term.serial_config()?)),
            _ => None,
        }) else {
            self.status = "当前标签不是串口".into();
            return;
        };
        self.ask(Mode::SerialBaud {
            owner,
            port: cfg.port,
            current: cfg.baud,
        });
        cx.notify();
    }
}
