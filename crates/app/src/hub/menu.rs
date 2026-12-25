use super::*;

const HEADINGS: [&str; 6] = ["会话", "文件", "编辑", "查看", "窗口", "工具"];

pub(super) struct Item {
    title: &'static str,
    glyph: &'static str,
    hint: String,
    pub(super) op: Op,
    pub(super) enabled: bool,
    separator: bool,
    danger: bool,
}
impl Item {
    fn new(title: &'static str, glyph: &'static str, op: Op) -> Self {
        Self {
            title,
            glyph,
            op,
            hint: String::new(),
            enabled: true,
            separator: false,
            danger: false,
        }
    }
    fn when(mut self, b: bool) -> Self {
        self.enabled = b;
        self
    }
    fn key(mut self, key: impl Into<String>) -> Self {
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

impl Workspace {
    pub(crate) fn smoke_symbol_menu(&mut self, name: &str, cx: &mut Context<Self>) {
        assert_eq!(self.desk().unwrap().host, "fixture");
        let row = self
            .menu_items(&Menu::Surface(None))
            .into_iter()
            .find(|item| item.title == name)
            .unwrap();
        assert!(row.enabled, "{name}: {}", row.hint);
        self.open_menu(Menu::Surface(None), Point::default(), cx);
        self.hub_action(row.op, cx);
        assert!(
            matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Index(_))),
            "{name} · {}",
            self.status
        );
        assert!(self.operation.is_none());
    }

    pub(crate) fn open_menu(&mut self, kind: Menu, at: Point<Pixels>, cx: &mut Context<Self>) {
        let first = self
            .menu_items(&kind)
            .iter()
            .position(|item| item.enabled)
            .unwrap_or(0);
        self.show_hub(Page::Menu { kind, at }, String::new(), cx);
        self.hub.menu_index = first;
    }
    pub(super) fn menu_items(&self, kind: &Menu) -> Vec<Item> {
        use Item as I;
        let item = |title, glyph, action| I::new(title, glyph, Op::Action(action));
        let tab = self.tabs.get(self.active);
        let code = matches!(tab.map(|t| &t.content), Some(Content::Code(_)));
        let shell = matches!(tab.map(|t| &t.content), Some(Content::Shell(_)));
        let split = self.split.is_some();
        let many = self.tabs.len() > 1;
        let key = |i| self.keys.label(i);
        match kind {
            Menu::Minimap => vec![
                I::new("隐藏代码缩略图", "sidebar", Op::Minimap)
                    .key(self.keys.hint("Ctrl+Shift+M")),
                I::new(
                    if self.sidebar_hidden {
                        "显示侧栏"
                    } else {
                        "隐藏侧栏"
                    },
                    "sidebar",
                    Op::Sidebar,
                )
                .key(key(5))
                .line(),
            ],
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
                    rows.push(item("转到定义", "arrow", Action::Definition).key("F12"));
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
                        rows.push(item("查找引用", "link", Action::References).key("Shift+F12"));
                    }
                };
                if selection {
                    rows.extend([
                        item("复制", "copy", Action::Copy).key("Ctrl+C"),
                        I::new("剪切", "cut", Op::Cut).key("Ctrl+X"),
                        I::new("粘贴", "clipboard", Op::Paste).key("Ctrl+V").line(),
                    ]);
                    if on_symbol {
                        push_symbol_items(&mut rows);
                        rows.last_mut().unwrap().separator = true;
                    } else {
                        rows.push(I::new("全选", "select", Op::SelectText).key("Ctrl+A"));
                        rows.push(
                            I::new("跳转到行", "arrow", Op::GotoLine)
                                .key(self.keys.hint("Ctrl+G"))
                                .line(),
                        );
                    }
                } else if on_symbol {
                    push_symbol_items(&mut rows);
                    rows.last_mut().unwrap().separator = true;
                    rows.extend([
                        I::new("粘贴", "clipboard", Op::Paste).key("Ctrl+V"),
                        I::new("全选", "select", Op::SelectText).key("Ctrl+A"),
                        I::new("跳转到行", "arrow", Op::GotoLine)
                            .key(self.keys.hint("Ctrl+G"))
                            .line(),
                    ]);
                } else {
                    rows.extend([
                        I::new("粘贴", "clipboard", Op::Paste).key("Ctrl+V"),
                        I::new("全选", "select", Op::SelectText).key("Ctrl+A"),
                        I::new("跳转到行", "arrow", Op::GotoLine)
                            .key(self.keys.hint("Ctrl+G"))
                            .line(),
                    ]);
                }
                rows.extend([
                    I::new(
                        if self.minimap_hidden {
                            "显示代码缩略图"
                        } else {
                            "隐藏代码缩略图"
                        },
                        "panel",
                        Op::Minimap,
                    )
                    .key(self.keys.hint("Ctrl+Shift+M"))
                    .line(),
                    item("打开 Git Graph", "git", Action::GitGraph).key("Ctrl+Shift+G"),
                    item("查看当前文件提交历史", "git", Action::GitHistory).when(code),
                    item("在关联终端中定位", "terminal", Action::SwitchPeer)
                        .key(key(3))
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
                    item("复制", "copy", Action::Copy).key("Ctrl+Shift+C"),
                    I::new("粘贴", "clipboard", Op::Paste).key("Ctrl+Shift+V"),
                    I::new("查找输出", "search", Op::FindOutput).key("Ctrl+Alt+F"),
                    I::new("清屏", "panel", Op::Clear).line(),
                    I::new(
                        if stamped {
                            "隐藏时间戳"
                        } else {
                            "显示时间戳"
                        },
                        "clock",
                        Op::Timestamps,
                    )
                    .when(shell.is_some()),
                    item("会话日志", "panel", Action::SerialLog)
                        .key("Ctrl+Alt+L")
                        .when(self.can_session_log()),
                    I::new("左右分屏", "split", Op::Split(false)),
                    I::new("上下分屏", "stack", Op::Split(true)),
                    I::new(
                        if self.broadcast_input {
                            "关闭同步输入"
                        } else {
                            "同步输入（分屏终端）"
                        },
                        "terminal",
                        Op::Broadcast,
                    )
                    .key("Ctrl+Alt+S")
                    .when(self.broadcast_input || self.broadcast_shell_count() >= 2),
                    item("打开远程目录", "folder", Action::OpenRemote)
                        .key(key(2))
                        .line()
                        .when(self.desk().is_some()),
                    item("Git Graph · 当前目录", "git", Action::GitGraph)
                        .key("Ctrl+Shift+G")
                        .when(self.desk().is_some()),
                    item("远端开发工具", "code", Action::DevTools)
                        .key("Ctrl+Shift+I")
                        .when(self.desk().is_some()),
                ]
            }
            Menu::Device(d, false) => vec![
                I::new("编辑参数", "pencil", Op::EditDevice(d.clone()))
                    .when(self.can_edit_device()),
                I::new("刷新设备配置", "clock", Op::RefreshDevices).when(self.can_edit_device()),
                I::new("删除配置…", "trash", Op::ConfirmDeviceRemoval(d.clone()))
                    .when(self.can_edit_device())
                    .destructive(),
            ],
            Menu::Device(d, true) => vec![
                I::new("取消", "arrow", Op::Cancel),
                I::new("确认删除配置", "trash", Op::RemoveDevice(d.clone()))
                    .when(self.can_edit_device())
                    .destructive(),
            ],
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
                item("新建终端", "terminal", self.new_terminal()).key(key(0)),
                item("新建会话 · SSH", "server", Action::Ssh),
                item("本地 Shell", "terminal", Action::ShellDialog),
                I::new("新建 SSH 主机", "plus", Op::Edit(None)).line(),
                I::new("管理 SSH 主机", "sliders", Op::Directory(false)),
                item("我的收藏", "star", Action::Favorites),
                item("远程文件", "folder", Action::Browse).line(),
                item("传输队列", "transfer", Action::Transfers),
                item("串口", "plug", Action::Serial),
                item("Telnet", "globe", Action::Telnet),
            ],
            Menu::Bar(1) => vec![
                item("打开文件", "file", Action::Open).key(key(1)),
                item("打开项目", "folder", Action::Folder),
                item("打开远程项目", "cloud", Action::OpenRemote).key(key(2)),
                item("保存", "upload", Action::Save)
                    .when(code)
                    .key(key(9))
                    .line(),
                item("另存副本", "copy", Action::SaveCopy)
                    .when(code)
                    .key(key(10)),
                I::new("从磁盘重新加载", "clock", Op::ReloadLocal)
                    .when(self.can_reload())
                    .key(self.reload_key()),
                item("关闭标签", "close", Action::Close)
                    .when(tab.is_some())
                    .key(key(8))
                    .line(),
            ],
            Menu::Bar(2) => vec![
                item("复制终端选区或屏幕", "copy", Action::Copy).when(shell),
                item("查找", "search", Action::Find)
                    .when(code)
                    .key("Ctrl+F"),
                item(
                    "项目搜索",
                    "search",
                    if self.section == Section::Remote {
                        Action::RemoteSearch
                    } else {
                        Action::Search
                    },
                )
                .key(key(7)),
                item("代码补全", "code", Action::Complete).when(code).line(),
                item("转到定义", "arrow", Action::Definition).when(code),
                item("查找引用", "link", Action::References).when(code),
            ],
            Menu::Bar(3) => vec![
                I::new(
                    if self.sidebar_hidden {
                        "显示侧栏"
                    } else {
                        "隐藏侧栏"
                    },
                    "sidebar",
                    Op::Sidebar,
                )
                .key(key(5)),
                I::new(
                    if self.minimap_hidden {
                        "显示代码缩略图"
                    } else {
                        "隐藏代码缩略图"
                    },
                    "panel",
                    Op::Minimap,
                )
                .key(self.keys.hint("Ctrl+Shift+M")),
                item("切换标签", "copy", Action::Switch)
                    .when(tab.is_some())
                    .key(key(4)),
                item("终端与代码", "code", Action::SwitchPeer)
                    .when(self.peer_index().is_some())
                    .key(key(3)),
                I::new("外观与快捷键", "sliders", Op::Settings)
                    .key(key(12))
                    .line(),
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
                    .when(split)
                    .key("Ctrl+Alt+→"),
                I::new(
                    if self.maximized {
                        "还原窗格"
                    } else {
                        "最大化窗格"
                    },
                    "window",
                    Op::Maximize,
                )
                .when(split)
                .key("Ctrl+Alt+Enter"),
                I::new("收起当前窗格", "close", Op::Detach).when(split),
                I::new("单栏", "merge", Op::Single).line().when(split),
                I::new("终端与代码", "split", Op::Preset(false)),
                I::new("嵌入式三格", "layout", Op::Preset(true)),
                I::new("上一个标签", "up", Op::Cycle(true))
                    .when(many)
                    .line(),
                I::new("下一个标签", "down", Op::Cycle(false))
                    .when(many)
                    .key(key(11)),
                item("保存工作区布局", "layout", Action::SaveLayout).line(),
                item("恢复工作区布局", "clock", Action::RestoreLayout),
                item("记住此 SSH 项目布局", "layout", Action::RememberBoard)
                    .line()
                    .when(self.board_desk().is_some()),
                item("恢复此 SSH 项目布局", "clock", Action::RestoreBoard)
                    .when(self.board_desk().is_some()),
            ],
            Menu::Bar(_) => vec![
                I::new("快捷命令", "terminal", Op::Commands).key("Ctrl+Shift+K"),
                I::new(
                    if self.shortcut_rail && self.right_expanded() {
                        "收起快捷键速查"
                    } else {
                        "快捷键速查"
                    },
                    "bolt",
                    Op::ShortcutRail,
                ),
                I::new(
                    if self.right_tools && self.right_expanded() && !self.shortcut_rail {
                        "收起会话工具栏"
                    } else {
                        "展开会话工具栏"
                    },
                    "panel",
                    Op::RightTools,
                ),
                item("打开 Git Graph", "git", Action::GitGraph).key("Ctrl+Shift+G"),
                item("查看当前文件提交历史", "git", Action::GitHistory).when(code),
                item("Git 状态", "git", Action::Git),
                item("远端开发工具", "code", Action::DevTools)
                    .key("Ctrl+Shift+I")
                    .when(self.tool_desk_index().is_some()),
                item("ADB Shell", "bolt", Action::Adb),
                item("十六进制发送", "code", Action::Hex).when(shell),
                I::new("远程编辑指南", "code", Op::Guide)
                    .key("Ctrl+F1")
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
                item("启动设置", "terminal", Action::Welcome),
                item("更新与反馈", "globe", Action::Support),
                I::new("设置", "sliders", Op::Settings).key(key(12)),
            ],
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
        let head = matches!(kind, Menu::Host(_) | Menu::Device(..));
        let bar = match kind {
            Menu::Bar(i) => Some(*i),
            _ => None,
        };
        let h = items.len() as f32 * 26.
            + items.iter().filter(|x| x.separator).count() as f32 * 7.
            + 10.
            + if head { 52. } else { 0. }
            + if bar.is_some() { 40. } else { 0. };
        let mut list = div()
            .id("menu-scroll")
            .overflow_y_scroll()
            .max_h(px(height - 26.));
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
                let on = j == current;
                strip = strip.child(
                    div()
                        .id(("menu-heading", j))
                        .flex_1()
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::view::R_SM + 1.))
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
            list = list.child(strip);
        }
        if let Menu::Device(device, deleting) = kind {
            list = list.child(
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
            list = list.child(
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
                .h(px(26.))
                .items_center()
                .rounded(px(crate::view::R_SM))
                .px(px(8.))
                .gap(px(7.))
                .text_size(px(12.5))
                .text_color(rgb(ink))
                .child(icon(
                    item.glyph,
                    13.5,
                    if item.enabled && !item.danger {
                        p.secondary
                    } else {
                        ink
                    },
                ))
                .child(div().flex_1().child(item.title))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(p.muted))
                        .child(item.hint),
                );
            if item.enabled {
                row = row
                    .cursor_pointer()
                    .when(i == self.hub.menu_index, |d| d.bg(rgb(p.active)))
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
        div()
            .absolute()
            .top(px(f32::from(at.y).min(height - h - 6.).max(6.)))
            .left(px(f32::from(at.x)
                .min(width - if bar.is_some() { 288. } else { 240. })
                .max(6.)))
            .w(px(if bar.is_some() { 280. } else { 232. }))
            .p(px(4.))
            .occlude()
            .rounded(px(crate::view::R_MD))
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.hairline))
            .shadow_lg()
            .child(list)
    }
}
