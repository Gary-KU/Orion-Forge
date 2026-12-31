use super::*;

// Prefer the regular upper-right position. When the selected row runs
// behind it, use the other end of the window, including in split panes.
fn search_space(height: f32, card: f32, band: Option<(f32, f32)>) -> (f32, f32) {
    let bottom = height - 12.;
    let top = 12.;
    let Some((first, last)) = band else {
        return (top, card);
    };
    if first >= top + card + 8. || last + 8. <= top {
        return (top, card);
    }
    let below = (bottom - last - 8.).max(0.);
    let above = (first - 20.).max(0.);
    if below >= card || below >= above {
        let space = below.min(card).max(80.);
        (bottom - space, space)
    } else {
        (12., above.min(card).max(80.))
    }
}

impl Workspace {
    fn selection_band(&self) -> Option<(f32, f32)> {
        let Content::Code(ed) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let (start, end) = ed.doc.selection()?;
        let rows = usize::from(self.grid.1);
        let (first, last) = if self.prefs.wrap {
            let wrap = wrapped::Wrap::new(self.grid, ed.typography(self.prefs.ty));
            let mut selected = wrap
                .visible(ed, rows)
                .enumerate()
                .filter(|(_, row)| (row.line, row.start) < end && (row.line, row.end) > start)
                .map(|(index, _)| index);
            let first = selected.next()?;
            (first, selected.last().unwrap_or(first))
        } else if ed.folding.state.is_empty() {
            if end.0 < ed.top || start.0 >= ed.top + rows {
                return None;
            }
            (
                start.0.saturating_sub(ed.top),
                (end.0 - ed.top).min(rows - 1),
            )
        } else {
            let line_count = ed.doc.line_count();
            let top_doc = ed.folding.state.snap_forward(ed.top, line_count)?;
            let top_vis = ed.folding.state.doc_to_visual(top_doc)?;
            let start_doc = ed.folding.state.snap_forward(start.0, line_count)?;
            let start_vis = ed.folding.state.doc_to_visual(start_doc)?;
            let end_doc = ed.folding.state.snap_backward(end.0);
            let end_vis = ed.folding.state.doc_to_visual(end_doc)?;
            if end_vis < top_vis || start_vis >= top_vis + rows {
                return None;
            }
            (
                start_vis.saturating_sub(top_vis),
                (end_vis - top_vis).min(rows - 1),
            )
        };
        let y = f32::from(self.origin.y);
        let line = f32::from(self.face(self.active).height);
        Some((y + first as f32 * line, y + (last + 1) as f32 * line))
    }
    fn hub_button<S: Into<SharedString>>(
        &self,
        id: usize,
        label: S,
        op: Op,
        accent: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.hub_action_button(id, label, op, accent, false, None, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn hub_action_button<S: Into<SharedString>>(
        &self,
        id: usize,
        label: S,
        op: Op,
        accent: bool,
        danger: bool,
        tab_index: Option<isize>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.theme.palette();
        let on_danger = if p.is_light() {
            forge_ui::CLOSE_ICON_ON_DANGER
        } else {
            p.canvas
        };
        let click_op = op.clone();
        let button = div()
            .h(px(
                if matches!(self.hub.page, Page::Query { .. } | Page::Goto) {
                    26.
                } else {
                    32.
                },
            ))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px(px(
                if matches!(self.hub.page, Page::Query { .. } | Page::Goto) {
                    6.
                } else {
                    12.
                },
            ))
            .rounded(px(crate::view::R_SM))
            .text_size(px(13.))
            .cursor_pointer()
            .when(danger, |d| {
                forge_ui::danger_button_style(d, p.error, on_danger)
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!danger && accent, |d| {
                d.bg(rgb(p.accent))
                    .text_color(rgb(p.canvas))
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!danger && !accent, |d| d.text_color(rgb(p.secondary)))
            .id(("host-action", id))
            .when(danger || accent, |d| d.hover(|d| d.opacity(0.87)))
            .when(!danger && !accent, |d| {
                d.hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            })
            .child(label.into())
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.hub_action(click_op.clone(), cx);
            }));
        if let Some(index) = tab_index {
            let key_op = op;
            button
                .tab_index(index)
                .focus(move |s| {
                    s.border_2()
                        .border_color(rgb(if danger { p.primary } else { p.accent }))
                })
                .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                    let k = e.keystroke.key.as_str();
                    let m = e.keystroke.modifiers;
                    match k {
                        "tab" if !m.control && !m.alt && !m.platform => {
                            if m.shift {
                                w.focus_prev();
                            } else {
                                w.focus_next();
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                        "left" | "right" if !m.modified() => {
                            if k == "left" {
                                w.focus_prev();
                            } else {
                                w.focus_next();
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                        "space" if !e.is_held && !m.modified() => {
                            w.focus(&s.focus);
                            s.hub_action(key_op.clone(), cx);
                            cx.stop_propagation();
                        }
                        "enter" if !e.is_held && !m.modified() => {
                            if !danger {
                                w.focus(&s.focus);
                                s.hub_action(key_op.clone(), cx);
                            }
                            cx.stop_propagation();
                        }
                        "enter" if !e.is_held && m.control && !m.shift && !m.alt && !m.platform => {
                            w.focus(&s.focus);
                            s.hub_action(Op::Submit, cx);
                            cx.stop_propagation();
                        }
                        "escape" => {
                            w.focus(&s.focus);
                            s.hub_action(Op::Cancel, cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }))
        } else {
            button
        }
    }

    pub(super) fn directory_rows(&self, hidden: bool) -> impl Iterator<Item = (usize, &HostEntry)> {
        let q = self
            .prompt
            .as_ref()
            .map(|p| p.value.trim().to_lowercase())
            .unwrap_or_default();
        self.hub.entries.iter().enumerate().filter(move |(_, h)| {
            h.hidden == hidden
                && (q.is_empty()
                    || h.label.to_lowercase().contains(&q)
                    || h.destination.to_lowercase().contains(&q))
        })
    }

    fn directory(&self, hidden: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let count = self.hub.entries.iter().filter(|e| e.hidden).count();
        let mut list = div()
            .id(("host-entries", hidden as usize))
            .track_scroll(&self.hub.directory_scroll)
            .overflow_y_scroll()
            .min_h_0()
            .flex_1();
        let mut empty = true;
        for (i, e) in self.directory_rows(hidden) {
            empty = false;
            let base = 32 + i * 4;
            let mut row = div()
                .id(("entry", i))
                .when(self.hub.directory_id.as_ref() == Some(&e.id), |d| {
                    d.bg(rgb(p.active))
                })
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(if e.destination == e.label { 44. } else { 56. }))
                .px_2()
                .rounded(px(crate::view::R_SM))
                .hover(move |d| d.bg(rgb(p.hover)))
                .child(icon("server", crate::icons::IconSize::Control, p.secondary))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(e.label.clone()),
                        )
                        .when(e.destination != e.label, |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(rgb(p.secondary))
                                    .child(e.destination.clone()),
                            )
                        }),
                )
                .child(div().text_size(px(11.)).text_color(rgb(p.secondary)).child(
                    if !e.imported {
                        "本地"
                    } else if e.modified {
                        "已编辑"
                    } else {
                        "OpenSSH"
                    },
                ));
            if hidden {
                row =
                    row.child(self.hub_button(base, "恢复", Op::Restore(e.id.clone()), false, cx));
            } else {
                for (k, (glyph, op)) in [
                    ("pencil", Op::Edit(Some(e.clone()))),
                    ("trash", Op::Remove(e.clone())),
                ]
                .into_iter()
                .enumerate()
                {
                    row = row.child(
                        div()
                            .id(("row-action", base + k))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(30.))
                            .rounded(px(crate::view::R_SM))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.active)))
                            .child(icon(
                                glyph,
                                crate::icons::IconSize::Control,
                                if k == 0 { p.primary } else { p.error },
                            ))
                            .on_click(cx.listener(move |s, _, _, cx| s.hub_action(op.clone(), cx))),
                    );
                }
            }
            list = list.child(row);
        }
        if empty {
            list = list.child(
                div()
                    .py_6()
                    .text_center()
                    .text_color(rgb(p.secondary))
                    .child(if self.hub.busy {
                        "正在读取…"
                    } else if self
                        .prompt
                        .as_ref()
                        .is_some_and(|p| !p.value.trim().is_empty())
                    {
                        "没有匹配的主机"
                    } else if hidden {
                        "没有已移除的导入主机"
                    } else {
                        "从右上角添加第一台 SSH 主机"
                    }),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.hub_button(
                        2,
                        format!("主机  {}", self.hub.entries.len() - count),
                        Op::Directory(false),
                        !hidden,
                        cx,
                    ))
                    .child(self.hub_button(
                        3,
                        format!("已移除  {count}"),
                        Op::Directory(true),
                        hidden,
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(self.hub_button(4, "刷新", Op::Reload, false, cx))
                    .child(self.hub_button(5, "＋ 新建主机", Op::Edit(None), false, cx)),
            )
            .child(self.hub_field("筛选名称或连接地址", cx))
            .child(list)
    }

    pub(crate) fn hub_overlay(
        &self,
        width: f32,
        height: f32,
        pane: Option<Bounds<Pixels>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let mut root = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center();
        let progress = self.hub.progress;
        let scrim = p.modal_scrim();
        let scrim_rgb = scrim & 0xffff_ff00;
        let scrim_max = (scrim & 0xff) as f32;
        let shade = |alpha: f32| {
            let scaled = if p.is_light() {
                (alpha / 120. * scrim_max * progress).min(112.)
            } else {
                (alpha * progress).min(255.)
            };
            rgba(scrim_rgb | scaled as u32)
        };
        if let Page::History(search) = &self.hub.page {
            return root.bg(shade(136.)).child(
                self.history_panel(search, width, height, cx)
                    .opacity(progress),
            );
        }
        if matches!(self.hub.page, Page::Commands) {
            return root
                .bg(shade(136.))
                .child(self.command_panel(width, height, cx).opacity(progress));
        }
        if matches!(self.hub.page, Page::Guide) {
            return root
                .bg(shade(152.))
                .child(self.ft_guide(width, height, cx).opacity(progress));
        }
        if let Page::Menu { kind, at } = &self.hub.page {
            let shield = div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| {
                        s.close_hub();
                        cx.stop_propagation();
                        cx.notify()
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|s, _, _, cx| {
                        s.close_hub();
                        cx.stop_propagation();
                        cx.notify()
                    }),
                );
            return root
                .bg(shade(54.))
                .child(shield)
                .child(self.popup(kind, *at, width, height, cx));
        }
        if self.hub_route() == crate::focus::Route::EditorTool {
            let b = pane.unwrap_or(Bounds::new(
                point(px(0.), px(0.)),
                size(px(width), px(height)),
            ));
            // Editor tools own only their card. Let the original pointer event
            // reach the file tree, tabs or editor after releasing prompt focus.
            return self.find_bar(b, cx);
        }
        root = root.bg(shade(116.));
        let (title, note, ok, w, h) = match &self.hub.page {
            Page::Hosts | Page::Hidden => ("SSH 主机管理", "仅保存到本机", "", 630., 530.),
            Page::Edit { original, .. } => (
                if original.is_some() {
                    "编辑 SSH 主机"
                } else {
                    "新建 SSH 主机"
                },
                if original.as_ref().is_some_and(|h| h.imported) {
                    "仅本机生效，保留 SSH 配置"
                } else {
                    "填别名或地址，勿填密码"
                },
                "保存",
                480.,
                352.,
            ),
            Page::Confirm(h) => {
                if h.imported {
                    (
                        "从主机列表移除？",
                        "将从 ForgeTerm 列表移除，保留原 SSH 配置，可随时从「已移除」恢复",
                        "移除  Ctrl+Enter",
                        485.,
                        278.,
                    )
                } else {
                    (
                        "删除本地 SSH 主机？",
                        "此操作不可撤销：将永久删除该本地主机记录（已打开的终端不受影响）",
                        "确认删除  Ctrl+Enter",
                        485.,
                        278.,
                    )
                }
            }
            Page::Goto | Page::Query { .. } => unreachable!(),
            Page::Menu { .. } | Page::Guide | Page::Commands | Page::History(_) => unreachable!(),
        };
        let compact = height < 350.;
        let confirm = matches!(self.hub.page, Page::Confirm(_));
        let mut card = div()
            .w(px((width - 36.).min(w).max(200.)))
            .h(px((height - 24.).min(h).max(160.)))
            .overflow_hidden()
            .flex()
            .flex_col()
            .p(px(if compact { 12. } else { 16. }))
            .gap(px(if compact { 8. } else { 10. }))
            .rounded(px(crate::view::R_XL))
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.edge))
            .shadow_md()
            .when(confirm, |d| d.tab_group())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        if confirm { "trash" } else { "server" },
                        crate::icons::IconSize::Control,
                        if confirm { p.error } else { p.secondary },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("close-hosts")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(32.))
                            .rounded(px(crate::view::R_SM))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon("close", crate::icons::IconSize::Control, p.secondary))
                            .on_click(cx.listener(|s, _, w, cx| {
                                w.focus(&s.focus);
                                s.hub_action(Op::Cancel, cx);
                            })),
                    ),
            );
        match &self.hub.page {
            Page::Edit {
                address,
                other,
                original,
            } => {
                let mut fields = div()
                    .id("host-edit-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(8.));
                for (i, (label, hint)) in [
                    ("显示名称", "例如  编译机 02（留空自动取主机名）"),
                    ("连接地址", "例如  dev@build-box:2222"),
                ]
                .into_iter()
                .enumerate()
                {
                    let mut field = div().flex().flex_none().flex_col().gap(px(3.)).child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(11.5))
                            .child(label),
                    );
                    field = field.child(self.paired_field(i, *address, other, hint, cx));
                    fields = fields.child(field);
                }
                let raw_addr = if *address {
                    self.prompt
                        .as_ref()
                        .map(|pr| pr.value.as_str())
                        .unwrap_or("")
                } else {
                    other.as_str()
                }
                .trim();
                let (parsed_user, parsed_host, parsed_port) = if raw_addr.is_empty() {
                    (None, None, None)
                } else {
                    let (u, hp) = match raw_addr.rsplit_once('@') {
                        Some((u, hp)) => (Some(u).filter(|s| !s.is_empty()), hp),
                        None => (None, raw_addr),
                    };
                    let (h, port) = match hp.rsplit_once(':') {
                        Some((h, p_str)) if !p_str.is_empty() && p_str.bytes().all(|b| b.is_ascii_digit()) => {
                            (Some(h).filter(|s| !s.is_empty()), Some(p_str))
                        }
                        _ => (Some(hp).filter(|s| !s.is_empty()), None),
                    };
                    (u, h, port)
                };
                let chip = |k: &str, v: &str| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .h(px(22.))
                        .px(px(6.))
                        .rounded(px(forge_ui::R_XS))
                        .bg(rgb(p.canvas))
                        .border_1()
                        .border_color(rgba(p.hairline))
                        .text_size(px(11.))
                        .child(div().text_color(rgb(p.muted)).child(k.to_owned()))
                        .child(
                            div()
                                .font_family(fonts::mono())
                                .text_color(rgb(p.primary))
                                .child(v.to_owned()),
                        )
                };
                let info_card = div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(9.))
                    .rounded(px(crate::view::R_SM))
                    .bg(rgb(p.surface))
                    .border_1()
                    .border_color(rgba(p.hairline))
                    .child(if parsed_host.is_some() {
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(5.))
                            .child(div().text_size(px(11.)).text_color(rgb(p.secondary)).child("解析预览"))
                            .when_some(parsed_user, |d, u| d.child(chip("用户", u)))
                            .when_some(parsed_host, |d, h| d.child(chip("主机", h)))
                            .child(chip("端口", parsed_port.unwrap_or("22")))
                    } else {
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(5.))
                            .child(div().text_size(px(11.)).text_color(rgb(p.secondary)).child("支持格式"))
                            .child(chip("标准", "user@host"))
                            .child(chip("端口", "user@host:2222"))
                            .child(chip("别名", "~/.ssh/config"))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.))
                            .text_color(rgb(p.secondary))
                            .child(icon("info", crate::icons::IconSize::Marker, p.muted))
                            .child(if original.as_ref().is_some_and(|h| h.imported) {
                                "源自 ~/.ssh/config · 仅覆写本机显示，不影响原配置"
                            } else {
                                "自动继承 ~/.ssh/config 的密钥、跳板机与代理 · 勿填密码"
                            }),
                    );
                fields = fields.child(info_card);
                card = card.child(fields);
            }
            Page::Confirm(e) => {
                let root_focus = self.focus.clone();
                let busy = self.hub.busy;
                let focus_confirm = canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        if !busy && root_focus.is_focused(window) {
                            let root_focus = root_focus.clone();
                            window.defer(cx, move |window, _| {
                                if root_focus.is_focused(window) {
                                    window.focus_next();
                                }
                            });
                        }
                    },
                )
                .size_0();
                card = card.child(
                    div()
                        .id("host-confirm-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(focus_confirm)
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px_3()
                                .py_2()
                                .rounded(px(crate::view::R_MD))
                                .bg(rgb(p.surface))
                                .border_1()
                                .border_color(rgba(p.edge))
                                .child(icon("server", crate::icons::IconSize::Control, p.secondary))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_size(px(14.))
                                                .child(e.label.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .font_family(fonts::mono())
                                                .text_size(px(12.))
                                                .text_color(rgb(p.secondary))
                                                .child(e.destination.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(forge_ui::R_XS))
                                        .bg(rgb(p.active))
                                        .text_size(px(forge_ui::TEXT_CAPTION))
                                        .text_color(rgb(p.secondary))
                                        .child(if e.imported {
                                            "OpenSSH"
                                        } else {
                                            "本地主机"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(rgb(if e.imported { p.secondary } else { p.error }))
                                .child(note),
                        ),
                );
            }
            _ => card = card.child(self.directory(matches!(self.hub.page, Page::Hidden), cx)),
        }
        let error = !self.hub.error.is_empty();
        let hint = if error {
            self.hub.error.as_str()
        } else if self.hub.busy {
            "正在处理…"
        } else if ok.is_empty() {
            note
        } else if confirm {
            "Tab 切换按钮 · Ctrl+Enter 确认"
        } else if ok == "保存" {
            "Tab 切换输入框"
        } else {
            ""
        };
        let mut footer = div()
            .flex()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(rgba(p.hairline))
            .pt_2()
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(if error { p.error } else { p.secondary }))
                    .child(hint.to_owned()),
            )
            .child(self.hub_action_button(
                6,
                if ok.is_empty() { "完成" } else { "取消" },
                Op::Cancel,
                false,
                false,
                confirm.then_some(0),
                cx,
            ));
        if !ok.is_empty() {
            footer = footer.child(self.hub_action_button(
                7,
                ok,
                Op::Submit,
                !confirm,
                confirm,
                confirm.then_some(1),
                cx,
            ));
        }
        let card = card.child(footer);
        root.child(card.opacity(progress))
    }

    fn paired_field(
        &self,
        i: usize,
        address: bool,
        other: &str,
        hint: &'static str,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        if address == (i == 1) {
            self.hub_field(hint, cx)
        } else {
            div().child(
                div()
                    .id("other-field")
                    .h(px(if matches!(self.hub.page, Page::Query { .. }) {
                        28.
                    } else {
                        34.
                    }))
                    .px_3()
                    // Focused placeholders sit 4px right of the caret.
                    .when(other.is_empty(), |d| d.pl(px(16.)))
                    .rounded(px(crate::view::R_SM))
                    .bg(rgb(p.canvas))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .flex()
                    .items_center()
                    .cursor_text()
                    .font_family(fonts::mono())
                    .text_size(px(fonts::FIELD_SIZE))
                    .line_height(px(fonts::FIELD_LINE))
                    .child(div().truncate().child(if other.is_empty() {
                        hint.to_owned()
                    } else {
                        other.to_owned()
                    }))
                    .when(other.is_empty(), |d| d.text_color(rgb(p.secondary)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.hub_action(Op::Field(i == 1), cx)
                        }),
                    ),
            )
        }
    }

    fn find_bar(&self, b: Bounds<Pixels>, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let width = (f32::from(b.size.width) - 24.).clamp(1., 348.);
        let compact = width < 296.;
        let mut card = div()
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(4.))
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.edge))
            .rounded(px(crate::view::R_MD))
            .shadow_md()
            .occlude();
        let row = || div().flex().flex_none().items_center().gap(px(4.));
        let mut height = 38.;
        let button = |id: usize, glyph: &'static str, label: &'static str, op: Op| {
            div()
                .id(("find-action", id))
                .size(px(26.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::view::R_SM))
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(p.hover)))
                .child(icon(glyph, crate::icons::IconSize::Small, p.primary))
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::view::FindHint {
                        text: label.into(),
                        palette: p,
                    })
                    .into()
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus);
                    s.hub_action(op.clone(), cx);
                }))
        };
        let close = button(0, "close", "关闭 (Esc)", Op::Cancel);
        let field = |f: Div| div().flex_1().min_w_0().child(f);
        if let Page::Query {
            case,
            replace,
            address,
            other,
        } = &self.hub.page
        {
            let input = self.paired_field(0, *address, other, "查找", cx);
            let mut controls = row()
                .child(self.hub_button(50, "Aa", Op::Search(SearchAction::Case), *case, cx))
                .child(button(
                    1,
                    "up",
                    "上一个 (Shift+Enter)",
                    Op::Search(SearchAction::Previous),
                ))
                .child(button(
                    2,
                    "down",
                    "下一个 (Enter)",
                    Op::Search(SearchAction::Next),
                ));
            if compact {
                card = card.child(row().child(field(input)).child(close));
            } else {
                controls = controls.child(close);
                card = card.child(row().child(field(input)).child(controls));
                controls = row();
            }
            if *replace {
                height += 32.;
                let second = self.paired_field(1, *address, other, "替换为（留空删除）", cx);
                let actions = row()
                    .child(self.hub_button(
                        53,
                        "替换",
                        Op::Search(SearchAction::Replace),
                        false,
                        cx,
                    ))
                    .child(self.hub_button(
                        54,
                        "全部替换",
                        Op::Search(SearchAction::All),
                        false,
                        cx,
                    ));
                if compact {
                    card = card.child(second);
                    controls = controls.child(actions);
                } else {
                    card = card.child(row().child(field(second)).child(actions));
                }
            }
            if compact {
                height += if *replace && width < 300. { 64. } else { 32. };
                card = card.child(controls.flex_wrap());
            }
        } else {
            card = card.child(
                row()
                    .child(field(self.hub_field("行号或行:列", cx)))
                    .child(self.hub_button(7, "跳转", Op::Submit, true, cx))
                    .child(close),
            );
        }
        if !self.hub.error.is_empty() {
            height += 24.;
            card = card.child(
                div()
                    .h(px(20.))
                    .text_size(px(12.))
                    .text_color(rgb(p.error))
                    .truncate()
                    .child(self.hub.error.clone()),
            );
        }
        let y = f32::from(b.top());
        let h = f32::from(b.size.height);
        let (top, available) = search_space(
            h,
            height,
            self.selection_band()
                .map(|(first, last)| (first - y, last - y)),
        );
        let top = top.min((h - available - 4.).max(0.));
        div()
            .absolute()
            .top(px(y + top))
            .left(px(f32::from(b.right()) - width - 12.))
            .child(
                div()
                    .id("find-scroll")
                    .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                        if s.hub_open() && matches!(s.hub.page, Page::Query { .. } | Page::Goto) {
                            s.close_hub();
                            cx.notify();
                        }
                    }))
                    .max_h(px(available.min((h - top).max(0.))))
                    .overflow_y_scroll()
                    .child(card.flex_none()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::search_space;

    #[test]
    fn find_avoids_line_five_and_the_bottom_of_a_split() {
        for height in [420., 540., 810.] {
            for card in [225., 313.] {
                for band in [(168., 186.), (162., 230.), (height - 64., height - 40.)] {
                    let (top, h) = search_space(height, card, Some(band));
                    assert!(top + h <= band.0 || top >= band.1);
                    assert!(top >= 12. && top + h <= height - 12.);
                }
            }
        }
        assert_eq!(search_space(810., 225., None), (12., 225.));
    }
}
