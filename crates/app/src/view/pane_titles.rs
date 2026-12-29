//! Multi-pane captions use the same identity invalidation as the tab strip.
use super::*;
use crate::icons::icon;
use panes::TITLE_HEIGHT;

// Only the four visible leaves need captions. Keep string work and serial
// configuration lookup off the steady-state repaint path.
pub(super) type Titles = [Option<(usize, Header)>; 4];

pub(super) struct Header {
    glyph: &'static str,
    title: SharedString,
    detail: Option<SharedString>,
    tooltip: Option<String>,
    serial: Option<forge_terminal::SerialConfig>,
}

fn breadcrumb(path: &str) -> String {
    let mut parts: Vec<_> = path
        .rsplit(['/', '\\'])
        .filter(|piece| !piece.is_empty() && *piece != ".")
        .take(4)
        .collect();
    parts.reverse();
    labels::safe(&parts.join("   ›   "))
}

impl Header {
    fn new(tab: &Tab, name: &str, serial: Option<forge_terminal::SerialConfig>) -> Self {
        let mut detail = None;
        let (_, host, path) = labels::identity(tab);
        let tooltip = match &tab.content {
            Content::Code(_) if !host.is_empty() && !path.is_empty() => {
                Some(format!("{host}  ·  {}", labels::safe(path)))
            }
            Content::Code(_) if !path.is_empty() => Some(labels::safe(path)),
            Content::Graph(_) if !path.is_empty() => Some(labels::safe(path)),
            Content::Shell(_) if !host.is_empty() && host != name => {
                Some(format!("{}  ·  {}", labels::safe(name), labels::safe(host)))
            }
            _ => None,
        };
        let (glyph, title) = match &tab.content {
            Content::Code(_) => (
                "file",
                if path.is_empty() {
                    name.to_owned()
                } else {
                    breadcrumb(path)
                },
            ),
            Content::Graph(_) => ("git", name.to_owned()),
            Content::Shell(shell) => {
                if let Some(config) = &serial {
                    detail = Some(format!("{}   ·   {}", config.baud, config.protocol()).into());
                    ("plug", format!("串口   {}", config.port))
                } else if shell.desk.is_some() || shell.reconnect.is_some() {
                    let kind = if tab.name.starts_with("SFTP  ") {
                        "SFTP"
                    } else {
                        "SSH"
                    };
                    let name = name
                        .strip_prefix(kind)
                        .and_then(|rest| rest.strip_prefix(' '))
                        .unwrap_or(name);
                    ("server", format!("{kind}   {name}"))
                } else {
                    ("terminal", name.to_owned())
                }
            }
        };
        Self {
            glyph,
            title: title.into(),
            detail,
            tooltip,
            serial,
        }
    }
}

impl Workspace {
    fn focus_caption(&mut self, index: usize, zoom: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.picker.is_some() || !self.visible().contains(&Some(index))
        {
            return;
        }
        w.focus(&self.focus);
        if index != self.active {
            self.select(index);
            self.reveal_active_file_if_enabled(cx);
        }
        if zoom {
            self.toggle_max();
        }
        cx.notify();
    }

    pub(super) fn pane_title(
        &mut self,
        slot: usize,
        index: usize,
        mut bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.theme.palette();
        let active = self.active == index;
        let upload = self.upload_drop(index, cx);
        let can_zoom = self.project_terminal().is_none();
        let show_tip = self.prompt.is_none() && self.picker.is_none();
        let live_serial = match &self.tabs[index].content {
            Content::Shell(shell) => shell.term.serial_config(),
            _ => None,
        };
        let saved = &mut self.paint.tab_names.pane_titles[slot];
        let header = match saved {
            Some((i, h)) if *i == index && h.serial == live_serial => h,
            _ => {
                &mut saved
                    .insert((
                        index,
                        Header::new(
                            &self.tabs[index],
                            &self.paint.tab_names.qualified[index],
                            live_serial,
                        ),
                    ))
                    .1
            }
        };
        bounds.origin.y -= px(TITLE_HEIGHT);
        bounds.size.height = px(TITLE_HEIGHT);
        let (zoom_glyph, zoom_tip) = if self.layout.maximized {
            ("win-restore", "还原分屏")
        } else {
            ("win-max", "最大化窗格")
        };
        let grouped = self.paint.tab_names.groups.group(index).is_some();
        let narrow = bounds.size.width < px(195.);
        let caption = pane_at(bounds)
            .id(("pane-title", index))
            .on_drop(upload)
            .flex()
            .items_center()
            .bg(rgb(if active { p.active } else { p.surface }))
            .border_b_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(if narrow { 5. } else { 8. }))
                    .pl(px(if narrow { 8. } else { 11. }))
                    .text_size(px(12.))
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .map(|d| {
                        if matches!(self.tabs[index].content, Content::Code(_))
                            && let Some(badge) =
                                file_icons::badge_for_palette(&self.tabs[index].name, p)
                        {
                            d.child(file_icons::render_badge(badge, 16.))
                        } else {
                            d.child(icon(
                                header.glyph,
                                crate::icons::IconSize::Control,
                                if active { p.accent } else { p.secondary },
                            ))
                        }
                    })
                    .child(
                        div()
                            .id(("pane-title-text", index))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(if active { p.primary } else { p.secondary }))
                            .child(header.title.clone())
                            .when(show_tip, |d| {
                                d.when_some(header.tooltip.clone(), |d, text| {
                                    d.tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: text.clone(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                })
                            }),
                    )
                    .when(bounds.size.width >= px(270.), |d| {
                        d.children(header.detail.clone().map(|detail| {
                            div().flex_none().text_color(rgb(p.secondary)).child(detail)
                        }))
                    })
                    .when(can_zoom && !narrow, |d| {
                        d.child(
                            div()
                                .id(("pane-zoom", index))
                                .w(px(32.))
                                .h_full()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.hover)))
                                .child(icon(
                                    zoom_glyph,
                                    crate::icons::IconSize::Control,
                                    p.secondary,
                                ))
                                .when(show_tip, |d| {
                                    d.tooltip(move |_, cx| {
                                        cx.new(|_| FindHint {
                                            text: zoom_tip.into(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                })
                                .on_click(cx.listener(move |s, _: &ClickEvent, w, cx| {
                                    cx.stop_propagation();
                                    s.focus_caption(index, true, w, cx);
                                })),
                        )
                    })
                    .when(grouped, |d| {
                        d.child(
                            div()
                                .id(("close-pane", index))
                                .w(px(30.))
                                .h_full()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .child(icon("close", crate::icons::IconSize::Small, p.secondary))
                                .when(show_tip, |d| {
                                    d.tooltip(move |_, cx| {
                                        cx.new(|_| FindHint {
                                            text: "关闭窗格".into(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                })
                                .on_click(cx.listener(move |s, _: &ClickEvent, w, cx| {
                                    cx.stop_propagation();
                                    if s.prompt.is_none()
                                        && s.picker.is_none()
                                        && s.visible().contains(&Some(index))
                                    {
                                        s.focus_caption(index, false, w, cx);
                                        s.act(Action::Close, cx);
                                    }
                                })),
                        )
                    }),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                cx.stop_propagation();
                s.focus_caption(index, e.click_count() == 2, w, cx);
            }));
        if grouped {
            caption
                .cursor_move()
                .on_drag(self.tab_drag(index, true), tab_groups::Preview::start)
        } else {
            caption
        }
    }
}

#[cfg(test)]
mod tests {
    use super::breadcrumb;

    #[test]
    fn editor_caption_retains_filename_and_nearest_parents() {
        assert_eq!(
            breadcrumb("./kernel/drivers/pwm/pwm.c"),
            "kernel   ›   drivers   ›   pwm   ›   pwm.c"
        );
        assert_eq!(
            breadcrumb(r"C:\src\board\drivers\pwm\计时.c"),
            "board   ›   drivers   ›   pwm   ›   计时.c"
        );
        assert_eq!(breadcrumb("./a\n\u{202e}b"), "ab");
    }
}
