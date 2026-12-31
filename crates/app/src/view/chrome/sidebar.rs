use super::*;

impl Workspace {
    /// Always-visible activity rail. Each item opens its drawer; clicking the
    /// open item again tucks the drawer away and returns the width to the panes.
    fn activity_rail(&self, cx: &mut Context<Self>) -> Div {
        // Neutral foreground for every palette, including tinted light themes.
        let ink = self.theme.palette().activity_ink();
        let settings_key = self.keys.hint("Ctrl+,");
        let git_count = self
            .active_git()
            .as_ref()
            .or(self.panels.git_drawer.as_ref())
            .and_then(|repo| {
                let m = repo.model.try_borrow().ok()?;
                if m.revoked || m.status_error.is_some() {
                    return None;
                }
                Some(m.status.as_ref()?.files.len())
            })
            .unwrap_or(0);
        let p = self.theme.palette();
        let open = !self.panels.sidebar_hidden && !self.panels.rail.folded_left;
        let mut rail = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(ICONS))
            .h_full()
            .relative()
            .when(!self.prefs.glass, |d| d.bg(rgb(p.surface)))
            .when(open, |d| d.border_r_1().border_color(rgba(p.hairline)))
            .when(
                open && (self.panels.section != Section::Remote || self.desk().is_some()),
                |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(self.paint.motion.activity_y()))
                            .left(px(0.))
                            .w(px(2.))
                            .h(px(ACTIVITY_HEIGHT))
                            .bg(rgb(ink)),
                    )
                },
            )
            .child(
                // The mark doubles as the application menu (会话/文件/编辑…).
                // Fill the top-left corner so Fitts's law has zero dead zone at (0, 0).
                div()
                    .id("app-menu")
                    .group("app-menu")
                    .flex_none()
                    .w(px(ICONS))
                    .h(px(TOP))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .id("app-menu-icon")
                            .size(px(CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .group_hover("app-menu", move |d| d.bg(rgb(p.hover)))
                            .group_active("app-menu", move |d| d.bg(rgb(p.active)))
                            .child(icon("terminal", crate::icons::IconSize::Navigation, ink)),
                    )
                    .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                        d.tooltip(move |_, cx| {
                            cx.new(|_| RailHint {
                                label: "主菜单".into(),
                                y: TOP * 0.5,
                                palette: p,
                            })
                            .into()
                        })
                    })
                    .map(|button| {
                        self.panel_button(button, false, cx, |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.open_menu(crate::hub::Menu::Bar(0), point(px(8.), px(TOP)), cx);
                        })
                    }),
            )
            .child(div().h(px(ACTIVITY_TOP - TOP)).flex_none());
        let remote = self.desk().is_some();
        for (slot, &section) in Section::ORDER
            .iter()
            .filter(|s| s.visible(remote))
            .enumerate()
        {
            let (glyph, _, hint) = section.info();
            let y = ACTIVITY_TOP
                + slot as f32 * (ACTIVITY_HEIGHT + ACTIVITY_GAP)
                + ACTIVITY_HEIGHT * 0.5;
            let count = if section == Section::Git {
                git_count
            } else {
                0
            };
            let on = open && self.panels.section == section;
            rail = rail.child(
                div()
                    .id(("activity", section as usize))
                    .relative()
                    .flex_none()
                    .w(px(ACTIVITY_WIDTH))
                    .h(px(ACTIVITY_HEIGHT))
                    .mb(px(ACTIVITY_GAP))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(!on, |d| d.opacity(0.68).hover(|d| d.opacity(1.)))
                    .active(|d| d.opacity(0.82))
                    .child(icon(glyph, crate::icons::IconSize::Navigation, ink))
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(2.))
                                .right(px(2.))
                                .min_w(px(14.))
                                .h(px(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .px(px(3.))
                                .rounded(px(forge_ui::R_XS))
                                .bg(rgb(p.accent))
                                .text_size(px(forge_ui::TEXT_CAPTION))
                                .text_color(rgb(p.canvas))
                                .child(if count > 99 {
                                    "99+".into()
                                } else {
                                    count.to_string()
                                }),
                        )
                    })
                    .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                        d.tooltip(move |_, cx| {
                            cx.new(|_| RailHint {
                                label: if count > 0 {
                                    format!("{hint} · {count} 个文件有变更")
                                } else {
                                    hint.into()
                                },
                                y,
                                palette: p,
                            })
                            .into()
                        })
                    })
                    .map(|button| {
                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                            w.focus(&s.focus);
                            if s.panels.section == section
                                && !s.panels.sidebar_hidden
                                && !s.panels.rail.folded_left
                            {
                                s.toggle_sidebar(cx);
                            } else {
                                s.reveal_section(section);
                                if section == Section::Git {
                                    s.show_git_drawer(cx);
                                }
                                s.layout.reveal_layout = true;
                                cx.notify();
                            }
                        })
                    }),
            );
        }
        rail.child(
            native_caption("rail-drag", WindowControlArea::Drag)
                .flex_1()
                .w_full(),
        )
        .child(
            // Fill the bottom-left corner so Fitts's law has zero dead zone at the screen edge.
            div()
                .id("rail-settings")
                .flex_none()
                .w(px(ICONS))
                .h(px(56.))
                .pb(px(10.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .opacity(0.68 + 0.32 * self.paint.motion.gear_level())
                .when(!self.paint.motion.rich(), |d| d.hover(|d| d.opacity(1.)))
                .active(|d| d.opacity(0.55))
                .on_hover(cx.listener(|s, on: &bool, _, cx| {
                    if s.paint.motion.gear_hover(*on) {
                        cx.notify();
                    }
                }))
                .child(
                    icon("gear", crate::icons::IconSize::Navigation, ink).with_transformation(
                        gpui::Transformation::rotate(gpui::radians(
                            self.paint.motion.gear_level() * std::f32::consts::PI / 10.,
                        )),
                    ),
                )
                .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                    d.tooltip(move |w, cx| {
                        let y = f32::from(w.viewport_size().height) - 10. - ACTIVITY_HEIGHT * 0.5;
                        cx.new(|_| RailHint {
                            label: if settings_key == "未设置" {
                                "设置".into()
                            } else {
                                format!("设置 ({settings_key})")
                            },
                            y,
                            palette: p,
                        })
                        .into()
                    })
                })
                .map(|button| {
                    self.panel_button(button, false, cx, |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.open_appearance(cx);
                    })
                }),
        )
    }

    pub(in crate::view) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        self.begin_panel(false);
        let outer = self
            .glass_surface(p.surface, 0.)
            .flex()
            .flex_none()
            .w(px(self.rail_width()))
            .h_full()
            .border_r_1()
            .border_color(rgba(p.hairline))
            .overflow_hidden()
            .child(self.activity_rail(cx));
        if self.panels.sidebar_hidden || self.panels.rail.folded_left {
            return outer;
        }
        let title = self.panels.section.info().1;
        let sidebar_key = self.keys.hint("Ctrl+Shift+B");
        let close_tip = if sidebar_key == "未设置" || sidebar_key.is_empty() {
            "隐藏侧栏".to_owned()
        } else {
            format!("隐藏侧栏 ({sidebar_key})")
        };
        let mut side = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(px(16.))
                    .pr(px(8.))
                    .h(px(TOP))
                    .child(
                        native_caption("drawer-drag", WindowControlArea::Drag)
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("drawer-close")
                            .group("drawer-close")
                            .size(px(CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .active(move |d| d.bg(rgb(p.active)))
                            .child(
                                icon("sidebar", crate::icons::IconSize::Control, p.secondary)
                                    .group_hover("drawer-close", move |s| {
                                        s.text_color(rgb(p.primary))
                                    }),
                            )
                            .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                                d.tooltip(move |_, cx| {
                                    cx.new(|_| FindHint {
                                        text: close_tip.clone(),
                                        palette: p,
                                    })
                                    .into()
                                })
                            })
                            .map(|button| {
                                self.panel_button(button, false, cx, |s, _, w, cx| {
                                    w.focus(&s.focus);
                                    s.toggle_sidebar(cx);
                                })
                            }),
                    ),
            );
        if self.panels.section == Section::Sessions {
            side = side.child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .pr(px(8.))
                    .child(
                        self.drawer_filter(cx)
                            .id("session-filter")
                            .map(|d| {
                                self.panel_button(d, false, cx, |s, _, _, cx| {
                                    s.focus_drawer_filter();
                                    cx.notify();
                                })
                            })
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        div()
                            .id("new-session")
                            .group("new-session")
                            .size(px(CONTROL))
                            .mb(px(4.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .active(move |d| d.bg(rgb(p.active)))
                            .child(
                                icon("plus", crate::icons::IconSize::Control, p.secondary)
                                    .group_hover("new-session", move |s| {
                                        s.text_color(rgb(p.primary))
                                    }),
                            )
                            .when(self.prompt.is_none() && self.picker.is_none(), |d| {
                                d.tooltip(move |_, cx| {
                                    cx.new(|_| FindHint {
                                        text: "新建会话 · SSH".to_owned(),
                                        palette: p,
                                    })
                                    .into()
                                })
                            })
                            .map(|button| {
                                self.panel_button(button, false, cx, |s, _, w, cx| {
                                    w.focus(&s.focus);
                                    s.act(Action::Ssh, cx);
                                })
                            }),
                    ),
            );
        }
        self.panels.keyboard.begin_content();
        if self.panels.section == Section::Remote && self.desk().is_some() {
            return outer.child(
                side.child(
                    self.explorer(cx)
                        .relative()
                        .left(px(self.paint.motion.side())),
                ),
            );
        } else if self.panels.section == Section::Project
            && self.project.has_tree
            && self.project.show_tree
        {
            side = side
                .child(self.tree_switch("项目操作与搜索结果", cx))
                .child(
                    self.project_panel(cx)
                        .relative()
                        .left(px(self.paint.motion.side())),
                );
        } else if self.panels.section == Section::Git {
            let list = div().flex().flex_col().size_full().min_h_0().pb_3();
            side = side.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        self.git_side(list, cx)
                            .relative()
                            .left(px(self.paint.motion.side())),
                    ),
            );
        } else {
            let list = div().flex().flex_col().pb_3();
            let rows = match self.panels.section {
                Section::Sessions | Section::Remote => self.session_rows(list, cx),
                Section::Project => self.project_rows(list, cx),
                Section::Tools => self.tool_rows(list, cx),
                Section::Git => list,
            };
            side = side.child(
                div()
                    .id(("sidebar-list", self.panels.section as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.paint.motion.scroll)
                    .on_drag_move::<crate::hub::HostDrag>(cx.listener(
                        |s, e: &DragMoveEvent<crate::hub::HostDrag>, _, cx| {
                            s.host_edge_scroll(e.event.position, cx)
                        },
                    ))
                    .child(
                        rows.id("list-content")
                            .relative()
                            .left(px(self.paint.motion.side()))
                            .on_scroll_wheel(cx.listener(|s, event: &ScrollWheelEvent, _, cx| {
                                if s.paint.motion.scroll_list(event) {
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            })),
                    ),
            );
        }
        outer.child(side)
    }
}
