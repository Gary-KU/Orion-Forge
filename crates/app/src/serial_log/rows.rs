use super::*;
use forge_terminal::{Keywords, SerialLine, SerialPage};
use std::{collections::VecDeque, ops::Range};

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

fn spans(
    text: &str,
    filter: &str,
    skin: theme::Palette,
    rules: Option<&Keywords>,
) -> Vec<(Range<usize>, u32)> {
    // ASCII case folding leaves UTF-8 byte ranges unchanged. The active
    // search takes priority, so highlight ranges are disjoint and ordered.
    if !filter.is_empty() {
        return text
            .to_ascii_lowercase()
            .match_indices(filter)
            .take(96)
            .map(|(at, _)| (at..at + filter.len(), skin.accent))
            .collect();
    }
    let Some(rules) = rules else {
        return Vec::new();
    };
    let ansi = skin.ansi();
    rules
        .hits(text)
        .map(|(range, ink)| (range, ink.resolve(&ansi)))
        .collect()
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
    let body = StyledText::new(SharedString::new(text.clone())).with_highlights(
        spans(&text, filter, skin, rules)
            .into_iter()
            .map(|(range, color)| (range, rgb(color).into())),
    );
    let stamp = line.local_timestamp();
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
            .map(|(range, color)| (&sample[range], color))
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
        assert_eq!(spans("设备", "", skin, rules), vec![(0..6, skin.ansi()[5])]);
        let hits = spans(text, "错误", skin, None);
        assert_eq!(hits.len(), 1);
        assert_eq!(&text[hits[0].0.clone()], "错误");
        assert_eq!(hits[0].1, skin.accent);
    }
}
