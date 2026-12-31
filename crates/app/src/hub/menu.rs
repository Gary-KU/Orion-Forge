use super::*;
use crate::bindings::CommandId as Cmd;
use std::borrow::Cow;

pub(super) const MENU_ROW: f32 = 30.;
const BAR_HEADER: f32 = 44. + MENU_ROW + 6.;
const MENU_EDGE: f32 = 8.;
const MENU_CHROME: f32 = 10.; // outer p(4) * 2 + border_1 * 2
const BAR_MENU_WIDTH: f32 = 344.;
const CONTEXT_MENU_WIDTH: f32 = 284.;

fn place_context_axis(anchor: f32, extent: f32, viewport: f32, margin: f32) -> f32 {
    let max_pos = (viewport - extent - margin).max(margin);
    if anchor + extent <= viewport - margin {
        anchor.min(max_pos).max(margin)
    } else if anchor - extent >= margin {
        (anchor - extent).min(max_pos).max(margin)
    } else {
        max_pos
    }
}

fn menu_scroll_max_height(viewport_height: f32, top: f32, header_h: f32, error_h: f32) -> f32 {
    let popup_max_h = (viewport_height - top - MENU_EDGE).max(0.);
    (popup_max_h - MENU_CHROME - header_h - error_h).max(0.)
}
pub(super) const HEADINGS: [&str; 6] = ["会话", "文件", "编辑", "查看", "窗口", "工具"];
const SERIAL_BAUDS: &[(u32, &str)] = &[
    (9_600, "9600"),
    (115_200, "115200"),
    (460_800, "460800"),
    (921_600, "921600 · MTK"),
    (1_000_000, "1000000"),
    (1_500_000, "1500000 · RK"),
    (2_000_000, "2000000"),
    (3_000_000, "3000000"),
];

fn session_menu_state(sh: &Session) -> (bool, bool) {
    if sh.term.serial_config().is_some() {
        if sh.term.exited() {
            (false, false)
        } else {
            match sh.term.serial_state() {
                Some(forge_terminal::SerialState::Connected) => (true, false),
                Some(
                    forge_terminal::SerialState::Disconnected
                    | forge_terminal::SerialState::Waiting,
                ) => (false, true),
                None => (false, false),
            }
        }
    } else if sh.term.exited() {
        (false, sh.reconnect.is_some())
    } else {
        (true, false)
    }
}

pub(super) struct Item {
    title: &'static str,
    glyph: &'static str,
    hint: Cow<'static, str>,
    pub(super) op: Op,
    pub(super) enabled: bool,
    separator: bool,
    danger: bool,
}
pub(super) fn scroll_row(items: &[Item], index: usize) -> usize {
    index
        + items
            .iter()
            .take(index + 1)
            .filter(|item| item.separator)
            .count()
}

impl Item {
    fn new(title: &'static str, glyph: &'static str, op: Op) -> Self {
        Self {
            title,
            glyph,
            op,
            hint: Cow::Borrowed(""),
            enabled: true,
            separator: false,
            danger: false,
        }
    }
    fn when(mut self, b: bool) -> Self {
        self.enabled &= b;
        self
    }
    fn named(mut self, title: &'static str) -> Self {
        self.title = title;
        self
    }
    fn key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.hint = key.into();
        self
    }
    fn line(mut self) -> Self {
        self.separator = true;
        self
    }
    fn destructive(mut self) -> Self {
        self.danger = true;
        self
    }
}

fn filter_commands(rows: impl IntoIterator<Item = Item>, query: &str) -> Vec<Item> {
    let query = query.trim().to_ascii_lowercase().replace('＋', "+");
    let mut exact = Vec::new();
    let mut shortcut = Vec::new();
    let mut seen = [false; Cmd::ALL.len()];
    let mut filtered = Vec::new();
    for mut row in rows {
        // Grant changes require a deliberate visit to their original menu.
        if row.danger || matches!(&row.op, Op::ForgetProjects(_) | Op::HostFt(..) | Op::AutoFt) {
            continue;
        }
        let (id, name, alias) = match &row.op {
            Op::Command(id) => {
                if std::mem::replace(&mut seen[*id as usize], true) {
                    continue;
                }
                let alias = match *id {
                    Cmd::Search => "项目搜索",
                    Cmd::Settings => "外观与快捷键",
                    _ => "",
                };
                (id.id(), id.title(), alias)
            }
            _ => ("", "", ""),
        };
        let title = row.title.to_ascii_lowercase();
        let key = row.hint.to_ascii_lowercase();
        if query.split_whitespace().all(|word| {
            title.contains(word)
                || key.contains(word)
                || name.contains(word)
                || alias.contains(word)
                || id.contains(word)
        }) {
            row.separator = false;
            if query == key && query.starts_with("ctrl+") {
                shortcut.push(row);
            } else if query == id || query == title || query == alias || query == name {
                exact.push(row);
            } else {
                filtered.push(row);
            }
        }
    }
    // Never turn an unavailable Ctrl+S into a Ctrl+Shift+… action on Enter.
    if !shortcut.is_empty() {
        shortcut
    } else if exact.is_empty() {
        filtered
    } else {
        exact.extend(filtered);
        exact
    }
}

impl Workspace {
    pub(crate) fn clear_menu_selected(&self) -> bool {
        matches!(&self.hub.page, Page::Menu {kind:kind @ Menu::Surface(_),..}
            if self.menu_items(kind).get(self.hub.menu_index).is_some_and(|item| matches!(item.op, Op::Clear)))
    }

    pub(crate) fn smoke_symbol_menu(&mut self, name: &str, cx: &mut Context<Self>) {
        assert_eq!(self.desk().map(|d| d.host.as_str()), Some("fixture"));
        let item = self
            .menu_items(&Menu::Surface(None))
            .into_iter()
            .find(|item| item.title == name);
        assert!(item.is_some(), "missing smoke menu item: {name}");
        if let Some(row) = item {
            assert!(row.enabled, "{name}: {}", row.hint);
            self.open_menu(Menu::Surface(None), Point::default(), cx);
            self.hub_action(row.op, cx);
            assert!(
                matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Index(_))),
                "{name} · {}",
                self.status
            );
            assert!(self.jobs.operation.is_none());
        }
    }

    fn remote_copy_relative(&self, host: &str, path: &str) -> Option<String> {
        let desk = self.desk().filter(|d| d.host == host)?;
        let root = desk.folder.as_ref()?.path.trim_end_matches('/');
        if root.is_empty() || root == "." {
            let trimmed = path.trim_start_matches("./");
            return (trimmed != path || !path.starts_with('/')).then(|| trimmed.to_owned());
        }
        if path == root {
            return None;
        }
        path.strip_prefix(root)
            .and_then(|s| s.strip_prefix('/'))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    pub(crate) fn open_menu(&mut self, kind: Menu, at: Point<Pixels>, cx: &mut Context<Self>) {
        let items = self.menu_rows(&kind);
        let first = if matches!(kind, Menu::SerialBaud(_)) {
            items
                .iter()
                .position(|item| item.enabled && item.hint.starts_with("当前"))
                .or_else(|| items.iter().position(|item| item.enabled))
                .unwrap_or(0)
        } else {
            items.iter().position(|item| item.enabled).unwrap_or(0)
        };
        self.show_hub(Page::Menu { kind, at }, String::new(), cx);
        self.hub.menu_index = first;
        self.hub.menu_scroll = ScrollHandle::default();
    }
    fn menu_command(&self, id: Cmd) -> Item {
        let glyph = match id {
            Cmd::NewTerminal => "terminal",
            Cmd::Open => "file",
            Cmd::OpenRemote => "cloud",
            Cmd::SwitchPeer | Cmd::Comment => "code",
            Cmd::SwitchTab | Cmd::SaveCopy => "copy",
            Cmd::Sidebar => "sidebar",
            Cmd::Theme | Cmd::Settings | Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomReset => "sliders",
            Cmd::Search | Cmd::Replace => "search",
            Cmd::Close => "close",
            Cmd::Save => "upload",
            Cmd::NextTab | Cmd::Unfold | Cmd::UnfoldAll => "down",
            Cmd::Fold | Cmd::FoldAll => "chevron",
            Cmd::Goto => "arrow",
            Cmd::Minimap => "panel",
            Cmd::Timestamps => "clock",
        };
        Item::new(id.title(), glyph, Op::Command(id))
            .key(self.keys.command_hint(id))
            .when(self.command_enabled(id))
    }

    // The Ctrl+K palette searches only application menu contributions.
    // Host/device context actions and saved terminal payloads are never indexed.
    pub(super) fn menu_items(&self, kind: &Menu) -> Vec<Item> {
        if matches!(kind, Menu::Bar(_))
            && let Some(Prompt {
                mode: Mode::Hub,
                value,
            }) = &self.prompt
            && !value.trim().is_empty()
        {
            let rows = (0..HEADINGS.len()).flat_map(|section| self.menu_rows(&Menu::Bar(section)));
            return filter_commands(rows, value);
        }
        self.menu_rows(kind)
    }

    pub(super) fn reset_menu_selection(&mut self) {
        if let Page::Menu {
            kind: kind @ Menu::Bar(_),
            ..
        } = &self.hub.page
        {
            let items = self.menu_items(kind);
            let first = items.iter().position(|item| item.enabled).unwrap_or(0);
            self.hub.menu_index = first;
            self.hub
                .menu_scroll
                .scroll_to_item(menu::scroll_row(&items, first));
        }
    }

    fn menu_rows(&self, kind: &Menu) -> Vec<Item> {
        use Item as I;
        let item = |title, glyph, action| {
            if let Some(id) = Cmd::from_action(&action) {
                self.menu_command(id).named(title)
            } else {
                I::new(title, glyph, Op::Action(action))
            }
        };
        let tab = self.tabs.get(self.active);
        let code = matches!(tab.map(|t| &t.content), Some(Content::Code(_)));
        let shell = matches!(tab.map(|t| &t.content), Some(Content::Shell(_)));
        let split = self.split.is_some();
        let many = self.tabs.len() > 1;
        let command = |id| self.menu_command(id);
        let sidebar = || {
            command(Cmd::Sidebar).named(if self.panels.sidebar_hidden {
                "显示侧栏"
            } else {
                "隐藏侧栏"
            })
        };
        let minimap = || {
            command(Cmd::Minimap).named(if self.minimap.hidden {
                "显示代码缩略图"
            } else {
                "隐藏代码缩略图"
            })
        };
        let fixed = |label| {
            self.keys
                .fixed_hint(label, self.key_context())
                .unwrap_or_default()
        };
        let broadcast = || {
            I::new(
                if self.interaction.broadcast_input {
                    "关闭同步输入"
                } else {
                    "同步输入（分屏终端）"
                },
                "terminal",
                Op::Broadcast,
            )
            .key(fixed("Ctrl+Alt+S"))
            .when(self.interaction.broadcast_input || self.broadcast_shell_count() >= 2)
        };
        match kind {
            Menu::Minimap => vec![minimap(), sidebar().line()],
            Menu::Surface(_) if code => {
                use language::index::Op as Index;
                let (selection, on_symbol) = match tab.map(|t| &t.content) {
                    Some(Content::Code(e)) => {
                        let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
                        if let Some((a, b)) = e.doc.selection() {
                            let ident_sel = a.0 == b.0
                                && b.1 > a.1
                                && b.1 - a.1 <= 128
                                && e.doc
                                    .line_chars_from(a.0, a.1)
                                    .take(b.1 - a.1)
                                    .all(is_ident);
                            (true, ident_sel)
                        } else {
                            let (row, col) = e.doc.cursor();
                            let around = e
                                .doc
                                .line_chars_from(row, col.saturating_sub(1))
                                .take(if col == 0 { 1 } else { 2 })
                                .any(is_ident);
                            (false, around)
                        }
                    }
                    _ => (false, false),
                };
                let mut rows = Vec::with_capacity(14);
                let push_symbol_items = |rows: &mut Vec<I>| {
                    rows.push(item("转到定义", "arrow", Action::Definition).key(fixed("F12")));
                    if tab.and_then(Tab::remote_file).is_some() {
                        let reason = self.semantic_unavailable();
                        let semantic = |name, glyph, op, hint| {
                            I::new(name, glyph, Op::Symbol(op))
                                .key(reason.unwrap_or(hint))
                                .when(reason.is_none())
                        };
                        rows.extend([
                            semantic("转到声明", "code", Index::Declaration, ""),
                            semantic("查找引用", "link", Index::References, "Shift+F12"),
                            semantic("预览定义", "search", Index::Preview, "Alt+F12"),
                            semantic("重命名符号…", "pencil", Index::Rename, "F2"),
                        ]);
                        if reason.is_some() {
                            rows.push(I::new("检查远端索引…", "code", Op::IndexSettings));
                        }
                    } else {
                        rows.push(
                            item("查找引用", "link", Action::References).key(fixed("Shift+F12")),
                        );
                    }
                };
                if selection {
                    rows.extend([
                        item("复制", "copy", Action::Copy).key(fixed("Ctrl+C")),
                        I::new("剪切", "cut", Op::Cut).key(fixed("Ctrl+X")),
                        I::new("粘贴", "clipboard", Op::Paste).key(fixed("Ctrl+V")),
                    ]);
                }
                if on_symbol {
                    let start = rows.len();
                    push_symbol_items(&mut rows);
                    if start > 0
                        && let Some(first) = rows.get_mut(start)
                    {
                        first.separator = true;
                    }
                }
                {
                    let start = rows.len();
                    if !selection {
                        rows.push(I::new("粘贴", "clipboard", Op::Paste).key(fixed("Ctrl+V")));
                    }
                    if !selection || !on_symbol {
                        rows.push(I::new("全选", "select", Op::SelectText).key(fixed("Ctrl+A")));
                        rows.push(command(Cmd::Goto));
                    }
                    if start > 0
                        && let Some(first) = rows.get_mut(start)
                    {
                        first.separator = true;
                    }
                }
                rows.extend([
                    minimap().line(),
                    command(Cmd::Fold).line(),
                    command(Cmd::Unfold),
                    command(Cmd::FoldAll),
                    command(Cmd::UnfoldAll),
                    item("打开 Git Graph", "git", Action::GitGraph)
                        .key(fixed("Ctrl+Shift+G"))
                        .line(),
                    item("查看当前文件提交历史", "git", Action::GitHistory).when(code),
                    command(Cmd::SwitchPeer)
                        .named("在关联终端中定位")
                        .when(self.peer_index().is_some()),
                ]);
                rows
            }
            Menu::Surface(_) => {
                let shell = self.tabs.get(self.active).and_then(|t| match &t.content {
                    Content::Shell(sh) => Some(sh),
                    _ => None,
                });
                let stamped = shell.is_some_and(|sh| sh.term.serial_timestamps());
                vec![
                    item("复制", "copy", Action::Copy).key(fixed("Ctrl+Shift+C")),
                    I::new("粘贴", "clipboard", Op::Paste).key(fixed("Ctrl+Shift+V")),
                    I::new("查找输出", "search", Op::FindOutput).key(fixed("Ctrl+Alt+F")),
                    I::new("清屏", "panel", Op::Clear),
                    command(Cmd::Timestamps)
                        .named(if stamped {
                            "隐藏时间戳"
                        } else {
                            "显示时间戳"
                        })
                        .line()
                        .when(shell.is_some()),
                    item("会话日志", "panel", Action::SerialLog)
                        .key(fixed("Ctrl+Alt+L"))
                        .when(self.can_session_log()),
                    I::new("左右分屏", "split", Op::Split(false)).line(),
                    I::new("上下分屏", "stack", Op::Split(true)),
                    broadcast(),
                    command(Cmd::OpenRemote)
                        .named("打开远程目录")
                        .line()
                        .when(self.desk().is_some()),
                    item("Git Graph · 当前目录", "git", Action::GitGraph)
                        .key(fixed("Ctrl+Shift+G"))
                        .when(self.desk().is_some()),
                    item("远端开发工具", "code", Action::DevTools)
                        .key(fixed("Ctrl+Shift+I"))
                        .when(self.desk().is_some()),
                ]
            }
            Menu::Device(d, false) => vec![
                I::new("编辑参数", "pencil", Op::EditDevice(d.clone()))
                    .when(self.can_edit_device()),
                I::new("刷新设备配置", "clock", Op::RefreshDevices).when(self.can_edit_device()),
                I::new("删除配置…", "trash", Op::ConfirmDeviceRemoval(d.clone()))
                    .when(self.can_edit_device())
                    .line()
                    .destructive(),
            ],
            Menu::Device(d, true) => vec![
                I::new("取消", "arrow", Op::Cancel),
                I::new("确认删除配置", "trash", Op::RemoveDevice(d.clone()))
                    .when(self.can_edit_device())
                    .destructive(),
            ],
            Menu::RemoteFolder {
                host, path, name, ..
            } => {
                let mut rows = vec![
                    I::new(
                        "以此目录作为根目录",
                        "folder",
                        Op::SetRemoteRoot {
                            host: host.clone(),
                            path: path.clone(),
                        },
                    ),
                    I::new(
                        "新建文件",
                        "file-plus",
                        Op::NewRemoteEntry {
                            dir: path.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                    I::new(
                        "新建文件夹",
                        "folder-plus",
                        Op::NewRemoteEntry {
                            dir: path.clone(),
                            is_dir: true,
                        },
                    ),
                    I::new("复制路径", "copy", Op::CopyPath(path.clone())).line(),
                ];
                if let Some(rel) = self.remote_copy_relative(host, path) {
                    rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(rel)));
                }
                rows.push(I::new("复制文件名", "copy", Op::CopyName(name.clone())));
                rows
            }
            Menu::RemoteFile {
                host,
                path,
                parent,
                name,
            } => {
                let mut rows = vec![I::new("复制路径", "copy", Op::CopyPath(path.clone()))];
                if let Some(rel) = self.remote_copy_relative(host, path) {
                    rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(rel)));
                }
                rows.push(I::new("复制文件名", "copy", Op::CopyName(name.clone())));
                rows.push(
                    I::new(
                        "在此目录新建文件",
                        "file-plus",
                        Op::NewRemoteEntry {
                            dir: parent.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                );
                rows.push(I::new(
                    "在此目录新建文件夹",
                    "folder-plus",
                    Op::NewRemoteEntry {
                        dir: parent.clone(),
                        is_dir: true,
                    },
                ));
                rows
            }
            Menu::LocalFolder { relative, name } => {
                let rel = relative.to_string_lossy().replace('\\', "/");
                vec![
                    I::new(
                        "以此目录作为根目录",
                        "folder",
                        Op::SetLocalRoot(relative.clone()),
                    ),
                    I::new(
                        "新建文件",
                        "file-plus",
                        Op::NewLocalEntry {
                            dir: relative.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                    I::new(
                        "新建文件夹",
                        "folder-plus",
                        Op::NewLocalEntry {
                            dir: relative.clone(),
                            is_dir: true,
                        },
                    ),
                    I::new(
                        "复制路径",
                        "copy",
                        Op::CopyPath(self.cwd.join(relative).to_string_lossy().into_owned()),
                    )
                    .line(),
                    I::new("复制相对路径", "copy", Op::CopyRelPath(rel)),
                    I::new("复制文件名", "copy", Op::CopyName(name.clone())),
                ]
            }
            Menu::LocalFile {
                relative,
                parent,
                name,
            } => {
                let rel = relative.to_string_lossy().replace('\\', "/");
                vec![
                    I::new(
                        "复制路径",
                        "copy",
                        Op::CopyPath(self.cwd.join(relative).to_string_lossy().into_owned()),
                    ),
                    I::new("复制相对路径", "copy", Op::CopyRelPath(rel)),
                    I::new("复制文件名", "copy", Op::CopyName(name.clone())),
                    I::new(
                        "在此目录新建文件",
                        "file-plus",
                        Op::NewLocalEntry {
                            dir: parent.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                    I::new(
                        "在此目录新建文件夹",
                        "folder-plus",
                        Op::NewLocalEntry {
                            dir: parent.clone(),
                            is_dir: true,
                        },
                    ),
                ]
            }
            Menu::GitFile {
                repo,
                sha,
                path,
                name,
                deleted,
            } => {
                let mut rows = vec![
                    I::new(
                        "打开差异",
                        "code",
                        Op::Git(repo.clone(), git::Op::Patch(sha.clone(), path.clone())),
                    )
                    .key("Enter"),
                    I::new(
                        "打开文件",
                        "file",
                        Op::OpenGitFile(repo.clone(), path.clone()),
                    )
                    .when(!*deleted && repo.file_location(path).is_some()),
                ];
                if let Some(abs) = repo.file_abs_path(path) {
                    rows.push(I::new("复制路径", "copy", Op::CopyPath(abs)).line());
                    rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(path.clone())));
                } else {
                    rows.push(
                        I::new("复制相对路径", "copy", Op::CopyRelPath(path.clone())).line(),
                    );
                }
                rows.push(I::new("复制文件名", "copy", Op::CopyName(name.clone())));
                rows.push(
                    I::new(
                        "按此文件筛选提交",
                        "search",
                        Op::Git(repo.clone(), git::Op::Path(Some(path.clone()))),
                    )
                    .key("X")
                    .line(),
                );
                rows
            }
            Menu::Tab(index) => {
                let Some(tab) = self.tabs.get(*index) else {
                    return Vec::new();
                };
                let mut rows = Vec::new();
                let copy_info = match &tab.content {
                    Content::Code(ed) => match &ed.origin {
                        Origin::Remote { file, .. } | Origin::Log { file, .. } => {
                            let rel = self.remote_copy_relative(&file.host, &file.path);
                            let name = file
                                .path
                                .rsplit('/')
                                .next()
                                .unwrap_or(&file.path)
                                .to_owned();
                            Some((file.path.clone(), rel, name))
                        }
                        Origin::Local(path) => {
                            let abs = path.to_string_lossy().into_owned();
                            let rel = crate::project::local_rel_path(&self.cwd, path)
                                .map(|r| r.to_string_lossy().replace('\\', "/"));
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| abs.clone());
                            Some((abs, rel, name))
                        }
                    },
                    _ => None,
                };
                if copy_info.is_some() {
                    rows.push(I::new("在文件栏中定位", "folder", Op::RevealTab(*index)));
                }
                if let Some((path, rel, name)) = copy_info {
                    rows.push(I::new("复制路径", "copy", Op::CopyPath(path)));
                    if let Some(rel) = rel {
                        rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(rel)));
                    }
                    rows.push(I::new("复制文件名", "copy", Op::CopyName(name)));
                }
                if let Content::Shell(sh) = &tab.content {
                    if let Some(cfg) = sh.term.serial_config() {
                        rows.push(
                            I::new("切换波特率…", "sliders", Op::SerialBaudMenu(*index))
                                .key(cfg.baud.to_string()),
                        );
                    }
                    let (can_disconnect, can_reconnect) = session_menu_state(sh);
                    if can_disconnect {
                        rows.push(I::new(
                            "断开会话",
                            "session-disconnect",
                            Op::DisconnectTab(*index),
                        ));
                    } else if can_reconnect {
                        rows.push(I::new(
                            "重新连接会话",
                            "session-reconnect",
                            Op::ReconnectTab(*index),
                        ));
                    }
                }
                rows.push(I::new("关闭标签", "close", Op::CloseTab(*index)).line());
                rows
            }
            Menu::SerialBaud(index) => {
                let Some(cfg) = self.tabs.get(*index).and_then(|tab| match &tab.content {
                    Content::Shell(sh) => sh.term.serial_config(),
                    _ => None,
                }) else {
                    return Vec::new();
                };
                let mut rows: Vec<Item> = SERIAL_BAUDS
                    .iter()
                    .map(|&(baud, label)| {
                        let active = cfg.baud == baud;
                        I::new(
                            label,
                            if active { "check" } else { "plug" },
                            Op::SerialBaud(baud),
                        )
                        .key(if active { "当前" } else { "" })
                    })
                    .collect();
                let custom_active = !SERIAL_BAUDS.iter().any(|&(baud, _)| baud == cfg.baud);
                rows.push(
                    I::new(
                        "自定义波特率…",
                        if custom_active { "check" } else { "sliders" },
                        Op::SerialBaudCustom,
                    )
                    .key(if custom_active {
                        Cow::Owned(format!("当前 {}", cfg.baud))
                    } else {
                        Cow::Borrowed("")
                    })
                    .line(),
                );
                rows
            }
            Menu::Host(e) => {
                let auto = self.ft_hosts.enabled(&e.destination);
                let mut items = vec![
                    item(
                        "连接终端",
                        "terminal",
                        Action::Host(e.label.clone(), e.destination.clone()),
                    ),
                    I::new(
                        if auto {
                            "关闭 ft 自动加载"
                        } else {
                            "记住 ft 并连接"
                        },
                        "code",
                        Op::HostFt(e.clone(), !auto),
                    )
                    .key("Bash"),
                    I::new("浏览远程文件", "folder", Op::Files(e.destination.clone())).key("SFTP"),
                    I::new(
                        "撤销项目授权",
                        "folder",
                        Op::ForgetProjects(e.destination.clone()),
                    ),
                    I::new("编辑主机", "pencil", Op::Edit(Some(e.clone()))).line(),
                ];
                if e.imported && e.modified {
                    items.push(I::new("还原导入值", "clock", Op::Reset(e.id.clone())));
                }
                let mut ids = self.hub.entries.iter().filter(|h| !h.hidden);
                let first = ids.clone().next().is_some_and(|x| x.id == e.id);
                let last = ids.next_back().is_some_and(|x| x.id == e.id);
                items.extend([
                    I::new("上移一位", "up", Op::Move(e.id.clone(), false)).when(!first),
                    I::new("下移一位", "down", Op::Move(e.id.clone(), true)).when(!last),
                    I::new(
                        if e.imported {
                            "从列表移除"
                        } else {
                            "删除主机"
                        },
                        "trash",
                        Op::Remove(e.clone()),
                    )
                    .line()
                    .destructive(),
                ]);
                items
            }
            Menu::Bar(0) => vec![
                command(Cmd::NewTerminal),
                I::new("新建会话…", "session-new", Op::NewSession),
                item("新建会话 · SSH", "server", Action::Ssh),
                item("本地 Shell", "terminal", Action::ShellDialog),
                I::new("新建 SSH 主机", "plus", Op::Edit(None)).line(),
                I::new("管理 SSH 主机", "sliders", Op::Directory(false)),
                item("我的收藏", "star", Action::Favorites),
                item("远程文件", "folder", Action::Browse).line(),
                item("传输队列", "transfer", Action::Transfers),
                item("串口", "plug", Action::Serial).line(),
                item("Telnet", "globe", Action::Telnet),
            ],
            Menu::Bar(1) => {
                let mut files = vec![
                    command(Cmd::Open),
                    item("打开项目", "folder", Action::Folder),
                    command(Cmd::OpenRemote),
                    command(Cmd::Save).line(),
                ];
                if tab.and_then(Tab::remote_file).is_some() {
                    files.push(item("检查远程更改…", "search", Action::ReviewRemote));
                }
                files.extend([
                    command(Cmd::SaveCopy),
                    I::new("从磁盘重新加载", "clock", Op::ReloadLocal)
                        .when(self.can_reload())
                        .key(fixed("Ctrl+Shift+R")),
                    command(Cmd::Close).line(),
                ]);
                files
            }
            Menu::Bar(2) => vec![
                item("复制终端选区或屏幕", "copy", Action::Copy).when(shell),
                item("查找", "search", Action::Find)
                    .when(code)
                    .key(fixed("Ctrl+F")),
                command(Cmd::Replace),
                command(Cmd::Search),
                command(Cmd::Goto),
                command(Cmd::Comment),
                command(Cmd::Fold).line(),
                command(Cmd::Unfold),
                command(Cmd::FoldAll),
                command(Cmd::UnfoldAll),
                item("代码补全", "code", Action::Complete)
                    .key(fixed("Ctrl+Space"))
                    .when(code)
                    .line(),
                item("转到定义", "arrow", Action::Definition)
                    .key(fixed("F12"))
                    .when(code),
                item("查找引用", "link", Action::References)
                    .key(fixed("Shift+F12"))
                    .when(code),
            ],
            Menu::Bar(3) => vec![
                sidebar(),
                minimap(),
                command(Cmd::Timestamps),
                I::new(
                    if self.prefs.platform_hints {
                        "隐藏 AOSP / MTK / RK 路径提示"
                    } else {
                        "显示 AOSP / MTK / RK 路径提示"
                    },
                    "info",
                    Op::PlatformHints,
                ),
                command(Cmd::SwitchTab),
                command(Cmd::SwitchPeer).when(self.peer_index().is_some()),
                command(Cmd::Theme).line(),
                command(Cmd::ZoomIn),
                command(Cmd::ZoomOut),
                command(Cmd::ZoomReset),
                command(Cmd::Settings),
                I::new(
                    "聚焦主内容",
                    "terminal",
                    Op::Region(crate::focus::Region::Content),
                )
                .line(),
                I::new(
                    "聚焦左侧栏",
                    "panel",
                    Op::Region(crate::focus::Region::Left),
                ),
                I::new(
                    "聚焦右侧栏",
                    "panel",
                    Op::Region(crate::focus::Region::Right),
                ),
                I::new("聚焦标签栏", "copy", Op::Region(crate::focus::Region::Tabs))
                    .when(tab.is_some()),
            ],
            Menu::Bar(4) => vec![
                item("新建窗口", "window", Action::NewWindow),
                I::new("左右分屏", "split", Op::Split(false))
                    .when(tab.is_some())
                    .line()
                    .key(if split && !self.stack() { "当前" } else { "" }),
                I::new("上下分屏", "stack", Op::Split(true))
                    .when(tab.is_some())
                    .key(if split && self.stack() { "当前" } else { "" }),
                I::new("向右拆分", "split", Op::Divide(false)).when(tab.is_some()),
                I::new("向下拆分", "stack", Op::Divide(true)).when(tab.is_some()),
                I::new("切换焦点窗格", "panel", Op::FocusPeer)
                    .line()
                    .when(split)
                    .key(fixed("Ctrl+Alt+→")),
                I::new(
                    if self.layout.maximized {
                        "还原窗格"
                    } else {
                        "最大化窗格"
                    },
                    "window",
                    Op::Maximize,
                )
                .when(split)
                .key(fixed("Ctrl+Alt+Enter")),
                broadcast(),
                I::new("收起当前窗格", "close", Op::Detach).when(split),
                I::new("单栏", "merge", Op::Single).line().when(split),
                I::new("终端与代码", "split", Op::Preset(false)),
                I::new("嵌入式三格", "layout", Op::Preset(true)),
                I::new(
                    crate::bindings::Navigation::PREVIOUS.0,
                    "up",
                    Op::Cycle(true),
                )
                .when(many)
                .key(fixed(crate::bindings::Navigation::PREVIOUS.1))
                .line(),
                command(Cmd::NextTab).when(many),
                item("保存工作区布局", "layout", Action::SaveLayout).line(),
                item("恢复工作区布局", "clock", Action::RestoreLayout),
                item("记住此 SSH 项目布局", "layout", Action::RememberBoard)
                    .line()
                    .when(self.board_desk().is_some()),
                item("恢复此 SSH 项目布局", "clock", Action::RestoreBoard)
                    .when(self.board_desk().is_some()),
            ],
            Menu::Bar(_) => {
                let (can_disconnect, can_reconnect) = tab
                    .and_then(|t| match &t.content {
                        Content::Shell(sh) => Some(session_menu_state(sh)),
                        _ => None,
                    })
                    .unwrap_or((false, false));
                vec![
                    I::new("快捷命令", "terminal", Op::Commands).key(fixed("Ctrl+Shift+K")),
                    I::new("串口控制", "plug", Op::SerialControls)
                        .when(self.serial_session().is_some()),
                    I::new("切换波特率…", "sliders", Op::SerialBaudMenu(self.active))
                        .key(
                            self.serial_session()
                                .and_then(|sh| sh.term.serial_config())
                                .map(|c| Cow::Owned(c.baud.to_string()))
                                .unwrap_or(Cow::Borrowed("")),
                        )
                        .when(self.serial_session().is_some()),
                    I::new(
                        "断开当前会话",
                        "session-disconnect",
                        Op::DisconnectTab(self.active),
                    )
                    .when(can_disconnect),
                    I::new(
                        "重新连接当前会话",
                        "session-reconnect",
                        Op::ReconnectTab(self.active),
                    )
                    .when(can_reconnect),
                    I::new(
                        if self.panels.shortcut_rail && self.right_expanded() {
                            "收起快捷键速查"
                        } else {
                            "快捷键速查"
                        },
                        "bolt",
                        Op::ShortcutRail,
                    ),
                    I::new(
                        if self.panels.right_tools
                            && self.right_expanded()
                            && !self.panels.shortcut_rail
                        {
                            "收起会话工具栏"
                        } else {
                            "展开会话工具栏"
                        },
                        "panel",
                        Op::RightTools,
                    ),
                    item("打开 Git Graph", "git", Action::GitGraph)
                        .key(fixed("Ctrl+Shift+G"))
                        .line(),
                    item("查看当前文件提交历史", "git", Action::GitHistory).when(code),
                    item("Git 状态", "git", Action::Git),
                    item("远端开发工具", "code", Action::DevTools)
                        .key(fixed("Ctrl+Shift+I"))
                        .line()
                        .when(self.tool_desk_index().is_some()),
                    item("ADB Shell", "bolt", Action::Adb),
                    item("十六进制发送", "code", Action::Hex).when(shell),
                    I::new("远程编辑指南", "code", Op::Guide)
                        .key(fixed("Ctrl+F1"))
                        .line(),
                    I::new("ft · 连接时自动加载", "terminal", Op::AutoFt)
                        .key(if self.auto_ft_enabled() {
                            "已开启"
                        } else {
                            "关闭"
                        })
                        .when(self.ft_destination().is_some()),
                    I::new("ft · 会话启用", "terminal", Op::EnableFt).when(self.can_enable_ft()),
                    I::new(
                        "撤销此主机的项目授权",
                        "folder",
                        Op::ForgetProjects(self.ft_destination().unwrap_or_default().to_owned()),
                    )
                    .when(self.ft_destination().is_some()),
                    item("启动设置", "terminal", Action::Welcome).line(),
                    item("更新与反馈", "globe", Action::Support),
                    command(Cmd::Settings),
                ]
            }
        }
    }

    pub(super) fn popup(
        &self,
        kind: &Menu,
        at: Point<Pixels>,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let items = self.menu_items(kind);
        let head = matches!(
            kind,
            Menu::Host(_)
                | Menu::Device(..)
                | Menu::RemoteFolder { .. }
                | Menu::RemoteFile { .. }
                | Menu::LocalFolder { .. }
                | Menu::LocalFile { .. }
                | Menu::GitFile { .. }
                | Menu::Tab(_)
                | Menu::SerialBaud(_)
        );
        let bar = match kind {
            Menu::Bar(i) => Some(*i),
            _ => None,
        };
        let error = (!self.hub.error.is_empty()).then_some(self.hub.error.as_str());
        let error_lines = error
            .map(|e| {
                let width_units: usize = e.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
                width_units.div_ceil(40).clamp(1, 3)
            })
            .unwrap_or(0);
        let error_h = if error_lines > 0 {
            13. + error_lines as f32 * 16.
        } else {
            0.
        };
        let header_h = if bar.is_some() {
            BAR_HEADER
        } else if head {
            52.
        } else {
            0.
        };
        let h = items.len() as f32 * MENU_ROW
            + items.iter().filter(|x| x.separator).count() as f32 * 7.
            + MENU_CHROME
            + header_h
            + error_h;
        // Long menus scroll independently of their headings. Switching sections
        // must not move a heading away from the pointer in short windows.
        let top = if bar.is_some() {
            f32::from(at.y)
                .min((height - 136.).max(MENU_EDGE))
                .max(MENU_EDGE)
        } else {
            place_context_axis(f32::from(at.y), h, height, MENU_EDGE)
        };
        let popup_max_h = (height - top - MENU_EDGE).max(0.);
        let scroll_max_h = menu_scroll_max_height(height, top, header_h, error_h);
        let mut header = div().flex_none();
        let mut list = div()
            .id("menu-scroll")
            .track_scroll(&self.hub.menu_scroll)
            .min_h_0()
            .overflow_y_scroll()
            .max_h(px(scroll_max_h));
        // The application menu: one popup, six headings as a segmented strip.
        if let Some(current) = bar {
            let mut strip = div()
                .flex()
                .flex_none()
                .gap(px(2.))
                .p(px(3.))
                .mb(px(6.))
                .rounded(px(crate::view::R_MD))
                .bg(rgb(p.surface));
            for (j, label) in HEADINGS.into_iter().enumerate() {
                let on = j == current
                    && self
                        .prompt
                        .as_ref()
                        .is_none_or(|p| p.value.trim().is_empty());
                strip = strip.child(
                    div()
                        .id(("menu-heading", j))
                        .flex_1()
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::view::R_SM))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .text_color(rgb(if on { p.primary } else { p.secondary }))
                        .when(on, |d| d.bg(rgb(p.active)).font_weight(FontWeight::MEDIUM))
                        .when(!on, |d| d.hover(move |d| d.text_color(rgb(p.primary))))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.open_menu(Menu::Bar(j), at, cx);
                        })),
                );
            }
            header = header.flex().flex_col().child(strip).child(
                self.hub_field("搜索操作或快捷键", cx)
                    .flex_none()
                    .mb(px(6.)),
            );
            if items.is_empty() {
                list = list.child(
                    div()
                        .h(px(MENU_ROW))
                        .px_2()
                        .flex()
                        .items_center()
                        .text_size(px(13.))
                        .text_color(rgb(p.secondary))
                        .child("没有匹配的操作"),
                );
            }
        }
        if let Menu::Device(device, deleting) = kind {
            header = header.child(
                div()
                    .px_3()
                    .py_1()
                    .h(px(52.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(device.name.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .text_ellipsis()
                            .child(if *deleting {
                                "仅移除配置，保留运行中的会话".to_owned()
                            } else {
                                device.detail()
                            }),
                    ),
            );
        }
        if let Menu::Host(e) = kind {
            header = header.child(
                div()
                    .px_3()
                    .py_1()
                    .h(px(52.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(e.label.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .text_ellipsis()
                            .child(if e.label == e.destination {
                                "OpenSSH 配置".to_string()
                            } else {
                                e.destination.clone()
                            }),
                    ),
            );
        }
        if let Menu::RemoteFolder { path, name, .. } | Menu::RemoteFile { path, name, .. } = kind
        {
            header = header.child(
                div()
                    .px_3()
                    .py_1()
                    .h(px(52.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .text_ellipsis()
                            .child(path.clone()),
                    ),
            );
        }
        if let Menu::LocalFolder { relative, name } | Menu::LocalFile { relative, name, .. } =
            kind
        {
            header = header.child(
                div()
                    .px_3()
                    .py_1()
                    .h(px(52.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .text_ellipsis()
                            .child(relative.to_string_lossy().replace('\\', "/")),
                    ),
            );
        }
        if let Menu::GitFile { path, name, .. } = kind {
            header = header.child(
                div()
                    .px_3()
                    .py_1()
                    .h(px(52.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .text_ellipsis()
                            .child(path.clone()),
                    ),
            );
        }
        if let Menu::Tab(index) = kind
            && let Some(tab) = self.tabs.get(*index)
        {
            let (title, host, path) = crate::view::tab_menu_caption(tab);
            let sub = if !host.is_empty() && !path.is_empty() {
                format!("{host} · {path}")
            } else if !path.is_empty() {
                path
            } else {
                host
            };
            header = header.child(
                div()
                    .px_3()
                    .py_1()
                    .h(px(52.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .text_ellipsis()
                            .child(sub),
                    ),
            );
        }
        if let Menu::SerialBaud(index) = kind
            && let Some(cfg) = self.tabs.get(*index).and_then(|tab| match &tab.content {
                Content::Shell(sh) => sh.term.serial_config(),
                _ => None,
            })
        {
            header = header.child(
                div()
                    .px_3()
                    .py_1()
                    .h(px(52.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(format!("切换波特率 · {}", cfg.port)),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .text_ellipsis()
                            .child(format!("当前 {} · {}", cfg.baud, cfg.protocol())),
                    ),
            );
        }
        for (i, item) in items.into_iter().enumerate() {
            if item.separator {
                list = list.child(div().mx_2().my(px(3.)).h(px(1.)).bg(rgba(p.hairline)));
            }
            let ink = if !item.enabled {
                p.muted
            } else if item.danger {
                p.error
            } else {
                p.primary
            };
            let mut row = div()
                .id(("menu-op", i))
                .flex()
                .h(px(MENU_ROW))
                .items_center()
                .rounded(px(crate::view::R_SM))
                .px(px(8.))
                .gap(px(8.))
                .text_size(px(13.))
                .text_color(rgb(ink))
                .child(icon(
                    item.glyph,
                    crate::icons::IconSize::Control,
                    if item.enabled && !item.danger {
                        p.secondary
                    } else {
                        ink
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(item.title),
                )
                .when(!item.hint.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(forge_ui::R_XS))
                            .bg(rgb(if item.enabled { p.canvas } else { p.surface }))
                            .border_1()
                            .border_color(rgba(if item.enabled { p.edge } else { p.hairline }))
                            .font_family(fonts::mono())
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .line_height(px(16.))
                            .text_color(rgb(if item.enabled { p.secondary } else { p.muted }))
                            .child(match item.hint {
                                Cow::Borrowed(s) => SharedString::from(s),
                                Cow::Owned(s) => SharedString::from(s),
                            }),
                    )
                });
            if item.enabled {
                row = row
                    .cursor_pointer()
                    .when(i == self.hub.menu_index, |d| d.bg(rgba(p.soft)))
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .on_hover(cx.listener(move |s, on: &bool, _, cx| {
                        if *on {
                            s.hub.menu_index = i;
                            cx.notify()
                        }
                    }))
                    .on_click(cx.listener(move |s, _, _, cx| s.hub_action(item.op.clone(), cx)));
            }
            list = list.child(row);
        }
        let progress = self.hub.progress;
        let popup_w = (if bar.is_some() {
            BAR_MENU_WIDTH
        } else {
            CONTEXT_MENU_WIDTH
        })
        .min((width - 2. * MENU_EDGE).max(0.));
        let left = if bar.is_some() {
            f32::from(at.x)
                .min((width - popup_w - MENU_EDGE).max(MENU_EDGE))
                .max(MENU_EDGE)
        } else {
            place_context_axis(f32::from(at.x), popup_w, width, MENU_EDGE)
        };
        let travel = (top - MENU_EDGE).min(8.) * (1. - progress);
        let mut popup = self
            .glass_surface(p.elevated, crate::view::R_LG)
            .absolute()
            .flex()
            .flex_col()
            .opacity(progress)
            .top(px(top - travel))
            .left(px(left))
            .w(px(popup_w))
            .max_h(px(popup_max_h))
            .p(px(4.))
            .occlude()
            .border_1()
            .border_color(rgba(p.edge))
            .shadow_lg()
            .child(header)
            .child(list);
        if let Some(err) = error {
            popup = popup.child(
                div()
                    .flex_none()
                    .mx(px(4.))
                    .mt(px(4.))
                    .pt(px(5.))
                    .pb(px(3.))
                    .px(px(4.))
                    .max_h(px((error_h - 4.).max(0.)))
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(rgb(p.error))
                    .child(err.to_owned()),
            );
        }
        popup
    }
}

#[cfg(test)]
mod tests {
    use super::{Cmd, Item, Op, filter_commands, scroll_row};
    use crate::bindings::Bindings;

    #[test]
    fn palette_prefers_exact_shortcuts_and_resolves_remapped_keys() {
        let mut keys = Bindings::default();
        let rows = |keys: &Bindings| {
            [Cmd::NewTerminal, Cmd::SaveCopy, Cmd::Save]
                .map(|id| Item::new(id.title(), "file", Op::Command(id)).key(keys.command_hint(id)))
        };
        let hits = filter_commands(rows(&keys), " Ctrl＋S ");
        assert_eq!(hits.len(), 1);
        assert!(matches!(hits[0].op, Op::Command(Cmd::Save)));
        keys.assign(Cmd::Save as usize, "q", false, false).unwrap();
        let hits = filter_commands(rows(&keys), "save Ctrl+Q");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].hint, "Ctrl+Q");
        assert!(matches!(hits[0].op, Op::Command(Cmd::Save)));
    }

    #[test]
    fn palette_deduplicates_by_id_and_preserves_context_and_confirmation_guards() {
        let rows = [
            Item::new("显示侧栏", "sidebar", Op::Command(Cmd::Sidebar))
                .line()
                .when(false)
                .when(true),
            Item::new("隐藏侧栏", "sidebar", Op::Command(Cmd::Sidebar)),
            Item::new("侧栏", "trash", Op::ForgetProjects(String::new())),
            Item::new("侧栏", "trash", Op::Cancel).destructive(),
        ];
        let hits = filter_commands(rows, "侧栏");
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].enabled && !hits[0].separator);

        let broadcast_row = || {
            [Item::new("同步输入（分屏终端）", "terminal", Op::Broadcast)
                .key("Ctrl+Alt+S")
                .when(true)]
        };
        assert_eq!(filter_commands(broadcast_row(), "同步输入").len(), 1);
        assert_eq!(filter_commands(broadcast_row(), "ctrl+alt+s").len(), 1);
    }

    #[test]
    fn keyboard_navigation_counts_separators_but_not_fixed_headers() {
        let entry = || Item::new("action", "code", Op::Cancel);
        let rows = [entry(), entry().line().when(false), entry(), entry().line()];
        assert_eq!(scroll_row(&rows, 0), 0);
        assert_eq!(scroll_row(&rows, 2), 3);
        assert_eq!(scroll_row(&rows, 3), 5);
    }

    #[test]
    fn folder_context_menu_disables_hub_text_input() {
        use super::{Hub, Menu, Page};
        use gpui::Point;
        use std::path::PathBuf;

        let mut hub = Hub {
            page: Page::Menu {
                kind: Menu::RemoteFolder {
                    host: "box".into(),
                    path: "/repo/sub".into(),
                    name: "sub".into(),
                },
                at: Point::default(),
            },
            ..Hub::default()
        };
        assert!(!hub.accepts_text_input());

        hub.page = Page::Menu {
            kind: Menu::LocalFolder {
                relative: PathBuf::from("src/view"),
                name: "view".into(),
            },
            at: Point::default(),
        };
        assert!(!hub.accepts_text_input());
    }

    #[test]
    fn context_menu_flips_and_clamps_inside_viewport() {
        use super::{MENU_EDGE, place_context_axis};
        // Normal placement opens down/right from pointer.
        assert_eq!(place_context_axis(100., 200., 800., MENU_EDGE), 100.);
        // Near bottom/right edge flips cleanly above/left of pointer.
        assert_eq!(place_context_axis(750., 200., 800., MENU_EDGE), 550.);
        // Extreme edge clamps inside viewport margin.
        assert_eq!(place_context_axis(798., 200., 800., MENU_EDGE), 592.);
        assert_eq!(place_context_axis(-20., 200., 800., MENU_EDGE), MENU_EDGE);
        // Short viewport where menu fits overall clamps without clipping.
        assert_eq!(place_context_axis(180., 250., 300., MENU_EDGE), 42.);
        // Menu taller than viewport starts at top/left margin.
        assert_eq!(place_context_axis(180., 450., 300., MENU_EDGE), MENU_EDGE);
    }

    #[test]
    fn menu_scroll_max_height_subtracts_outer_chrome_header_and_error() {
        use super::{BAR_HEADER, MENU_CHROME, MENU_EDGE, menu_scroll_max_height};
        let scroll = menu_scroll_max_height(400., 36., BAR_HEADER, 29.);
        assert_eq!(
            scroll,
            400. - 36. - MENU_EDGE - MENU_CHROME - BAR_HEADER - 29.
        );
        // Never underflows in tiny viewports.
        assert_eq!(menu_scroll_max_height(60., 36., BAR_HEADER, 29.), 0.);
    }
}
