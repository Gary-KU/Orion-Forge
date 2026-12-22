use super::*;

// Prefer the regular upper-right position. When the selected row runs
// behind it, use the other end of the window, including in split panes.
fn search_space(height: f32, card: f32, band: Option<(f32, f32)>) -> (f32, f32) {
    let bottom = height - 12.;
    let top = 82_f32.min(bottom - card).max(12.);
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
        } else {
            if end.0 < ed.top || start.0 >= ed.top + rows {
                return None;
            }
            (
                start.0.saturating_sub(ed.top),
                (end.0 - ed.top).min(rows - 1),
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
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<S> {
        let p = self.theme.palette();
        div()
            .id(("host-action", id))
            .h(px(31.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px_3()
            .rounded(px(7.))
            .text_size(px(13.))
            .cursor_pointer()
            .when(accent, |d| {
                d.bg(rgb(p.accent))
                    .text_color(rgb(p.canvas))
                    .font_weight(FontWeight::MEDIUM)
                    .hover(|d| d.opacity(0.87))
            })
            .when(!accent, |d| {
                d.text_color(rgb(p.secondary))
                    .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            })
            .child(label.into())
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.hub_action(op.clone(), cx);
            }))
    }

    fn directory(&self, hidden: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let q = self
            .prompt
            .as_ref()
            .map(|p| p.value.trim().to_lowercase())
            .unwrap_or_default();
        let count = self.hub.entries.iter().filter(|e| e.hidden).count();
        let mut list = div()
            .id(("host-entries", hidden as usize))
            .overflow_y_scroll()
            .min_h_0()
            .flex_1();
        let mut empty = true;
        for (i, e) in self.hub.entries.iter().enumerate().filter(|(_, h)| {
            h.hidden == hidden
                && (q.is_empty()
                    || h.label.to_lowercase().contains(&q)
                    || h.destination.to_lowercase().contains(&q))
        }) {
            empty = false;
            let base = 32 + i * 4;
            let mut row = div()
                .id(("entry", i))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(if e.destination == e.label { 44. } else { 56. }))
                .px_2()
                .rounded(px(7.))
                .hover(move |d| d.bg(rgb(p.hover)))
                .child(icon("server", 16., p.secondary))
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
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.active)))
                            .child(icon(glyph, 16., if k == 0 { p.primary } else { p.error }))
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
                    } else if !q.is_empty() {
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

    pub(crate) fn hub_overlay(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut root = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center();
        if let Page::History(search) = &self.hub.page {
            return root
                .bg(rgba((p.canvas << 8) | 0x88))
                .child(self.history_panel(search, width, height, cx));
        }
        if matches!(self.hub.page, Page::Commands) {
            return root
                .bg(rgba((p.canvas << 8) | 0x88))
                .child(self.command_panel(width, height, cx));
        }
        if matches!(self.hub.page, Page::Guide) {
            return root
                .bg(rgba((p.canvas << 8) | 0x98))
                .child(self.ft_guide(width, height, cx));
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
                .child(shield)
                .child(self.popup(kind, *at, width, height, cx));
        }
        let search = matches!(self.hub.page, Page::Query { .. } | Page::Goto);
        root = if search {
            root.items_start().justify_end().pr(px(18.))
        } else {
            root.bg(rgba((p.canvas << 8) | 0x74))
        };
        let (title, note, ok, w, h) = match &self.hub.page {
            Page::Hosts | Page::Hidden => {
                ("SSH 主机管理", "更改仅保存在 ForgeTerm 中", "", 630., 530.)
            }
            Page::Edit { original, .. } => (
                if original.is_some() {
                    "编辑 SSH 主机"
                } else {
                    "新建 SSH 主机"
                },
                if original.as_ref().is_some_and(|h| h.imported) {
                    "仅在 ForgeTerm 内生效，系统 SSH 配置保持原样。"
                } else {
                    "可填写 SSH 别名或 user@host:port，请勿填写密码。"
                },
                "保存",
                520.,
                354.,
            ),
            Page::Confirm(h) => {
                if h.imported {
                    (
                        "从主机列表移除？",
                        "系统 SSH 配置保持原样。可在「已移除」中恢复。",
                        "移除",
                        485.,
                        255.,
                    )
                } else {
                    (
                        "删除本地主机？",
                        "将删除这条本地记录。已打开的终端会继续运行。",
                        "删除",
                        485.,
                        255.,
                    )
                }
            }
            Page::Goto => ("跳转到行", "输入行号或行:列", "跳转", 390., 178.),
            Page::Query { replace, .. } => (
                if *replace {
                    "查找与替换"
                } else {
                    "查找"
                },
                "Enter 下一个    Shift+Enter 上一个",
                "",
                485.,
                if *replace { 313. } else { 225. },
            ),
            Page::Menu { .. } | Page::Guide | Page::Commands | Page::History(_) => unreachable!(),
        };
        let mut card = div()
            .w(px((width - 36.).min(w)))
            .h(px((height - 24.).min(h)))
            .flex()
            .flex_col()
            .p(px(20.))
            .gap(px(13.))
            .rounded(px(14.))
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.edge))
            .shadow_md()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        if search { "search" } else { "server" },
                        19.,
                        p.accent,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("close-hosts")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(27.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon("close", 15., p.secondary))
                            .on_click(cx.listener(|s, _, _, cx| s.hub_action(Op::Cancel, cx))),
                    ),
            );
        match &self.hub.page {
            Page::Goto => card = card.child(self.hub_field("行号或行:列，例如 120:5", cx)),
            Page::Edit { address, other, .. } | Page::Query { address, other, .. } => {
                let fields = if search {
                    [("查找", "输入查找内容"), ("替换为", "留空即删除")]
                } else {
                    [
                        ("显示名称", "例如  编译机 02"),
                        ("连接地址", "例如  dev@build-box:2222"),
                    ]
                };
                for (i, (label, hint)) in fields
                    .into_iter()
                    .take(
                        if matches!(self.hub.page, Page::Query { replace: false, .. }) {
                            1
                        } else {
                            2
                        },
                    )
                    .enumerate()
                {
                    let mut field = div().flex().flex_col().gap_1().child(
                        div()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .child(label),
                    );
                    if *address == (i == 1) {
                        field = field.child(self.hub_field(hint, cx));
                    } else {
                        field = field.child(
                            div()
                                .id("other-field")
                                .h(px(40.))
                                .px_3()
                                .rounded(px(6.))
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
                                    other.clone()
                                }))
                                .when(other.is_empty(), |d| d.text_color(rgb(p.secondary)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, w, cx| {
                                        w.focus(&s.focus);
                                        s.hub_action(Op::Field(i == 1), cx)
                                    }),
                                ),
                        );
                    }
                    card = card.child(field)
                }
                if let Page::Query { case, replace, .. } = self.hub.page {
                    let mut actions = div().flex().items_center().gap_1();
                    for (i, (label, action)) in [
                        ("Aa", SearchAction::Case),
                        ("上一个", SearchAction::Previous),
                        ("下一个", SearchAction::Next),
                        ("替换", SearchAction::Replace),
                        ("全部替换", SearchAction::All),
                    ]
                    .into_iter()
                    .take(if replace { 5 } else { 3 })
                    .enumerate()
                    {
                        actions = actions.child(self.hub_button(
                            50 + i,
                            label,
                            Op::Search(action),
                            case && i == 0,
                            cx,
                        ));
                    }
                    card = card.child(actions);
                } else {
                    card = card.child(
                        div()
                            .flex_1()
                            .text_color(rgb(p.secondary))
                            .text_size(px(12.))
                            .child(note),
                    );
                }
            }
            Page::Confirm(e) => {
                card = card.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(div().truncate().text_size(px(16.)).child(e.label.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_color(rgb(p.secondary))
                                .child(e.destination.clone()),
                        )
                        .child(
                            div()
                                .pt_2()
                                .text_size(px(12.))
                                .text_color(rgb(p.secondary))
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
                    .text_size(px(12.))
                    .text_color(rgb(if error { p.error } else { p.secondary }))
                    .child(hint.to_owned()),
            )
            .child(self.hub_button(
                6,
                if ok.is_empty() { "完成" } else { "取消" },
                Op::Cancel,
                false,
                cx,
            ));
        if !ok.is_empty() {
            footer = footer.child(self.hub_button(7, ok, Op::Submit, true, cx));
        }
        let card = card.child(footer);
        if search {
            let (top, available) = search_space(height, h, self.selection_band());
            root.pt(px(top)).child(
                div()
                    .id("find-scroll")
                    .max_h(px(available))
                    .overflow_y_scroll()
                    .child(card.flex_none()),
            )
        } else {
            root.child(card)
        }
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
        assert_eq!(search_space(810., 225., None), (82., 225.));
    }
}
