use super::*;
use forge_terminal::{Keywords, SerialLine, SerialPage};
use std::{collections::VecDeque, ops::Range};
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Visible {
    lines: VecDeque<SerialLine>,
    latest: u64,
    pending: Option<SerialLine>,
    filter: String,
    pub(super) offset: usize,
    wheel: f32,
}

impl Visible {
    pub(super) fn filter(&self) -> &str {
        &self.filter
    }
    pub(super) fn count(&self) -> usize {
        self.lines.len() + usize::from(self.pending.is_some())
    }

    pub(super) fn refresh(&mut self, log: &SerialLog, filter: &str, capacity: usize) -> SerialPage {
        if !filter.eq_ignore_ascii_case(&self.filter) {
            self.filter = filter.to_ascii_lowercase();
            self.lines.clear();
            self.pending = None;
            self.latest = 0;
            self.offset = 0;
        }
        let mut page = log.since(self.latest);
        self.latest = page.latest;
        while self.lines.front().is_some_and(|l| l.number < page.first) {
            self.lines.pop_front();
        }
        let before = self.count();
        self.lines
            .extend(page.lines.drain(..).filter(|l| l.matches(&self.filter)));
        self.pending = page.pending.take().filter(|l| l.matches(&self.filter));
        if self.offset != 0 {
            self.offset = self
                .offset
                .saturating_add(self.count())
                .saturating_sub(before)
                .min(self.count().saturating_sub(capacity));
        }
        page
    }

    pub(super) fn visible(&self, capacity: usize) -> impl Iterator<Item = &SerialLine> {
        let end = self.count().saturating_sub(self.offset);
        let start = end.saturating_sub(capacity);
        self.lines
            .iter()
            .chain(&self.pending)
            .skip(start)
            .take(end - start)
    }

    pub(super) fn scroll(&mut self, delta: f32, capacity: usize) {
        self.wheel += delta;
        let rows = (self.wheel / 22.).trunc() as isize;
        self.wheel -= rows as f32 * 22.;
        self.offset = self
            .offset
            .saturating_add_signed(rows)
            .min(self.count().saturating_sub(capacity));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StyleRun {
    color: u32,
    matched: bool,
}

fn spans(
    text: &str,
    filter: &str,
    skin: theme::Palette,
    rules: Option<&Keywords>,
) -> Vec<(Range<usize>, StyleRun)> {
    let keywords: Vec<(Range<usize>, u32)> = match rules {
        Some(rules) => {
            let ansi = skin.ansi();
            rules
                .hits(text)
                .filter(|(r, _)| !r.is_empty())
                .map(|(range, ink)| (range, ink.resolve(&ansi)))
                .collect()
        }
        None => Vec::new(),
    };
    // ASCII case folding leaves UTF-8 byte ranges unchanged.
    let matches: Vec<Range<usize>> = if filter.is_empty() {
        Vec::new()
    } else {
        let lowered = filter.to_ascii_lowercase();
        text.to_ascii_lowercase()
            .match_indices(&lowered)
            .take(96)
            .map(|(at, _)| at..at + lowered.len())
            .collect()
    };
    if matches.is_empty() {
        return keywords
            .into_iter()
            .map(|(range, color)| {
                (
                    range,
                    StyleRun {
                        color,
                        matched: false,
                    },
                )
            })
            .collect();
    }
    if keywords.is_empty() {
        return matches
            .into_iter()
            .map(|range| {
                (
                    range,
                    StyleRun {
                        color: skin.accent,
                        matched: true,
                    },
                )
            })
            .collect();
    }
    let mut points = Vec::with_capacity((keywords.len() + matches.len()) * 2);
    for (r, _) in &keywords {
        points.push(r.start);
        points.push(r.end);
    }
    for r in &matches {
        points.push(r.start);
        points.push(r.end);
    }
    points.sort_unstable();
    points.dedup();
    let mut out = Vec::with_capacity(points.len());
    let (mut ki, mut mi) = (0, 0);
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        while ki < keywords.len() && keywords[ki].0.end <= start {
            ki += 1;
        }
        while mi < matches.len() && matches[mi].end <= start {
            mi += 1;
        }
        let kw_color = keywords
            .get(ki)
            .filter(|(r, _)| r.start <= start && end <= r.end)
            .map(|(_, c)| *c);
        let matched = matches
            .get(mi)
            .is_some_and(|r| r.start <= start && end <= r.end);
        let style = match (kw_color, matched) {
            (Some(color), matched) => StyleRun { color, matched },
            (None, true) => StyleRun {
                color: skin.accent,
                matched: true,
            },
            (None, false) => continue,
        };
        out.push((start..end, style));
    }
    out
}

struct RowTip {
    stamp: Option<String>,
    text: SharedString,
    palette: theme::Palette,
}

impl Render for RowTip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let viewport = window.viewport_size();
        div()
            .max_w(px((f32::from(viewport.width) - 24.).clamp(1., 640.)))
            .max_h(px((f32::from(viewport.height) - 24.).clamp(1., 320.)))
            .overflow_hidden()
            .px_2()
            .py_1()
            .rounded(px(crate::view::R_SM))
            .bg(rgb(p.elevated))
            .border_1()
            .border_color(rgba(p.edge))
            .shadow_md()
            .font_family(fonts::mono())
            .text_size(px(12.))
            .line_height(px(18.))
            .whitespace_normal()
            .text_color(rgb(p.primary))
            .when_some(self.stamp.as_ref(), |d, stamp| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(p.secondary))
                        .child(stamp.clone()),
                )
            })
            .child(div().child(self.text.clone()))
    }
}

pub(super) fn render(
    line: &SerialLine,
    filter: &str,
    timestamps: bool,
    narrow: bool,
    skin: theme::Palette,
    rules: Option<&Keywords>,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let text = line.text.clone();
    let shared = SharedString::new(text.clone());
    let body = StyledText::new(shared.clone()).with_highlights(
        spans(&text, filter, skin, rules)
            .into_iter()
            .map(|(range, style)| {
                let highlight = if style.matched {
                    HighlightStyle {
                        color: Some(rgb(style.color).into()),
                        background_color: Some(rgba(skin.soft).into()),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    }
                } else {
                    rgb(style.color).into()
                };
                (range, highlight)
            }),
    );
    let stamp = line.local_timestamp();
    let long = text.width() > if narrow { 36 } else { 64 };
    let tip_text = long.then_some(shared);
    let tip_stamp = (long && timestamps).then(|| stamp.clone());
    div()
        .id(("serial-row", line.number as usize))
        .flex()
        .flex_none()
        .items_center()
        .h(px(22.))
        .px_2()
        .gap_2()
        .whitespace_nowrap()
        .overflow_hidden()
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(skin.hover)))
        .when_some(tip_text, |d, full| {
            d.tooltip(move |_, cx| {
                cx.new(|_| RowTip {
                    stamp: tip_stamp.clone(),
                    text: full.clone(),
                    palette: skin,
                })
                .into()
            })
        })
        .when(timestamps, |d| {
            d.child(
                div()
                    .text_color(rgb(skin.secondary))
                    .text_size(px(11.))
                    .flex_none()
                    .child(if narrow {
                        stamp[..8].to_owned()
                    } else {
                        stamp.clone()
                    }),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(body),
        )
        .on_click(cx.listener(move |s, _, _, cx| {
            let copied = if timestamps {
                format!("{stamp} {text}")
            } else {
                text.to_string()
            };
            cx.write_to_clipboard(ClipboardItem::new_string(copied));
            s.status = "已复制会话日志行".into();
            cx.notify();
            cx.stop_propagation();
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn highlights_are_ordered_unicode_ranges_and_not_parts_of_identifiers() {
        let skin = theme::Theme::Obsidian.palette();
        let rules = Keywords::compile(true, true, true, &["设备".to_owned()]).unwrap();
        let rules = rules.as_ref();
        let text = "中🙂 [ERROR] warning ok ready_state 错误";
        assert!(spans(text, "", skin, None).is_empty());
        let names = spans(text, "", skin, rules)
            .into_iter()
            .map(|(r, _)| &text[r])
            .collect::<Vec<_>>();
        assert_eq!(names, ["ERROR", "warning", "ok", "错误"]);
        let sample = "rockchip-drm RK3566 foo_rockchip Kernel panic ERROR WARN";
        let colors = spans(sample, "", skin, rules)
            .into_iter()
            .map(|(range, style)| (&sample[range], style.color))
            .collect::<Vec<_>>();
        assert_eq!(
            colors,
            vec![
                ("rockchip", skin.info),
                ("RK3566", skin.info),
                ("Kernel panic", skin.error),
                ("ERROR", skin.error),
                ("WARN", skin.warn)
            ]
        );
        assert_eq!(
            spans("设备", "", skin, rules),
            vec![(
                0..6,
                StyleRun {
                    color: skin.ansi()[5],
                    matched: false,
                }
            )]
        );
        let hits = spans(text, "错误", skin, None);
        assert_eq!(hits.len(), 1);
        assert_eq!(&text[hits[0].0.clone()], "错误");
        assert_eq!(hits[0].1.color, skin.accent);
        assert!(hits[0].1.matched);

        let merged = spans(sample, "err", skin, rules)
            .into_iter()
            .map(|(range, style)| (&sample[range], style.color, style.matched))
            .collect::<Vec<_>>();
        assert_eq!(
            merged,
            vec![
                ("rockchip", skin.info, false),
                ("RK3566", skin.info, false),
                ("Kernel panic", skin.error, false),
                ("ERR", skin.error, true),
                ("OR", skin.error, false),
                ("WARN", skin.warn, false),
            ]
        );
    }
}
