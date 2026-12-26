use super::*;

mod scene;
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(windows)]
        self.paint.output_paint.begin_frame();
        self.paint.grid_batches.borrow_mut().begin(
            window.scale_factor(),
            self.visible().iter().flatten().count(),
        );
        self.advance_hub(window);
        self.sync_git(cx);
        self.sync_bars(window, cx);
        self.sync_drafts(window, cx);
        self.sync_profile_query();
        let viewport = window.viewport_size();
        let skin = self.theme.palette();
        if let Some(sky) = self.weather.preview_sky() {
            if self.appearance_open() {
                return self.weather_preview(sky, skin, window, cx);
            }
            self.weather.cancel_preview();
        }
        let (rail, room, right) = self.panels.rail.layout(
            f32::from(viewport.width),
            self.panels.sidebar_hidden,
            self.panels.right_tools || self.panels.shortcut_rail,
        );
        let resizable = self.left_resizable()
            && self.prompt.is_none()
            && self.picker.is_none()
            && !self.hub_open()
            && self.layout.divider_drag.is_none()
            && self.welcome.is_none();
        if !resizable {
            self.panels.rail.release();
        }
        self.schedule_follow(cx);
        self.paint.tab_names.groups.sync(self.tabs.len());
        let (slide, animating) = self.slide_frame(room + right, window);
        #[cfg(windows)]
        let pending_hint = self
            .tabs
            .get(self.active)
            .is_some_and(|tab| matches!(&tab.content, Content::Shell(sh) if sh.term.is_dirty()));
        let hint = self.history_hint();
        let serial_active = self.serial_session().is_some();
        let footer_visible = serial_active
            || hint.is_some()
            || self.offer_ft()
            || self.log_recording()
            || !self.prefs.hide_status
            || !self.status.is_empty()
            || self.jobs.transfers.pending() > 0;
        let bottom = if serial_active {
            serial_tools::HEIGHT
        } else {
            BOTTOM
        };
        let height = f32::from(viewport.height) - TOP - if footer_visible { bottom } else { 0. };
        if let Some(guide) = &self.welcome {
            let maxed = window.is_maximized();
            return guide
                .render(&self.focus, viewport, skin, cx)
                .relative()
                .when(self.client_caption, |d| {
                    d.child(caption_overlay(skin, maxed))
                })
                .map(|d| caption::frame(d, window, self.client_caption))
                .when(self.hub_open(), |d| {
                    d.child(self.hub_overlay(
                        f32::from(viewport.width),
                        f32::from(viewport.height),
                        None,
                        cx,
                    ))
                });
        }
        let scene::Scene {
            body,
            second,
            symbols,
            mosaic,
            titles,
            active_bounds,
            code_active,
            minimap_width,
            mut label,
        } = self.pane_scene((rail, room, height), (slide, animating), skin, window, cx);
        // Draw above both panes and consume clicks before they can move focus.
        let appearance = self.appearance_open();
        let overlay = if appearance || self.hub_open() || self.session_open() {
            None
        } else if let Some(picker) = &self.picker {
            let trust = matches!(
                picker.items,
                picker::Choices::Trust(_) | picker::Choices::Launch(_)
            );
            Some(
                self.overlay(room, 12., self.picker_view(picker, height < 368., cx))
                    // Scrolling a long path must never move the selection from Cancel to Allow.
                    .when(!trust, |d| d.on_scroll_wheel(cx.listener(Self::wheel))),
            )
        } else {
            self.prompt.as_ref().map(|prompt| {
                if let Mode::Switch(index) = prompt.mode {
                    return self.switcher_panel(prompt, index, room, height, cx);
                }
                if let Mode::SerialLog(panel) = &prompt.mode {
                    return self.serial_log_panel(prompt, panel, room, height, cx);
                }
                if let Mode::DevTools = &prompt.mode {
                    return self.dev_tools_panel(room, height, cx);
                }
                if let Mode::SerialTools(owner) = &prompt.mode {
                    return self.serial_tool_panel(owner, room, height, cx);
                }
                if let Mode::Quick(files) = &prompt.mode {
                    return self.quick_panel(prompt, files, room, height, cx);
                }
                if let Mode::Publish(review) = &prompt.mode {
                    return self.review_panel(review, room, height, cx);
                }
                let top = if height < 410. { 18. } else { 62. };
                self.overlay(room, top, self.prompt_view(prompt, cx))
            })
        };
        #[cfg(windows)]
        let hint = if pending_hint {
            let current = self.history_hint();
            if !footer_visible && (current.is_some() || self.offer_ft()) {
                // Only a newly visible footer can change the terminal's height.
                window.request_animation_frame();
            }
            current
        } else {
            hint
        };
        let offer_ft = self.offer_ft() && hint.is_none();
        let index_chip = self.index_chip(cx);
        if let Some(state) = self.indicators(index_chip.is_some()) {
            label = state;
        }
        let pending = self.jobs.transfers.pending();
        if pending > 0 {
            label = format!("⇅ {pending}    {label}");
        }
        let footer = if serial_active {
            self.serial_footer(room, cx)
        } else {
            div()
                .h(px(BOTTOM))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .bg(rgb(skin.surface))
                .text_size(px(12.))
                .px_4()
                .when_some(self.audio.timer_text(false), |d, text| {
                    d.child(
                        div()
                            .id("pomodoro-status")
                            .flex_none()
                            .text_color(rgb(skin.accent))
                            .cursor_pointer()
                            .child(text)
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.focus_route() == crate::focus::Route::Workspace {
                                    s.open_appearance(cx);
                                    if s.appearance_open() {
                                        s.style_choice(crate::appearance::Choice::Page(7), cx);
                                    }
                                }
                            })),
                    )
                })
                .when(offer_ft, |d| d.child(self.ft_tip(cx)))
                .when_some(hint.clone(), |d, txt| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(rgb(skin.accent))
                            .child(txt),
                    )
                })
                .when(!offer_ft && hint.is_none(), |d| {
                    d.child(
                        div()
                            .flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(crate::icons::icon(
                                if self.status.is_empty() {
                                    "folder"
                                } else {
                                    "panel"
                                },
                                crate::icons::IconSize::Small,
                                skin.secondary,
                            ))
                            .child(
                                div()
                                    .text_color(rgb(skin.secondary))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(if self.status.is_empty() {
                                        self.tabs
                                            .get(self.active)
                                            .and_then(Tab::remote_file)
                                            .map(|f| format!("{}   {}", f.host, f.path))
                                            .unwrap_or_else(|| {
                                                if self.project.has_tree || !self.tabs.is_empty() {
                                                    let raw = self.cwd.display().to_string();
                                                    let max = if room < 700. { 36 } else { 58 };
                                                    middle_ellipsis(&raw, max)
                                                } else {
                                                    "本地工作区".into()
                                                }
                                            })
                                    } else {
                                        self.status.clone()
                                    }),
                            ),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(rgb(skin.secondary))
                        .when_some(index_chip, |d, chip| d.child(chip))
                        .when_some(self.completion_chip(cx), |d, chip| {
                            d.child(chip)
                                .child(div().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                        })
                        .when(!self.right_expanded() && room > 680., |d| {
                            d.child(
                                div()
                                    .id("open-quick-commands")
                                    .cursor_pointer()
                                    .rounded(px(4.))
                                    .px_1()
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                                    .child("快捷命令")
                                    .on_click(cx.listener(|s, _, _, cx| s.show_commands(cx))),
                            )
                            .child(div().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                        })
                        .when(self.can_session_log(), |d| d.child(self.log_indicator(cx)))
                        .when(self.tabs.is_empty() && self.jobs.operation.is_none(), |d| {
                            d.child(div().size(px(5.)).rounded_full().bg(rgb(skin.ok)))
                        })
                        .child(label),
                )
        };
        let tab_bar = self.tab_bar(room + right, window.is_maximized(), cx);
        let reduced = self.prefs.motion_level() == appearance::MotionLevel::Reduced;
        // Only request frames while the sheet or category highlight moves.
        if appearance && self.page_position().1 > 0. {
            window.request_animation_frame();
        }
        let reveal = if appearance
            && !reduced
            && let Some(start) = self.appearance.opened_at
        {
            let progress =
                crate::motion::entrance(start.elapsed().as_secs_f32(), self.prefs.rich_motion);
            if progress < 1. {
                window.request_animation_frame();
            }
            progress
        } else {
            1.
        };
        let sheet_offset = (1. - reveal) * if self.prefs.rich_motion { 20. } else { 12. };
        let sky = self.weather.layer(skin, reduced, cx);
        if sky.is_some() {
            window.request_animation_frame();
        }
        div()
            .size_full()
            .relative()
            .flex()
            .bg(rgb(skin.canvas))
            .text_color(rgb(skin.primary))
            .font_family(fonts::ui())
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .map(|d| self.bind_jump_mark(d, cx))
            .when(
                self.region_active() && self.focus_route() == crate::focus::Route::Workspace,
                |d| d.capture_any_mouse_down(cx.listener(|s, _, _, cx| s.return_to_content(cx))),
            )
            .map(|d| symbols.bind(d, cx))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(Self::mouse_history),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(Self::mouse_history),
            )
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(tab_bar)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_1()
                                            .min_h_0()
                                            .relative()
                                            .when_some(
                                                self.appearance.backdrop.image(),
                                                |d, image| {
                                                    d.child(
                                                        div()
                                                            .absolute()
                                                            .inset_0()
                                                            .overflow_hidden()
                                                            .opacity(
                                                                f32::from(
                                                                    if self.tabs.is_empty() {
                                                                        self.appearance
                                                                            .backdrop
                                                                            .opacity()
                                                                    } else {
                                                                        self.appearance
                                                                            .backdrop
                                                                            .work_opacity(
                                                                                self.theme,
                                                                            )
                                                                    },
                                                                ) / 100.,
                                                            )
                                                            .child(
                                                                img(image)
                                                                    .size_full()
                                                                    .object_fit(ObjectFit::Cover),
                                                            ),
                                                    )
                                                    .when(!self.tabs.is_empty(), |d| {
                                                        d.child(self.wallpaper_scrim())
                                                    })
                                                },
                                            )
                                            .when_some(sky, |d, layer| d.child(layer))
                                            .child(body)
                                            .children(second)
                                            .when(titles, |d| {
                                                d.children(mosaic.panes.iter().enumerate().map(
                                                    |(slot, &(i, b))| {
                                                        self.pane_title(slot, i, b, cx)
                                                    },
                                                ))
                                            })
                                            .children(mosaic.lines.into_iter().map(
                                                |(drag, line)| self.divider_line(drag, line, cx),
                                            ))
                                            .when_some(
                                                self.broadcast_banner(active_bounds, room, cx),
                                                |d, el| d.child(el),
                                            )
                                            .when_some(
                                                self.term_search_bar(active_bounds, room, cx),
                                                |d, el| d.child(el),
                                            )
                                            .when_some(
                                                self.scroll_to_bottom_pill(active_bounds, room, cx),
                                                |d, el| d.child(el),
                                            )
                                            .when_some(
                                                self.autocomplete_popup(
                                                    active_bounds,
                                                    room,
                                                    self.face(self.active),
                                                    cx,
                                                ),
                                                |d, el| d.child(el),
                                            )
                                            .when_some(
                                                self.jump_hint_banner(
                                                    active_bounds,
                                                    room,
                                                    minimap_width,
                                                    cx,
                                                ),
                                                |d, el| d.child(el),
                                            )
                                            .when(code_active && self.minimap.hidden, |d| {
                                                d.child(self.minimap_restore_button(
                                                    active_bounds,
                                                    room,
                                                    cx,
                                                ))
                                            })
                                            .when_some(self.layout.divider_drag, |d, drag| {
                                                d.child(self.divider_drag_overlay(drag, rail, cx))
                                            })
                                            .children(overlay),
                                    )
                                    .when(footer_visible, |d| d.child(footer)),
                            )
                            .child(self.right_column(right, cx)),
                    ),
            )
            .when(resizable, |d| d.child(self.rail_grip(cx)))
            .children(self.session_overlay(viewport, cx))
            .when(appearance, |d| {
                let (w, h) = (f32::from(viewport.width), f32::from(viewport.height));
                let inset = if w < 680. || h < 510. { 0. } else { 12. };
                let sheet = self.gallery((w - 2. * inset).max(0.), (h - 2. * inset).max(0.), cx);
                // Sibling hitboxes prevent sheet clicks reaching the dismiss target.
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("settings-dismiss")
                                .absolute()
                                .inset_0()
                                .bg(rgba(
                                    (Palette::SETTINGS_SCRIM & !255)
                                        | (((Palette::SETTINGS_SCRIM & 255) as f32 * reveal)
                                            as u32),
                                ))
                                .on_click(cx.listener(|s, _, _, cx| s.close_settings(cx))),
                        )
                        .child(
                            sheet
                                .opacity(0.76 + 0.24 * reveal)
                                .absolute()
                                .top(px(inset))
                                .right(px(inset - sheet_offset)),
                        ),
                )
            })
            .when(self.hub_open(), |d| {
                let mut bounds = active_bounds;
                bounds.origin.x += px(rail);
                bounds.origin.y += px(TOP);
                d.child(self.hub_overlay(
                    f32::from(viewport.width),
                    f32::from(viewport.height),
                    Some(bounds),
                    cx,
                ))
            })
            .when_some(self.audio.break_decision, |d, started| {
                let elapsed = started.elapsed().as_secs_f32();
                let reveal = if reduced {
                    1.
                } else {
                    (elapsed / 0.38).min(1.)
                };
                if reveal < 1. {
                    window.request_animation_frame();
                }
                d.child(self.focus_break_card(reveal, skin, cx))
            })
            .map(|d| caption::frame(d, window, self.client_caption))
    }
}
