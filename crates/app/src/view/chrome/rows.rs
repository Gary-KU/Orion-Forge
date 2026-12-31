use super::*;

impl Workspace {
    pub(super) fn open_rows(
        &self,
        mut side: Div,
        filtered: Option<&[usize]>,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = filtered.map_or(self.tabs.len(), <[usize]>::len);
        if count == 0 {
            return side;
        }
        let p = self.theme.palette();
        side = side.child(
            div()
                .flex_none()
                .h(px(SESSION_HEADER))
                .flex()
                .items_center()
                .justify_between()
                .px(px(16.))
                .pt(px(17.))
                .pb(px(7.))
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child("已打开")
                .child(
                    div()
                        .font_family(fonts::mono())
                        .child(self.paint.tab_names.numbers[count - 1].clone()),
                ),
        );
        let rows = self.paint.motion.session_rows(count);
        let spacer = |n: usize| div().flex_none().h(px(n as f32 * SESSION_ROW));
        if rows.start > 0 {
            side = side.child(spacer(rows.start));
        }
        let remaining = count - rows.end;
        let digits = self.paint.tab_names.numbers[self.tabs.len() - 1].len();
        for pos in rows {
            let i = filtered.map_or(pos, |indices| indices[pos]);
            let t = &self.tabs[i];
            let active = i == self.active;
            let mark = &self.paint.tab_names.marks.rows[i];
            let (disconnected, waiting, quick_action) = match &t.content {
                Content::Shell(sh) => {
                    let is_serial = sh.term.serial_config().is_some();
                    let disconnected = sh.term.serial_state()
                        == Some(forge_terminal::SerialState::Disconnected)
                        || (!is_serial && sh.term.exited());
                    let waiting = sh.term.serial_reconnecting();
                    let reconnectable = if is_serial {
                        !sh.term.exited()
                    } else {
                        sh.reconnect.is_some()
                    };
                    let action = if disconnected && reconnectable {
                        Some(("open-tab-reconnect", "session-reconnect", "重新连接会话", true))
                    } else if !disconnected && !waiting {
                        Some(("open-tab-disconnect", "session-disconnect", "断开会话", false))
                    } else {
                        None
                    };
                    (disconnected, waiting, action)
                }
                _ => (false, false, None),
            };
            let has_quick_action = quick_action.is_some();
            let status_badge = if disconnected {
                Some(("已断开", p.muted))
            } else if waiting {
                Some(("重连中", p.warn))
            } else {
                None
            };
            let show_protocol = status_badge.is_none();
            let show_split = i != self.active && self.visible().contains(&Some(i));
            let has_meta = (show_protocol && mark.serial.is_some())
                || show_split
                || status_badge.is_some()
                || t.dirty();
            let group_name: SharedString = format!("open-tab-row-{i}").into();
            let name = &self.paint.tab_names.side[i];
            let title = match &mark.serial {
                Some(port) if *name == port.name => port.side.clone(),
                _ => name.clone(),
            };
            side = side.child(
                div()
                    .id(("open-tab", i))
                    .group(group_name.clone())
                    .when(self.paint.tab_names.groups.group(i).is_some(), |d| {
                        d.on_drag(self.tab_drag(i, true), tab_groups::Preview::start)
                    })
                    .on_drop(self.upload_drop(i, cx))
                    .flex_none()
                    .flex()
                    .relative()
                    .h(px(SESSION_ROW))
                    .mx(px(8.))
                    .px(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .cursor_pointer()
                    .rounded(px(R_SM))
                    .when(!active, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                    .when(active, |d| d.bg(rgba(p.soft)))
                    .when(self.prefs.hide_numbers, |d| {
                        if let Content::Code(_) = &t.content
                            && let Some(badge) = file_icons::badge_for_palette(&t.name, p)
                        {
                            d.child(file_icons::render_badge(badge, 18.))
                        } else {
                            d.child(icon(
                                mark.glyph,
                                crate::icons::IconSize::Control,
                                mark.color(p),
                            ))
                        }
                    })
                    .when(!self.prefs.hide_numbers, |d| {
                        if let Content::Code(_) = &t.content
                            && let Some(badge) = file_icons::badge_for_palette(&t.name, p)
                        {
                            d.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .w(px(fonts::ordinal_width(digits).round()))
                                            .flex()
                                            .justify_end()
                                            .font_family(fonts::mono())
                                            .text_size(px(fonts::ORDINAL_SIZE))
                                            .text_color(rgb(if active {
                                                p.accent
                                            } else {
                                                p.secondary
                                            }))
                                            .child(self.paint.tab_names.numbers[i].clone()),
                                    )
                                    .child(file_icons::render_badge(badge, 16.)),
                            )
                        } else {
                            d.child(session_prefix(
                                self.paint.tab_names.numbers[i].clone(),
                                digits,
                                if active { p.accent } else { p.secondary },
                                mark.glyph,
                                mark.color(p),
                            ))
                        }
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(fonts::mono())
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_color(rgb(if disconnected { p.secondary } else { p.primary }))
                            .child(title),
                    )
                    .when(has_meta, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(8.))
                                .when(has_quick_action, |d| {
                                    d.group_hover(group_name.clone(), |d| d.opacity(0.))
                                })
                                .when_some(
                                    mark.serial.as_ref().filter(|_| show_protocol),
                                    |d, port| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .text_color(rgb(p.secondary))
                                                .text_size(px(11.))
                                                .child(port.protocol.clone()),
                                        )
                                    },
                                )
                                .when(show_split, |d| {
                                    d.child(icon(
                                        "split",
                                        crate::icons::IconSize::Control,
                                        p.secondary,
                                    ))
                                })
                                .when_some(status_badge, |d, (label, color)| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(div().size(px(5.)).rounded_full().bg(rgb(color)))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(color))
                                                    .whitespace_nowrap()
                                                    .child(label),
                                            ),
                                    )
                                })
                                .when(status_badge.is_none() && t.dirty(), |d| {
                                    d.child(div().size(px(5.)).rounded_full().bg(rgb(p.warn)))
                                }),
                        )
                    })
                    .when_some(quick_action, |d, (id, glyph, tip, reconnect)| {
                        d.child(
                            div()
                                .id((id, i))
                                .absolute()
                                .right(px(6.))
                                .top(px((SESSION_ROW - 20.) * 0.5))
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(px(20.))
                                .rounded(px(forge_ui::R_XS))
                                .cursor_pointer()
                                .opacity(0.)
                                .group_hover(group_name.clone(), |d| d.opacity(1.))
                                .hover(move |d| d.bg(rgb(p.active)))
                                .child(icon(glyph, crate::icons::IconSize::Marker, p.secondary))
                                .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                                    d.tooltip(move |_, cx| {
                                        cx.new(|_| FindHint {
                                            text: tip.into(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_, _, _, cx| {
                                        cx.stop_propagation();
                                    }),
                                )
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&s.focus);
                                    if reconnect {
                                        s.reconnect_session(i, cx);
                                    } else {
                                        s.disconnect_session(i, cx);
                                    }
                                })),
                        )
                    })
                    .map(|button| {
                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.select_session(i);
                            cx.notify();
                        })
                    }),
            );
        }
        side.when(remaining > 0, |d| d.child(spacer(remaining)))
    }
    pub(super) fn command_height(&self) -> f32 {
        if self.prefs.dense { 32. } else { 35. }
    }

    pub(super) fn session_rows(&self, side: Div, cx: &mut Context<Self>) -> Div {
        let quick = "Ctrl+Shift+T";
        let remote = self.desk().is_some();
        // Keep original tab indices for selection, drag/drop, and keyboard ordinals.
        let filtered = self.drawer_query().map(|_| {
            self.tabs
                .iter()
                .enumerate()
                .filter_map(|(i, tab)| {
                    let (kind, host) = match &tab.content {
                        Content::Shell(s) => match &s.reconnect {
                            Some(c) => (
                                if s.desk.is_some() { "SSH" } else { "远程" },
                                c.destination.as_str(),
                            ),
                            None => ("本机", ""),
                        },
                        Content::Code(_) => ("编辑器", ""),
                        Content::Graph(_) => ("Git Graph", ""),
                    };
                    self.drawer_matches(&[&tab.name, kind, host]).then_some(i)
                })
                .collect::<Vec<_>>()
        });
        let count = filtered.as_ref().map_or(self.tabs.len(), Vec::len);
        let mut side = self.open_rows(side, filtered.as_deref(), cx);
        let mut top = if count == 0 {
            0.
        } else {
            SESSION_HEADER + SESSION_ROW * count as f32
        };
        if remote && self.drawer_matches(&["打开远程项目"]) {
            side = side.child(self.button(
                92,
                "打开远程项目".into(),
                "Ctrl+Shift+E",
                Action::OpenRemote,
                cx,
            ));
            top += self.command_height();
        }

        if remote && self.drawer_matches(&["远端开发工具", "clangd", "Java", "Ctags", "代理"])
        {
            side = side.child(self.button(
                97,
                "远端开发工具".into(),
                "Ctrl+Shift+I",
                Action::DevTools,
                cx,
            ));
            top += self.command_height();
        }
        side = self.host_rows(side, &mut top, self.command_height(), cx);
        side = self.device_rows(side, &mut top, self.command_height(), cx);
        side = self.profile_rows(side, &mut top, self.command_height(), cx);
        // Groups below the visible tabs should add height without allocating
        // action labels, hover states, icons and callbacks every frame.
        let visible = self.paint.motion.session_viewport();
        let mut group =
            |mut list: Div, title: &'static str, items: &[(usize, &str, &'static str, Action)]| {
                const HEADING: f32 = 45.;
                let items = items.iter().filter(|(_, label, hint, action)| {
                    let alias = if matches!(action, Action::Cmd) {
                        "CMD"
                    } else {
                        ""
                    };
                    self.drawer_matches(&[title, label, hint, alias])
                });
                let count = items.clone().count();
                if count == 0 {
                    return list;
                }
                let height = HEADING + self.command_height() * count as f32;
                let y = top;
                top += height;
                if top <= visible.start || y >= visible.end {
                    return list.child(div().h(px(height)).flex_none());
                }
                list = list.child(self.header(title).h(px(HEADING)));
                for (id, label, hint, action) in items {
                    list = list.child(self.button(*id, (*label).into(), hint, action.clone(), cx));
                }
                list
            };
        side = group(
            side,
            "本机",
            &[
                (135, "新建会话", "Shell", Action::ShellDialog),
                (
                    1,
                    "命令提示符",
                    if self.powershell { "" } else { quick },
                    Action::Cmd,
                ),
                (
                    2,
                    "PowerShell",
                    if self.powershell { quick } else { "" },
                    Action::PowerShell,
                ),
            ],
        );
        side = group(
            side,
            "远程",
            &[
                (6, "SSH 连接", "", Action::Ssh),
                (
                    19,
                    "远程文件",
                    if remote { "SFTP" } else { "Ctrl+Shift+E" },
                    Action::Browse,
                ),
                (21, "传输队列", "", Action::Transfers),
            ],
        );
        side = group(
            side,
            "会话管理",
            &[
                (16, "我的收藏", "", Action::Favorites),
                (17, "收藏 SSH", "", Action::AddSsh),
                (18, "收藏 SFTP", "", Action::AddSftp),
            ],
        );
        if self.drawer_matches(&["重新连接"])
            && matches!(self.tabs.get(self.active).map(|t| &t.content), Some(Content::Shell(s)) if s.term.exited() && s.reconnect.is_some())
        {
            side = side.child(self.button(24, "重新连接".into(), "新标签", Action::Reconnect, cx));
        } else if top == 0. {
            side = side.child(self.header("没有匹配的会话或主机"));
        }
        side
    }
    pub(super) fn project_rows(&self, mut side: Div, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        side = side.child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(2.))
                .child(self.header("文件与目录"))
                .child(self.button(54, "打开项目".into(), "", Action::Folder, cx))
                .child(self.button(55, "打开文件".into(), "Ctrl+O", Action::Open, cx))
                .child(self.button(56, "全文搜索".into(), "Ctrl+Shift+F", Action::Search, cx))
                .child(self.button(57, "Git 状态".into(), "", Action::Git, cx)),
        );
        if self.project.has_tree {
            side = side.child(
                div()
                    .flex_none()
                    .pt(px(8.))
                    .child(self.tree_switch("返回文件树", cx)),
            );
        } else if self.project.hits.is_empty() && !self.project.searched {
            side = side.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .mx(px(16.))
                    .mt(px(14.))
                    .pt(px(12.))
                    .gap(px(4.))
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .child(
                        div()
                            .text_size(px(forge_ui::TEXT_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.secondary))
                            .child("尚未打开本地项目"),
                    )
                    .child(
                        div()
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .line_height(px(17.))
                            .text_color(rgb(p.secondary))
                            .child("打开文件夹后可在此浏览文件树与搜索结果"),
                    ),
            );
        }
        if !self.project.hits.is_empty() || self.project.searched {
            // The worker caps results at 100; say so instead of implying an exact total.
            let count = match self.project.hits.len() {
                n if n >= 100 => "100+".to_owned(),
                n => n.to_string(),
            };
            side = side
                .child(
                    div()
                        .flex_none()
                        .h(px(1.))
                        .mx(px(16.))
                        .mt(px(10.))
                        .mb(px(4.))
                        .bg(rgba(p.hairline)),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .px(px(16.))
                        .h(px(34.))
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(p.secondary))
                        .child(format!("搜索结果  ·  {count}"))
                        .child(
                            div()
                                .id("clear-hits")
                                .min_w(px(CONTROL))
                                .h(px(forge_ui::metrics::HIT_COMPACT))
                                .px_2()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(R_SM))
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                .active(move |d| d.bg(rgb(p.active)))
                                .child("清除")
                                .map(|button| {
                                    self.panel_button(button, false, cx, |s, _, w, cx| {
                                        w.focus(&s.focus);
                                        s.project.hits.clear();
                                        s.project.searched = false;
                                        cx.notify();
                                    })
                                }),
                        ),
                );
            if self.project.hits.is_empty() {
                side = side.child(
                    div()
                        .flex_none()
                        .px(px(16.))
                        .py(px(6.))
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(p.secondary))
                        .child("无匹配结果"),
                );
            }
            for (i, hit) in self.project.hits.iter().enumerate() {
                side = side.child(self.search_hit(i, hit, cx));
            }
        }
        side
    }
    pub(super) fn tree_switch(
        &self,
        title: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        div()
            .id("tree-switch")
            .flex()
            .flex_none()
            .mx(px(8.))
            .px(px(10.))
            .h(px(32.))
            .gap(px(8.))
            .items_center()
            .rounded(px(R_SM))
            .border_1()
            .border_color(rgba(p.hairline))
            .text_size(px(forge_ui::TEXT_META))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.secondary))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon("panel", crate::icons::IconSize::Small, p.secondary))
            .child(title)
            .map(|button| {
                self.panel_button(button, false, cx, |s, _, w, cx| {
                    w.focus(&s.focus);
                    s.project.show_tree = !s.project.show_tree;
                    cx.notify();
                })
            })
    }
    pub(super) fn tool_rows(&self, mut side: Div, cx: &mut Context<Self>) -> Div {
        if self.debugger.active() {
            side = side.child(self.debug_panel(cx));
        }
        match self.tabs.get(self.active).map(|tab| &tab.content) {
            Some(Content::Code(ed)) => {
                let remote = ed.origin.remote().is_some();
                side = side
                    .child(self.header(if remote {
                        "远程文件"
                    } else {
                        "本地文件"
                    }))
                    .child(self.button(8, "保存".into(), "Ctrl+S", Action::Save, cx))
                    .child(self.button(23, "另存副本".into(), "Ctrl+Shift+S", Action::SaveCopy, cx))
                    .when(remote, |d| {
                        d.child(self.button(
                            208,
                            "检查远程更改…".into(),
                            "",
                            Action::ReviewRemote,
                            cx,
                        ))
                        .child(self.button(
                            44,
                            "打开所在目录".into(),
                            "SFTP",
                            Action::RemoteParent,
                            cx,
                        ))
                    })
                    .child(self.button(11, "关闭文件".into(), "Ctrl+Shift+W", Action::Close, cx))
                    .child(self.header("代码编辑与导航"))
                    .child(self.button(9, "文件内查找".into(), "Ctrl+F", Action::Find, cx))
                    .child(self.button(20, "代码补全".into(), "Ctrl Space", Action::Complete, cx))
                    .child(self.button(22, "转到定义".into(), "F12", Action::Definition, cx))
                    .child(self.button(26, "查找引用".into(), "⇧ F12", Action::References, cx))
                    .child(if self.can_navigate(false) {
                        self.button(25, "返回上一位置".into(), "Alt ←", Action::Back, cx)
                            .into_any_element()
                    } else {
                        let p = self.theme.palette();
                        div()
                            .id(("command", 25usize))
                            .flex()
                            .flex_none()
                            .h(px(self.command_height()))
                            .mx(px(8.))
                            .px(px(8.))
                            .gap(px(11.))
                            .items_center()
                            .rounded(px(R_MD))
                            .opacity(0.45)
                            .child(icon("arrow", crate::icons::IconSize::Control, p.secondary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child("返回上一位置"),
                            )
                            .when(self.rail_width() >= ICONS + 200., |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(rgb(p.secondary))
                                        .child(
                                            self.keys
                                                .visible_hint("Alt ←", self.key_context())
                                                .unwrap_or_default()
                                                .replace("Shift+", "⇧ ")
                                                .replace('+', " "),
                                        ),
                                )
                            })
                            .into_any_element()
                    });
                if !remote && !self.debugger.active() {
                    let lines = self.debugger.lines(ed);
                    let mark = if lines
                        .binary_search(&((ed.doc.cursor().0 + 1) as u32))
                        .is_ok()
                    {
                        "移除当前断点"
                    } else {
                        "设置断点"
                    };
                    side = side
                        .child(self.header("本地调试"))
                        .child(self.button(39, mark.into(), "F9", Action::Breakpoint, cx))
                        .when(!lines.is_empty(), |d| {
                            d.child(self.button(
                                45,
                                format!("清除全部 · {}", lines.len()),
                                "⇧ F9",
                                Action::ClearBreakpoints,
                                cx,
                            ))
                        })
                        .child(self.button(40, "选择程序并调试".into(), "F5", Action::Debug, cx));
                }
            }
            Some(Content::Shell(_)) => {
                side = side
                    .child(self.header("当前终端"))
                    .child(self.button(10, "复制选区或屏幕".into(), "Ctrl ⇧ C", Action::Copy, cx))
                    .child(self.button(15, "十六进制发送".into(), "HEX", Action::Hex, cx))
                    .child(self.button(11, "关闭终端".into(), "Ctrl+Shift+W", Action::Close, cx));
            }
            Some(Content::Graph(_)) => {
                side = side.child(self.header("Git 历史")).child(self.button(
                    11,
                    "关闭标签".into(),
                    "Ctrl+Shift+W",
                    Action::Close,
                    cx,
                ));
            }
            None => {}
        }

        if let Some(shell) = self.desk_index() {
            side = side.child(self.header("远程会话"));
            if self.peer_index().is_some() {
                let label = if shell == self.active {
                    "返回代码"
                } else {
                    "切到终端"
                };
                side = side.child(self.button(
                    94,
                    label.into(),
                    "Ctrl+Shift+J",
                    Action::SwitchPeer,
                    cx,
                ));
            }
            side = side.child(self.button(
                97,
                "远端开发工具".into(),
                "Ctrl+Shift+I",
                Action::DevTools,
                cx,
            ));
        }

        side = side.child(self.header("窗口与布局")).child(self.button(
            59,
            "新窗口".into(),
            "",
            Action::NewWindow,
            cx,
        ));
        // A pinned terminal stays visible. Split only merges the upper panes
        // in this layout, so a single editor has nothing to merge.
        let split = match self.project_terminal() {
            Some(_) if self.visible_all()[2].is_some() => Some("合并上方窗格"),
            Some(_) => None,
            None if self.split.is_some() => Some("合并视图"),
            None if !self.tabs.is_empty() => Some("左右分屏"),
            None => None,
        };
        if let Some(label) = split {
            side = side.child(self.button(60, label.into(), "", Action::Split, cx));
        }
        side.child(self.button(61, "保存布局".into(), "", Action::SaveLayout, cx))
            .child(self.button(62, "恢复布局".into(), "", Action::RestoreLayout, cx))
            .child(self.header("新建连接"))
            .child(self.button(6, "SSH 连接".into(), "", Action::Ssh, cx))
            .child(self.button(7, "SFTP 终端".into(), "", Action::Sftp, cx))
            .child(self.button(13, "串口".into(), "COM", Action::Serial, cx))
            .child(self.button(14, "Telnet".into(), "明文", Action::Telnet, cx))
            .child(self.button(58, "ADB Shell".into(), "", Action::Adb, cx))
    }
}
