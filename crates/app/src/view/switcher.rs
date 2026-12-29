//! A transient index into the current tabs. Never keep copies of terminal
//! frames or editor buffers, and lay out only the visible result rows.
use super::*;
use crate::icons::icon;
use std::{borrow::Cow, ops::Range};

fn detail(tab: &Tab) -> (&'static str, Cow<'_, str>) {
    match &tab.content {
        Content::Shell(shell) => {
            if let Some(c) = &shell.reconnect {
                ("server", Cow::Borrowed(&c.destination))
            } else if let Some(d) = &shell.desk {
                ("server", Cow::Borrowed(&d.host))
            } else {
                ("terminal", Cow::Borrowed("本地终端"))
            }
        }
        Content::Graph(g) => ("git", Cow::Owned(g.caption())),
        Content::Code(editor) => match &editor.origin {
            Origin::Local(path) => ("file", path.to_string_lossy()),
            Origin::Remote { file, .. } | Origin::Log { file, .. } => {
                ("cloud", Cow::Owned(file.label()))
            }
        },
    }
}

fn number(query: &str) -> Option<usize> {
    let digits = query.strip_prefix('#').unwrap_or(query);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<usize>().ok()?.checked_sub(1)
}

fn rank(needle: &str, title: &str, context: &str) -> Option<usize> {
    let title = title.to_lowercase();
    if title == needle {
        return Some(0);
    }
    if title.contains(needle) {
        return Some(1);
    }
    let context = context.to_lowercase().replace('\\', "/");
    needle
        .split_whitespace()
        .all(|word| title.contains(word) || context.contains(word))
        .then_some(2)
}

fn results(tabs: &[Tab], active: usize, query: &str) -> Vec<usize> {
    let query = query.trim();
    // The empty search starts on the next tab, wrapping at the end.
    let start = active.saturating_add(1).min(tabs.len());
    let order = (start..tabs.len()).chain(0..start);
    if query.is_empty() {
        return order.collect();
    }
    let direct = number(query).filter(|&n| n < tabs.len());
    if query
        .strip_prefix('#')
        .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        return direct.into_iter().collect();
    }
    let needle = query.to_lowercase().replace('\\', "/");
    let mut groups = [vec![], vec![], vec![]];
    for i in order {
        if direct != Some(i)
            && let Some(group) = rank(&needle, &tabs[i].name, &detail(&tabs[i]).1)
        {
            groups[group].push(i);
        }
    }
    direct
        .into_iter()
        .chain(groups.into_iter().flatten())
        .collect()
}

fn visible(total: usize, index: usize, limit: usize) -> Range<usize> {
    let count = total.min(limit);
    let first = index.saturating_sub(count / 2).min(total - count);
    first..first + count
}

fn ordinal_digits(total: usize) -> usize {
    if total == 0 {
        2
    } else {
        (total.ilog10() as usize + 1).max(2)
    }
}

fn shifted(index: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let n = count as isize;
    ((index % count) as isize + delta.rem_euclid(n)).rem_euclid(n) as usize
}

impl Workspace {
    pub(crate) fn move_switcher(&mut self, delta: isize) {
        if let Some(Prompt {
            mode: Mode::Switch(index),
            value,
        }) = &mut self.prompt
        {
            let n = results(&self.tabs, self.active, value).len();
            *index = shifted(*index, delta, n);
        }
    }

    pub(crate) fn commit_switcher(&mut self, value: &str, index: usize, cx: &mut Context<Self>) {
        if let Some(&i) = results(&self.tabs, self.active, value).get(index) {
            self.act(Action::Select(i), cx);
        } else {
            // A failed filter must not drop subsequent typing into a terminal.
            self.prompt = Some(Prompt {
                mode: Mode::Switch(0),
                value: value.to_owned(),
            });
            cx.notify();
        }
    }

    fn dismiss_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Switch(_))) {
            self.prompt = None;
            self.interaction.marked.clear();
            window.focus(&self.focus);
            cx.notify();
        }
    }

    pub(crate) fn switcher_panel(
        &self,
        prompt: &Prompt,
        index: usize,
        room: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let width = overlay_width(room);
        let compact = width < 340.;
        let small = height < 220.;
        let row = if small { 32. } else { 42. };
        let margin = if small { 4. } else { 12. };
        let footer = !small && !compact;
        let fixed =
            margin * 2. + 48. + if small { 0. } else { 32. } + if footer { 34. } else { 0. };
        let capacity = (((height - fixed - 16.) / row).floor() as usize).clamp(1, 7);
        let top = ((height - fixed - capacity as f32 * row) * 0.26).clamp(0., 68.);
        let matches = results(&self.tabs, self.active, &prompt.value);
        let count = matches.len();
        let mut panel = div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .occlude()
            .max_h(px((height - top).max(0.)))
            .bg(rgb(skin.elevated))
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(skin.edge))
            .p(px(margin))
            .text_color(rgb(skin.primary))
            .text_size(px(13.));
        if !small {
            panel = panel.child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(28.))
                    .px_1()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(icon(
                                "search",
                                crate::icons::IconSize::Control,
                                skin.secondary,
                            ))
                            .child(div().font_weight(FontWeight::MEDIUM).child("切换标签")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(fonts::mono())
                                    .text_color(rgb(skin.secondary))
                                    .child(format!("{} / {}", count, self.tabs.len())),
                            )
                            .child(
                                div()
                                    .id("switcher-close")
                                    .flex()
                                    .flex_none()
                                    .size(px(24.))
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(skin.hover)))
                                    .child(icon(
                                        "close",
                                        crate::icons::IconSize::Control,
                                        skin.secondary,
                                    ))
                                    .on_click(cx.listener(|s, _, window, cx| {
                                        s.dismiss_switcher(window, cx);
                                        cx.stop_propagation();
                                    })),
                            ),
                    ),
            );
        }
        panel = panel.child(
            self.prompt_input(
                prompt,
                if width < 400. {
                    "名称或编号"
                } else {
                    "标签、主机、路径或编号（#12）"
                },
                cx,
            )
            .flex_none()
            .mb(px(6.)),
        );
        if count == 0 {
            panel = panel.child(
                div()
                    .h(px(row))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(skin.secondary))
                    .child("没有匹配的标签"),
            );
        }
        let digits = ordinal_digits(self.tabs.len());
        let ordinal_w = (digits as f32 * 7.5).ceil();
        for n in visible(count, index, capacity) {
            let i = matches[n];
            let tab = &self.tabs[i];
            let (glyph, info) = detail(tab);
            let show_info = !compact && !info.is_empty() && info != tab.name.as_str();
            let selected = n == index;
            let current = i == self.active;
            let ink = if selected {
                skin.accent
            } else {
                skin.secondary
            };
            let item = div()
                .id(("switch-tab", i))
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .h(px(row))
                .rounded(px(R_MD))
                .px(px(if compact { 5. } else { 10. }))
                .gap(px(if compact { 5. } else { 10. }))
                .overflow_hidden()
                .cursor_pointer()
                .when(selected, |d| d.bg(rgba(skin.soft)))
                .when(!selected, |d| d.hover(move |h| h.bg(rgb(skin.hover))))
                .child(
                    div()
                        .flex_none()
                        .w(px(ordinal_w))
                        .flex()
                        .justify_end()
                        .font_family(fonts::mono())
                        .text_size(px(12.))
                        .text_color(rgb(ink))
                        .child(format!("{:02}", i + 1)),
                )
                .when(width >= 220., |d| {
                    d.child(icon(glyph, crate::icons::IconSize::Control, ink))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .overflow_hidden()
                        .child(
                            div()
                                .min_w_0()
                                .when(show_info, |d| d.max_w(px(width * 0.42)))
                                .when(!show_info, |d| d.flex_1())
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(tab.name.clone()),
                        )
                        .when(show_info, |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(rgb(skin.secondary))
                                    .text_size(px(12.))
                                    .child(info.into_owned()),
                            )
                        }),
                )
                .when(tab.dirty(), |d| {
                    d.child(
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(skin.accent)),
                    )
                })
                .when(current, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(skin.secondary))
                            .child("当前"),
                    )
                })
                .on_click(cx.listener(move |s, _, window, cx| {
                    if let Some(Prompt {
                        mode: Mode::Switch(_),
                        value,
                    }) = &s.prompt
                        && results(&s.tabs, s.active, value).get(n) == Some(&i)
                    {
                        window.focus(&s.focus);
                        let value = value.clone();
                        s.commit_switcher(&value, n, cx);
                        cx.stop_propagation();
                    }
                }));
            panel = panel.child(item);
        }
        if footer {
            panel = panel.child(
                div()
                    .flex()
                    .flex_none()
                    .mt(px(6.))
                    .h(px(28.))
                    .pt(px(5.))
                    .px_1()
                    .border_t_1()
                    .border_color(rgba(skin.hairline))
                    .items_center()
                    .justify_between()
                    .text_color(rgb(skin.secondary))
                    .text_size(px(12.))
                    .child("↑ ↓ 选择      Enter 切换")
                    .child("Esc 取消"),
            );
        }
        // Sibling hitboxes keep panel clicks from reaching the backdrop dismiss target.
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px((top - self.paint.motion.overlay_y().round()).max(0.)))
            .pb(px(12.))
            .occlude()
            .child(
                div()
                    .id("switcher-dismiss")
                    .absolute()
                    .inset_0()
                    .bg(rgba((skin.canvas << 8) | 0x62))
                    .on_click(cx.listener(|s, _, window, cx| {
                        s.dismiss_switcher(window, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(panel.w(px(width)))
            .on_scroll_wheel(cx.listener(|s, event: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(event.delta.pixel_delta(px(40.)).y);
                if dy != 0. {
                    s.move_switcher(if dy < 0. { 1 } else { -1 });
                    cx.notify();
                }
                cx.stop_propagation();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{number, ordinal_digits, rank, shifted, visible};

    #[test]
    fn ordinal_digits_scale_for_hundreds_of_tabs() {
        assert_eq!(ordinal_digits(0), 2);
        assert_eq!(ordinal_digits(1), 2);
        assert_eq!(ordinal_digits(99), 2);
        assert_eq!(ordinal_digits(100), 3);
        assert_eq!(ordinal_digits(999), 3);
        assert_eq!(ordinal_digits(1000), 4);
    }

    #[test]
    fn direct_tab_numbers_and_text_priority() {
        assert_eq!(number("#03"), Some(2));
        assert_eq!(number("10"), Some(9));
        for invalid in ["#0", "#", "+7", "2.5", "12ssh"] {
            assert_eq!(number(invalid), None);
        }
        assert!(rank("dev", "DEV", "") < rank("dev", "dev-3", ""));
        assert_eq!(rank("box", "SSH", "build@Box:22"), Some(2));
        assert_eq!(
            rank("src/文件 test", "TEST.rs", r"C:\src\文件\test.rs"),
            Some(2)
        );
        assert_eq!(rank("src missing", "test.rs", "src"), None);
    }

    #[test]
    fn arrows_wrap_and_keep_selected_visible() {
        assert_eq!(shifted(0, -1, 0), 0);
        assert_eq!(shifted(0, -1, 12), 11);
        assert_eq!(shifted(11, 1, 12), 0);
        for total in 1..110 {
            for index in 0..total {
                let window = visible(total, index, 7);
                assert!(window.contains(&index) && window.len() <= 7 && window.end <= total);
            }
        }
    }
}
