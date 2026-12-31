//! Shared picker and single-field prompts. Protocol-specific forms live in session_dialog.
use super::*;

fn paste_preview(text: &str) -> String {
    const MAX_LINES: usize = 40;
    let cleaned = text.replace("\r\n", "\n").replace('\r', "\n");
    if cleaned.split('\n').nth(8).is_none() {
        return board::preview(text);
    }
    let notice = if text.chars().any(forge_terminal::forbidden_paste_char) {
        "已阻止不安全控制符"
    } else {
        "请核对发送内容"
    };
    let mut lines = cleaned.split('\n');
    let mut snippet = Vec::new();
    for (i, line) in lines.by_ref().take(MAX_LINES).enumerate() {
        let mut chars = line.chars();
        let part: String = chars
            .by_ref()
            .take(120)
            .flat_map(char::escape_debug)
            .collect();
        snippet.push(format!(
            "{:02}   {}{}",
            i + 1,
            part,
            if chars.next().is_some() { "…" } else { "" }
        ));
    }
    let more = lines.count();
    let count = snippet.len() + more;
    if more > 0 {
        snippet.push(format!("… 还有 {more} 行"));
    }
    format!(
        "{} 字节 · {} 行 · {notice}\n{}",
        text.len(),
        count,
        snippet.join("\n")
    )
}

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
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(relative(1.))
            .bg(rgb(skin.elevated))
            .p_2()
            .shadow_md()
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(skin.edge));
        let mut body = div()
            .id("picker-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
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
                    .flex_none()
                    .px_2()
                    .py_1()
                    .whitespace_normal()
                    .line_height(px(18.))
                    .text_color(rgb(skin.warn))
                    .child(p.title()),
            );
            for (i, path) in paths.into_iter().enumerate() {
                body = body.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_start()
                        .gap_2()
                        .rounded(px(R_SM))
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
                    .flex_none()
                    .px_2()
                    .items_center()
                    .h(px(32.))
                    .gap_2()
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(rgb(skin.primary))
                            .child(p.title()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(skin.secondary))
                            .child(format!(
                                "{} / {}    Esc",
                                if total == 0 {
                                    0
                                } else {
                                    p.selected.min(total - 1) + 1
                                },
                                total
                            )),
                    ),
            );
        }
        let files = matches!(&p.items, picker::Choices::Files { .. });
        if files {
            let mut tools = div()
                .flex()
                .flex_none()
                .flex_wrap()
                .px_2()
                .items_center()
                .gap_2()
                .min_h(px(28.));
            for (id, key, title) in [
                (0, "u", "上传 U"),
                (1, "r", "刷新 R"),
                (2, "n", "新建 N"),
                (3, "s", self.jobs.file_worker.sort_label()),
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
        let is_transfers = matches!(&p.items, picker::Choices::Transfers(_));
        let transfers_waiting = match &p.items {
            picker::Choices::Transfers(rows) => {
                rows.get(p.selected).is_some_and(|r| r.state == "等待中")
            }
            _ => false,
        };
        if is_transfers && total == 0 {
            body = body.child(
                div()
                    .id("transfers-empty")
                    .flex_none()
                    .py_6()
                    .px_4()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(crate::icons::icon(
                        "transfer",
                        crate::icons::IconSize::Feature,
                        skin.secondary,
                    ))
                    .child(
                        div()
                            .text_size(px(forge_ui::TEXT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(skin.primary))
                            .child("当前没有进行中或历史传输任务"),
                    )
                    .child(
                        div()
                            .text_size(px(forge_ui::TEXT_META))
                            .text_color(rgb(skin.secondary))
                            .child("拖入文件到远程面板即可上传"),
                    ),
            );
        }
        for i in base..(base + 6).min(total) {
            let selected = p.selected == i;
            let editable = matches!(&p.items,picker::Choices::Files{entries,..} if i>0 && !entries[i-1].is_dir);
            let cancel_id = match &p.items {
                picker::Choices::Transfers(rows) => {
                    rows.get(i).filter(|r| r.state == "等待中").map(|r| r.id)
                }
                _ => None,
            };
            let (name, raw_detail) = p.label(i);
            let detail = match &p.items {
                picker::Choices::Files { entries, .. } if i > 0 => {
                    if let Some(item) = entries.get(i - 1) {
                        if item.is_dir {
                            "打开".into()
                        } else {
                            format!("{}  ↓", crate::transfer::format_bytes(item.size))
                        }
                    } else {
                        raw_detail
                    }
                }
                _ => raw_detail,
            };
            let detail_color = match &p.items {
                picker::Choices::Transfers(rows) => rows
                    .get(i)
                    .map_or(skin.secondary, |r| crate::transfer::state_color(r.state, skin)),
                _ => skin.accent,
            };
            let primary_content = if trust {
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_normal()
                    .text_size(px(forge_ui::TEXT_META))
                    .line_height(px(15.))
                    .text_color(rgb(skin.primary))
                    .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(name)
            } else {
                let split: Option<(String, Option<String>)> = match &p.items {
                    picker::Choices::Definitions(_) => {
                        let (leaf, parent) = crate::quick::split_leaf_parent(&name);
                        Some((leaf.to_owned(), parent.map(str::to_owned)))
                    }
                    picker::Choices::RemoteHits(results) => {
                        results.report.hits.get(i).map(|hit| {
                            let (leaf, parent) = crate::quick::split_leaf_parent(&hit.path);
                            let primary = format!("{leaf}:{}", hit.line);
                            let secondary = match parent {
                                Some(dir) if !hit.preview.is_empty() => {
                                    format!("{dir}  ·  {}", hit.preview)
                                }
                                Some(dir) => dir.to_owned(),
                                None => hit.preview.clone(),
                            };
                            (
                                primary,
                                (!secondary.is_empty()).then_some(secondary),
                            )
                        })
                    }
                    picker::Choices::Symbols(results) => {
                        results.hits.items.get(i).map(|hit| {
                            let (leaf, parent) = crate::quick::split_leaf_parent(&hit.path);
                            let primary = if results.hits.source
                                != forge_remote_agent::index::Provider::Ctags
                                && !hit.signature.is_empty()
                            {
                                hit.signature.clone()
                            } else {
                                hit.name.clone()
                            };
                            let location = match parent {
                                Some(dir) => format!("{leaf}:{}  ·  {dir}", hit.line),
                                None => format!("{leaf}:{}", hit.line),
                            };
                            (primary, Some(location))
                        })
                    }
                    _ => None,
                };
                if let Some((leaf, parent)) = split {
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .overflow_hidden()
                        .child(
                            div()
                                .min_w_0()
                                .when(parent.is_some(), |d| d.max_w(relative(0.62)))
                                .when(parent.is_none(), |d| d.flex_1())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(rgb(skin.primary))
                                .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                                .child(leaf),
                        )
                        .when_some(parent, |d, dir| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(forge_ui::TEXT_META))
                                    .text_color(rgb(skin.secondary))
                                    .child(dir),
                            )
                        })
                } else {
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(rgb(skin.primary))
                        .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                        .child(name)
                }
            };
            body = body.child(
                div()
                    .id(("choice", i))
                    .flex_none()
                    .h(px(32.))
                    .px_2()
                    .flex()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .rounded(px(R_SM))
                    .border_1()
                    .when(selected, |d| {
                        d.bg(rgba(skin.soft))
                            .border_color(rgba((skin.accent << 8) | 0x99))
                    })
                    .when(!selected, |d| {
                        d.bg(rgb(skin.elevated))
                            .border_color(rgba(0))
                            .hover(move |s| s.bg(rgb(skin.hover)))
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(px(3.))
                            .h(px(16.))
                            .rounded_full()
                            .bg(if selected {
                                rgb(skin.accent)
                            } else {
                                rgba(0)
                            }),
                    )
                    .child(primary_content)
                    .when(editable, |d| {
                        d.child(
                            div()
                                .id(("edit-file", i))
                                .rounded(px(R_SM))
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
                    .when_some(cancel_id, |d, id| {
                        d.child(
                            div()
                                .id(("cancel-transfer", i))
                                .rounded(px(R_SM))
                                .px_2()
                                .flex_none()
                                .text_color(rgb(skin.secondary))
                                .hover(|s| s.bg(rgb(skin.active)))
                                .child("取消")
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&s.focus);
                                    s.cancel_waiting(id);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_color(rgb(detail_color))
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .when(is_transfers, |d| {
                                d.child(div().size(px(6.)).rounded_full().bg(rgb(detail_color)))
                            })
                            .child(detail),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.pick(i, cx);
                    })),
            );
        }
        menu.child(body).child(
            div()
                .flex_none()
                .pt_1()
                .px_2()
                .text_color(rgb(skin.secondary))
                .text_size(px(forge_ui::TEXT_CAPTION))
                .child(if trust {
                    "滚轮查看路径 · Enter 确认"
                } else if files {
                    "↵ 进入或下载 · E 编辑 · L 日志"
                } else if is_transfers {
                    if total == 0 {
                        "Esc 关闭"
                    } else if transfers_waiting {
                        "↑ ↓ 选择 · Delete 取消等待项 · Esc 关闭"
                    } else {
                        "↑ ↓ 选择 · Esc 关闭"
                    }
                } else {
                    "↑ ↓ 选择 · Enter 确认"
                }),
        )
    }
    fn inline_entry_prompt(&self, p: &Prompt) -> bool {
        if self.panels.sidebar_hidden || self.panels.rail.folded_left {
            return false;
        }
        match &p.mode {
            Mode::NewRemoteEntry { host, .. } => {
                self.panels.section == Section::Remote
                    && self
                        .desk()
                        .is_some_and(|d| d.folder.is_some() && &d.host == host)
            }
            Mode::NewLocalEntry { .. } => {
                self.panels.section == Section::Project
                    && self.project.has_tree
                    && self.project.show_tree
            }
            _ => false,
        }
    }

    pub(crate) fn overlay(&self, room: f32, top: f32, panel: Div) -> Div {
        // Inline tree creation renders in the sidebar without blocking the terminal.
        // Also short-circuit here so composition.rs does not mount an occluding backdrop.
        if self.picker.is_none()
            && self
                .prompt
                .as_ref()
                .is_some_and(|p| self.inline_entry_prompt(p))
        {
            return div().absolute().w_0().h_0();
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px((top - self.paint.motion.overlay_y().round()).max(0.)))
            .pb(px(12.))
            .occlude()
            .bg(rgba(self.theme.palette().modal_scrim()))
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
        let empty = p.value.is_empty() && self.interaction.marked.is_empty();
        let text = if empty {
            hint.to_owned()
        } else {
            format!("{}{}", p.value, self.interaction.marked)
        };
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: text.len(),
                    font: font(fonts::mono()),
                    color: rgb(if empty {
                        skin.secondary
                    } else {
                        skin.primary
                    })
                    .into(),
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
                let origin = point(x, bounds.top());
                let _ = line.paint(origin, px(H), window, cx);
                window.paint_quad(fill(caret, rgb(skin.accent)));
                entity.update(cx, |s, _| s.interaction.ime = caret);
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
            .rounded(px(R_SM))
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
        if self.inline_entry_prompt(p) {
            return div().absolute().w_0().h_0();
        }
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
            Mode::Intel(_) => ("code", "发送当前全文、路径和光标到远端？", "", "本次允许"),
            Mode::Index(req) => req.labels(),
            Mode::DevTools => unreachable!("handled by dev_tools_panel"),
            Mode::GitLink(_) => ("git", "允许 Git Graph 读取这个仓库？", "", "本次只读"),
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
            Mode::NewRemoteEntry { is_dir: true, .. } => {
                ("folder-plus", "新建远程文件夹", "名称或路径，如 a/b/new_dir", "创建")
            }
            Mode::NewRemoteEntry { is_dir: false, .. } => (
                "file-plus",
                "新建远程文件",
                "文件名或路径，如 a/b/helper.cpp",
                "创建",
            ),
            Mode::NewLocalEntry { is_dir: true, .. } => {
                ("folder-plus", "新建文件夹", "名称或路径，如 a/b/new_dir", "创建")
            }
            Mode::NewLocalEntry { is_dir: false, .. } => (
                "file-plus",
                "新建文件",
                "文件名或路径，如 a/b/helper.cpp",
                "创建",
            ),
            Mode::AgentSearch(_) => ("search", "远程搜索", "输入搜索内容", "搜索"),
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
            Mode::DeleteProfile => ("trash", "移除本地收藏？", "", "确认移除"),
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
            Mode::GitFilter(true) => ("folder", "提交路径", "项目内相对路径，留空清除", "筛选"),
            Mode::GitFilter(false) => ("search", "搜索提交", "标题、作者或 SHA，留空清除", "搜索"),
            Mode::Search => ("search", "全文搜索", "输入关键词，留空列出文件", "搜索"),
            Mode::Hex { .. } => ("code", "发送原始字节", "41 42 0D", "发送"),
            Mode::SerialBaud { .. } => (
                "plug",
                "切换串口波特率",
                "例如 921600 / 1000000 / 1500000",
                "切换",
            ),
            Mode::EnableFt(_) => ("terminal", "仅在可信 Bash 的空提示符下启用", "", "发送命令"),
            Mode::ConfirmFtProject(req) if req.for_git() => {
                ("git", "信任并记住当前 SSH 项目？", "", "打开 Git Graph")
            }
            Mode::ConfirmFtProject(_) => ("folder", "信任并记住这个远程项目？", "", "授权并打开"),
            Mode::Paste(_) if p.raw_paste() => {
                ("terminal", "换行可能立即执行命令", "", "按原文发送")
            }
            Mode::Paste(_) => ("terminal", "确认粘贴到当前终端？", "", "括号粘贴"),
            Mode::Discard(_) => ("file", "放弃未保存修改并关闭？", "", "放弃并关闭"),
            Mode::ReloadLocal(_) => ("file", "从磁盘重新加载？", "", "放弃修改并重载"),
        };
        let discard_name = if let Mode::Discard(id) = &p.mode {
            self.tabs.iter().find_map(|tab| {
                matches!(&tab.content, Content::Code(editor)
                    if id.ptr_eq(&std::rc::Rc::downgrade(&editor.read_id)))
                .then_some(tab.name.as_str())
            })
        } else {
            None
        };
        let unsafe_paste = matches!(p.mode, Mode::Paste(_))
            && p.value.chars().any(forge_terminal::forbidden_paste_char);
        let note = match &p.mode {
            Mode::Discard(_) => {
                Some("此操作将永久丢弃未保存修改并关闭文件，请按 Ctrl+Enter 或点击确认")
            }
            Mode::DeleteProfile => Some("移除后需重新添加该收藏，请按 Ctrl+Enter 或点击确认"),
            Mode::ReloadLocal(_) => Some("将丢弃未保存的修改和撤销记录"),
            Mode::DropUpload(offer) => Some(offer.note()),
            Mode::GitLink(_) => {
                Some("请核对 .git 链接指向的目录。文件浏览、搜索、索引均不会获得额外权限。")
            }
            Mode::ConfirmFtProject(req) if req.for_git() => {
                Some("允许读取以下项目文件和 Git 历史，不包含父目录或外置 Git 目录。")
            }
            Mode::ConfirmFtProject(_) => Some("仅读取此主机上的指定项目目录"),
            Mode::EnableFt(_) => Some("仅本次会话生效，不改启动文件"),
            Mode::Paste(_) if unsafe_paste => {
                Some("检测到隐藏或危险控制符，已禁止发送，请按 Esc 取消")
            }
            Mode::Paste(_) if p.raw_paste() => Some("未启用括号粘贴，原文可能逐行执行"),
            Mode::Paste(_) => Some("换行转为 LF，程序仍可能执行命令"),
            Mode::Replace(_) => Some("仅限可信私有项目，复核后原子替换 · 区分大小写，输入不符将关闭且不写入"),
            Mode::Intel(req) => Some(req.consent()),
            Mode::Index(req) => Some(req.note()),
            Mode::AgentSearch(_) => {
                Some("仅搜索当前目录 · 最多 100 项、32 MiB，建议在模块目录中搜索")
            }
            Mode::ConfirmFollow => Some("仅跟随下方目录及子目录，越界停止"),
            Mode::RemoteDirectory { reported: true, .. } => {
                Some("记住项目读取权限，登录目录仅浏览")
            }
            Mode::RemoteDirectory { .. } => Some("支持绝对路径，先核对软链接目标"),
            Mode::Browse => Some("需要已知主机与公钥"),
            Mode::AddSftp => Some("分组最多三级，用 / 分隔"),
            Mode::FilterProfiles => Some("空格分隔条件 · Ctrl+U 清空"),
            Mode::Hex { .. } => Some("发送原始字节，不转换换行"),
            Mode::SerialBaud { .. } => {
                Some("支持常用（921600 MTK · 1000000 · 1500000 RK）及任意 50 – 12000000 波特率")
            }
            Mode::NewRemoteEntry { is_dir: true, .. }
            | Mode::NewLocalEntry { is_dir: true, .. } => {
                if p.value.contains('/') {
                    Some("将自动创建多级父目录")
                } else {
                    Some("支持多级路径，如 drivers/panel/new_panel")
                }
            }
            Mode::NewRemoteEntry { is_dir: false, .. }
            | Mode::NewLocalEntry { is_dir: false, .. } => {
                if p.value.contains('/') {
                    Some("将自动创建多级父目录，不覆盖已有文件")
                } else {
                    Some("支持多级路径，如 src/helper.cpp")
                }
            }
            _ => None,
        };
        let target = match &p.mode {
            Mode::Discard(_) => discard_name.map(|name| format!("文件   {name}")),
            Mode::Hex { .. } => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::SerialBaud { port, current, .. } => {
                Some(format!("串口   {port}  ·  当前 {current}"))
            }
            Mode::DropUpload(offer) => Some(offer.summary(&p.value)),
            Mode::ConfirmFtProject(req) => Some(format!("SFTP    {}", req.host())),
            Mode::Paste(_) | Mode::EnableFt(_) => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::Replace(review) => Some(review.file.label()),
            Mode::GitLink(req) => Some(format!("SSH    {}", req.target())),
            Mode::Index(req) => Some(req.target()),
            Mode::RemoteDirectory { host, .. } => Some(format!("SFTP    {host}")),
            Mode::AgentSearch(origin) => origin
                .target()
                .map(|(host, dir)| format!("目标   {host}   ·   {dir}")),
            Mode::Mkdir(panel) => match &panel.items {
                picker::Choices::Files { host, dir, .. } => {
                    Some(format!("目标   {host}   ·   {dir}"))
                }
                _ => None,
            },
            Mode::NewRemoteEntry { host, dir, .. } => {
                let dir_label = if dir.is_empty() { "~" } else { dir.as_str() };
                Some(format!("目标   {host}:{dir_label}"))
            }
            Mode::NewLocalEntry { dir, .. } => {
                let rel = dir.strip_prefix(&self.cwd).unwrap_or(dir.as_path());
                let label = if rel.as_os_str().is_empty() || rel == std::path::Path::new(".") {
                    let root = self
                        .cwd
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if root.is_empty() {
                        ".".to_owned()
                    } else {
                        root
                    }
                } else {
                    rel.display().to_string().replace('\\', "/")
                };
                Some(format!("目标   {label}"))
            }
            _ => None,
        };
        let input = if p.editable() {
            self.prompt_input(p, hint, cx)
        } else {
            let is_paste = matches!(p.mode, Mode::Paste(_));
            let value = match &p.mode {
                Mode::Paste(_) => paste_preview(&p.value),
                Mode::Discard(_) => match discard_name {
                    Some(name) => format!("将放弃「{name}」中未保存的修改并关闭文件。"),
                    None => "确认后将放弃未保存修改并关闭文件。".to_owned(),
                },
                _ => p.value.clone(),
            };
            div().bg(rgb(skin.canvas)).rounded(px(R_SM)).p_3().child(
                div()
                    .id("prompt-summary")
                    .max_h(px(if p.tool_confirmation() || is_paste {
                        180.
                    } else {
                        88.
                    }))
                    .overflow_y_scroll()
                    .when(is_paste, |d| {
                        d.font_family(fonts::mono())
                            .text_size(px(12.))
                            .line_height(px(18.))
                    })
                    .child(div().w_full().whitespace_normal().child(value)),
            )
        };
        let mount_consent = p.mount_consent();
        let tool_confirmation = p.tool_confirmation();
        let approval = p.approval();
        let reload = matches!(p.mode, Mode::ReloadLocal(_));
        let paste = matches!(p.mode, Mode::Paste(_));
        let destructive = matches!(p.mode, Mode::Discard(_) | Mode::DeleteProfile);
        let raw_paste = p.raw_paste();
        let shortcut = if tool_confirmation {
            "点击"
        } else if mount_consent {
            "Ctrl+Shift+Enter"
        } else if raw_paste
            || destructive
            || matches!(
                p.mode,
                Mode::DropUpload(_) | Mode::ConfirmFtProject(_) | Mode::ReloadLocal(_)
            )
        {
            "Ctrl+Enter"
        } else {
            "Enter"
        };
        let mut actions = div().flex().flex_none().flex_wrap().justify_end().gap_2();
        let line_count = if paste {
            board::split_commands(&p.value).len()
        } else {
            0
        };
        actions = actions.child(
            div()
                .id("escape")
                .flex_none()
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(12.))
                .gap(px(9.))
                .cursor_pointer()
                .rounded(px(R_SM))
                .text_color(rgb(skin.secondary))
                .hover(move |s| s.bg(rgb(skin.hover)).text_color(rgb(skin.primary)))
                .active(move |s| s.bg(rgb(skin.active)))
                .child("取消")
                .child(
                    div()
                        .font_family(fonts::mono())
                        .text_size(px(forge_ui::TEXT_CAPTION))
                        .child("Esc"),
                )
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus);
                    s.prompt_key("escape", cx);
                })),
        );
        if paste && line_count >= 2 {
            actions = actions.child(
                div()
                    .id("paste-by-line")
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(12.))
                    .gap(px(9.))
                    .rounded(px(R_SM))
                    .border_1()
                    .border_color(rgba(skin.edge))
                    .when(unsafe_paste, |d| {
                        d.opacity(0.42).text_color(rgb(skin.muted))
                    })
                    .when(!unsafe_paste, |d| {
                        d.cursor_pointer()
                            .text_color(rgb(skin.primary))
                            .hover(move |s| s.bg(rgb(skin.hover)))
                            .active(move |s| s.bg(rgb(skin.active)))
                            .on_click(cx.listener(|s, click: &gpui::ClickEvent, w, cx| {
                                if click.click_count() != 1 {
                                    return;
                                }
                                w.focus(&s.focus);
                                if s.prompt.as_ref().is_some_and(|prompt| {
                                    prompt
                                        .value
                                        .chars()
                                        .any(forge_terminal::forbidden_paste_char)
                                }) {
                                    return;
                                }
                                if let Some(prompt) = s.prompt.take()
                                    && let Mode::Paste(p) = prompt.mode
                                {
                                    s.confirm_paste_lines(p, &prompt.value, cx);
                                }
                                cx.notify();
                            }))
                    })
                    .child(format!("逐行发送 ({line_count})"))
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(11.))
                            .opacity(0.8)
                            .child("Shift+Enter"),
                    ),
            );
        }
        {
            let (key, title, shortcut, primary) = (
                "enter",
                if paste && line_count >= 2 {
                    "全部发送"
                } else {
                    submit
                },
                shortcut,
                true,
            );
            let on_danger = if skin.is_light() {
                forge_ui::CLOSE_ICON_ON_DANGER
            } else {
                skin.canvas
            };
            let approval = approval.clone();
            actions = actions.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(12.))
                    .gap(px(9.))
                    .rounded(px(R_SM))
                    .when(primary && destructive, |d| {
                        forge_ui::danger_button_style(d, skin.error, on_danger)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(primary && !destructive, |d| {
                        d.bg(rgb(skin.primary)).text_color(rgb(skin.canvas))
                    })
                    .when(!primary, |d| d.text_color(rgb(skin.secondary)))
                    .when(unsafe_paste, |d| d.opacity(0.42))
                    .id(key)
                    .when(!unsafe_paste, |d| {
                        d.cursor_pointer()
                            .when(primary, |d| {
                                d.hover(|s| s.opacity(0.9)).active(|s| s.opacity(0.78))
                            })
                            .when(!primary, |d| {
                                d.hover(move |s| {
                                    s.bg(rgb(skin.hover)).text_color(rgb(skin.primary))
                                })
                                .active(move |s| s.bg(rgb(skin.active)))
                            })
                            .on_click(cx.listener(move |s, click: &gpui::ClickEvent, w, cx| {
                                // A stale callback or the second half of a double-click
                                // on the path check must not accept the new write grant.
                                if primary
                                    && (mount_consent
                                        != s.prompt.as_ref().is_some_and(Prompt::mount_consent)
                                        || tool_confirmation
                                            != s.prompt
                                                .as_ref()
                                                .is_some_and(Prompt::tool_confirmation)
                                        || approval != s.prompt.as_ref().and_then(Prompt::approval)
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
                                        || (paste
                                            && s.prompt.as_ref().is_some_and(|prompt| {
                                                prompt
                                                    .value
                                                    .chars()
                                                    .any(forge_terminal::forbidden_paste_char)
                                            }))
                                        || destructive
                                            != matches!(
                                                s.prompt.as_ref().map(|p| &p.mode),
                                                Some(Mode::Discard(_) | Mode::DeleteProfile)
                                            )
                                        || raw_paste
                                            != s.prompt.as_ref().is_some_and(Prompt::raw_paste)
                                        || ((mount_consent
                                            || tool_confirmation
                                            || reload
                                            || paste
                                            || destructive)
                                            && click.click_count() != 1))
                                {
                                    return;
                                }
                                w.focus(&s.focus);
                                s.prompt_key(key, cx);
                            }))
                    })
                    .child(title)
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(11.))
                            .opacity(0.8)
                            .child(shortcut),
                    ),
            );
        }
        let hex = matches!(p.mode, Mode::Hex { .. });
        let gap = if hex { 8. } else { 12. };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .text_size(px(15.))
            .line_height(px(21.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(crate::icons::icon(
                glyph,
                crate::icons::IconSize::Control,
                if destructive { skin.error } else { skin.accent },
            ))
            .child(div().flex_1().min_w_0().child(label));
        let replace_mismatch = matches!(&p.mode, Mode::Replace(_))
            && !p.value.is_empty()
            && p.value != "SAVE";
        let body = div()
            .flex()
            .flex_col()
            .gap(px(gap))
            .when_some(note, |d, text| {
                let drop_error = matches!(&p.mode, Mode::DropUpload(offer) if offer.note_is_error());
                d.child(
                    div()
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(if unsafe_paste || drop_error {
                            skin.error
                        } else if matches!(p.mode, Mode::Hex { .. }) {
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
                        .max_h(px(40.))
                        .overflow_y_scroll()
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(if matches!(p.mode, Mode::DropUpload(_)) {
                            skin.primary
                        } else {
                            skin.secondary
                        }))
                        .line_height(px(18.))
                        .child(div().w_full().whitespace_normal().child(path)),
                )
            })
            .child(input)
            .when_some(self.hex_history(p, cx), |d, choices| d.child(choices))
            .when_some(
                p.field_error().or_else(|| {
                    (matches!(
                        p.mode,
                        Mode::NewRemoteEntry { .. } | Mode::NewLocalEntry { .. }
                    ) && !self.status.is_empty())
                    .then_some(self.status.as_str())
                }),
                |d, error| {
                    d.child(
                        div()
                            .text_color(rgb(skin.error))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(error.to_owned()),
                    )
                },
            )
            .when(replace_mismatch, |d| {
                d.child(
                    div()
                        .text_color(rgb(skin.error))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child("需精确输入大写 SAVE（不含空格），否则确认后将关闭弹窗且不写入远端"),
                )
            })
            .when(matches!(p.mode, Mode::AddSftp), |d| {
                d.child(self.profile_group_choices(p, cx))
            })
            .when(matches!(p.mode, Mode::FilterProfiles), |d| {
                d.child(self.profile_matches())
            });
        // A confirmation's controls stay reachable even when a long target,
        // command preview or validation message takes several lines.
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(relative(1.))
            .gap(px(gap))
            .bg(rgb(skin.elevated))
            .p(px(14.))
            .rounded(px(R_XL))
            .when(!hex, |d| {
                d.shadow_md().border_1().border_color(rgba(skin.edge))
            })
            .child(header)
            .child(
                div()
                    .id("prompt-body")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(actions)
    }
}
