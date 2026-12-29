use super::{Device, Library, Target};
use crate::{
    Action, Workspace,
    hub::Menu,
    icons::icon,
    motion::{GROUP_HEADER, SessionGroup},
    view::{R_MD, R_SM},
};
use gpui::{prelude::*, *};
use std::{
    collections::{BTreeMap, HashSet},
    time::Instant,
};

#[derive(Clone)]
enum Row {
    Group(String, usize),
    Entry(usize),
}
#[derive(Default, Clone)]
pub(super) struct Panel {
    folded: bool,
    closed: HashSet<String>,
    query: String,
    rows: Vec<Row>,
    matches: usize,
}

impl Panel {
    pub(super) fn refresh(&mut self, items: &[Device]) {
        self.closed
            .retain(|group| items.iter().any(|d| d.group.as_ref() == Some(group)));
        let words: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut groups = BTreeMap::<Option<&str>, Vec<usize>>::new();
        self.matches = 0;
        for (i, d) in items.iter().enumerate() {
            if !words.is_empty() {
                let alias = match d.target {
                    Target::Serial(_) => "串口 serial uart",
                    Target::Telnet { .. } => "telnet",
                    Target::Shell(_) => "本地 shell",
                };
                let text = format!(
                    "{} {} {alias} {} {} {}",
                    d.extras.description,
                    d.name,
                    d.group.as_deref().unwrap_or("未分组"),
                    d.badge(),
                    d.detail()
                )
                .to_lowercase();
                if !words.iter().all(|word| text.contains(word)) {
                    continue;
                }
            }
            groups.entry(d.group.as_deref()).or_default().push(i);
            self.matches += 1;
        }
        self.rows.clear();
        for (group, ids) in groups {
            if let Some(group) = group {
                self.rows.push(Row::Group(group.to_owned(), ids.len()));
                if words.is_empty() && self.closed.contains(group) {
                    continue;
                }
            }
            self.rows.extend(ids.into_iter().map(Row::Entry));
        }
    }
}

impl Library {
    pub(crate) fn filter(&mut self, query: Option<&str>) {
        let query = query.unwrap_or_default().trim();
        if self.panel.query != query {
            self.panel.query = query.to_owned();
            self.panel.refresh(&self.items);
        }
    }
    fn toggle_group(&mut self, path: &str) {
        if !self.panel.closed.remove(path) {
            self.panel.closed.insert(path.into());
        }
        self.panel.refresh(&self.items);
    }
}

impl Workspace {
    pub(crate) fn can_edit_device(&self) -> bool {
        !self.jobs.device_deleting
    }

    pub(crate) fn remove_saved_device(&mut self, device: Device, cx: &mut Context<Self>) {
        if !self.can_edit_device() || self.prompt.is_some() {
            return;
        }
        self.jobs.device_deleting = true;
        let mut library = self.devices.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    library.remove(&device)?;
                    Ok::<_, String>((library.items, device.name))
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.jobs.device_deleting = false;
                s.status = match result {
                    Ok((items, name)) => {
                        // Keep the live filter and any disclosure changes while writing.
                        s.devices.install(items);
                        format!("已删除「{name}」配置，已打开的会话不受影响")
                    }
                    Err(e) => e,
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_devices(&mut self) {
        if !self.can_edit_device() {
            return;
        }
        self.devices = Library::load();
        self.status = self
            .devices
            .error
            .clone()
            .unwrap_or_else(|| "已刷新设备配置".into());
    }
    pub(crate) fn device_rows(
        &self,
        side: Div,
        top: &mut f32,
        h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let library = &self.devices;
        let list = &library.panel;
        let searching = !list.query.is_empty();
        if searching && list.matches == 0 {
            return side;
        }
        let folded = list.folded && !searching;
        let failed = library.error.is_some();
        let rows = &list.rows;
        let group = SessionGroup::layout(
            self.paint.motion.session_viewport(),
            top,
            h,
            if folded || failed { 0 } else { rows.len() },
            false,
            0,
        );
        if group.offscreen {
            return side.child(div().flex_none().h(px(group.height)));
        }
        let mut side = side.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(GROUP_HEADER))
                .pt(px(7.))
                .pl(px(13.))
                .pr(px(12.))
                .child(
                    div()
                        .id("device-fold")
                        .flex()
                        .items_center()
                        .flex_1()
                        .gap_1()
                        .text_size(px(12.))
                        .text_color(rgb(if failed { p.error } else { p.secondary }))
                        .h(px(32.))
                        .when(!searching, |d| {
                            d.cursor_pointer()
                                .hover(move |d| d.text_color(rgb(p.primary)))
                                .child(icon(
                                    if folded { "right" } else { "down" },
                                    crate::icons::IconSize::Control,
                                    p.secondary,
                                ))
                        })
                        .child(if failed {
                            "设备读取失败"
                        } else {
                            "本地与设备"
                        })
                        .child(list.matches.to_string())
                        .map(|button| {
                            self.panel_button(button, false, cx, move |s, _, _, cx| {
                                if failed {
                                    s.refresh_devices();
                                } else if !searching {
                                    s.devices.panel.folded = !s.devices.panel.folded;
                                }
                                cx.notify();
                            })
                        }),
                )
                .child(
                    div()
                        .id("new-device")
                        .size(px(32.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .child(icon("plus", crate::icons::IconSize::Control, p.secondary))
                        .map(|button| {
                            self.panel_button(button, false, cx, |s, _, w, cx| {
                                if s.prompt.is_none() && s.picker.is_none() {
                                    s.blur_drawer_filter();
                                    w.focus(&s.focus);
                                    s.act(Action::Serial, cx);
                                }
                            })
                        }),
                ),
        );
        if folded || failed {
            return side;
        }
        let std::ops::Range { start, end } = group.rows;
        let gap = |n: usize| div().flex_none().h(px(h * n as f32));
        if start > 0 {
            side = side.child(gap(start));
        }
        for (pos, row) in rows.iter().enumerate().take(end).skip(start) {
            let common = div()
                .id((
                    if matches!(row, Row::Entry(_)) {
                        "saved-device"
                    } else {
                        "device-group"
                    },
                    pos,
                ))
                .h(px(h))
                .mx(px(8.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(9.))
                .rounded(px(R_MD))
                .whitespace_nowrap();
            match row {
                Row::Group(path, count) => {
                    let label = path.clone();
                    let open = searching || !list.closed.contains(path);
                    side = side.child(
                        common
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .when(!searching, |d| {
                                d.cursor_pointer()
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .child(icon(
                                        if open { "down" } else { "right" },
                                        crate::icons::IconSize::Control,
                                        p.secondary,
                                    ))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(path.clone()),
                            )
                            .child(count.to_string())
                            .map(|button| {
                                self.panel_button(button, false, cx, move |s, _, _, cx| {
                                    if !searching {
                                        s.devices.toggle_group(&label);
                                        cx.notify();
                                    }
                                })
                            }),
                    );
                }
                Row::Entry(index) => {
                    let device = &library.items[*index];
                    let entry = device.clone();
                    let context = device.clone();
                    let glyph = match device.target {
                        Target::Serial(_) => "plug",
                        Target::Telnet { .. } => "globe",
                        Target::Shell(_) => "terminal",
                    };
                    side = side.child(
                        common
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(device.name.clone()),
                            )
                            .child(
                                div()
                                    .max_w(relative(0.55))
                                    .text_size(px(11.))
                                    .px(px(5.))
                                    .py(px(2.))
                                    .rounded(px(R_SM))
                                    .bg(rgb(p.elevated))
                                    .text_color(rgb(p.secondary))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(device.badge()),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                    if s.prompt.is_none() && s.picker.is_none() {
                                        s.blur_drawer_filter();
                                        w.focus(&s.focus);
                                        s.open_menu(
                                            Menu::Device(context.clone(), false),
                                            e.position,
                                            cx,
                                        );
                                    }
                                    cx.stop_propagation();
                                }),
                            )
                            .map(|button| {
                                self.panel_button(
                                    button,
                                    false,
                                    cx,
                                    move |s, e: &ClickEvent, w, cx| {
                                        if s.prompt.is_none()
                                            && s.picker.is_none()
                                            && s.jobs.operation.is_none()
                                            && !s.session_saving()
                                            && s.hub.accept_connection_click(e, Instant::now())
                                            && s.devices.items.contains(&entry)
                                        {
                                            s.blur_drawer_filter();
                                            w.focus(&s.focus);
                                            s.connect_device(entry.clone(), cx);
                                        }
                                    },
                                )
                            }),
                    );
                }
            }
        }
        side.when(end < rows.len(), |d| d.child(gap(rows.len() - end)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Device, Library, Row, Target};
    #[test]
    fn device_filter_reveals_hits_without_changing_folds() {
        let mut library = Library::default();
        let group = "实验室/RK3566";
        library.install(vec![
            Device {
                extras: Default::default(),
                name: "控制台".into(),
                group: Some(group.into()),
                target: Target::Telnet {
                    host: "board".into(),
                    port: 23,
                },
            },
            Device {
                extras: Default::default(),
                name: "控制台 B".into(),
                group: None,
                target: Target::Shell(4),
            },
        ]);
        assert_eq!(library.panel.matches, 2);
        library.toggle_group(group);
        assert!(matches!(
            library.panel.rows.as_slice(),
            [Row::Entry(1), Row::Group(_, 1)]
        ));
        library.filter(Some("rk3566 BOARD 23"));
        assert_eq!(library.panel.matches, 1);
        assert!(matches!(
            library.panel.rows.as_slice(),
            [Row::Group(_, 1), Row::Entry(0)]
        ));
        library.filter(Some("wsl"));
        assert!(matches!(library.panel.rows.as_slice(), [Row::Entry(1)]));
        library.filter(None);
        assert!(matches!(
            library.panel.rows.as_slice(),
            [Row::Entry(1), Row::Group(_, 1)]
        ));
    }
}
