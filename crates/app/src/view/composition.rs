use super::*;

mod scene;

struct StatusTip {
    text: String,
    palette: Palette,
}

impl Render for StatusTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(520.))
            .px_2()
            .py_1()
            .rounded(px(R_SM))
            .bg(rgb(self.palette.elevated))
            .border_1()
            .border_color(rgba(self.palette.edge))
            .shadow_md()
            .font_family(fonts::ui())
            .text_size(px(12.))
            .text_color(rgb(self.palette.primary))
            .child(self.text.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusTone {
    Neutral,
    Ok,
    Error,
}

impl StatusTone {
    fn color(self, skin: Palette) -> u32 {
        match self {
            Self::Neutral => skin.secondary,
            Self::Ok => skin.ok,
            Self::Error => skin.error,
        }
    }
}

fn status_tone(status: &str) -> StatusTone {
    if status.is_empty() {
        return StatusTone::Neutral;
    }
    const ERRORS: &[&str] = &[
        "未能保存",
        "保存未写入",
        "未写入",
        "失败",
        "错误",
        "拒绝",
        "缺失",
        "缺少",
        "未就绪",
        "未找到",
        "已阻止",
        "已失效",
        "已断开",
    ];
    if status.contains("可随时重连") {
        return StatusTone::Neutral;
    }
    if ERRORS.iter().any(|needle| status.contains(needle)) {
        return StatusTone::Error;
    }
    const OK: &[&str] = &["已保存", "已原位保存", "已复制", "就绪", "成功"];
    if OK.iter().any(|needle| status.contains(needle)) {
        return StatusTone::Ok;
    }
    StatusTone::Neutral
}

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
        let serial_active = self.serial_session().is_some();
        let paste_lines = self.paste_lines_active();
        let base_footer_visible = serial_active
            || paste_lines
            || self.offer_ft()
            || self.log_recording()
            || !self.prefs.hide_status
            || !self.status.is_empty()
            || self.jobs.transfers.pending() > 0;
        #[cfg(windows)]
        let hint = if base_footer_visible && pending_hint {
            // `pane_scene` pulls the dirty shell frame and recomputes `hint` right after.
            None
        } else {
            self.history_hint()
        };
        #[cfg(not(windows))]
        let hint = self.history_hint();
        let footer_visible = base_footer_visible || hint.is_some();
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
        // Draw at the root window above all chrome so modals isolate the rail,
        // tab bar, footer, right tools, and background RailHint tooltips.
        let (overlay_w, overlay_h) = (f32::from(viewport.width), f32::from(viewport.height));
        let appearance = self.appearance_open();
        let overlay = if appearance || self.hub_open() || self.session_open() {
            None
        } else if let Some(picker) = &self.picker {
            let trust = matches!(
                picker.items,
                picker::Choices::Trust(_) | picker::Choices::Launch(_)
            );
            let top = if overlay_h < 368. { 12. } else { TOP + 12. };
            Some(
                self.overlay(
                    overlay_w,
                    top,
                    self.picker_view(picker, overlay_h < 368., cx),
                )
                // Scrolling a long path must never move the selection from Cancel to Allow.
                .when(!trust, |d| d.on_scroll_wheel(cx.listener(Self::wheel))),
            )
        } else {
            self.prompt.as_ref().map(|prompt| {
                if let Mode::Switch(index) = prompt.mode {
                    return self.switcher_panel(prompt, index, overlay_w, overlay_h, cx);
                }
                if let Mode::SerialLog(panel) = &prompt.mode {
                    return self.serial_log_panel(prompt, panel, overlay_w, overlay_h, cx);
                }
                if let Mode::DevTools = &prompt.mode {
                    return self.dev_tools_panel(overlay_w, overlay_h, cx);
                }
                if let Mode::SerialTools(owner) = &prompt.mode {
                    return self.serial_tool_panel(owner, overlay_w, overlay_h, cx);
                }
                if let Mode::Quick(files) = &prompt.mode {
                    return self.quick_panel(prompt, files, overlay_w, overlay_h, cx);
                }
                if let Mode::Publish(review) = &prompt.mode {
                    return self.review_panel(review, overlay_w, overlay_h, cx);
                }
                let top = if overlay_h < 410. { 18. } else { TOP + 62. };
                self.overlay(overlay_w, top, self.prompt_view(prompt, cx))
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
        let no_hint = hint.is_none();
        let offer_ft = self.offer_ft() && no_hint;
        let index_chip = self.index_chip(cx);
        if let Some(state) = self.indicators(index_chip.is_some()) {
            if code_active && !label.is_empty() && !label.contains(&state) {
                label = format!("{label}  ·  {state}");
            } else {
                label = state;
            }
        }
        let pending = self.jobs.transfers.pending();
        if pending > 0 {
            label = format!("⇅ {pending}    {label}");
        }
        let audio_prefs = if self.appearance_open() {
            self.appearance.audio
        } else {
            self.audio.current_prefs()
        };
        #[cfg(windows)]
        let music_active = self.audio.music_playing.is_some();
        #[cfg(not(windows))]
        let music_active = false;
        let audio_active = music_active
            || self.audio.preview.is_some()
            || (self.audio.focus == ambience::Focus::Running && audio_prefs.focus_scene.is_some())
            || (!self.audio.focus_active() && audio_prefs.enabled.contains(&true));
        let footer = if serial_active {
            self.serial_footer(room, cx)
        } else {
            let op_progress = self.jobs.operation.as_ref().and_then(|_| {
                let started = self.jobs.operation_started?;
                let reduced = self.prefs.motion_level() == appearance::MotionLevel::Reduced;
                if !reduced {
                    window.request_animation_frame();
                }
                let t = if reduced {
                    0.35
                } else {
                    (started.elapsed().as_secs_f32() * 0.75) % 1.0
                };
                Some(t)
            });
            div()
                .relative()
                .h(px(BOTTOM))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .overflow_hidden()
                .bg(rgb(skin.surface))
                .text_size(px(12.))
                .px_4()
                .when_some(op_progress, |d, t| {
                    let bar_w = 120.0_f32;
                    let travel = (room + bar_w).max(bar_w);
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(t * travel - bar_w))
                            .w(px(bar_w))
                            .h(px(2.))
                            .bg(rgba((skin.accent << 8) | 0xc8)),
                    )
                })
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
                .when(paste_lines, |d| {
                    d.child(
                        div()
                            .id("paste-lines-cancel")
                            .flex_none()
                            .h(px(22.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .rounded(px(R_SM))
                            .bg(rgba((skin.warn << 8) | 0x26))
                            .border_1()
                            .border_color(rgba((skin.warn << 8) | 0xc8))
                            .text_color(rgb(skin.primary))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(move |h| h.bg(rgba((skin.warn << 8) | 0x3a)))
                            .child(div().size(px(5.)).rounded_full().bg(rgb(skin.warn)))
                            .child("停止逐行发送 (Esc)")
                            .on_click(cx.listener(|s, _, w, cx| {
                                cx.stop_propagation();
                                w.focus(&s.focus);
                                s.cancel_paste_lines();
                                cx.notify();
                            })),
                    )
                })
                .when(offer_ft, |d| d.child(self.ft_tip(cx)))
                .when_some(hint, |d, txt| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w(px(100.))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(rgb(skin.accent))
                            .child(txt),
                    )
                })
                .when(!offer_ft && no_hint, |d| {
                    let tone = status_tone(&self.status);
                    let status_color = tone.color(skin);
                    let is_error = tone == StatusTone::Error;
                    let status_text = if self.status.is_empty() {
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
                    };
                    d.child(
                        div()
                            .flex_1()
                            .min_w(px(100.))
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(crate::icons::icon(
                                if self.status.is_empty() {
                                    "folder"
                                } else {
                                    "panel"
                                },
                                crate::icons::IconSize::Small,
                                status_color,
                            ))
                            .child(
                                div()
                                    .id("status-message")
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(rgb(status_color))
                                    .when(!self.status.is_empty(), |d| {
                                        let full = if is_error {
                                            format!("完整错误（点击复制）：\n{}", self.status)
                                        } else {
                                            self.status.clone()
                                        };
                                        d.tooltip(move |_, cx| {
                                            cx.new(|_| StatusTip {
                                                text: full.clone(),
                                                palette: skin,
                                            })
                                            .into()
                                        })
                                    })
                                    .when(is_error, |d| {
                                        d.cursor_pointer().on_click(cx.listener(|s, _, _, cx| {
                                            if status_tone(&s.status) == StatusTone::Error {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    s.status.clone(),
                                                ));
                                                s.status = "已复制报错详情到剪贴板".into();
                                                cx.notify();
                                            }
                                        }))
                                    })
                                    .child(status_text),
                            ),
                    )
                })
                .child(
                    div()
                        .flex_shrink()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(rgb(skin.secondary))
                        .when_some(index_chip, |d, chip| d.child(chip))
                        .when_some(
                            self.prefs
                                .platform_hints
                                .then(|| {
                                    let tab = self.tabs.get(self.active);
                                    let path: std::borrow::Cow<'_, str> = tab
                                        .and_then(Tab::remote_file)
                                        .map(|f| std::borrow::Cow::Borrowed(f.path.as_str()))
                                        .or_else(|| {
                                            tab.and_then(|t| match &t.content {
                                                Content::Code(e) => match &e.origin {
                                                    Origin::Local(p) => Some(p.to_string_lossy()),
                                                    _ => None,
                                                },
                                                Content::Graph(g) => {
                                                    Some(std::borrow::Cow::Owned(g.caption()))
                                                }
                                                _ => None,
                                            })
                                        })
                                        .or_else(|| {
                                            self.desk().and_then(|d| {
                                                d.folder.as_ref().map(|f| {
                                                    std::borrow::Cow::Borrowed(f.path.as_str())
                                                })
                                            })
                                        })?;
                                    crate::platform_atlas::describe_path(&path)
                                })
                                .flatten(),
                            |d, hint| {
                                let full_tip = format!(
                                    "{} · {}\n{}\n（可在 Ctrl+K 或设置中关闭）",
                                    hint.platform, hint.badge, hint.summary
                                );
                                d.child(
                                    div()
                                        .id("status-platform-hint")
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded(px(R_SM))
                                        .bg(rgba(skin.soft))
                                        .border_1()
                                        .border_color(rgba(skin.hairline))
                                        .whitespace_nowrap()
                                        .text_size(px(forge_ui::TEXT_CAPTION))
                                        .line_height(px(14.))
                                        .text_color(rgb(skin.accent))
                                        .cursor_default()
                                        .tooltip(move |_, cx| {
                                            cx.new(|_| StatusTip {
                                                text: full_tip.clone(),
                                                palette: skin,
                                            })
                                            .into()
                                        })
                                        .child(hint.chip_text()),
                                )
                                .child(div().flex_none().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                            },
                        )
                        .when_some(self.completion_chip(cx), |d, chip| {
                            d.child(chip)
                                .child(div().flex_none().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                        })
                        .when(audio_active, |d| {
                            let muted = !audio_prefs.audible();
                            let tip = if muted {
                                "音频已静音（点击或按 Ctrl+Alt+M 取消静音）".to_owned()
                            } else {
                                format!(
                                    "音频播放中 · {}%（点击或按 Ctrl+Alt+M 一键静音）",
                                    audio_prefs.master
                                )
                            };
                            d.child(
                                div()
                                    .id("status-audio-mute")
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .cursor_pointer()
                                    .rounded(px(R_SM))
                                    .px(px(6.))
                                    .py(px(1.))
                                    .bg(rgba(if muted { skin.edge } else { skin.soft }))
                                    .text_color(rgb(if muted {
                                        skin.secondary
                                    } else {
                                        skin.accent
                                    }))
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| StatusTip {
                                            text: tip.clone(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                                    .child(div().size(px(5.)).rounded_full().bg(rgb(if muted {
                                        skin.muted
                                    } else {
                                        skin.ok
                                    })))
                                    .child(if muted {
                                        "已静音".to_owned()
                                    } else {
                                        format!("音频 {}%", audio_prefs.master)
                                    })
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.toggle_mute(cx);
                                    })),
                            )
                            .child(div().flex_none().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                        })
                        .when(!self.right_expanded() && room > 680., |d| {
                            d.child(
                                div()
                                    .id("open-quick-commands")
                                    .flex_none()
                                    .cursor_pointer()
                                    .rounded(px(forge_ui::R_XS))
                                    .px_1()
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                                    .child("快捷命令")
                                    .on_click(cx.listener(|s, _, _, cx| s.show_commands(cx))),
                            )
                            .child(div().flex_none().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                        })
                        .when_some(
                            {
                                let (errors, warnings) = self.active_diagnostic_counts();
                                lsp_widgets::diagnostic_pill(skin, errors, warnings)
                            },
                            |d, pill| {
                                d.child(
                                    div()
                                        .id("status-diag-pill")
                                        .flex_none()
                                        .cursor_pointer()
                                        .child(pill)
                                        .on_click(
                                            cx.listener(|s, _, _, cx| s.jump_diagnostic(true, cx)),
                                        ),
                                )
                                .child(div().flex_none().w(px(1.)).h(px(12.)).bg(rgba(skin.edge)))
                            },
                        )
                        .when(self.can_session_log(), |d| d.child(self.log_indicator(cx)))
                        .when(self.tabs.is_empty() && self.jobs.operation.is_none(), |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .size(px(5.))
                                    .rounded_full()
                                    .bg(rgb(skin.ok)),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(label),
                        ),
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
        if sky.is_some() && !reduced {
            window.request_animation_frame();
        }
        let backdrop_image = self.appearance.backdrop.image();
        let has_backdrop = backdrop_image.is_some();
        let has_sky = sky.is_some();
        let backdrop_opacity = {
            let bg = &self.appearance.backdrop;
            let effective = match self.appearance.opacity_drag {
                Some(drag) if self.tabs.is_empty() => drag.min(40),
                Some(drag) => {
                    let mut preview = bg.clone();
                    preview.set_opacity(drag);
                    preview.work_opacity(self.theme)
                }
                None if self.tabs.is_empty() => bg.opacity(),
                None => bg.work_opacity(self.theme),
            };
            f32::from(effective) / 100.
        };
        let minimap_restore_visible = code_active && self.minimap.hidden;
        let top_right_offset = if minimap_restore_visible { 36. } else { 0. };
        let mut top_right_bounds = active_bounds;
        top_right_bounds.origin.y += px(top_right_offset);
        top_right_bounds.size.height =
            (top_right_bounds.size.height - px(top_right_offset)).max(px(0.));
        let jump_hint =
            self.jump_hint_banner(top_right_bounds, room, height, minimap_width, cx);
        let lsp_hover = if jump_hint.is_some() {
            None
        } else {
            self.lsp_hover_overlay(top_right_bounds, room, height, minimap_width, cx)
        };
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
                                            .when_some(backdrop_image, |d, image| {
                                                d.child(
                                                    div()
                                                        .absolute()
                                                        .inset_0()
                                                        .overflow_hidden()
                                                        .opacity(backdrop_opacity)
                                                        .child(
                                                            img(image)
                                                                .size_full()
                                                                .object_fit(ObjectFit::Cover),
                                                        ),
                                                )
                                            })
                                            .when_some(sky, |d, layer| d.child(layer))
                                            .when(
                                                !self.tabs.is_empty() && (has_backdrop || has_sky),
                                                |d| d.child(self.wallpaper_scrim()),
                                            )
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
                                            .when_some(jump_hint, |d, el| d.child(el))
                                            .when_some(lsp_hover, |d, el| d.child(el))
                                            .when(minimap_restore_visible, |d| {
                                                d.child(self.minimap_restore_button(
                                                    active_bounds,
                                                    room,
                                                    cx,
                                                ))
                                            })
                                            .when_some(self.layout.divider_drag, |d, drag| {
                                                d.child(self.divider_drag_overlay(drag, rail, cx))
                                            }),
                                    )
                                    .when(footer_visible, |d| d.child(footer)),
                            )
                            .child(self.right_column(right, cx)),
                    ),
            )
            .when(resizable, |d| d.child(self.rail_grip(cx)))
            .children(self.session_overlay(viewport, cx))
            .children(overlay)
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
                    (elapsed / 0.18).min(1.)
                };
                if reveal < 1. {
                    window.request_animation_frame();
                }
                d.child(self.focus_break_card(reveal, skin, cx))
            })
            .map(|d| caption::frame(d, window, self.client_caption))
    }
}

#[cfg(test)]
mod tests {
    use super::{StatusTone, status_tone};

    #[test]
    fn status_tone_classifies_in_place_save_and_unwritten_errors() {
        assert_eq!(status_tone("已原位保存（已备份）"), StatusTone::Ok);
        assert_eq!(
            status_tone("已原位保存  host  main.c  ·  备份  bak"),
            StatusTone::Ok
        );
        assert_eq!(
            status_tone("文档或核对状态已变化，未写入"),
            StatusTone::Error
        );
        assert_eq!(status_tone("未输入 SAVE，未写入远端"), StatusTone::Error);
        assert_eq!(
            status_tone("草稿与基准版本一致，无需写入远端"),
            StatusTone::Neutral
        );
    }
}
