use super::*;

fn local_dir_action(
    index: usize,
    rel_for_new: PathBuf,
    title: &str,
    is_dir: bool,
    skin: Palette,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let (id, glyph, tip) = if is_dir {
        (
            ("local-dir-new-folder", index),
            "folder-plus",
            format!("在 {title} 中新建文件夹"),
        )
    } else {
        (
            ("local-dir-new-file", index),
            "file-plus",
            format!("在 {title} 中新建文件"),
        )
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(px(R_XS))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(skin.active)))
        .child(crate::icons::icon(
            glyph,
            crate::icons::IconSize::Marker,
            skin.secondary,
        ))
        .tooltip(move |_, cx| {
            cx.new(|_| explorer::Tip {
                text: tip.clone(),
                palette: skin,
            })
            .into()
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |s, _, w, cx| {
            cx.stop_propagation();
            w.focus(&s.focus);
            s.start_new_local_entry(rel_for_new.clone(), is_dir, cx);
        }))
}

impl Workspace {
    fn local_root_action(&self, is_dir: bool, skin: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let (id, glyph, tip) = if is_dir {
            ("local-new-folder", "folder-plus", "在项目根目录新建文件夹")
        } else {
            ("local-new-file", "file-plus", "在项目根目录新建文件")
        };
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(forge_ui::metrics::HIT_COMPACT))
            .rounded(px(R_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(skin.hover)))
            .child(crate::icons::icon(
                glyph,
                crate::icons::IconSize::Small,
                skin.secondary,
            ))
            .tooltip(move |_, cx| {
                cx.new(|_| explorer::Tip {
                    text: tip.into(),
                    palette: skin,
                })
                .into()
            })
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    w.focus(&s.focus);
                    s.start_new_local_entry(PathBuf::new(), is_dir, cx);
                })
            })
    }

    pub(super) fn project_panel(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let busy = self.project.tree_busy();
        let root = self
            .cwd
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .px_4()
                    .h(px(34.))
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(root),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(2.))
                            .child(self.local_root_action(false, skin, cx))
                            .child(self.local_root_action(true, skin, cx))
                            .child(if self.project.has_expanded() {
                                div()
                                    .id("local-collapse-all")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(skin.hover)))
                                    .child(crate::icons::icon(
                                        "collapse-all",
                                        crate::icons::IconSize::Small,
                                        skin.secondary,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "全部折叠 (Ctrl+Shift+Alt+E)".into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                                    .map(|button| {
                                        self.panel_button(button, false, cx, |s, _, w, cx| {
                                            w.focus(&s.focus);
                                            s.collapse_all_local(cx);
                                        })
                                    })
                            } else {
                                div()
                                    .id("local-collapse-all")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .rounded(px(R_SM))
                                    .opacity(0.42)
                                    .child(crate::icons::icon(
                                        "collapse-all",
                                        crate::icons::IconSize::Small,
                                        skin.muted,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "全部折叠（无已展开目录 · Ctrl+Shift+Alt+E）"
                                                .into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                            })
                            .child(if !busy {
                                div()
                                    .id("tree-refresh")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(32.))
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .flex_none()
                                    .hover(move |s| s.bg(rgb(skin.hover)))
                                    .child(crate::icons::icon(
                                        "refresh",
                                        crate::icons::IconSize::Control,
                                        skin.secondary,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "刷新".into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                                    .map(|button| {
                                        self.panel_button(button, false, cx, |s, _, w, cx| {
                                            w.focus(&s.focus);
                                            if !s.project.tree_busy() {
                                                s.open_project(s.cwd.clone(), cx);
                                            }
                                        })
                                    })
                            } else {
                                div()
                                    .id("tree-refresh")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(32.))
                                    .rounded(px(R_SM))
                                    .flex_none()
                                    .opacity(0.42)
                                    .child(crate::icons::icon(
                                        "refresh",
                                        crate::icons::IconSize::Control,
                                        skin.muted,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "读取中…".into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                            }),
                    ),
            )
            .child(self.button(31, "全文搜索".into(), "Ctrl+Shift+F", Action::Search, cx));

        if self.project.rows.is_empty() {
            panel = panel.child(div().flex_1().child(self.header("没有可见文件")));
        } else {
            self.panel_list(self.project.rows.len(), |s, i, _, cx| {
                s.activate_tree(i, cx)
            });
            let zoom = self.sidebar_zoom();
            let row_h = (26. * zoom).round();
            let indent = 12. * zoom;
            let text_px = (13.0 * zoom).round();
            let badge_px = (18. * zoom).clamp(14., 26.);
            panel = panel.child(
                uniform_list(
                    "project-rows",
                    self.project.rows.len(),
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let active = s.tabs.get(s.active).and_then(|tab| match &tab.content {
                            Content::Code(ed) => match &ed.origin {
                                Origin::Local(path) => crate::project::local_rel_path(&s.cwd, path),
                                _ => None,
                            },
                            _ => None,
                        });
                        let mut items = Vec::new();
                        for i in range {
                            let Some(row) = s.project.rows.get(i) else {
                                break;
                            };
                            let relative = row.entry.relative.clone();
                            let full_rel = relative.to_string_lossy().replace('\\', "/");
                            let title = relative
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            let current = active
                                .as_deref()
                                .is_some_and(|a| crate::project::local_rel_eq(a, &relative));
                            let tint = if current { skin.accent } else { skin.secondary };
                            let is_dir = row.entry.is_dir;
                            let loading = s.project.loading(&relative);
                            let tip_base = if loading {
                                format!("{full_rel} · 正在读取…")
                            } else {
                                full_rel
                            };
                            let tip_path = s.cwd.join(&relative).to_string_lossy().into_owned();
                            let tip = crate::platform_atlas::append_hint(
                                tip_base,
                                &tip_path,
                                s.prefs.platform_hints,
                            );
                            let dir_group = is_dir.then(|| SharedString::from(format!("ldir-{i}")));
                            let dir_ctx = is_dir.then(|| (relative.clone(), title.clone()));
                            let file_ctx = (!is_dir).then(|| {
                                let parent = relative
                                    .parent()
                                    .map(std::path::Path::to_path_buf)
                                    .unwrap_or_default();
                                (relative.clone(), parent, title.clone())
                            });
                            let dir_hover = dir_group.clone().map(|group_name| {
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(2.))
                                    .opacity(0.)
                                    .group_hover(group_name, |d| d.opacity(1.))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                    )
                                    .child(local_dir_action(
                                        i,
                                        relative.clone(),
                                        &title,
                                        false,
                                        skin,
                                        cx,
                                    ))
                                    .child(local_dir_action(
                                        i,
                                        relative.clone(),
                                        &title,
                                        true,
                                        skin,
                                        cx,
                                    ))
                            });
                            items.push(
                                div()
                                    .id(("project-row", i))
                                    .map(|d| s.panel_row(d, i, cx))
                                    .when_some(dir_group, |d, group_name| d.group(group_name))
                                    .when_some(dir_ctx, |d, (rel, name)| {
                                        d.on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                                cx.stop_propagation();
                                                w.focus(&s.focus);
                                                s.open_menu(
                                                    hub::Menu::LocalFolder {
                                                        relative: rel.clone(),
                                                        name: name.clone(),
                                                    },
                                                    e.position,
                                                    cx,
                                                );
                                            }),
                                        )
                                    })
                                    .when_some(file_ctx, |d, (rel, parent, name)| {
                                        d.on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                                cx.stop_propagation();
                                                w.focus(&s.focus);
                                                s.open_menu(
                                                    hub::Menu::LocalFile {
                                                        relative: rel.clone(),
                                                        parent: parent.clone(),
                                                        name: name.clone(),
                                                    },
                                                    e.position,
                                                    cx,
                                                );
                                            }),
                                        )
                                    })
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .pl(px(10. + indent * row.depth.min(7) as f32))
                                    .pr(px(8.))
                                    .h(px(row_h))
                                    .text_size(px(text_px))
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .when(current, |d| {
                                        d.bg(rgba(skin.soft)).text_color(rgb(skin.accent))
                                    })
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                                    .child(
                                        div()
                                            .w(px(12.))
                                            .h(px(12.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_none()
                                            .when(is_dir, |d| {
                                                d.child(s.paint.motion.chevron(
                                                    row.expanded,
                                                    crate::icons::IconSize::Marker,
                                                    tint,
                                                    |b| matches!(b, crate::motion::Branch::Folder(path) if path == &relative),
                                                ))
                                            }),
                                    )
                                    .map(|d| {
                                        if loading {
                                            d.child(crate::icons::icon(
                                                "clock",
                                                crate::icons::IconSize::Control,
                                                tint,
                                            ))
                                        } else if is_dir {
                                            d.child(crate::icons::icon(
                                                "folder",
                                                crate::icons::IconSize::Control,
                                                skin.folder(),
                                            ))
                                        } else if let Some(badge) =
                                            file_icons::badge_for_palette(&title, skin)
                                        {
                                            d.child(file_icons::render_badge(badge, badge_px))
                                        } else {
                                            d.child(crate::icons::icon(
                                                "file",
                                                crate::icons::IconSize::Control,
                                                tint,
                                            ))
                                        }
                                    })
                                    .child(div().min_w_0().flex_1().truncate().child(title))
                                    .when(loading, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .text_size(px(11.))
                                                .text_color(rgb(skin.secondary))
                                                .child("读取中…"),
                                        )
                                    })
                                    .when_some(dir_hover, |d, actions| d.child(actions))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: tip.clone(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        if s.project
                                            .rows
                                            .get(i)
                                            .is_some_and(|r| r.entry.relative == relative)
                                        {
                                            w.focus(&s.focus);
                                            s.activate_tree(i, cx);
                                        }
                                    })),
                            );
                        }
                        items
                    }),
                )
                .track_scroll(self.panels.keyboard.tree.clone()).w_full()
                .flex_1()
                .min_h_0(),
            );
        }
        if let Some(Content::Code(ed)) = self.tabs.get(self.active).map(|t| &t.content) {
            panel = panel
                .child(self.button(32, "转到定义".into(), "F12", Action::Definition, cx))
                .child(self.button(33, "查找引用".into(), "Shift+F12", Action::References, cx));
            if matches!(ed.origin, Origin::Local(_)) {
                panel = panel
                    .child(self.button(34, "断点".into(), "F9", Action::Breakpoint, cx))
                    .child(self.button(35, "调试".into(), "F5", Action::Debug, cx));
            }
        }
        panel
    }

    pub(super) fn debug_panel(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let paused = self.debugger.paused();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .child(self.header(if paused.is_some() {
                "调试   ·   已暂停"
            } else {
                "调试   ·   运行中"
            }));
        if let Some(location) = self.debugger.description() {
            panel = panel.child(
                div()
                    .mx_2()
                    .px_2()
                    .py_1()
                    .rounded(px(R_SM))
                    .bg(rgb(skin.canvas))
                    .text_color(rgb(skin.error))
                    .text_size(px(12.))
                    .child(location),
            );
        }
        if paused.is_some() {
            panel = panel
                .child(self.button(41, "继续".into(), "F5", Action::Debug, cx))
                .child(self.button(42, "单步跳过".into(), "F10", Action::Step, cx));
        }
        panel = panel.child(self.button(43, "停止调试".into(), "Shift+F5", Action::EndDebug, cx));
        if let Some(pause) = paused {
            for (name, items) in [("局部变量", &pause.variables), ("调用栈", &pause.frames)]
            {
                panel = panel.child(self.header(name));
                if items.is_empty() {
                    panel = panel.child(
                        div()
                            .px_4()
                            .text_color(rgb(skin.secondary))
                            .child("暂不可用"),
                    );
                }
                for item in items {
                    panel = panel.child(
                        div()
                            .mx_2()
                            .px_2()
                            .py_1()
                            .rounded(px(R_SM))
                            .bg(rgb(skin.elevated))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .whitespace_normal()
                            .child(item.clone()),
                    );
                }
            }
        }
        panel
    }
}
