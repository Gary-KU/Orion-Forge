//! Shared picker and single-field prompts. Protocol-specific forms live in session_dialog.
use super::*;

impl Workspace {
    pub(super) fn picker_view(
        &self,
        p: &picker::Picker,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let total = p.len();
        let base = p.selected / 6 * 6;
        let trust = matches!(
            &p.items,
            picker::Choices::Trust(_) | picker::Choices::Launch(_)
        );
        let mut menu = div()
            .bg(rgb(skin.elevated))
            .p_2()
            .shadow_md()
            .rounded(px(9.))
            .border_1()
            .border_color(rgba(skin.edge));
        let details = match &p.items {
            picker::Choices::Trust(prompt) => {
                Some((["服务", "目录"].as_slice(), prompt.paths().to_vec()))
            }
            picker::Choices::Launch(request) => Some((
                ["调试器", "程序", "断点"].as_slice(),
                request.paths().to_vec(),
            )),
            _ => None,
        };
        if let Some((labels, paths)) = details {
            menu = menu.child(
                div()
                    .px_2()
                    .py_1()
                    .whitespace_normal()
                    .line_height(px(18.))
                    .text_color(rgb(skin.warn))
                    .child(p.title()),
            );
            for (i, path) in paths.into_iter().enumerate() {
                menu = menu.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .rounded_md()
                        .bg(rgb(skin.canvas))
                        .px_2()
                        .py_1()
                        .mb_1()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(skin.secondary))
                                .child(labels[i]),
                        )
                        .child(
                            div()
                                .id(("trust-path", i))
                                .flex_1()
                                .min_w_0()
                                .max_h(px(if compact { 34. } else { 51. }))
                                .overflow_y_scroll()
                                .child(div().w_full().whitespace_normal().child(path)),
                        ),
                );
            }
        } else {
            menu = menu.child(
                div()
                    .flex()
                    .px_2()
                    .items_center()
                    .h(px(32.))
                    .gap_2()
                    .justify_between()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(rgb(skin.accent))
                            .child(p.title()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(skin.secondary))
                            .child(format!("{} / {}    Esc", p.selected + 1, total)),
                    ),
            );
        }
        let files = matches!(&p.items, picker::Choices::Files { .. });
        if files {
            let mut tools = div()
                .flex()
                .flex_wrap()
                .px_2()
                .items_center()
                .gap_2()
                .min_h(px(28.));
            for (id, key, title) in [
                (0, "u", "上传 U"),
                (1, "r", "刷新 R"),
                (2, "n", "新建 N"),
                (3, "s", self.file_worker.sort_label()),
                (5, "f", "远程搜索 F"),
                (4, "d", "断开 D"),
            ] {
                tools = tools.child(
                    div()
                        .id(("file-tool", id as usize))
                        .cursor_pointer()
                        .text_color(rgb(skin.secondary))
                        .hover(|s| s.text_color(rgb(skin.primary)))
                        .child(title)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.picker_key(key, cx);
                        })),
                );
            }
            menu = menu.child(tools);
        }
        for i in base..(base + 6).min(total) {
            let editable = matches!(&p.items,picker::Choices::Files{entries,..} if i>0 && !entries[i-1].is_dir);
            let (name, detail) = p.label(i);
            menu = menu.child(
                div()
                    .id(("choice", i))
                    .h(px(32.))
                    .px_2()
                    .flex()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .rounded_md()
                    .bg(if p.selected == i {
                        rgba(skin.soft)
                    } else {
                        rgb(skin.elevated)
                    })
                    .hover(|s| s.bg(rgb(skin.hover)))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(trust, |d| {
                                d.whitespace_normal()
                                    .text_size(px(12.))
                                    .line_height(px(15.))
                            })
                            .child(name),
                    )
                    .when(editable, |d| {
                        d.child(
                            div()
                                .id(("edit-file", i))
                                .rounded_md()
                                .px_2()
                                .flex_none()
                                .text_color(rgb(skin.secondary))
                                .hover(|s| s.bg(rgb(skin.active)))
                                .child("编辑")
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&s.focus);
                                    s.edit_remote(i, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(skin.accent))
                            .text_size(px(11.))
                            .child(detail),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.pick(i, cx);
                    })),
            );
        }
        menu.child(
            div()
                .pt_1()
                .px_2()
                .text_color(rgb(skin.secondary))
                .text_size(px(11.))
                .child(if trust {
                    "滚轮查看路径    ↑ ↓ 选择    Enter 确认    Esc 取消"
                } else if files {
                    "↑ ↓ 选择    Enter 下载或进入目录    E 编辑    L 日志"
                } else {
                    "↑ ↓ 选择    PgUp / PgDn 翻页    Enter 确认"
                }),
        )
    }
    pub(crate) fn overlay(&self, room: f32, top: f32, panel: Div) -> Div {
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px((top - self.motion.overlay_y().round()).max(0.)))
            .occlude()
            .bg(rgba((self.theme.palette().canvas << 8) | 0x62))
            .child(panel.w(px(overlay_width(room))))
    }

    pub(crate) fn prompt_input(
        &self,
        p: &Prompt,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let focus = self.focus.clone();
        let entity = cx.entity();
        let empty = p.value.is_empty() && self.marked.is_empty();
        let text = if empty {
            hint.to_owned()
        } else {
            format!("{}{}", p.value, self.marked)
        };
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: text.len(),
                    font: font(fonts::mono()),
                    color: rgb(if empty { skin.secondary } else { skin.primary }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    text.into(),
                    px(fonts::FIELD_SIZE),
                    &[run],
                    None,
                );
                // Input is append-only. Keep the tail visible and anchor the OS
                // candidate window to the actual glyph advance, even in split view.
                let advance = if empty { px(0.) } else { line.width };
                let inset = (advance + px(2.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let caret = Bounds::new(
                    point(x + advance, bounds.top() + px(1.)),
                    size(px(1.5), px(H - 2.)),
                );
                let origin = point(if empty { x + px(3.) } else { x }, bounds.top());
                let _ = line.paint(origin, px(H), window, cx);
                window.paint_quad(fill(caret, rgb(skin.accent)));
                entity.update(cx, |s, _| s.ime = caret);
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .w_full()
        .h(px(H));

        div()
            .flex()
            .items_center()
            .bg(rgb(skin.canvas))
            .border_1()
            .border_color(rgb(if p.field_error().is_some() {
                skin.error
            } else {
                skin.accent
            }))
            .rounded(px(6.))
            .h(px(40.))
            .px(px(12.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, _| w.focus(&s.focus)),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().child(field))
    }

    pub(super) fn prompt_view(&self, p: &Prompt, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let (glyph, label, hint, submit) = match &p.mode {
            Mode::Restore(_) => ("layout", "合并已保存的本地布局？保留当前标签", "", "合并"),
            Mode::Keys
            | Mode::Appearance
            | Mode::Hub
            | Mode::Switch(_)
            | Mode::Quick(_)
            | Mode::SerialLog(_)
            | Mode::SerialTools(_)
            | Mode::Publish(_) => {
                unreachable!("custom review panel")
            }
            Mode::Replace(_) => (
                "upload",
                "原位保存并保留备份",
                "输入大写 SAVE 后确认",
                "保存原文件",
            ),
            Mode::Intel(_) => ("code", "发送当前文档给远程语言服务？", "", "本次允许"),
            Mode::Index(req) => req.labels(),
            Mode::Upload(..) => ("upload", "上传到私有目录？若目标存在将停止", "", "上传"),
            Mode::DropUpload(offer) if offer.authorizing() => {
                ("upload", "允许写入挂载项目？", "", "仅本次上传")
            }
            Mode::DropUpload(_)
                if p.value.starts_with('/')
                    && self.desk().is_some_and(|d| {
                        d.scope.as_ref().is_some_and(|scope| {
                            scope.root().starts_with('/') && scope.resolve_ft(&p.value).is_some()
                        })
                    }) =>
            {
                (
                    "upload",
                    "挂载项目 · 核对后需单独授权",
                    "远程路径，含文件名",
                    "核对路径",
                )
            }
            Mode::DropUpload(_) => ("upload", "确认 SFTP 上传", "远程路径，含文件名", "确认上传"),
            Mode::Mkdir(_) => ("folder", "新建远程目录", "仅输入一级目录名", "新建"),
            Mode::AgentSearch(_) => ("search", "远程搜索", "输入搜索内容", "搜索"),
            Mode::AddSsh => (
                "star",
                "收藏 SSH",
                "名称 | user@host:port | 可选分组",
                "收藏",
            ),
            Mode::AddSftp => (
                "star",
                "收藏 SFTP",
                "名称 | user@host:port | 可选分组",
                "收藏",
            ),
            Mode::FilterProfiles => (
                "search",
                "筛选收藏会话",
                "名称、分组、主机或协议",
                "保留筛选",
            ),
            Mode::DeleteProfile => ("trash", "移除本地收藏？", "", "移除"),
            Mode::ConfirmFollow => ("link", "跟随 SSH 目录变化？", "", "启用跟随"),
            Mode::RemoteDirectory { .. } => (
                "folder",
                "核对远程项目",
                "~ 或 ~/projects/demo",
                "核对并打开",
            ),
            Mode::Browse => ("folder", "浏览 SFTP", "user@host:port", "浏览"),
            Mode::Connect(_) => unreachable!("handled by session_dialog"),
            Mode::Sftp => ("transfer", "连接 SFTP", "user@host:port", "连接"),
            Mode::GitFilter(true) => (
                "folder",
                "提交路径",
                "相对路径，如 drivers/gpu/drm，留空清除",
                "筛选",
            ),
            Mode::GitFilter(false) => ("search", "搜索提交", "标题、作者或 SHA，留空清除", "搜索"),
            Mode::Search => ("search", "全文搜索", "输入关键词，留空列出文件", "搜索"),
            Mode::Hex { .. } => ("code", "发送原始字节", "41 42 0D", "发送"),
            Mode::EnableFt(_) => ("terminal", "仅在可信 Bash 的空提示符下启用", "", "发送命令"),
            Mode::ConfirmFtProject(_) => ("folder", "信任并记住这个远程项目？", "", "授权并打开"),
            Mode::Paste(_) if p.raw_paste() => {
                ("terminal", "换行可能立即执行命令", "", "按原文发送")
            }
            Mode::Paste(_) => ("terminal", "确认粘贴到当前终端？", "", "括号粘贴"),
            Mode::Discard => ("file", "是否放弃未保存的修改？", "", "放弃修改"),
            Mode::ReloadLocal(_) => ("file", "从磁盘重新加载？", "", "放弃修改并重载"),
        };
        let note = match &p.mode {
            Mode::ReloadLocal(_) => Some(
                "重新加载将丢弃未保存的修改和撤销记录。按 Esc 取消并保留当前内容，可先另存副本。",
            ),
            Mode::DropUpload(offer) => Some(offer.note()),
            Mode::ConfirmFtProject(_) => Some(
                "仅记住此 SSH 主机和实际项目目录的读取权限。更换主机或目录需重新授权。Esc 取消。",
            ),
            Mode::EnableFt(_) => {
                Some("先完成 SSH 登录，确认没有正在运行的程序。仅本次会话生效，不修改启动文件。")
            }
            Mode::Paste(_) if p.raw_paste() => Some(
                "未检测到括号粘贴。按原文发送会保留所有换行，可能逐行执行。仅在确认执行时按 Ctrl+Enter。",
            ),
            Mode::Paste(_) => {
                Some("终端已启用括号粘贴。换行统一为 LF，不追加回车。目标程序仍可能执行命令。")
            }
            Mode::Replace(_) => Some(
                "Linux 上的 forge-remote-agent 将再次比对原文，原子交换并保留隐藏备份。仅用于可信私有项目。",
            ),
            Mode::Intel(req) => Some(req.consent()),
            Mode::Index(req) => Some(req.note()),
            Mode::AgentSearch(_) => Some("将通过 SSH 启动 ~/.local/bin/forge-remote-agent"),
            Mode::ConfirmFollow => Some(
                "仅在当前终端和远程侧栏可见时，使用现有 SFTP 连接读取下方目录及子目录列表。离开范围后停止。",
            ),
            Mode::RemoteDirectory { reported: true, .. } => {
                Some("确认后记住此主机和项目的读取权限。登录根目录仅供浏览。Ctrl+U 清空")
            }
            Mode::RemoteDirectory { .. } => {
                Some("可输入绝对路径或 ~/项目。软链接将先核对真实目录。Ctrl+U 清空")
            }
            Mode::Browse => Some("需要已知主机与公钥"),
            Mode::AddSsh | Mode::AddSftp => {
                Some("可选择已有分组，或在地址后加 | RK3566/开发板。最多三级。")
            }
            Mode::FilterProfiles => Some("空格分隔多个条件。Ctrl+U 清空，Esc 取消。"),
            Mode::Hex { .. } => Some("按 Enter 或点击发送将直接发送原始字节，不转换换行。"),
            _ => None,
        };
        let target = match &p.mode {
            Mode::Hex { .. } => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::DropUpload(offer) => Some(offer.summary(&p.value)),
            Mode::ConfirmFtProject(req) => Some(format!("SFTP    {}", req.host())),
            Mode::Paste(_) | Mode::EnableFt(_) => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::Replace(review) => Some(review.file.label()),
            Mode::Index(req) => Some(req.target()),
            Mode::RemoteDirectory { host, .. } => Some(format!("SFTP    {host}")),
            Mode::Mkdir(panel) | Mode::AgentSearch(panel) => match &panel.items {
                picker::Choices::Files { host, dir, .. } => {
                    Some(format!("目标   {host}   ·   {dir}"))
                }
                _ => None,
            },
            _ => None,
        };
        let input = if p.editable() {
            self.prompt_input(p, hint, cx)
        } else {
            let value = match &p.mode {
                Mode::Paste(_) => board::preview(&p.value),
                Mode::Discard => "确认后将关闭文件".to_owned(),
                _ => p.value.clone(),
            };
            div().bg(rgb(skin.canvas)).rounded(px(6.)).p_3().child(
                div()
                    .id("prompt-summary")
                    .max_h(px(88.))
                    .overflow_y_scroll()
                    .child(div().w_full().whitespace_normal().child(value)),
            )
        };
        let mount_consent = p.mount_consent();
        let tool_confirmation = p.tool_confirmation();
        let reload = matches!(p.mode, Mode::ReloadLocal(_));
        let paste = matches!(p.mode, Mode::Paste(_));
        let raw_paste = p.raw_paste();
        let shortcut = if tool_confirmation {
            "点击"
        } else if mount_consent {
            "Ctrl+Shift+Enter"
        } else if raw_paste
            || matches!(
                p.mode,
                Mode::DropUpload(_) | Mode::ConfirmFtProject(_) | Mode::ReloadLocal(_)
            )
        {
            "Ctrl+Enter"
        } else {
            "Enter"
        };
        let mut actions = div().flex().justify_end().gap_2();
        for (key, title, shortcut, primary) in [
            ("escape", "取消", "Esc", false),
            ("enter", submit, shortcut, true),
        ] {
            actions = actions.child(
                div()
                    .id(key)
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(12.))
                    .gap(px(9.))
                    .cursor_pointer()
                    .rounded(px(5.))
                    .text_color(rgb(if primary { skin.canvas } else { skin.secondary }))
                    .when(primary, |d| {
                        d.bg(rgb(skin.primary))
                            .hover(|s| s.opacity(0.9))
                            .active(|s| s.opacity(0.78))
                    })
                    .when(!primary, |d| {
                        d.hover(move |s| s.bg(rgb(skin.hover)).text_color(rgb(skin.primary)))
                            .active(move |s| s.bg(rgb(skin.active)))
                    })
                    .child(title)
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(11.))
                            .opacity(0.8)
                            .child(shortcut),
                    )
                    .on_click(cx.listener(move |s, click: &gpui::ClickEvent, w, cx| {
                        // A stale callback or the second half of a double-click
                        // on the path check must not accept the new write grant.
                        if primary
                            && (mount_consent
                                != s.prompt.as_ref().is_some_and(Prompt::mount_consent)
                                || tool_confirmation
                                    != s.prompt.as_ref().is_some_and(Prompt::tool_confirmation)
                                || reload
                                    != matches!(
                                        s.prompt.as_ref().map(|p| &p.mode),
                                        Some(Mode::ReloadLocal(_))
                                    )
                                || paste
                                    != matches!(
                                        s.prompt.as_ref().map(|p| &p.mode),
                                        Some(Mode::Paste(_))
                                    )
                                || raw_paste != s.prompt.as_ref().is_some_and(Prompt::raw_paste)
                                || ((mount_consent || tool_confirmation || reload || paste)
                                    && click.click_count() != 1))
                        {
                            return;
                        }
                        w.focus(&s.focus);
                        s.prompt_key(key, cx);
                    })),
            );
        }
        let hex = matches!(p.mode, Mode::Hex { .. });
        div()
            .flex()
            .flex_col()
            .gap(px(if hex { 8. } else { 14. }))
            .bg(rgb(skin.elevated))
            .p(px(18.))
            .rounded(px(if hex { R_XL } else { 9. }))
            .when(!hex, |d| {
                d.shadow_md().border_1().border_color(rgba(skin.edge))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(15.))
                    .line_height(px(21.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::icons::icon(glyph, 18., skin.accent))
                    .child(div().flex_1().min_w_0().child(label)),
            )
            .when_some(note, |d, text| {
                d.child(
                    div()
                        .text_color(rgb(if matches!(p.mode, Mode::Hex { .. }) {
                            skin.warn
                        } else {
                            skin.secondary
                        }))
                        .line_height(px(18.))
                        .child(text.to_owned()),
                )
            })
            .when_some(target, |d, path| {
                d.child(
                    div()
                        .id("prompt-target")
                        .max_h(px(36.))
                        .overflow_y_scroll()
                        .text_color(rgb(skin.secondary))
                        .line_height(px(18.))
                        .child(div().w_full().whitespace_normal().child(path)),
                )
            })
            .child(input)
            .when_some(self.hex_history(p, cx), |d, choices| d.child(choices))
            .when_some(p.field_error(), |d, error| {
                d.child(
                    div()
                        .text_color(rgb(skin.error))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child(error.to_owned()),
                )
            })
            .when(matches!(p.mode, Mode::AddSsh | Mode::AddSftp), |d| {
                d.child(self.profile_group_choices(p, cx))
            })
            .when(matches!(p.mode, Mode::FilterProfiles), |d| {
                d.child(self.profile_matches())
            })
            .child(actions)
    }
}
