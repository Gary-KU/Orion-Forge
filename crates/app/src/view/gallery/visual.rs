use super::*;
use std::cell::Cell;

pub(crate) fn matches_theme(theme: Theme, filter: u8) -> bool {
    let light = theme.palette().is_light();
    match filter {
        1 => !light,
        2 => light,
        _ => true,
    }
}

fn strength(x: f32, left: f32, width: f32) -> u8 {
    (((x - left) / width.max(1.)).clamp(0., 1.) * 40.).round() as u8
}

impl Workspace {
    pub(super) fn theme_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();

        let gap = px(if compact { 6. } else { 8. });
        let mut tiles = div().flex().flex_none().flex_col().gap(gap);

        let columns = self.appearance.gallery_columns();
        let filter = self.appearance.theme_filter;
        let theme_managed = self.config_file.manages(Choice::Theme(self.theme));
        let mut header = div().flex().items_center().gap(px(4.)).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("颜色主题"))
                .when(theme_managed, |d| d.child(managed_badge(p))),
        );
        for (index, label) in ["全部", "深色", "浅色"].into_iter().enumerate() {
            let active = index as u8 == filter;
            header = header.child(
                div()
                    .id(("theme-filter", index))
                    .h(px(32.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(R_SM))
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(rgba(p.soft)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| {
                        d.text_color(rgb(p.secondary))
                            .hover(move |d| d.bg(rgb(p.hover)))
                    })
                    .child(label)
                    .setting_click(self, cx, move |s, cx| {
                        s.appearance.theme_filter = index as u8;
                        cx.notify();
                    }),
            );
        }
        tiles = tiles.child(header);
        let visible: Vec<_> = Theme::ALL
            .into_iter()
            .filter(|&t| matches_theme(t, filter))
            .collect();
        for themes in visible.chunks(columns) {
            let mut row = div().flex().flex_none().gap(gap);
            for &theme in themes {
                let t = theme.palette();
                let chosen = self.theme == theme;
                let managed = self.config_file.manages(Choice::Theme(theme));
                row = row.child(
                    div()
                        .id(("swatch", theme as usize))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .rounded(px(R_MD))
                        .bg(rgb(p.surface))
                        .overflow_hidden()
                        .border_1()
                        .border_color(if chosen {
                            rgba((p.accent << 8) | 255)
                        } else {
                            rgba(p.edge)
                        })
                        .when(managed, |d| d.cursor_not_allowed().opacity(0.62))
                        .when(!managed, |d| {
                            d.cursor_pointer()
                                .when(!chosen, |d| {
                                    d.hover(move |d| d.border_color(rgb(p.secondary)))
                                })
                                .active(|s| s.opacity(0.83))
                        })
                        .child(preview(t, compact, self.prefs.ty.editor.render_family()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .px(px(if compact { 7. } else { 11. }))
                                .h(px(if compact { 25. } else { 32. }))
                                .border_t_1()
                                .border_color(rgba(p.hairline))
                                .rounded_b(px(8.))
                                .text_color(rgb(p.primary))
                                .text_size(px(12.))
                                .when(chosen, |d| {
                                    d.bg(rgba(p.soft)).font_weight(FontWeight::SEMIBOLD)
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(theme.title()),
                                )
                                .when(chosen, |d| {
                                    d.child(
                                        div()
                                            .size(px(16.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .bg(rgb(p.accent))
                                            .child(icon(
                                                "check",
                                                crate::icons::IconSize::Marker,
                                                p.canvas,
                                            )),
                                    )
                                }),
                        )
                        .setting_click(self, cx, move |s, cx| {
                            s.style_choice(Choice::Theme(theme), cx);
                        }),
                );
            }
            // Keep the last row aligned if the catalog grows by one theme.
            tiles = tiles.child(row.children((themes.len()..columns).map(|_| div().flex_1())));
        }

        tiles
    }

    pub(super) fn opacity_slider(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let bg = &self.appearance.backdrop;
        let row = preferences::row(44.);
        if bg.image().is_none() {
            return row.text_color(rgb(p.secondary)).text_size(px(12.)).child(
                bg.warning()
                    .unwrap_or("选择壁纸后可调节可见度，支持本地 PNG、JPEG")
                    .to_owned(),
            );
        }
        let value = self.appearance.opacity_drag.unwrap_or_else(|| bg.opacity());
        let fraction = f32::from(value) / 40.;
        let span = Rc::new(Cell::new((0., 1.)));
        let measure = span.clone();
        let read = move |x: Pixels| {
            let (left, width) = span.get();
            strength(x.into(), left, width)
        };
        let press = read.clone();
        let finish = |s: &mut Self, _: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>| {
            if let Some(next) = s.appearance.opacity_drag.take() {
                w.focus(&s.focus);
                s.style_choice(Choice::Strength(next), cx);
                cx.notify();
            }
        };
        let mut line = row.child(div().w(px(92.)).flex_none().child("壁纸可见度"));
        for delta in [-1i8, 1] {
            if delta > 0 {
                let (measure, press, read) = (measure.clone(), press.clone(), read.clone());
                line = line.child(
                    div()
                        .id("wallpaper-opacity")
                        .flex_1()
                        .relative()
                        .h(px(32.))
                        .mx(px(8.))
                        .cursor_pointer()
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, _, _| {
                                    measure.set((bounds.left().into(), bounds.size.width.into()))
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(14.))
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(p.active)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(14.))
                                .w(relative(fraction))
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(p.accent)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(8.))
                                .left(relative(fraction))
                                .ml(px(-8.))
                                .size(px(16.))
                                .rounded_full()
                                .bg(rgb(p.elevated))
                                .border_2()
                                .border_color(rgb(p.accent))
                                .shadow_sm(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                s.appearance.opacity_drag = Some(press(e.position.x));
                                cx.notify();
                            }),
                        )
                        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                            if s.appearance.opacity_drag.is_some() && e.dragging() {
                                let next = Some(read(e.position.x));
                                if next != s.appearance.opacity_drag {
                                    s.appearance.opacity_drag = next;
                                    cx.notify();
                                }
                            }
                        }))
                        .on_mouse_up(MouseButton::Left, cx.listener(finish))
                        .on_mouse_up_out(MouseButton::Left, cx.listener(finish)),
                );
            }
            let next = value.saturating_add_signed(delta).min(40);
            let disabled = next == value;
            line = line.child(
                div()
                    .id(("opacity-step", (delta + 1) as usize))
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(R_SM))
                    .text_color(rgb(if disabled { p.muted } else { p.primary }))
                    .when(disabled, |d| d.opacity(0.45))
                    .when(!disabled, |d| {
                        d.cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .active(|d| d.opacity(0.74))
                            .setting_click(self, cx, move |s, cx| {
                                s.style_choice(Choice::Strength(next), cx)
                            })
                    })
                    .child(if delta < 0 { "−" } else { "+" }),
            );
        }
        line.child(
            div()
                .w(px(42.))
                .flex_none()
                .text_right()
                .font_family(fonts::mono())
                .child(format!("{value}%")),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Theme, matches_theme, strength};
    #[test]
    fn theme_filters_partition_the_catalog() {
        for t in Theme::ALL {
            assert!(matches_theme(t, 0));
            assert_ne!(matches_theme(t, 1), matches_theme(t, 2));
        }
        assert!(matches_theme(Theme::ModernLight, 2));
        assert!(matches_theme(Theme::ModernDark, 1));
    }
    #[test]
    fn track_supports_each_percent_and_clamps() {
        for x in -5..46 {
            assert_eq!(
                strength(20. + x as f32 * 5., 20., 200.),
                x.clamp(0, 40) as u8
            );
        }
    }
}
