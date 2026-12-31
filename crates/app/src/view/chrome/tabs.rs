use super::*;

impl Workspace {
    pub(super) fn tool(
        &self,
        glyph: &'static str,
        title: &'static str,
        action: Action,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        let tip = if title.is_empty() && self.prompt.is_none() && self.picker.is_none() {
            let split = self.split.is_some();
            let (label, chord) = match &action {
                Action::Switch => ("快速切换标签", Some("Ctrl+Shift+P")),
                Action::Cmd | Action::PowerShell | Action::PreferredShell => {
                    ("新建本地终端", Some("Ctrl+Shift+T"))
                }
                Action::Split if self.project_terminal().is_some() => ("合并上方窗格", None),
                Action::Split if split => ("合并分屏", None),
                Action::Split => ("分屏", None),
                Action::RemoteSearch => ("远端搜索", Some("Ctrl+Shift+F")),
                Action::Search => ("全文搜索", Some("Ctrl+Shift+F")),
                _ => ("", None),
            };
            (!label.is_empty()).then(|| match chord {
                Some(chord) => {
                    let hint = self.keys.hint(chord);
                    if hint == "未设置" || hint.is_empty() {
                        label.to_owned()
                    } else {
                        format!("{label} ({hint})")
                    }
                }
                None => label.to_owned(),
            })
        } else {
            None
        };
        div()
            .id(glyph)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(28.))
            .min_w(px(28.))
            .px(px(6.))
            .cursor_pointer()
            .rounded(px(R_SM))
            .text_color(rgb(p.secondary))
            .text_size(px(12.))
            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
            .when(!title.is_empty(), |d| d.child(title))
            .when_some(tip, |d, text| {
                d.tooltip(move |_, cx| {
                    cx.new(|_| FindHint {
                        text: text.clone(),
                        palette: p,
                    })
                    .into()
                })
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.act(action.clone(), cx);
                cx.stop_propagation();
            }))
    }
    fn chrome_icon_btn(
        &self,
        id: &'static str,
        glyph: &'static str,
        tip_text: String,
        (active, enabled): (bool, bool),
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = self.theme.palette();
        let show_tip = self.prompt.is_none() && self.picker.is_none();
        let color = if active { p.accent } else { p.secondary };
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(R_SM))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                    .active(move |d| d.bg(rgb(p.active)))
            })
            .when(!enabled, |d| d.opacity(0.38))
            .child(icon(glyph, crate::icons::IconSize::Control, color))
            .when(show_tip, |d| {
                d.tooltip(move |_, cx| {
                    cx.new(|_| FindHint {
                        text: tip_text.clone(),
                        palette: p,
                    })
                    .into()
                })
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if !enabled {
                    return;
                }
                w.focus(&s.focus);
                on_click(s, cx);
                cx.notify();
            }))
    }

    pub(crate) fn tab_strip_layout(
        &self,
        room: f32,
        entry_count: usize,
    ) -> (crate::motion::Strip, bool, bool, bool, bool) {
        let want_switcher = self.tabs.len() > 1;
        let want_split = match self.project_terminal() {
            Some(_) => self.visible_all()[2].is_some(),
            None => !self.tabs.is_empty(),
        };
        let caption = self.client_caption;
        let base_full = crate::motion::Strip::controls_width(want_switcher, want_split, caption);
        let show_session =
            room >= base_full + crate::motion::Strip::SESSION_CLUSTER_RESERVE + 96.;
        let session_w = if show_session {
            crate::motion::Strip::SESSION_CLUSTER_RESERVE
        } else {
            0.
        };
        let full = base_full + session_w;
        let show_switcher = want_switcher && room >= full;
        let without_switcher =
            crate::motion::Strip::controls_width(show_switcher, want_split, caption) + session_w;
        let show_divider = room >= without_switcher;
        let controls =
            without_switcher - if show_divider { 0. } else { crate::motion::Strip::DIVIDER_RESERVE };
        (
            crate::motion::Strip::for_bar(room, entry_count, controls),
            show_switcher,
            want_split,
            show_divider,
            show_session,
        )
    }

    pub(in crate::view) fn tab_bar(
        &mut self,
        room: f32,
        maxed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let entries = self.tab_strip_entries();
        let count = entries.len();
        let (g, show_switcher, show_split, show_divider, show_session) =
            self.tab_strip_layout(room, count);
        let compact = g.compact;
        let numbers = self.tabs.len() > 1 && !self.prefs.hide_numbers;
        let gap = if g.tab < 115. { 4. } else { 7. };
        let digits = if numbers {
            (self.tabs.len().ilog10() + 1).max(2) as usize
        } else {
            0
        };
        let close_target = if compact { 26. } else { 28. };
        let show_glyph = !compact || !numbers;
        let glyph_size = if compact { 14. } else { 16. };
        // Keep every name stable across selection changes, including 100+ tabs.
        let label_width = g.tab
            - 19.
            - if numbers {
                fonts::ordinal_width(digits) + gap
            } else {
                0.
            }
            - if show_glyph {
                glyph_size + 2. + gap
            } else {
                0.
            }
            - close_target
            - gap;
        self.paint.tab_names.refresh(
            &self.tabs,
            (label_width / if compact { 6.1 } else { 6.7 })
                .floor()
                .max(5.) as usize,
        );
        self.paint.tab_names.marks.sync_serial(&self.tabs);
        let mut offset = self.paint.motion.offset().min(g.limit);
        let cursor = self.focused_tab_slot();
        if let Some(slot) = cursor {
            offset = g.reveal(slot, offset);
        }
        let (start, end) = if g.width > 0. {
            (
                (offset / g.tab) as usize,
                (((offset + g.width) / g.tab).ceil() as usize).min(count),
            )
        } else {
            (0, 0)
        };
        let mut strip = div()
            .relative()
            .flex()
            .h_full()
            .flex_none()
            .items_start()
            .left(px(start as f32 * g.tab - offset));
        if self.tabs.is_empty() {
            strip = strip.child(div().flex().h_full().items_center().pl_2().child("工作台"));
        }
        let active_slot = self.paint.tab_names.groups.slot(self.tab_strip_active());
        let show_tip = self.prompt.is_none() && self.picker.is_none();
        for (slot, &i) in entries.iter().enumerate().take(end).skip(start) {
            let group = self.paint.tab_names.groups.group(i);
            let t = &self.tabs[i];
            let active = active_slot == self.paint.tab_names.groups.slot(i);
            let dirty = group.map_or_else(
                || t.dirty(),
                |tree| {
                    tree.leaves()
                        .into_iter()
                        .flatten()
                        .any(|j| self.tabs[j].dirty())
                },
            );
            let unseen = !active
                && !dirty
                && group.map_or_else(
                    || matches!(&t.content, Content::Shell(sh) if sh.term.is_dirty()),
                    |tree| {
                        tree.leaves().into_iter().flatten().any(|j| {
                            matches!(&self.tabs[j].content, Content::Shell(sh) if sh.term.is_dirty())
                        })
                    },
                );
            let mark = &self.paint.tab_names.marks.rows[i];
            let title = match mark.serial.as_ref() {
                Some(port) => port.live_title(&self.paint.tab_names.names[i]),
                None => self.paint.tab_names.names[i].clone(),
            };
            let ink = if active { p.primary } else { p.secondary };
            let tip_text = show_tip.then(|| tab_tooltip_text(&self.tabs, i, group, mark));
            let detail = mark
                .serial
                .as_ref()
                .filter(|_| group.is_none() && !numbers)
                .and_then(|port| {
                    use unicode_width::UnicodeWidthStr;
                    let budget = label_width;
                    port.detail(budget - title.as_ref().width() as f32 * 7. - gap)
                });
            let swatch = tab_swatch(t, &self.paint.tab_names, p);
            let tab = div()
                .id(("tab", i))
                .group("top-tab")
                .on_drop(self.upload_drop(i, cx))
                .relative()
                .flex()
                .flex_none()
                .overflow_hidden()
                .h(px(TOP))
                .w(px(g.tab.max(0.)))
                .items_center()
                .gap(px(gap))
                .pl(px(10.))
                .pr(px(4.))
                .cursor_pointer()
                .border_r_1()
                .border_color(rgba(p.hairline))
                .text_color(rgb(ink))
                .text_size(px(if compact { 12. } else { 12.5 }))
                .when(active, |d| {
                    // Flat flush tab blending into the canvas below, with a single
                    // crisp 2px top accent bar in the host/session swatch hue.
                    // The bar is absolute so the label never shifts on activation.
                    d.when(!self.appearance.backdrop.minimal_tabs, |d| {
                        let d = d.child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .right(px(0.))
                                .top(px(0.))
                                .h(px(2.))
                                .bg(rgb(swatch)),
                        );
                        if self.paint.motion.rich() {
                            let fade = self.paint.motion.tab_entry();
                            let alpha = (255. - 57. * fade) as u32;
                            d.bg(rgba((p.canvas << 8) | alpha))
                        } else {
                            d.bg(rgb(p.canvas))
                        }
                    })
                    .font_weight(FontWeight::MEDIUM)
                })
                .when(!active, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .right(px(0.))
                            .top(px(0.))
                            .h(px(2.))
                            .bg(rgba((swatch << 8) | 0x45)),
                    )
                })
                .when(!active && !self.paint.motion.rich(), |d| {
                    d.hover(move |d| d.bg(rgb(p.hover)))
                        .when(!compact, |d| {
                            d.on_hover(cx.listener(move |s, on: &bool, _, cx| {
                                if s.paint.motion.set_hovered_tab(i, *on) {
                                    cx.notify();
                                }
                            }))
                        })
                })
                .when(!active && self.paint.motion.rich(), |d| {
                    let alpha = (255. * self.paint.motion.hover_level(i)) as u32;
                    d.when(alpha > 0, |d| d.bg(rgba((p.hover << 8) | alpha)))
                        .on_hover(cx.listener(move |s, on: &bool, _, cx| {
                            let changed =
                                s.paint.motion.set_hovered_tab(i, *on)
                                    | s.paint.motion.hover_tab(i, *on);
                            if changed {
                                cx.notify();
                            }
                        }))
                })
                .when(group.is_none() && numbers, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .font_family(fonts::mono())
                            .text_size(px(fonts::ORDINAL_SIZE))
                            .text_color(rgb(if active { p.accent } else { p.secondary }))
                            .child(self.paint.tab_names.numbers[i].clone()),
                    )
                })
                .when_some(group, |d, tree| {
                    let count = match tree.leaves() {
                        [_, _, _, Some(_)] => "4",
                        [_, _, Some(_), _] => "3",
                        _ => "2",
                    };
                    d.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(3.))
                            .text_size(px(11.))
                            .text_color(rgb(if active { p.accent } else { p.secondary }))
                            .child(icon(
                                "split",
                                crate::icons::IconSize::Control,
                                if active { p.accent } else { ink },
                            ))
                            .child(count),
                    )
                })
                .when(show_glyph && group.is_none(), |d| {
                    if let Content::Code(_) = &t.content
                        && let Some(badge) = file_icons::badge_for_palette(&t.name, p)
                    {
                        d.child(file_icons::render_badge(badge, glyph_size + 2.))
                    } else {
                        d.child(icon(
                            mark.glyph,
                            if compact {
                                crate::icons::IconSize::Small
                            } else {
                                crate::icons::IconSize::Control
                            },
                            mark.color(p),
                        ))
                    }
                })
                .when(dirty || unseen, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(if dirty { p.accent } else { p.info })),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(title),
                )
                .when_some(detail, |d, text| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(p.secondary))
                            .child(text.clone()),
                    )
                })
                .when(group.is_none() && (!compact || active), |d| {
                    let close_interactive = active || self.paint.motion.tab_hovered(i);
                    d.child(
                        div()
                            .id(("close-tab", i))
                            .when(!active && !close_interactive, |d| d.opacity(0.))
                            .size(px(close_target))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .child(icon("close", crate::icons::IconSize::Small, p.secondary))
                            .when(close_interactive, |d| {
                                d.hover(move |d| d.bg(rgb(p.active))).on_click(cx.listener(
                                    move |s, _, w, cx| {
                                        cx.stop_propagation();
                                        if s.prompt.is_some()
                                            || s.picker.is_some()
                                            || i >= s.tabs.len()
                                            || s.paint.tab_names.groups.group(i).is_some()
                                            || (!active && !s.paint.motion.tab_hovered(i))
                                        {
                                            return;
                                        }
                                        w.focus(&s.focus);
                                        s.close_tab(i, cx);
                                        cx.notify();
                                    },
                                ))
                            }),
                    )
                })
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if s.prompt.is_some()
                            || s.picker.is_some()
                            || i >= s.tabs.len()
                            || s.paint.tab_names.groups.group(i).is_some()
                        {
                            return;
                        }
                        w.focus(&s.focus);
                        s.close_tab(i, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        if s.prompt.is_some()
                            || s.picker.is_some()
                            || i >= s.tabs.len()
                            || s.paint.tab_names.groups.group(i).is_some()
                        {
                            return;
                        }
                        w.focus(&s.focus);
                        s.open_menu(hub::Menu::Tab(i), e.position, cx);
                    }),
                )
                .when_some(tip_text, |d, text| {
                    d.tooltip(move |_, cx| {
                        cx.new(|_| explorer::Tip {
                            text: text.clone(),
                            palette: p,
                        })
                        .into()
                    })
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    w.focus(&s.focus);
                    if s.paint.tab_names.groups.group(i).is_some() {
                        s.layout.maximized = false;
                    }
                    s.act(Action::Select(i), cx);
                }));
            let tab = tab.when(cursor == Some(slot), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_2()
                        .border_color(rgb(p.accent)),
                )
            });
            // Left chrome: pl(4) + back(28) + fwd(28) + spacer(2) + 3*gap(2) = 68.
            let left = self.rail_width() + 68. + slot as f32 * g.tab - offset;
            strip = strip.child(self.draggable_tab(tab, i, left, g.tab.max(0.), cx));
        }
        let (left_overflow, right_overflow) = tab_overflow_edges(offset, g.limit);
        let tabs = div()
            .id("tabs")
            .relative()
            .flex()
            .flex_shrink()
            .min_w_0()
            .w(px(g.width))
            .h_full()
            .overflow_hidden()
            .when(g.width > 0. && g.tab * (count as f32) < g.width, |d| {
                // Only the unoccupied tail can drag. Tabs keep click, drop
                // and scroll handling even when there are hundreds of them.
                d.child(
                    self.tab_tail(
                        native_caption("tab-tail-drag", WindowControlArea::Drag),
                        g.tab,
                        offset,
                        cx,
                    )
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .left(px(g.tab * count as f32)),
                )
            })
            .child(strip)
            .when(
                g.width > 0. && !self.tabs.is_empty() && self.appearance.backdrop.minimal_tabs,
                |d| {
                    let full = (g.tab - 24.).max(20.);
                    let inset = (full * 0.25 * self.paint.motion.tab_entry()).round();
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(4.))
                            .h(px(2.))
                            .rounded_full()
                            .bg(rgb(p.accent))
                            .left(px(self.paint.motion.indicator() - offset + 12. + inset))
                            .w(px((full - 2. * inset).max(12.))),
                    )
                },
            )
            // Soft 18px theme-surface fades hint at hidden tabs without occluding pointer events.
            .when(g.width > 0. && left_overflow, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(18.))
                        .border_l_1()
                        .border_color(rgba(p.edge))
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(rgba((p.surface << 8) | 0xf2), 0.),
                            linear_color_stop(rgba(p.surface << 8), 1.),
                        )),
                )
            })
            .when(g.width > 0. && right_overflow, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(18.))
                        .border_r_1()
                        .border_color(rgba(p.edge))
                        .bg(linear_gradient(
                            270.,
                            linear_color_stop(rgba((p.surface << 8) | 0xf2), 0.),
                            linear_color_stop(rgba(p.surface << 8), 1.),
                        )),
                )
            })
            .on_scroll_wheel(cx.listener(move |s, event: &ScrollWheelEvent, _, cx| {
                if g.limit > 0. {
                    if s.paint.motion.wheel(event, g.limit) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }));
        let split = self.split.is_some();
        let can_back = self.can_navigate(false);
        let can_forward = self.can_navigate(true);
        let left_open = !self.panels.sidebar_hidden && !self.panels.rail.folded_left;
        let right_open = self.right_expanded();
        let has_peer = self.peer_index().is_some();
        let bottom_active = !self.layout.maximized && split;
        let left_hint = {
            let hint = self.keys.hint("Ctrl+Shift+B");
            if hint == "未设置" || hint.is_empty() {
                "切换左侧栏".to_owned()
            } else {
                format!("切换左侧栏 ({hint})")
            }
        };
        let peer_hint = {
            let hint = self.keys.hint("Ctrl+Shift+J");
            if hint == "未设置" || hint.is_empty() {
                "切换终端与代码".to_owned()
            } else {
                format!("切换终端与代码 ({hint})")
            }
        };
        let (can_disconnect, can_reconnect) = match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Shell(s)) => {
                let serial = s.term.serial_state();
                let exited = s.term.exited();
                let connected = match serial {
                    Some(state) => !exited && state != forge_terminal::SerialState::Disconnected,
                    None => !exited,
                };
                let reconnect = match serial {
                    Some(forge_terminal::SerialState::Disconnected) => !exited,
                    Some(_) => false,
                    None => exited && s.reconnect.is_some(),
                };
                (connected, reconnect)
            }
            _ => (false, false),
        };
        let session_new_btn = self.chrome_icon_btn(
            "session-new",
            "session-new",
            "新建会话 (SSH / 串口 / Shell / Telnet)".into(),
            (false, true),
            cx,
            |s, cx| s.act(Action::NewSession, cx),
        );
        let session_disconnect_btn = self.chrome_icon_btn(
            "session-disconnect",
            "session-disconnect",
            "断开当前会话（保留历史）".into(),
            (false, can_disconnect),
            cx,
            |s, cx| s.act(Action::Disconnect, cx),
        );
        let session_reconnect_btn = self.chrome_icon_btn(
            "session-reconnect",
            "session-reconnect",
            "重新连接当前会话".into(),
            (can_reconnect, can_reconnect),
            cx,
            |s, cx| s.act(Action::Reconnect, cx),
        );
        let back_btn = self.chrome_icon_btn(
            "nav-back",
            "arrow-left",
            "后退 (Alt+←)".into(),
            (false, can_back),
            cx,
            |s, cx| {
                s.travel(false);
                s.reveal_active_file_if_enabled(cx);
            },
        );
        let fwd_btn = self.chrome_icon_btn(
            "nav-forward",
            "arrow",
            "前进 (Alt+→)".into(),
            (false, can_forward),
            cx,
            |s, cx| {
                s.travel(true);
                s.reveal_active_file_if_enabled(cx);
            },
        );
        let left_btn = self.chrome_icon_btn(
            "toggle-left-panel",
            "sidebar",
            left_hint,
            (left_open, true),
            cx,
            |s, cx| s.toggle_sidebar(cx),
        );
        let bottom_tip = if has_peer {
            peer_hint
        } else if self.project_terminal().is_some() {
            if show_split {
                "合并上方窗格".to_owned()
            } else {
                "切换终端与代码".to_owned()
            }
        } else if split {
            "合并分屏".to_owned()
        } else {
            "分屏".to_owned()
        };
        let bottom_btn = self.chrome_icon_btn(
            "toggle-bottom-panel",
            "panel",
            bottom_tip,
            (bottom_active, !self.tabs.is_empty() && (has_peer || show_split)),
            cx,
            |s, cx| {
                if s.peer_index().is_some() {
                    s.act(Action::SwitchPeer, cx);
                } else {
                    s.act(Action::Split, cx);
                }
            },
        );
        let right_btn = self.chrome_icon_btn(
            "toggle-right-panel",
            "sidebar-right",
            "切换右侧栏".into(),
            (right_open, true),
            cx,
            |s, cx| {
                if s.right_expanded() {
                    s.set_right_panel(None, cx);
                } else {
                    let target = if s.panels.shortcut_rail {
                        commands::RightPanel::Shortcuts
                    } else {
                        commands::RightPanel::Sessions
                    };
                    s.set_right_panel(Some(target), cx);
                }
            },
        );
        // One 40px row: history nav, tabs, a drag gap, icon tools,
        // one-click panel toggles, and the native window buttons.
        div()
            .flex()
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .h(px(TOP))
            .gap(px(2.))
            .pl(px(4.))
            .bg(rgb(p.surface))
            .border_b_1()
            .border_color(rgba(p.hairline))
            .child(back_btn)
            .child(fwd_btn)
            .child(div().w(px(2.)).flex_none())
            .child(self.tab_tail(tabs, g.tab, offset, cx))
            .when(show_switcher, |d| {
                d.child(self.tool("down", "", Action::Switch, cx))
            })
            .child(
                self.tab_tail(
                    native_caption("rail-gap-drag", WindowControlArea::Drag),
                    g.tab,
                    offset,
                    cx,
                )
                .flex_1()
                .min_w_0()
                .h_full(),
            )
            .when(show_session, |d| {
                d.child(session_new_btn)
                    .child(session_disconnect_btn)
                    .child(session_reconnect_btn)
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .h(px(TOP))
                            .mx(px(3.))
                            .child(div().w(px(1.)).h(px(14.)).bg(rgba(p.hairline))),
                    )
            })
            .child(self.tool("plus", "", self.new_terminal(), cx))
            .when(show_split, |d| {
                d.child(self.tool(if split { "merge" } else { "split" }, "", Action::Split, cx))
            })
            .child(self.tool(
                "search",
                "",
                if self.panels.section == Section::Remote {
                    Action::RemoteSearch
                } else {
                    Action::Search
                },
                cx,
            ))
            .when(show_divider, |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .h(px(TOP))
                        .mx(px(3.))
                        .child(div().w(px(1.)).h(px(16.)).bg(rgba(p.edge))),
                )
            })
            .child(left_btn)
            .child(bottom_btn)
            .child(right_btn)
            .child(div().w(px(4.)).flex_none())
            .when(self.client_caption, |d| {
                d.child(crate::view::caption_buttons(p, maxed))
            })
    }
}

fn single_tab_tooltip(tab: &Tab, mark: Option<&tab_marks::Mark>) -> String {
    let (title, host, path) = labels::identity(tab);
    match &tab.content {
        Content::Code(_) => {
            if !host.is_empty() && !path.is_empty() {
                format!("{host}  ·  {}", labels::safe(path))
            } else if !path.is_empty() {
                labels::safe(path)
            } else {
                labels::safe(title)
            }
        }
        Content::Graph(_) => {
            if !path.is_empty() {
                labels::safe(path)
            } else {
                labels::safe(title)
            }
        }
        Content::Shell(shell) => {
            if let Some(port) = mark.and_then(|m| m.serial.as_ref()) {
                port.tooltip()
            } else if let Some(config) = shell.term.serial_config() {
                tab_marks::serial_tooltip_from_config(&config)
            } else if !host.is_empty() && host != title {
                format!("{}  ·  {}", labels::safe(title), labels::safe(host))
            } else {
                labels::safe(title)
            }
        }
    }
}

fn tab_tooltip_text(
    tabs: &[Tab],
    index: usize,
    group: Option<&tiles::Tree>,
    mark: &tab_marks::Mark,
) -> String {
    if let Some(tree) = group {
        let mut parts = Vec::new();
        for j in tree.leaves().into_iter().flatten() {
            if let Some(leaf) = tabs.get(j) {
                parts.push(single_tab_tooltip(leaf, None));
            }
        }
        if !parts.is_empty() {
            return parts.join("   |   ");
        }
    }
    single_tab_tooltip(&tabs[index], Some(mark))
}

fn tab_overflow_edges(offset: f32, limit: f32) -> (bool, bool) {
    (offset > 0.5, offset < limit - 0.5)
}

#[cfg(test)]
mod tests {
    use super::tab_overflow_edges;

    #[test]
    fn overflow_edges_track_hidden_tabs_on_both_sides() {
        assert_eq!(tab_overflow_edges(0., 0.), (false, false));
        assert_eq!(tab_overflow_edges(0., 120.), (false, true));
        assert_eq!(tab_overflow_edges(0.4, 120.), (false, true));
        assert_eq!(tab_overflow_edges(48., 120.), (true, true));
        assert_eq!(tab_overflow_edges(119.6, 120.), (true, false));
        assert_eq!(tab_overflow_edges(120., 120.), (true, false));
    }

    #[test]
    fn drag_and_tail_origins_match_prepended_nav_controls() {
        let left_chrome = 4. + 28. + 28. + 2. + 3. * 2.;
        assert_eq!(left_chrome, 68.);
        let card_left = left_chrome + 2.;
        assert_eq!(card_left, 70.);
    }
}
