use super::*;

impl Workspace {
    pub(super) fn bar_menu_rows(&self, section: usize) -> Vec<Item> {
        use Item as I;
        let tab = self.tabs.get(self.active);
        let code = matches!(tab.map(|t| &t.content), Some(Content::Code(_)));
        let shell = matches!(tab.map(|t| &t.content), Some(Content::Shell(_)));
        let split = self.split.is_some();
        let many = self.tabs.len() > 1;
        let item = |title, glyph, action| self.menu_action_item(title, glyph, action);
        let command = |id| self.menu_command(id);
        let fixed = |label| self.menu_fixed_hint(label);

        match section {
            0 => vec![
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
            1 => {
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
            2 => vec![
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
            3 => vec![
                self.menu_sidebar_item(),
                self.menu_minimap_item(),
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
            4 => vec![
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
                self.menu_broadcast_item(),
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
            _ => {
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
}
