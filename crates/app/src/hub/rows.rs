use super::*;
use crate::motion::{GROUP_HEADER, SessionGroup};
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

/// Only indices are cached. Host identity, destinations and credentials never come from a heading.
#[derive(Debug, PartialEq)]
enum Row {
    Head(String, usize, bool),
    Host(usize, bool),
}

#[derive(Default)]
pub(super) struct HostList {
    rows: Vec<Row>,
    count: usize,
}

/// `gongyulong-113` → (`gongyulong`, `113`). Only a 2–4 digit suffix counts
/// as a server number, so names like `build-x86` stay as they are.
pub(crate) fn server_of(label: &str) -> Option<(&str, &str)> {
    let (user, server) = label.rsplit_once('-')?;
    (!user.is_empty()
        && (2..=4).contains(&server.len())
        && server.bytes().all(|b| b.is_ascii_digit()))
    .then_some((user, server))
}

impl Hub {
    pub(crate) fn expand_for_host(&mut self, label: &str, destination: &str) {
        let entry = self
            .entries
            .iter()
            .find(|e| !e.hidden && e.destination == destination);
        let server = server_of(label)
            .or_else(|| entry.and_then(|e| server_of(&e.label)))
            .or_else(|| server_of(destination));
        if let Some((_, server)) = server {
            self.collapsed = false;
            if self.expanded.insert(server.to_owned()) {
                self.refresh_groups(None);
            }
        }
    }

    // Rebuild only on input or host changes, never on each terminal repaint.
    // Match after grouping, so a single match still shows its server heading.
    pub(super) fn refresh_groups(&mut self, recent: Option<&str>) {
        let mut groups = std::collections::HashMap::<_, Vec<usize>>::new();
        for (i, item) in self.entries.iter().enumerate() {
            if !item.hidden
                && let Some((_, server)) = server_of(&item.label)
            {
                groups.entry(server).or_default().push(i);
            }
        }
        if !self.groups_initialized {
            let first = self
                .entries
                .iter()
                .filter(|e| !e.hidden)
                .filter_map(|e| server_of(&e.label).map(|(_, k)| k))
                .find(|k| groups[k].len() > 1);
            if let Some(first) = first {
                if !groups
                    .iter()
                    .any(|(k, m)| m.len() > 1 && self.expanded.contains(*k))
                {
                    let server = recent
                        .and_then(|id| self.entries.iter().find(|e| !e.hidden && e.id == id))
                        .and_then(|e| server_of(&e.label))
                        .map(|(_, k)| k)
                        .filter(|k| groups[k].len() > 1)
                        .unwrap_or(first);
                    self.expanded.insert(server.to_owned());
                }
                self.groups_initialized = true;
            }
        }
        let list = &mut self.host_list;
        list.rows.clear();
        list.count = 0;
        let filter = &self.drawer;
        let matches =
            |item: &HostEntry| filter.matches(&[&item.label, &item.destination, "SSH 主机"]);
        for (i, item) in self.entries.iter().enumerate() {
            if item.hidden {
                continue;
            }
            if let Some((_, server)) = server_of(&item.label) {
                let Some(mut members) = groups.remove(server) else {
                    continue;
                };
                if members.len() > 1 {
                    members.retain(|&id| matches(&self.entries[id]));
                    if !members.is_empty() {
                        let open = filter.active() || self.expanded.contains(server);
                        list.count += members.len();
                        list.rows
                            .push(Row::Head(server.into(), members.len(), open));
                        if open {
                            list.rows
                                .extend(members.into_iter().map(|id| Row::Host(id, true)));
                        }
                    }
                    continue;
                }
            }
            if matches(item) {
                list.rows.push(Row::Host(i, false));
                list.count += 1;
            }
        }
    }
}

/// A stable hue per server so the same machine always reads the same colour.
fn server_tint(p: theme::Palette, key: &str) -> u32 {
    let hash = key
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    let ansi = p.ansi();
    [p.accent, p.info, p.ok, p.warn, ansi[5], ansi[6]][(hash % 6) as usize]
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
            .rounded(px(crate::view::R_SM))
            .bg(rgb(p.active))
            .border_1()
            .border_color(rgba(p.edge))
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .child(icon("grip", crate::icons::IconSize::Control, p.accent))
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
        let n = self.hub.host_list.count;
        let searching = self.hub.drawer.active();
        if n == 0 && searching {
            return side;
        }
        let collapsed = self.hub.collapsed && !searching;
        let items = &self.hub.host_list.rows;
        let group = SessionGroup::layout(
            self.paint.motion.session_viewport(),
            top,
            row_h,
            if collapsed || n == 0 { 0 } else { items.len() },
            !collapsed && n == 0,
            2,
        );
        if group.offscreen {
            return side.child(div().flex_none().h(px(group.height)));
        }
        let title = div()
            .id("ssh-group")
            .flex()
            .items_center()
            .gap_1()
            .flex_1()
            .h(px(32.))
            .text_color(rgb(p.secondary))
            .text_size(px(12.))
            .when(!searching, |d| {
                d.cursor_pointer()
                    .hover(move |d| d.text_color(rgb(p.primary)))
                    .child(self.paint.motion.chevron(
                        !collapsed,
                        crate::icons::IconSize::Control,
                        p.secondary,
                        |b| matches!(b, crate::motion::Branch::Hosts),
                    ))
            })
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.primary))
                    .child("SSH 主机"),
            )
            .child(div().font_family(fonts::mono()).child(format!("({n:02})")))
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, _, cx| {
                    if searching {
                        return;
                    }
                    s.hub.collapsed = !s.hub.collapsed;
                    s.paint
                        .motion
                        .disclose(crate::motion::Branch::Hosts, !s.hub.collapsed);
                    cx.notify();
                })
            });
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(GROUP_HEADER))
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
                    .size(px(32.))
                    .flex_none()
                    .rounded(px(crate::view::R_MD))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
                    .map(|button| {
                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.hub_action(op.clone(), cx);
                        })
                    }),
            );
        }
        side = side.child(head);
        if collapsed {
            return side;
        }
        if n == 0 {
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
                    .rounded(px(crate::view::R_SM))
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(if self.hub.busy {
                        "正在读取…"
                    } else if self.hub.entries.is_empty() {
                        "添加 SSH 主机"
                    } else {
                        "管理已移除的主机"
                    })
                    .map(|button| {
                        self.panel_button(button, false, cx, |s, _, _, cx| {
                            s.hub_action(
                                if s.hub.entries.is_empty() {
                                    Op::Edit(None)
                                } else {
                                    Op::Directory(true)
                                },
                                cx,
                            )
                        })
                    }),
            );
        }
        let n = items.len();
        let std::ops::Range { start, end } = group.rows;
        let gap = |count: usize| div().h(px(count as f32 * row_h)).flex_none();
        if start > 0 {
            side = side.child(gap(start));
        }
        for (pos, item) in items.iter().enumerate().take(end).skip(start) {
            let (i, entry, short) = match item {
                Row::Head(key, count, open) => {
                    let tint = server_tint(p, key);
                    let key_for_click = key.clone();
                    side = side.child(
                        div()
                            .id(("host-group", pos))
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(row_h))
                            .mx(px(8.))
                            .pl(px(8.))
                            .pr(px(12.))
                            .gap(px(8.))
                            .rounded(px(crate::view::R_SM))
                            .when(!searching, |d| {
                                d.cursor_pointer()
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .child(icon(
                                        if *open { "down" } else { "right" },
                                        crate::icons::IconSize::Control,
                                        p.secondary,
                                    ))
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .h(px(20.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(crate::view::R_SM))
                                    .bg(rgba((tint << 8) | 0x2e))
                                    .text_color(rgb(tint))
                                    .text_size(px(11.))
                                    .font_family(fonts::mono())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(key.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.))
                                    .text_color(rgb(p.secondary))
                                    .child("服务器"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_family(fonts::mono())
                                    .text_color(rgb(p.muted))
                                    .child(count.to_string()),
                            )
                            .map(|button| {
                                self.panel_button(button, false, cx, move |s, _, _, cx| {
                                    if searching {
                                        return;
                                    }
                                    if !s.hub.expanded.remove(&key_for_click) {
                                        s.hub.expanded.insert(key_for_click.clone());
                                    }
                                    s.hub.refresh_groups(None);
                                    cx.notify();
                                })
                            }),
                    );
                    continue;
                }
                Row::Host(i, grouped) => {
                    let entry = &self.hub.entries[*i];
                    let short = if *grouped {
                        server_of(&entry.label).map(|(name, _)| name)
                    } else {
                        None
                    };
                    (*i, entry, short)
                }
            };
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
                .mx(px(8.))
                .px(px(3.))
                .when(short.is_some(), |d| d.pl(px(14.)))
                .rounded(px(crate::view::R_SM))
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
                        .w(px(32.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_move()
                        .relative()
                        .child(
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(rgb(if self.ssh_tab_open(&entry.destination) {
                                    p.ok
                                } else {
                                    p.muted
                                }))
                                .group_hover("host-row", |s| s.opacity(0.)),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(0.)
                                .group_hover("host-row", |s| s.opacity(1.))
                                .child(icon("grip", crate::icons::IconSize::Control, p.secondary)),
                        )
                        .on_drag(drag, |info, _, _, cx| cx.new(|_| info.clone())),
                )
                .child(
                    div()
                        .id(("connect-host", i))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .child(icon("server", crate::icons::IconSize::Small, p.secondary))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .font_family(fonts::mono())
                                .child(crate::view::labels::fit(short.unwrap_or(&entry.label), 17)),
                        )
                        .map(|button| {
                            self.panel_button(button, false, cx, move |s, e: &ClickEvent, w, cx| {
                                if s.prompt.is_some()
                                    || s.picker.is_some()
                                    || !s.hub.accept_connection_click(e, Instant::now())
                                {
                                    return;
                                }
                                w.focus(&s.focus);
                                s.hub_action(action.clone(), cx);
                            })
                        }),
                )
                .child(
                    div()
                        .id(("host-more", i))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(32.))
                        .flex_none()
                        .rounded(px(crate::view::R_MD))
                        .cursor_pointer()
                        .opacity(0.)
                        .group_hover("host-row", |s| s.opacity(1.))
                        .hover(move |d| d.bg(rgb(p.active)))
                        .child(icon("more", crate::icons::IconSize::Control, p.secondary))
                        .map(|button| {
                            self.panel_button(button, false, cx, move |s, e: &ClickEvent, w, cx| {
                                w.focus(&s.focus);
                                s.open_menu(Menu::Host(more.clone()), e.position(), cx);
                                cx.stop_propagation();
                            })
                        }),
                );
            side = side.child(row);
        }
        side.when(end < n, |s| s.child(gap(n - end)))
    }

    pub(crate) fn host_edge_scroll(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let b = self.paint.motion.scroll.bounds();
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
        self.paint.motion.scroll_list(&ScrollWheelEvent {
            delta: ScrollDelta::Lines(point(0., lines)),
            ..Default::default()
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Hub, Instant, Row, server_of};
    use crate::hosts::HostEntry;
    use gpui::{ClickEvent, MouseClickEvent, point, px};

    fn entry(label: &str) -> HostEntry {
        HostEntry {
            id: label.into(),
            label: label.into(),
            destination: label.into(),
            imported: true,
            hidden: false,
            modified: false,
        }
    }

    #[test]
    fn hosts_group_by_server_suffix_in_list_order() {
        assert_eq!(server_of("gongyulong-113"), Some(("gongyulong", "113")));
        assert_eq!(server_of("build-x86"), None);
        assert_eq!(server_of("-113"), None);
        assert_eq!(server_of("a-1"), None);
        let mut hub = Hub {
            entries: [
                "daibaoye-113",
                "gongyulong-112",
                "gongyulong-113",
                "timfeng-212",
                "nas",
            ]
            .map(entry)
            .into(),
            ..Default::default()
        };
        hub.refresh_groups(None);
        assert_eq!(
            hub.host_list.rows,
            [
                Row::Head("113".into(), 2, true),
                Row::Host(0, true),
                Row::Host(2, true),
                Row::Host(1, false),
                Row::Host(3, false),
                Row::Host(4, false)
            ]
        );
        // An intentional fold survives a refresh.
        hub.expanded.clear();
        hub.refresh_groups(None);
        assert_eq!(
            hub.host_list.rows,
            [
                Row::Head("113".into(), 2, false),
                Row::Host(1, false),
                Row::Host(3, false),
                Row::Host(4, false)
            ]
        );
        hub.entries = ["a-112", "b-113", "c"].map(entry).into();
        hub.refresh_groups(None);
        assert_eq!(
            hub.host_list.rows,
            [
                Row::Host(0, false),
                Row::Host(1, false),
                Row::Host(2, false)
            ]
        );
    }

    #[test]
    fn recent_group_wins_then_other_connections_reveal_their_own_group() {
        let mut hub = Hub {
            entries: ["a-113", "dev-112", "b-113", "build-112"].map(entry).into(),
            ..Default::default()
        };
        hub.refresh_groups(Some("build-112"));
        assert!(hub.expanded.contains("112") && !hub.expanded.contains("113"));
        hub.expand_for_host("other label", "a-113");
        assert_eq!(hub.host_list.rows[0], Row::Head("113".into(), 2, true));
        assert!(hub.expanded.contains("112"));
    }

    #[test]
    fn session_filter_expands_matches_without_changing_fold_or_exposing_hidden_hosts() {
        let mut hub = Hub {
            entries: ["a-113", "编译-113", "b-113"].map(entry).into(),
            ..Default::default()
        };
        hub.entries[1].destination = "USER@Build".into();
        hub.entries[2].hidden = true;
        hub.refresh_groups(None);
        hub.expanded.clear();
        hub.drawer.value = "编译 build".into();
        hub.drawer.update_terms();
        hub.refresh_groups(None);
        assert_eq!(
            hub.host_list.rows,
            [Row::Head("113".into(), 1, true), Row::Host(1, true)]
        );
        assert_eq!(hub.host_list.count, 1);
        hub.drawer.value = "113".into();
        hub.drawer.update_terms();
        hub.refresh_groups(None);
        assert_eq!(hub.host_list.count, 2);
        hub.drawer.value.clear();
        hub.drawer.update_terms();
        hub.refresh_groups(None);
        assert_eq!(hub.host_list.rows, [Row::Head("113".into(), 2, false)]);
    }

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
        for row in [32., 35.] {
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
