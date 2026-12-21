use super::*;
use crate::review::{Choice, Review, State};
use std::ops::Range;

impl Workspace {
    pub(super) fn review_panel(
        &self,
        r: &Review,
        room: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let compact = room < 610.;
        let short = height < 400.;
        let blocked = r.state == State::Blocked;
        let restricted = !r.allowed(false);
        let (caption, color) = match r.state {
            State::Local => ("打开时的原文 → 当前草稿", p.secondary),
            State::Verified => ("已核对的远端原文 → 当前草稿", p.ok),
            State::Blocked => ("只读 · 未导出草稿", p.error),
            State::Recheck => ("需要重新核对远端原文", p.error),
            State::Conflict => ("冲突  ·  最新远端 → 当前草稿", p.error),
        };
        let error = self
            .prompt
            .as_ref()
            .map(|p| p.value.clone())
            .filter(|s| !s.is_empty());
        let note = if restricted {
            format!(
                "草稿已保留。按 Esc 返回，再按 {} 可另存本地副本。",
                self.keys.hint("Ctrl+Shift+S")
            )
        } else if compact {
            "发布新修订时，SFTP 复核后另建文件，原文件不变。".into()
        } else {
            "发布新修订会通过 SFTP 复核并另建文件，原文件不变。当前标签将切换到新修订。".into()
        };
        let mut actions = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(6.));
        for (choice, id, label, key) in [
            (Choice::Cancel, "cancel-review", "返回", "Esc"),
            (Choice::Verify, "verify-review", "核对原文", "Ctrl R"),
            (Choice::Replace, "replace-review", "原位保存…", "Ctrl ↵"),
            (Choice::Publish, "publish-review", "发布新修订", "↵"),
        ] {
            if (choice == Choice::Replace && !r.allowed(true))
                || (choice == Choice::Publish && restricted)
                || (choice == Choice::Verify && blocked)
            {
                continue;
            }
            let primary = choice == Choice::Publish;
            actions = actions.child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .px(px(if compact { 7. } else { 11. }))
                    .h(px(33.))
                    .gap_2()
                    .text_color(rgb(if primary { p.canvas } else { p.primary }))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(primary, |b| b.bg(rgb(p.primary)).hover(|s| s.opacity(0.89)))
                    .when(!primary, |b| b.hover(move |s| s.bg(rgb(p.active))))
                    .child(label)
                    .when(!compact, |b| {
                        b.child(div().text_size(px(11.)).opacity(0.72).child(key))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.review_action(choice, cx);
                        cx.notify();
                    })),
            );
        }
        let count = r.diff.rows.len();
        let list = uniform_list(
            ("review-rows", r.diff.rows.as_ptr() as usize as u64),
            count,
            cx.processor(move |s, range: Range<usize>, _, _| {
                let Some(Mode::Publish(review)) = s.prompt.as_ref().map(|p| &p.mode) else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| {
                        let row = review.diff.rows.get(i)?;
                        let (sign, fg, tint) = match (row.old, row.new) {
                            (None, Some(_)) => ("+", p.ok, 0x16),
                            (Some(_), None) => ("−", p.error, 0x15),
                            (None, None) => ("·", p.secondary, 0),
                            _ => (" ", p.secondary, 0),
                        };
                        let mut line = div()
                            .w_full()
                            .h(px(24.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .font_family(s.prefs.ty.editor.name())
                            .bg(rgba((fg << 8) | tint))
                            .text_size(px(13.))
                            .text_color(rgb(fg));
                        for n in [row.old, row.new] {
                            line = line.child(
                                div()
                                    .flex_none()
                                    .w(px(48.))
                                    .text_right()
                                    .text_size(px(12.))
                                    .child(n.map(|v| v.to_string()).unwrap_or_default()),
                            );
                        }
                        let text: String = row
                            .text
                            .chars()
                            .map(|c| {
                                if c == '\t' {
                                    ' '
                                } else if c.is_control()
                                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                                {
                                    '�'
                                } else {
                                    c
                                }
                            })
                            .collect();
                        Some(
                            line.child(sign).child(
                                div()
                                    .id(("review-line", i))
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_x_scroll()
                                    .whitespace_nowrap()
                                    .text_color(rgb(if row.old.is_none() && row.new.is_none() {
                                        fg
                                    } else {
                                        p.primary
                                    }))
                                    .child(text),
                            ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(((count.max(4) as f32) * 24.)
            .min((height - if compact { 328. } else { 296. }).clamp(48., 432.))));
        let mut body = div()
            .w(px((room - 32.).clamp(0., 868.)))
            .flex()
            .flex_col()
            .text_size(px(13.))
            .rounded(px(8.))
            .overflow_hidden()
            .shadow_md()
            .border_1()
            .border_color(rgba(p.edge))
            .bg(rgb(p.elevated))
            .child(
                div()
                    .p(px(if short { 9. } else { 16. }))
                    .flex()
                    .flex_col()
                    .gap(px(if short { 4. } else { 8. }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(16.))
                                    .child("检查远程更改"),
                            )
                            .when(!blocked, |d| {
                                d.child(
                                    div()
                                        .text_color(rgb(p.ok))
                                        .child(format!("+{}", r.diff.added)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(p.error))
                                        .child(format!("−{}", r.diff.removed)),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(color))
                                    .child(caption),
                            ),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .font_family(self.prefs.ty.editor.name())
                            .id("review-file")
                            .max_h(px(if short { 24. } else { 46. }))
                            .overflow_y_scroll()
                            .child(r.file.label()),
                    ),
            );
        if blocked {
            body = body.child(
                div()
                    .bg(rgb(p.canvas))
                    .p_4()
                    .child("已停止比较，未向远端发送草稿。"),
            );
        } else if count > 0 {
            body = body.child(div().w_full().bg(rgb(p.canvas)).py_2().child(list));
        } else {
            body = body.child(div().bg(rgb(p.canvas)).p_4().child("当前对照内容相同"));
        }
        body = body
            .child(
                div()
                    .px_4()
                    .pt(px(if short { 6. } else { 12. }))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(rgb(p.secondary))
                    .when_some(error, |d, message| {
                        d.child(div().text_color(rgb(p.error)).child(message))
                    })
                    .child(div().child(note))
                    .child(
                        div()
                            .when(restricted, |d| d.text_color(rgb(p.error)))
                            .child(r.replacement_hint()),
                    )
                    .id("review-notes")
                    .max_h(px(if short { 80. } else { 130. }))
                    .overflow_y_scroll(),
            )
            .child(div().p(px(if short { 7. } else { 12. })).child(actions));
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(if short {
                6.
            } else {
                (height * 0.092).clamp(6., 62.)
            }))
            .occlude()
            .bg(rgba((p.canvas << 8) | 0x80))
            .child(body)
    }
}
