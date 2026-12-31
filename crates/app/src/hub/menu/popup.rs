use super::*;

fn context_header(title: String, subtitle: String, secondary: u32) -> Div {
    div()
        .px_3()
        .py_1()
        .h(px(52.))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_ellipsis()
                .child(title),
        )
        .child(
            div()
                .text_color(rgb(secondary))
                .text_size(px(12.))
                .text_ellipsis()
                .child(subtitle),
        )
}

impl Workspace {
    fn popup_context_caption(&self, kind: &Menu) -> Option<(String, String)> {
        match kind {
            Menu::Device(device, deleting) => Some((
                device.name.clone(),
                if *deleting {
                    "仅移除配置，保留运行中的会话".to_owned()
                } else {
                    device.detail()
                },
            )),
            Menu::Host(e) => Some((
                e.label.clone(),
                if e.label == e.destination {
                    "OpenSSH 配置".to_string()
                } else {
                    e.destination.clone()
                },
            )),
            Menu::RemoteFolder { path, name, .. } | Menu::RemoteFile { path, name, .. } => {
                Some((name.clone(), path.clone()))
            }
            Menu::LocalFolder { relative, name } | Menu::LocalFile { relative, name, .. } => {
                Some((name.clone(), relative.to_string_lossy().replace('\\', "/")))
            }
            Menu::GitFile { path, name, .. } => Some((name.clone(), path.clone())),
            Menu::Tab(index) => {
                let tab = self.tabs.get(*index)?;
                let (title, host, path) = crate::view::tab_menu_caption(tab);
                let sub = if !host.is_empty() && !path.is_empty() {
                    format!("{host} · {path}")
                } else if !path.is_empty() {
                    path
                } else {
                    host
                };
                Some((title, sub))
            }
            Menu::SerialBaud(index) => {
                let cfg = self.tabs.get(*index).and_then(|tab| match &tab.content {
                    Content::Shell(sh) => sh.term.serial_config(),
                    _ => None,
                })?;
                Some((
                    format!("切换波特率 · {}", cfg.port),
                    format!("当前 {} · {}", cfg.baud, cfg.protocol()),
                ))
            }
            Menu::Surface(_) | Menu::Minimap | Menu::Bar(_) => None,
        }
    }

    pub(in crate::hub) fn popup(
        &self,
        kind: &Menu,
        at: Point<Pixels>,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let items = self.menu_items(kind);
        let head = matches!(
            kind,
            Menu::Host(_)
                | Menu::Device(..)
                | Menu::RemoteFolder { .. }
                | Menu::RemoteFile { .. }
                | Menu::LocalFolder { .. }
                | Menu::LocalFile { .. }
                | Menu::GitFile { .. }
                | Menu::Tab(_)
                | Menu::SerialBaud(_)
        );
        let bar = match kind {
            Menu::Bar(i) => Some(*i),
            _ => None,
        };
        let error = (!self.hub.error.is_empty()).then_some(self.hub.error.as_str());
        let error_lines = error
            .map(|e| {
                let width_units: usize = e.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
                width_units.div_ceil(40).clamp(1, 3)
            })
            .unwrap_or(0);
        let error_h = if error_lines > 0 {
            13. + error_lines as f32 * 16.
        } else {
            0.
        };
        let header_h = if bar.is_some() {
            BAR_HEADER
        } else if head {
            52.
        } else {
            0.
        };
        let h = items.len() as f32 * MENU_ROW
            + items.iter().filter(|x| x.separator).count() as f32 * 7.
            + MENU_CHROME
            + header_h
            + error_h;
        // Long menus scroll independently of their headings. Switching sections
        // must not move a heading away from the pointer in short windows.
        let top = if bar.is_some() {
            f32::from(at.y)
                .min((height - 136.).max(MENU_EDGE))
                .max(MENU_EDGE)
        } else {
            place_context_axis(f32::from(at.y), h, height, MENU_EDGE)
        };
        let popup_max_h = (height - top - MENU_EDGE).max(0.);
        let scroll_max_h = menu_scroll_max_height(height, top, header_h, error_h);
        let mut header = div().flex_none();
        let mut list = div()
            .id("menu-scroll")
            .track_scroll(&self.hub.menu_scroll)
            .min_h_0()
            .overflow_y_scroll()
            .max_h(px(scroll_max_h));
        // The application menu: one popup, six headings as a segmented strip.
        if let Some(current) = bar {
            let mut strip = div()
                .flex()
                .flex_none()
                .gap(px(2.))
                .p(px(3.))
                .mb(px(6.))
                .rounded(px(crate::view::R_MD))
                .bg(rgb(p.surface));
            for (j, label) in HEADINGS.into_iter().enumerate() {
                let on = j == current
                    && self
                        .prompt
                        .as_ref()
                        .is_none_or(|p| p.value.trim().is_empty());
                strip = strip.child(
                    div()
                        .id(("menu-heading", j))
                        .flex_1()
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::view::R_SM))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .text_color(rgb(if on { p.primary } else { p.secondary }))
                        .when(on, |d| d.bg(rgb(p.active)).font_weight(FontWeight::MEDIUM))
                        .when(!on, |d| d.hover(move |d| d.text_color(rgb(p.primary))))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.open_menu(Menu::Bar(j), at, cx);
                        })),
                );
            }
            header = header.flex().flex_col().child(strip).child(
                self.hub_field("搜索操作或快捷键", cx)
                    .flex_none()
                    .mb(px(6.)),
            );
            if items.is_empty() {
                list = list.child(
                    div()
                        .h(px(MENU_ROW))
                        .px_2()
                        .flex()
                        .items_center()
                        .text_size(px(13.))
                        .text_color(rgb(p.secondary))
                        .child("没有匹配的操作"),
                );
            }
        }
        if let Some((title, subtitle)) = self.popup_context_caption(kind) {
            header = header.child(context_header(title, subtitle, p.secondary));
        }
        for (i, item) in items.into_iter().enumerate() {
            if item.separator {
                list = list.child(div().mx_2().my(px(3.)).h(px(1.)).bg(rgba(p.hairline)));
            }
            let ink = if !item.enabled {
                p.muted
            } else if item.danger {
                p.error
            } else {
                p.primary
            };
            let mut row = div()
                .id(("menu-op", i))
                .flex()
                .h(px(MENU_ROW))
                .items_center()
                .rounded(px(crate::view::R_SM))
                .px(px(8.))
                .gap(px(8.))
                .text_size(px(13.))
                .text_color(rgb(ink))
                .child(icon(
                    item.glyph,
                    crate::icons::IconSize::Control,
                    if item.enabled && !item.danger {
                        p.secondary
                    } else {
                        ink
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(item.title),
                )
                .when(!item.hint.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(forge_ui::R_XS))
                            .bg(rgb(if item.enabled { p.canvas } else { p.surface }))
                            .border_1()
                            .border_color(rgba(if item.enabled { p.edge } else { p.hairline }))
                            .font_family(fonts::mono())
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .line_height(px(16.))
                            .text_color(rgb(if item.enabled { p.secondary } else { p.muted }))
                            .child(match item.hint {
                                Cow::Borrowed(s) => SharedString::from(s),
                                Cow::Owned(s) => SharedString::from(s),
                            }),
                    )
                });
            if item.enabled {
                row = row
                    .cursor_pointer()
                    .when(i == self.hub.menu_index, |d| d.bg(rgba(p.soft)))
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .on_hover(cx.listener(move |s, on: &bool, _, cx| {
                        if *on {
                            s.hub.menu_index = i;
                            cx.notify()
                        }
                    }))
                    .on_click(cx.listener(move |s, _, _, cx| s.hub_action(item.op.clone(), cx)));
            }
            list = list.child(row);
        }
        let progress = self.hub.progress;
        let popup_w = (if bar.is_some() {
            BAR_MENU_WIDTH
        } else {
            CONTEXT_MENU_WIDTH
        })
        .min((width - 2. * MENU_EDGE).max(0.));
        let left = if bar.is_some() {
            f32::from(at.x)
                .min((width - popup_w - MENU_EDGE).max(MENU_EDGE))
                .max(MENU_EDGE)
        } else {
            place_context_axis(f32::from(at.x), popup_w, width, MENU_EDGE)
        };
        let travel = (top - MENU_EDGE).min(8.) * (1. - progress);
        let mut popup = self
            .glass_surface(p.elevated, crate::view::R_LG)
            .absolute()
            .flex()
            .flex_col()
            .opacity(progress)
            .top(px(top - travel))
            .left(px(left))
            .w(px(popup_w))
            .max_h(px(popup_max_h))
            .p(px(4.))
            .occlude()
            .border_1()
            .border_color(rgba(p.edge))
            .shadow_lg()
            .child(header)
            .child(list);
        if let Some(err) = error {
            popup = popup.child(
                div()
                    .flex_none()
                    .mx(px(4.))
                    .mt(px(4.))
                    .pt(px(5.))
                    .pb(px(3.))
                    .px(px(4.))
                    .max_h(px((error_h - 4.).max(0.)))
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(rgb(p.error))
                    .child(err.to_owned()),
            );
        }
        popup
    }
}
