use super::*;
use std::time::{Duration, Instant};

impl Hub {
    // Opening a tab moves both host lists under the pointer. Track the gesture
    // across rows, including small slips outside the OS double-click rectangle.
    pub(crate) fn accept_connection_click(&mut self, event: &ClickEvent, now: Instant) -> bool {
        if !event.standard_click() {
            return false;
        }
        let Some(at) = event.mouse_position() else {
            return true;
        };
        let previous = self.last_connection_click.replace((now, at));
        event.click_count() == 1
            && !previous.is_some_and(|(then, pos)| {
                now.duration_since(then) < Duration::from_millis(650)
                    && (at - pos).magnitude() <= 8.
            })
    }
}

#[derive(Clone)]
pub(crate) struct HostDrag {
    id: String,
    label: String,
    index: usize,
    colors: theme::Palette,
}

impl Render for HostDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(32.))
            .max_w(px(205.))
            .rounded(px(6.))
            .bg(rgb(p.active))
            .border_1()
            .border_color(rgba(p.edge))
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .child(icon("grip", 15., p.accent))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.label.clone()),
            )
    }
}

impl Workspace {
    pub(crate) fn host_rows(
        &self,
        mut side: Div,
        top: &mut f32,
        row_h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let n = self.hub.entries.iter().filter(|e| !e.hidden).count();
        let collapsed = self.hub.collapsed;
        let title = div()
            .id("ssh-group")
            .flex()
            .items_center()
            .gap_1()
            .flex_1()
            .h(px(28.))
            .text_color(rgb(p.secondary))
            .text_size(px(12.))
            .cursor_pointer()
            .hover(move |d| d.text_color(rgb(p.primary)))
            .child(self.motion.chevron(!collapsed, 14., p.secondary, |b| {
                matches!(b, crate::motion::Branch::Hosts)
            }))
            .child("SSH 主机")
            .child(div().ml_1().font_family(fonts::mono()).child(n.to_string()))
            .on_click(cx.listener(|s, _, _, cx| {
                s.hub.collapsed = !s.hub.collapsed;
                s.motion
                    .disclose(crate::motion::Branch::Hosts, !s.hub.collapsed);
                cx.notify();
            }));
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(41.))
            .pt(px(7.))
            .pl(px(13.))
            .pr(px(12.))
            .child(title);
        for (i, (glyph, op)) in [("plus", Op::Edit(None)), ("sliders", Op::Directory(false))]
            .into_iter()
            .enumerate()
        {
            head = head.child(
                div()
                    .id(("host-header", i))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(26.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon(glyph, 15., p.secondary))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.hub_action(op.clone(), cx);
                    })),
            );
        }
        side = side.child(head);
        *top += 41.;
        if collapsed {
            return side;
        }
        if n == 0 {
            *top += row_h;
            return side.child(
                div()
                    .id("no-hosts")
                    .mx_3()
                    .px_3()
                    .h(px(row_h))
                    .flex_none()
                    .flex()
                    .items_center()
                    .text_color(rgb(p.secondary))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .rounded(px(5.))
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(if self.hub.busy {
                        "正在读取…"
                    } else if self.hub.entries.is_empty() {
                        "添加 SSH 主机"
                    } else {
                        "管理已移除的主机"
                    })
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.hub_action(
                            if s.hub.entries.is_empty() {
                                Op::Edit(None)
                            } else {
                                Op::Directory(true)
                            },
                            cx,
                        )
                    })),
            );
        }
        let view = self.motion.session_viewport();
        let start = (((view.start - *top) / row_h).floor() as usize)
            .saturating_sub(2)
            .min(n);
        let end = (((view.end - *top) / row_h).ceil() as usize)
            .saturating_add(2)
            .min(n);
        *top += n as f32 * row_h;
        let gap = |count: usize| div().h(px(count as f32 * row_h)).flex_none();
        if start > 0 {
            side = side.child(gap(start));
        }
        for (i, entry) in self
            .hub
            .entries
            .iter()
            .filter(|e| !e.hidden)
            .enumerate()
            .take(end)
            .skip(start)
        {
            let drag = HostDrag {
                id: entry.id.clone(),
                label: entry.label.clone(),
                index: i,
                colors: p,
            };
            let target = entry.id.clone();
            let context = entry.clone();
            let more = entry.clone();
            let action = Op::Action(Action::Host(entry.label.clone(), entry.destination.clone()));
            let row = div()
                .id(("host", i))
                .group("host-row")
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(px(row_h))
                .mx(px(9.))
                .px(px(3.))
                .rounded(px(6.))
                .hover(move |d| d.bg(rgb(p.hover)))
                .drag_over::<HostDrag>(move |d, info, _, _| {
                    if info.index == i {
                        return d;
                    }
                    let d = d.bg(rgba(p.soft)).border_color(rgb(p.accent));
                    if info.index < i {
                        d.border_b_2()
                    } else {
                        d.border_t_2()
                    }
                })
                .on_drop(cx.listener(move |s, info: &HostDrag, _, cx| {
                    s.move_host(&info.id, &target, cx);
                    cx.stop_propagation();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        w.focus(&s.focus);
                        s.open_menu(Menu::Host(context.clone()), e.position, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .id("grip")
                        .flex_none()
                        .w(px(21.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_move()
                        .opacity(0.)
                        .group_hover("host-row", |s| s.opacity(1.))
                        .child(icon("grip", 14., p.muted))
                        .on_drag(drag, |info, _, _, cx| cx.new(|_| info.clone())),
                )
                .child(
                    div()
                        .id("connect-host")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .child(icon(
                            "server",
                            15.,
                            if entry.modified || !entry.imported {
                                p.accent
                            } else {
                                p.secondary
                            },
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .font_family(fonts::mono())
                                .child(crate::view::labels::fit(&entry.label, 17)),
                        )
                        .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                            if s.prompt.is_some()
                                || s.picker.is_some()
                                || !s.hub.accept_connection_click(e, Instant::now())
                            {
                                return;
                            }
                            w.focus(&s.focus);
                            s.hub_action(action.clone(), cx);
                        })),
                )
                .child(
                    div()
                        .id("host-more")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(25.))
                        .flex_none()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .opacity(0.)
                        .group_hover("host-row", |s| s.opacity(1.))
                        .hover(move |d| d.bg(rgb(p.active)))
                        .child(icon("more", 16., p.secondary))
                        .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                            w.focus(&s.focus);
                            s.open_menu(Menu::Host(more.clone()), e.position(), cx);
                            cx.stop_propagation();
                        })),
                );
            side = side.child(row);
        }
        side.when(end < n, |s| s.child(gap(n - end)))
    }

    pub(crate) fn host_edge_scroll(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let b = self.motion.scroll.bounds();
        if !b.contains(&position) {
            return;
        }
        let lines = if position.y < b.top() + px(32.) {
            1.
        } else if position.y > b.bottom() - px(32.) {
            -1.
        } else {
            return;
        };
        self.motion.scroll_list(&ScrollWheelEvent {
            delta: ScrollDelta::Lines(point(0., lines)),
            ..Default::default()
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Hub, Instant};
    use gpui::{ClickEvent, MouseClickEvent, point, px};

    fn click(y: f32, count: usize) -> ClickEvent {
        let mut mouse = MouseClickEvent::default();
        mouse.down.position = point(px(80.), px(y));
        mouse.up.position = mouse.down.position;
        mouse.down.click_count = count;
        mouse.up.click_count = count;
        ClickEvent::Mouse(mouse)
    }

    #[test]
    fn host_reflow_cannot_retarget_a_repeated_click() {
        let now = Instant::now();
        for row in [30., 35.] {
            let mut hub = Hub::default();
            // Opening SSH from a local tab adds a tab row and a project button.
            let y = 4.5 * row;
            let shifted = y - crate::motion::SESSION_ROW - row;
            assert_eq!((shifted / row) as usize, 2);
            assert!(hub.accept_connection_click(&click(y, 1), now));
            assert!(!hub.accept_connection_click(&click(y, 2), now + Duration::from_millis(200)));
            assert!(
                !hub.accept_connection_click(&click(y + 6., 1), now + Duration::from_millis(700))
            );
            assert!(hub.accept_connection_click(&click(y, 1), now + Duration::from_millis(1400)));
        }
    }

    #[test]
    fn deliberate_row_change_and_keyboard_activation_stay_immediate() {
        let now = Instant::now();
        let mut hub = Hub::default();
        assert!(hub.accept_connection_click(&click(100., 1), now));
        assert!(hub.accept_connection_click(&click(130., 1), now));
        assert!(hub.accept_connection_click(&ClickEvent::default(), now));
        assert!(!hub.accept_connection_click(&click(130., 3), now + Duration::from_secs(1)));
    }
}
