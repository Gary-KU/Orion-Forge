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
        div()
            .id(glyph)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(CONTROL))
            .min_w(px(CONTROL))
            .px(px(8.))
            .cursor_pointer()
            .rounded(px(R_SM))
            .text_color(rgb(p.secondary))
            .text_size(px(12.))
            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
            .when(!title.is_empty(), |d| d.child(title))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.act(action.clone(), cx);
                cx.stop_propagation();
            }))
    }
    pub(in crate::view) fn tab_bar(
        &mut self,
        room: f32,
        maxed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let count = self.paint.tab_names.groups.count(self.tabs.len());
        let g = crate::motion::Strip::new(room, count);
        let compact = g.compact;
        let numbers = self.tabs.len() > 1 && !self.prefs.hide_numbers;
        let gap = if g.tab < 115. { 4. } else { 7. };
        let digits = if numbers {
            (self.tabs.len().ilog10() + 1).max(2) as usize
        } else {
            0
        };
        let close_target = if compact { 22. } else { 26. };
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
            - if show_glyph { glyph_size + gap } else { 0. }
            - close_target
            - gap;
        self.paint.tab_names.refresh(
            &self.tabs,
            (label_width / if compact { 6.1 } else { 6.7 })
                .floor()
                .max(5.) as usize,
        );
        let mut offset = self.paint.motion.offset().min(g.limit);
        let cursor = self.focused_tab_slot();
        if let Some(slot) = cursor {
            offset = g.reveal(slot, offset);
        }
        let start = (offset / g.tab) as usize;
        let end = (((offset + g.width) / g.tab).ceil() as usize).min(count);
        let mut strip = div()
            .relative()
            .flex()
            .h_full()
            .flex_none()
            .items_center()
            .left(px(start as f32 * g.tab - offset));
        if self.tabs.is_empty() {
            strip = strip.child(div().flex().h_full().items_center().pl_2().child("工作台"));
        }
        for slot in start..end {
            let i = self.paint.tab_names.groups.at(slot);
            let group = self.paint.tab_names.groups.group(i);
            let t = &self.tabs[i];
            let active = self.paint.tab_names.groups.slot(self.active) == slot;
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
            let title = self.paint.tab_names.names[i].clone();
            let ink = if active { p.primary } else { p.secondary };
            let mark = &self.paint.tab_names.marks.rows[i];
            let detail = mark
                .serial
                .as_ref()
                .filter(|_| group.is_none() && !numbers)
                .and_then(|port| {
                    use unicode_width::UnicodeWidthStr;
                    let budget = label_width;
                    port.detail(budget - title.as_ref().width() as f32 * 7. - gap)
                });
            let swatch = tab_swatch(t, title.as_ref(), p);
            let tab = div()
                .id(("tab", i))
                .group("top-tab")
                .on_drop(self.upload_drop(i, cx))
                .relative()
                .flex()
                .flex_none()
                .overflow_hidden()
                .h(px(36.))
                .w(px(g.tab - 4.))
                .mx(px(2.))
                .rounded(px(R_MD))
                .items_center()
                .gap(px(gap))
                .pl(px(11.))
                .pr(px(5.))
                .cursor_pointer()
                .text_color(rgb(ink))
                .text_size(px(if compact { 12. } else { 13. }))
                .child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(3.))
                        .rounded_r(px(2.))
                        .bg(rgba((swatch << 8) | if active { 0xff } else { 0x99 })),
                )
                .when(active, |d| {
                    // Keep the close target centered. The top edge replaces
                    // the shadow without adding another element per tab.
                    d.when(!self.appearance.backdrop.minimal_tabs, |d| {
                        let d = d.border_t_2().border_color(rgb(p.accent)).pb(px(2.));
                        if self.paint.motion.rich() {
                            let fade = self.paint.motion.tab_entry();
                            let alpha = (255. - 57. * fade) as u32;
                            d.bg(rgba((p.active << 8) | alpha))
                        } else {
                            d.bg(rgb(p.active))
                        }
                    })
                    .font_weight(FontWeight::MEDIUM)
                })
                .when(!active && !self.paint.motion.rich(), |d| {
                    d.hover(move |d| d.bg(rgb(p.hover)))
                })
                .when(!active && self.paint.motion.rich(), |d| {
                    let alpha = (255. * self.paint.motion.hover_level(i)) as u32;
                    d.when(alpha > 0, |d| d.bg(rgba((p.hover << 8) | alpha)))
                        .on_hover(cx.listener(move |s, on: &bool, _, cx| {
                            if s.paint.motion.hover_tab(i, *on) {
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
                        && let Some(badge) = file_icons::badge_for_name(&t.name)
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
                            .absolute()
                            .top(px(4.))
                            .right(px(6.))
                            .size(px(5.))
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
                .when(group.is_none(), |d| {
                    d.child(
                        div()
                            .id(("close-tab", i))
                            .when(!active, |d| {
                                d.opacity(0.).group_hover("top-tab", |d| d.opacity(1.))
                            })
                            .size(px(close_target))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_SM))
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon("close", crate::icons::IconSize::Small, p.secondary))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if s.prompt.is_some()
                                    || s.picker.is_some()
                                    || i >= s.tabs.len()
                                    || s.paint.tab_names.groups.group(i).is_some()
                                {
                                    return;
                                }
                                w.focus(&s.focus);
                                // Use the normal save/log/publish checks for the target tab.
                                let previous = s.active;
                                let count = s.tabs.len();
                                if previous != i {
                                    s.select(i);
                                }
                                s.act(Action::Close, cx);
                                if previous != i && s.prompt.is_none() {
                                    let shifted = s.tabs.len() < count && i < previous;
                                    s.select(previous - usize::from(shifted));
                                }
                            })),
                    )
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
                        .rounded(px(R_MD))
                        .border_2()
                        .border_color(rgb(p.accent)),
                )
            });
            let left = self.rail_width() + 8. + slot as f32 * g.tab - offset;
            strip = strip.child(self.draggable_tab(tab, i, left, g.tab - 4., cx));
        }
        let tabs = div()
            .id("tabs")
            .relative()
            .flex()
            .w(px(g.width))
            .flex_none()
            .h_full()
            .overflow_hidden()
            .when(g.tab * (count as f32) < g.width, |d| {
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
                !self.tabs.is_empty() && self.appearance.backdrop.minimal_tabs,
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
            .on_scroll_wheel(cx.listener(move |s, event: &ScrollWheelEvent, _, cx| {
                if g.limit > 0. {
                    if s.paint.motion.wheel(event, g.limit) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }));
        let split = self.split.is_some();
        // One 40px row: tabs, a drag gap, three icon tools and the native
        // window buttons. Menus live behind the rail mark (and Ctrl+K).
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOP))
            .gap(px(2.))
            .pl(px(6.))
            .bg(rgb(p.surface))
            .child(self.tab_tail(tabs, g.tab, offset, cx))
            .when(self.tabs.len() > 1, |d| {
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
            .child(self.tool("plus", "", self.new_terminal(), cx))
            .when(!self.tabs.is_empty(), |d| {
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
            .child(div().w(px(6.)).flex_none())
            .when(self.client_caption, |d| {
                d.child(crate::view::caption_buttons(p, maxed))
            })
    }
}
