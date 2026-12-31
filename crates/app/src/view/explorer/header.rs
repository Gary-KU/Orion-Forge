use super::*;
use std::time::Duration;

fn icon_btn(
    id: &'static str,
    glyph: &'static str,
    glyph_color: u32,
    tip: &'static str,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(TOOLBAR_BTN))
        .h(px(TOOLBAR_BTN))
        .rounded(px(R_SM))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(p.hover)))
        .active(move |d| d.bg(rgb(p.active)))
        .child(icon(glyph, crate::icons::IconSize::Small, glyph_color))
        .tooltip(move |_, cx| {
            cx.new(|_| Tip {
                text: tip.into(),
                palette: p,
            })
            .into()
        })
}

impl Workspace {
    pub(super) fn explorer_host_bar(
        &self,
        d: &crate::bridge::Desk,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut host_bar = div()
            .flex_none()
            .flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(32.))
            .px_3()
            .gap(px(6.))
            .items_center()
            .child(icon("server", crate::icons::IconSize::Small, p.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .font_family(fonts::mono())
                    .text_size(px(12.5))
                    .child(d.host.clone()),
            );
        if let Some(scope) = &d.scope {
            let enabled = scope.enabled;
            let follow_tip = if enabled {
                "跟随 cd 已启用 · 点击停止跟随终端目录"
            } else {
                "开启目录跟随…"
            };
            host_bar = host_bar.child(
                div()
                    .id("remote-follow-toggle")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(R_SM))
                    .border_1()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .when(enabled, |d| {
                        d.bg(rgba(p.soft))
                            .border_color(rgba((p.accent << 8) | 0x66))
                            .text_color(rgb(p.accent))
                            .font_weight(FontWeight::MEDIUM)
                            .hover(move |d| d.bg(rgba((p.accent << 8) | 0x33)))
                    })
                    .when(!enabled, |d| {
                        d.border_color(rgba(p.hairline))
                            .text_color(rgb(p.secondary))
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                    })
                    .child(icon(
                        "link",
                        crate::icons::IconSize::Marker,
                        if enabled { p.accent } else { p.secondary },
                    ))
                    .child("跟随")
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            text: follow_tip.into(),
                            palette: p,
                        })
                        .into()
                    })
                    .map(|button| {
                        self.panel_button(button, false, cx, |s, _, w, cx| {
                            s.interaction.crumb_menu = false;
                            w.focus(&s.focus);
                            s.act(Action::Follow, cx);
                        })
                    }),
            );
        }
        host_bar
    }

    pub(super) fn explorer_action_row(
        &self,
        peer: Option<usize>,
        in_shell: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        // Compact primary actions: keep view switch & directory switch high-discoverability
        // on one tight row so the file tree keeps maximum vertical space.
        let mut action_row = div()
            .flex_none()
            .flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(6.))
            .px_3()
            .mb(px(4.));
        if peer.is_some() {
            action_row = action_row.child(self.compact_remote_action(
                "remote-switch-peer",
                if in_shell { "code" } else { "terminal" },
                p.accent,
                if in_shell {
                    "返回代码"
                } else {
                    "切到终端"
                },
                "Ctrl+Shift+J",
                Action::SwitchPeer,
                false,
                p,
                cx,
            ));
        }
        action_row.child(self.compact_remote_action(
            "remote-switch-dir",
            "folder",
            p.secondary,
            "切换目录",
            "Ctrl+Shift+E",
            Action::OpenRemote,
            peer.is_none() && self.rail_width() >= ICONS + 200.,
            p,
            cx,
        ))
    }

    pub(super) fn explorer_toolbar(
        &self,
        d: &crate::bridge::Desk,
        folder: &Rc<crate::bridge::Folder>,
        display: &str,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let path = folder.path.as_str();
        let count = folder.entries.len();
        let has_expanded = d.has_expanded();
        let copied = self.interaction.copied_path.as_deref() == Some(display);
        let controls = div()
            .flex()
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(4.))
            .h(px(30.))
            .pl_3()
            .pr_2()
            .border_t_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .overflow_hidden()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.secondary))
                            .child("文件"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(rgb(p.muted))
                            .child(format!("{count}")),
                    ),
            );
        let mut actions = div().flex().flex_none().items_center().gap(px(2.));
        // New file and new folder in the current directory.
        for (id, glyph, tip, is_dir) in [
            ("remote-new-file", "file-plus", "在当前目录新建文件", false),
            (
                "remote-new-folder",
                "folder-plus",
                "在当前目录新建文件夹",
                true,
            ),
        ] {
            let root_dir = path.to_owned();
            let listing = folder.clone();
            actions = actions.child(icon_btn(id, glyph, p.secondary, tip, p).map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    let Some(d) = s.desk() else {
                        return;
                    };
                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                        return;
                    }
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    s.start_new_remote_entry(root_dir.clone(), is_dir, cx);
                })
            }));
        }
        // Copy full remote path with brief check feedback.
        let copy_value = display.to_owned();
        actions = actions.child(
            icon_btn(
                "remote-copy-path",
                if copied { "check" } else { "copy" },
                if copied { p.ok } else { p.secondary },
                if copied {
                    "已复制路径"
                } else {
                    "复制当前路径"
                },
                p,
            )
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, _, cx| {
                    let value = copy_value.clone();
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    s.interaction.copied_path = Some(value.clone());
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        Timer::after(Duration::from_millis(1500)).await;
                        let _ = this.update(cx, |s, cx| {
                            if s.interaction.copied_path.as_deref() == Some(value.as_str()) {
                                s.interaction.copied_path = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                })
            }),
        );
        // Quick-add current directory to the Ctags module index (when inside a valid module).
        let index_rel = d.bound_project().and_then(|root| {
            let rel = path
                .strip_prefix(root.path())
                .and_then(|tail| tail.strip_prefix('/'))?;
            crate::language::index::valid_module(rel).then(|| rel.to_owned())
        });
        if let Some(rel) = index_rel {
            let index_state = d.index.for_root(d.bound_project());
            let index_building = index_state.is_some_and(|st| st.building());
            let index_done = index_state.is_some_and(|st| st.modules().iter().any(|m| m == &rel));
            let (index_glyph, index_color, index_tip) = if index_building {
                ("stop", p.accent, "正在索引… 点击取消 (Ctags)")
            } else if index_done {
                ("stack", p.ok, "已建立索引 · 点击重建… (Ctags)")
            } else {
                ("stack", p.secondary, "索引此目录… (Ctags)")
            };
            let listing = folder.clone();
            actions = actions.child(
                icon_btn("remote-index-dir", index_glyph, index_color, index_tip, p)
                    .when(index_building, |d| d.bg(rgba(p.soft)))
                    .map(|button| {
                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                            let Some(d) = s.desk() else {
                                return;
                            };
                            if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                return;
                            }
                            let op = if d
                                .index
                                .for_root(d.bound_project())
                                .is_some_and(|st| st.building())
                            {
                                crate::language::index::Op::Cancel
                            } else {
                                crate::language::index::Op::Build
                            };
                            s.interaction.crumb_menu = false;
                            w.focus(&s.focus);
                            s.ask_index(op, cx);
                            cx.notify();
                        })
                    }),
            );
        }
        // Collapse all expanded subdirectories in one click.
        if has_expanded {
            let listing = folder.clone();
            actions = actions.child(
                icon_btn(
                    "remote-collapse-all",
                    "collapse-all",
                    p.secondary,
                    "全部折叠 (Ctrl+Shift+Alt+E)",
                    p,
                )
                .map(|button| {
                    self.panel_button(button, false, cx, move |s, _, w, cx| {
                        let Some(d) = s.desk() else {
                            return;
                        };
                        if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                            return;
                        }
                        s.interaction.crumb_menu = false;
                        w.focus(&s.focus);
                        s.collapse_all(cx);
                    })
                }),
            );
        } else {
            actions = actions.child(
                div()
                    .id("remote-collapse-all")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(TOOLBAR_BTN))
                    .h(px(TOOLBAR_BTN))
                    .rounded(px(R_SM))
                    .opacity(0.42)
                    .child(icon("collapse-all", crate::icons::IconSize::Small, p.muted))
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            text: "全部折叠（无已展开目录 · Ctrl+Shift+Alt+E）".into(),
                            palette: p,
                        })
                        .into()
                    }),
            );
        }
        let at_root = d.scope.as_ref().is_some_and(|s| s.root() == path);
        let parent = path
            .rsplit_once('/')
            .and_then(|(dir, _)| (!dir.is_empty()).then(|| dir.to_owned()))
            .filter(|dir| !(at_root && dir == "."));
        for (id, glyph, tip, dir, authorize_up) in [
            ("remote-up", "up", "返回上级目录", parent, at_root),
            (
                "remote-refresh",
                "refresh",
                "刷新目录",
                Some(path.to_owned()),
                false,
            ),
        ] {
            let Some(dir) = dir else { continue };
            let listing = folder.clone();
            actions = actions.child(icon_btn(id, glyph, p.secondary, tip, p).map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    let Some(d) = s.desk() else {
                        return;
                    };
                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                        return;
                    }
                    let host = d.host.clone();
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    s.prompt = None;
                    if authorize_up {
                        s.authorize_parent_directory(host, dir.clone(), cx);
                    } else {
                        s.open_directory(host, dir.clone(), cx);
                    }
                })
            }));
        }
        controls.child(actions)
    }
}
