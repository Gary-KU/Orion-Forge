//! Floating workbench overlays extracted from `view.rs` to keep the main
//! render path focused on pane layout and text painting.
use super::*;

#[derive(Default)]
pub(crate) struct TermSearch {
    pub open: bool,
    pub query: String,
    pub case_sensitive: bool,
    pub hits: Vec<forge_terminal::SearchHit>,
    pub current: usize,
}

impl Workspace {
    pub(super) fn focus_break_card(
        &self,
        reveal: f32,
        skin: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let progress = 1. - (1. - reveal).powi(3);
        let (_, _, minutes) = self.audio.dial(self.appearance.audio);
        div()
            .absolute()
            .top(px(64. + (1. - progress) * 8.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("focus-break-card")
                    .occlude()
                    .opacity(progress)
                    .w(px(330.))
                    .max_w_full()
                    .mx_3()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgba(skin.edge))
                    .bg(rgba((skin.elevated << 8) | 0xe9))
                    .shadow_lg()
                    .child(div().text_color(rgb(skin.primary)).child("专注结束"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(skin.secondary))
                            .child(format!("休息 {minutes} 分钟，或开始下一轮专注。")),
                    )
                    .child(div().flex().justify_end().gap_2().children(
                        [(false, "继续工作"), (true, "开始休息")].map(|(rest, label)| {
                            div()
                                .id(("focus-break-choice", usize::from(rest)))
                                .cursor_pointer()
                                .rounded(px(7.))
                                .px_3()
                                .py_1()
                                .text_size(px(13.))
                                .text_color(rgb(skin.primary))
                                .bg(rgba(if rest { skin.soft } else { skin.hairline }))
                                .hover(move |d| d.bg(rgb(skin.hover)))
                                .child(label)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    w.focus(&s.focus);
                                    s.choose_focus_break(rest, cx);
                                }))
                        }),
                    )),
            )
    }

    pub(crate) fn open_term_search(&mut self, cx: &mut Context<Self>) {
        let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return;
        };
        if let Some((a, b)) = self.interaction.selection
            && a.0 == b.0
            && a.1 != b.1
        {
            let text = sh.frame.selected_text(a, b);
            let trimmed = text.trim();
            if !trimmed.is_empty() && trimmed.len() <= 128 && !trimmed.contains('\n') {
                self.interaction.term_search.query = trimmed.to_owned();
            }
        }
        self.interaction.term_search.open = true;
        self.refresh_term_search(true);
        cx.notify();
    }

    pub(crate) fn close_term_search(&mut self) {
        self.interaction.term_search.open = false;
        self.interaction.term_search.hits.clear();
        self.interaction.term_search.current = 0;
    }

    pub(crate) fn refresh_term_search(&mut self, jump: bool) {
        let query = self.interaction.term_search.query.clone();
        let cs = self.interaction.term_search.case_sensitive;
        let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
        else {
            self.interaction.term_search.hits.clear();
            return;
        };
        let hits = sh.term.search_scrollback(&query, cs, 1000);
        self.interaction.term_search.hits = hits;
        self.interaction.term_search.current = 0;
        if jump && let Some(first) = self.interaction.term_search.hits.first() {
            sh.term.scroll_to_raw_line(first.raw);
        }
    }

    pub(crate) fn step_term_search(&mut self, prev: bool) {
        let n = self.interaction.term_search.hits.len();
        if n == 0 {
            return;
        }
        self.interaction.term_search.current = if prev {
            (self.interaction.term_search.current + n - 1) % n
        } else {
            (self.interaction.term_search.current + 1) % n
        };
        let raw = self.interaction.term_search.hits[self.interaction.term_search.current].raw;
        if let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            sh.term.scroll_to_raw_line(raw);
        }
    }

    pub(super) fn term_search_bar(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.interaction.term_search.open
            || !matches!(
                self.tabs.get(self.active).map(|t| &t.content),
                Some(Content::Shell(_))
            )
        {
            return None;
        }
        let skin = self.theme.palette();
        let top = f32::from(active_bounds.origin.y)
            + if self.interaction.broadcast_input {
                40.
            } else {
                8.
            };
        // Keep the entire field and navigation cluster inside the workspace
        // even when the active pane is the narrow left half of a split.
        let width = (room - 24.).clamp(0., 392.);
        let right =
            (room - f32::from(active_bounds.right()) + 12.).clamp(0., (room - width - 12.).max(0.));
        let count_text = if self.interaction.term_search.query.is_empty() {
            String::new()
        } else if self.interaction.term_search.hits.is_empty() {
            "无匹配".to_owned()
        } else {
            format!(
                "{}/{}",
                self.interaction.term_search.current + 1,
                self.interaction.term_search.hits.len()
            )
        };
        let empty = self.interaction.term_search.query.is_empty();
        let cs = self.interaction.term_search.case_sensitive;
        Some(
            div()
                .absolute()
                .top(px(top))
                .right(px(right))
                .w(px(width))
                .h(px(34.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(R_MD))
                .bg(rgba((skin.elevated << 8) | 0xf2))
                .border_1()
                .border_color(rgba(skin.edge))
                .text_size(px(12.))
                .child(crate::icons::icon(
                    "search",
                    crate::icons::IconSize::Small,
                    skin.secondary,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(fonts::mono())
                        .text_color(rgb(if empty { skin.secondary } else { skin.primary }))
                        .child(if empty {
                            "查找终端输出…".to_owned()
                        } else {
                            self.interaction.term_search.query.clone()
                        }),
                )
                .when(!count_text.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(if self.interaction.term_search.hits.is_empty() {
                                skin.error
                            } else {
                                skin.secondary
                            }))
                            .child(count_text),
                    )
                })
                .child(
                    div()
                        .id("ts-case")
                        .px(px(5.))
                        .py(px(2.))
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .when(cs, |d| d.bg(rgb(skin.active)).text_color(rgb(skin.accent)))
                        .when(!cs, |d| d.text_color(rgb(skin.secondary)))
                        .hover(move |h| h.bg(rgb(skin.hover)))
                        .child("Aa")
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus);
                            s.interaction.term_search.case_sensitive =
                                !s.interaction.term_search.case_sensitive;
                            s.refresh_term_search(true);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("ts-prev")
                        .px(px(5.))
                        .py(px(2.))
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .text_color(rgb(skin.secondary))
                        .hover(move |h| h.bg(rgb(skin.hover)).text_color(rgb(skin.primary)))
                        .child("↑")
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus);
                            s.step_term_search(true);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("ts-next")
                        .px(px(5.))
                        .py(px(2.))
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .text_color(rgb(skin.secondary))
                        .hover(move |h| h.bg(rgb(skin.hover)).text_color(rgb(skin.primary)))
                        .child("↓")
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus);
                            s.step_term_search(false);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("ts-close")
                        .px(px(5.))
                        .py(px(2.))
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .text_color(rgb(skin.secondary))
                        .hover(move |h| h.bg(rgb(skin.hover)).text_color(rgb(skin.primary)))
                        .child("×")
                        .on_click(cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus);
                            s.close_term_search();
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn minimap_restore_button(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let skin = self.theme.palette();
        let top = f32::from(active_bounds.origin.y) + 10.;
        let right = (room - f32::from(active_bounds.right())).max(0.) + 6.;
        div()
            .id("minimap-restore")
            .absolute()
            .top(px(top))
            .right(px(right))
            .w(px(22.))
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(R_SM))
            .bg(rgba((skin.elevated << 8) | 0xcc))
            .border_1()
            .border_color(rgba(skin.hairline))
            .cursor_pointer()
            .hover(move |h| h.bg(rgb(skin.hover)).border_color(rgba(skin.edge)))
            .child(crate::icons::icon(
                "panel",
                crate::icons::IconSize::Small,
                skin.secondary,
            ))
            .on_click(cx.listener(|s, _, w, cx| {
                w.focus(&s.focus);
                s.toggle_minimap(cx);
            }))
    }

    pub(super) fn scroll_to_bottom_pill(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let Some(Tab {
            content: Content::Shell(sh),
            ..
        }) = self.tabs.get(self.active)
        else {
            return None;
        };
        let (at, max) = sh.term.scroll_position();
        if max == 0 || at >= max {
            return None;
        }
        let skin = self.theme.palette();
        let has_new = sh.term.is_dirty();
        let right = (room - f32::from(active_bounds.right())).max(0.) + 16.;
        let bottom_offset = f32::from(active_bounds.origin.y + active_bounds.size.height);
        let top = (bottom_offset - 40.).max(f32::from(active_bounds.origin.y) + 8.);
        Some(
            div()
                .id("scroll-to-bottom")
                .absolute()
                .top(px(top))
                .right(px(right))
                .h(px(28.))
                .px(px(11.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(R_SM))
                .bg(rgba((skin.elevated << 8) | 0xe8))
                .border_1()
                .border_color(rgba(if has_new {
                    (skin.accent << 8) | 0xcc
                } else {
                    skin.edge
                }))
                .text_size(px(12.))
                .text_color(rgb(skin.primary))
                .cursor_pointer()
                .hover(move |h| h.bg(rgb(skin.hover)))
                .when(has_new, |d| {
                    d.child(div().size(px(6.)).rounded_full().bg(rgb(skin.accent)))
                })
                .child("↓ 回到最新")
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus);
                    if let Some(Tab {
                        content: Content::Shell(sh),
                        ..
                    }) = s.tabs.get_mut(s.active)
                    {
                        let (_, max) = sh.term.scroll_position();
                        sh.term.scroll_with_edges(-(max as i32));
                        s.interaction.selection = None;
                        cx.notify();
                    }
                })),
        )
    }

    pub(super) fn broadcast_banner(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.interaction.broadcast_input {
            return None;
        }
        let count = self.broadcast_shell_count();
        if count < 2 {
            return None;
        }
        let skin = self.theme.palette();
        let top = f32::from(active_bounds.origin.y) + 8.;
        let right = (room - f32::from(active_bounds.right())).max(0.) + 16.;
        Some(
            div()
                .id("broadcast-banner")
                .absolute()
                .top(px(top))
                .right(px(right))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(R_SM))
                .bg(rgba((skin.warn << 8) | 0x26))
                .border_1()
                .border_color(rgba((skin.warn << 8) | 0xc8))
                .text_size(px(12.))
                .text_color(rgb(skin.primary))
                .cursor_pointer()
                .hover(move |h| h.bg(rgba((skin.warn << 8) | 0x3a)))
                .child(div().size(px(6.)).rounded_full().bg(rgb(skin.warn)))
                .child(format!("同步输入中 · {count} 窗格 · 点击关闭"))
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus);
                    s.toggle_broadcast(cx);
                })),
        )
    }

    pub(super) fn divider_line(
        &self,
        drag: tiles::Drag,
        line: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let mut hit = line;
        let mut strip = line;
        strip.origin = point(px(0.), px(0.));
        if drag.down {
            hit.origin.y -= px(3.);
            hit.size.height += px(6.);
            strip.origin.y = px(3.);
        } else {
            hit.origin.x -= px(3.);
            hit.size.width += px(6.);
            strip.origin.x = px(3.);
        }
        pane_at(hit)
            .occlude()
            .cursor(if drag.down {
                CursorStyle::ResizeUpDown
            } else {
                CursorStyle::ResizeLeftRight
            })
            .child(pane_at(strip).bg(rgba(skin.hairline)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if s.prompt.is_none() && s.picker.is_none() {
                        s.layout.divider_drag = Some(drag);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
    }

    pub(super) fn divider_drag_overlay(
        &self,
        drag: tiles::Drag,
        rail: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .cursor(if drag.down {
                CursorStyle::ResizeUpDown
            } else {
                CursorStyle::ResizeLeftRight
            })
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.dragging() {
                    let coord = if drag.down {
                        f32::from(e.position.y) - TOP
                    } else {
                        f32::from(e.position.x) - rail
                    };
                    if let Some(t) = &mut s.split {
                        t.set_ratio(
                            drag.id,
                            ((coord - drag.start) * 100. / drag.span.max(1.)).round() as i16,
                        );
                        s.layout.reveal_layout = true;
                    }
                } else {
                    s.layout.divider_drag = None;
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.layout.divider_drag = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.layout.divider_drag = None;
                    cx.notify();
                }),
            )
    }

    pub(super) fn autocomplete_popup(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        face: Face,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let crate::commands::suggest::Menu {
            prefix,
            items,
            selected,
            cursor: (cur_col, cur_row),
        } = self.suggest_menu()?;
        let skin = self.theme.palette();
        const ROW_H: f32 = 26.;
        let has_hints = items.iter().any(|it| !it.hint.is_empty());
        let pane_w = f32::from(active_bounds.size.width).min(room);
        let pane_h = f32::from(active_bounds.size.height);
        if pane_w < 108. || pane_h < ROW_H + 14. {
            return None;
        }
        let max_text_chars = items
            .iter()
            .map(|it| it.text.chars().count())
            .max()
            .unwrap_or(6);
        let content_w = if has_hints {
            (max_text_chars as f32 * 7.5 + 108.).clamp(192., 236.)
        } else {
            (max_text_chars as f32 * 7.8 + 72.).clamp(164., 304.)
        };
        let popup_w = content_w.min(pane_w - 12.);
        let cell_w = face.cell();
        let line_h = f32::from(face.height);
        let anchor_col = cur_col.saturating_sub(prefix.chars().count());
        let left_bound = f32::from(active_bounds.left());
        let raw_left = left_bound + INSET_X + anchor_col as f32 * cell_w;
        let max_left = (f32::from(active_bounds.right()) - popup_w - 8.).max(left_bound + 4.);
        let left = raw_left.clamp(left_bound + 4., max_left);
        let below =
            f32::from(active_bounds.origin.y) + INSET_Y + (cur_row + 1) as f32 * line_h + 2.;
        let bottom = f32::from(active_bounds.origin.y + active_bounds.size.height);
        let upper = f32::from(active_bounds.origin.y) + 4.;
        let above = below - line_h - 4.;
        let down = bottom - 4. - below;
        let up = above - upper;
        // Keep keyboard focus in the visible row window; preserve original
        // item indexes for mouse acceptance.
        let capacity = (((down.max(up) - 10.) / ROW_H) as usize).max(1);
        let count = items.len().min(capacity);
        let start = selected
            .unwrap_or(0)
            .saturating_sub(count / 2)
            .min(items.len() - count);
        let popup_h = count as f32 * ROW_H + 10.;
        let top = if popup_h <= down || down >= up {
            below.min(bottom - 4. - popup_h).max(upper)
        } else {
            (above - popup_h).max(upper)
        };
        let rows = items
            .into_iter()
            .enumerate()
            .skip(start)
            .take(count)
            .map(|(i, item)| {
                let is_sel = selected == Some(i);
                let hint = item.hint;
                let source = if hint.is_empty() {
                    item.kind.source_label()
                } else {
                    hint
                };
                let ink = skin.suggestion_ink(if is_sel { skin.active } else { skin.elevated });
                let mut label = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .px(px(7.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(fonts::mono())
                    .text_size(px(12.));
                // One element per style run, not per character.
                let mut from = 0;
                let mut bold = item.matches.contains(&0);
                for bi in item
                    .text
                    .char_indices()
                    .map(|(i, _)| i)
                    .skip(1)
                    .chain([item.text.len()])
                {
                    let next = item.matches.binary_search(&bi).is_ok();
                    if bi == item.text.len() || next != bold {
                        label = label.child(
                            div()
                                .flex_none()
                                .text_color(rgb(if bold || is_sel { skin.primary } else { ink }))
                                .when(bold, |d| d.font_weight(FontWeight::BOLD))
                                .child(item.text[from..bi].to_owned()),
                        );
                        from = bi;
                        bold = next;
                    }
                }
                div()
                    .id(("ac-item", i))
                    .h(px(ROW_H))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .rounded(px(R_SM))
                    .when(is_sel, |d| d.bg(rgb(skin.active)))
                    .when(!is_sel, |d| d.hover(move |h| h.bg(rgb(skin.hover))))
                    .child(label)
                    .when(popup_w >= if hint.is_empty() { 132. } else { 168. }, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .pr(px(8.))
                                .text_size(px(11.))
                                .text_color(rgb(ink))
                                .child(source),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.accept_suggestion(i, !hint.is_empty(), cx);
                        cx.notify();
                    }))
            });
        Some(
            div()
                .absolute()
                .top(px(top))
                .left(px(left))
                .w(px(popup_w))
                .occlude()
                .p(px(4.))
                .flex()
                .flex_col()
                .rounded(px(R_MD))
                .overflow_hidden()
                .bg(rgb(skin.elevated))
                .border_1()
                .border_color(rgba(skin.edge))
                .children(rows),
        )
    }

    pub(super) fn wallpaper_scrim(&self) -> Div {
        let p = self.theme.palette();
        let light = p.is_light();
        // 0 = 均衡 (default), 1 = 清透, 2 = 护眼
        let alpha = match (self.appearance.backdrop.scrim, light) {
            (1, true) => 0x30,
            (1, false) => 0x22,
            (2, true) => 0x86,
            (2, false) => 0x70,
            (_, true) => 0x58,
            (_, false) => 0x42,
        };
        div().absolute().inset_0().bg(rgba((p.canvas << 8) | alpha))
    }
}
