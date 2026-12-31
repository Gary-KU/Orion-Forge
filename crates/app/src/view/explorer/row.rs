use super::*;

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_tree_row(
        &self,
        rows: &Rc<Vec<TreeRow>>,
        idx: usize,
        owner_host: &str,
        active_path: Option<&str>,
        p: Palette,
        row_h: f32,
        indent: f32,
        zoom: f32,
        text_px: f32,
        badge_px: f32,
        highlight_keyboard: bool,
        inline_target: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = &rows[idx];
        let item = row.entry();
        let path = row.path();
        let tip_base = if row.loading {
            format!("{path} · 正在读取…")
        } else {
            path.clone()
        };
        let tip = crate::platform_atlas::append_hint(tip_base, &path, self.prefs.platform_hints);
        let current = active_path.is_some_and(|a| a == path);
        let snapshot = rows.clone();
        let is_dir = item.is_dir;
        let dir_hover = is_dir.then(|| {
            (
                SharedString::from(format!("rdir-{idx}")),
                path.clone(),
                item.name.clone(),
            )
        });
        let dir_ctx = is_dir.then(|| (owner_host.to_owned(), path.clone(), item.name.clone()));
        let file_ctx = (!is_dir).then(|| {
            let parent = match path.rsplit_once('/') {
                Some(("", _)) => "/".to_owned(),
                Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
                _ => ".".to_owned(),
            };
            (owner_host.to_owned(), path.clone(), parent, item.name.clone())
        });
        div()
            .id(ElementId::Name(path.into()))
            .when_some(dir_hover.as_ref().map(|(g, _, _)| g.clone()), |d, g| {
                d.group(g)
            })
            .when_some(dir_ctx, |d, (host, path, name)| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        s.interaction.crumb_menu = false;
                        w.focus(&s.focus);
                        s.open_menu(
                            hub::Menu::RemoteFolder {
                                host: host.clone(),
                                path: path.clone(),
                                name: name.clone(),
                            },
                            e.position,
                            cx,
                        );
                    }),
                )
            })
            .when_some(file_ctx, |d, (host, path, parent, name)| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        s.interaction.crumb_menu = false;
                        w.focus(&s.focus);
                        s.open_menu(
                            hub::Menu::RemoteFile {
                                host: host.clone(),
                                path: path.clone(),
                                parent: parent.clone(),
                                name: name.clone(),
                            },
                            e.position,
                            cx,
                        );
                    }),
                )
            })
            .when(highlight_keyboard, |d| self.panel_row(d, idx, cx))
            .relative()
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(row_h))
            .pl(px(TREE_PAD + indent * row.depth.min(GUIDE_LEVELS) as f32))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(text_px))
            .cursor_pointer()
            .rounded(px(R_SM))
            .when(current, |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
            .when(inline_target, |d| {
                d.bg(rgba((p.accent << 8) | 0x18))
                    .border_1()
                    .border_color(rgba((p.accent << 8) | 0x4a))
                    .text_color(rgb(p.primary))
            })
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(guides::tree_guides(row, p, row_h, indent))
            .child(
                div()
                    .w(px(12.))
                    .h(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .when(is_dir, |d| {
                        d.child(icon(
                            if row.expanded { "down" } else { "chevron" },
                            crate::icons::IconSize::Marker,
                            p.secondary,
                        ))
                    }),
            )
            .map(|d| {
                if is_dir {
                    d.child(icon(
                        "folder",
                        crate::icons::IconSize::Control,
                        p.folder(),
                    ))
                } else if let Some(badge) = file_icons::badge_for_palette(&item.name, p) {
                    d.child(file_icons::render_badge(badge, badge_px))
                } else {
                    d.child(icon("file", crate::icons::IconSize::Control, p.secondary))
                }
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .line_height(px((22. * zoom).round()))
                            .truncate()
                            .child(item.name.clone()),
                    ),
            )
            .when_some(
                if row.loading {
                    Some("读取中…")
                } else if row.empty {
                    Some("空目录")
                } else {
                    None
                },
                |d, label| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .line_height(px((18. * zoom).round()))
                            .text_color(rgb(p.secondary))
                            .child(label),
                    )
                },
            )
            .when_some(dir_hover, |d, (group_name, dir_path, dir_name)| {
                // Overlay the trailing edge instead of reserving width: the
                // actions take no layout space and, while invisible, paint no
                // click/tooltip handlers, so the row keeps its full hit area.
                let mut dir_actions = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(4.))
                    .pl(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .bg(rgb(p.hover))
                    .invisible()
                    .group_hover(group_name, |d| d.visible());
                for (id, glyph, tip, new_dir) in [
                    (
                        "remote-dir-new-file",
                        "file-plus",
                        format!("在 {dir_name} 中新建文件"),
                        false,
                    ),
                    (
                        "remote-dir-new-folder",
                        "folder-plus",
                        format!("在 {dir_name} 中新建文件夹"),
                        true,
                    ),
                ] {
                    let target_dir = dir_path.clone();
                    dir_actions = dir_actions.child(
                        div()
                            .id((id, idx))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(ROW_ACTION_BTN))
                            .h(px(ROW_ACTION_BTN))
                            .rounded(px(forge_ui::R_XS))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.active)))
                            .child(icon(glyph, crate::icons::IconSize::Marker, p.secondary))
                            .tooltip(move |_, cx| {
                                cx.new(|_| Tip {
                                    text: tip.clone(),
                                    palette: p,
                                })
                                .into()
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| {
                                    cx.stop_propagation();
                                }),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.interaction.crumb_menu = false;
                                w.focus(&s.focus);
                                s.start_new_remote_entry(target_dir.clone(), new_dir, cx);
                            })),
                    );
                }
                d.child(dir_actions)
            })
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    text: tip.clone(),
                    palette: p,
                })
                .into()
            })
            .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                let count = click.click_count();
                let new_tab = count == 2;
                if count > 2 || (is_dir && new_tab) {
                    return;
                }
                if !is_dir {
                    w.focus(&s.focus);
                }
                s.interaction.crumb_menu = false;
                s.prompt = None;
                s.open_tree_row(&snapshot, idx, w.modifiers().shift, new_tab, cx);
            }))
    }
}
