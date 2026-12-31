use super::*;

impl Workspace {
    pub(super) fn surface_menu_rows(&self) -> Vec<Item> {
        use Item as I;
        let tab = self.tabs.get(self.active);
        let code = matches!(tab.map(|t| &t.content), Some(Content::Code(_)));
        let item = |title, glyph, action| self.menu_action_item(title, glyph, action);
        let command = |id| self.menu_command(id);
        let fixed = |label| self.menu_fixed_hint(label);

        if code {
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
                    rows.push(item("查找引用", "link", Action::References).key(fixed("Shift+F12")));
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
                self.menu_minimap_item().line(),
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
        } else {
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
                self.menu_broadcast_item(),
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
    }
}
