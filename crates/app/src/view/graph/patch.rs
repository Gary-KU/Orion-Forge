use super::*;
use crate::git::{LineInfo, LineKind};
impl Workspace {
    pub(super) fn git_patch(
        &self,
        g: &Rc<Repo>,
        patch: &crate::git::Patch,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let count = patch.hunks.len();
        let path_tip = patch.path.clone();
        let back_repo = g.clone();
        let back_btn = div()
            .id("git-back")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px(px(8.))
            .rounded(px(R_SM))
            .bg(rgba(p.soft))
            .border_1()
            .border_color(rgba((p.accent << 8) | 0x44))
            .text_size(px(forge_ui::TEXT_META))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.primary))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(icon("arrow-left", crate::icons::IconSize::Control, p.accent))
            .child("返回")
            .child(
                div()
                    .flex_none()
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(R_XS))
                    .bg(rgb(p.canvas))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .font_family(fonts::mono())
                    .text_size(px(forge_ui::TEXT_CAPTION))
                    .line_height(px(12.))
                    .text_color(rgb(p.secondary))
                    .child("Esc"),
            )
            .tooltip(move |_, cx| {
                cx.new(|_| explorer::Tip {
                    text: "返回提交列表 (Esc / Alt+← / 鼠标返回键)".into(),
                    palette: p,
                })
                .into()
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                w.focus(&s.focus);
                s.git_op(&back_repo, Op::Back, cx)
            }));
        let mut bar = div()
            .h(px(36.))
            .flex_none()
            .px(px(forge_ui::SPACE_2))
            .flex()
            .items_center()
            .gap(px(forge_ui::SPACE_2))
            .bg(rgb(p.surface))
            .border_b_1()
            .border_color(rgba(p.edge))
            .child(back_btn)
            .child(
                div()
                    .id("git-patch-path")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(fonts::mono())
                            .text_size(px(forge_ui::TEXT_META))
                            .text_color(rgb(p.primary))
                            .child(patch.path.clone()),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| explorer::Tip {
                            text: path_tip.clone(),
                            palette: p,
                        })
                        .into()
                    }),
            );
        if count > 0 {
            bar = bar
                .child(
                    control("git-prev", "↑", p, g, Op::Hunk(false), cx)
                        .flex_none()
                        .h(px(24.))
                        .bg(rgb(p.canvas))
                        .border_1()
                        .border_color(rgba(p.edge))
                        .tooltip(move |_, cx| {
                            cx.new(|_| explorer::Tip {
                                text: "上一处变更 (Shift+F7)".into(),
                                palette: p,
                            })
                            .into()
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(fonts::mono())
                        .text_size(px(forge_ui::TEXT_CAPTION))
                        .text_color(rgb(p.secondary))
                        .child(format!("{} / {count}", patch.current + 1)),
                )
                .child(
                    control("git-next", "↓", p, g, Op::Hunk(true), cx)
                        .flex_none()
                        .h(px(24.))
                        .bg(rgb(p.canvas))
                        .border_1()
                        .border_color(rgba(p.edge))
                        .tooltip(move |_, cx| {
                            cx.new(|_| explorer::Tip {
                                text: "下一处变更 (F7)".into(),
                                palette: p,
                            })
                            .into()
                        }),
                );
        }
        let d = div().size_full().min_w_0().flex().flex_col().child(bar);
        if patch.lines.is_empty() {
            return d.child(label("没有可显示的文本差异", p.secondary).p_3());
        }
        let g = g.clone();
        let list = uniform_list(
            ("git-diff", Rc::as_ptr(&patch.scroll.0) as usize),
            patch.lines.len(),
            cx.processor(move |s, range: Range<usize>, _, _| {
                let m = g.model.borrow();
                let Some(patch) = &m.patch else {
                    return Vec::new();
                };
                // GPUI shifts the whole virtual row horizontally. Keep its gutter
                // and +/- sign pinned and clip the translated code to their right.
                let x = patch.scroll.0.borrow().base_handle.offset().x;
                let alpha = if p.is_light() { 0x22 } else { 0x16 };
                let num = |n: Option<u32>| {
                    div()
                        .w(px(34.))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .child(n.map(|n| n.to_string()).unwrap_or_default())
                };
                range
                    .filter_map(|i| {
                        let line = patch.lines.get(i)?;
                        let info = patch.info.get(i).copied().unwrap_or(LineInfo {
                            kind: LineKind::Meta,
                            old: None,
                            new: None,
                        });
                        let rest = line.get(1..).unwrap_or("");
                        let (tint, alpha, body_fg, marker, body) = match info.kind {
                            LineKind::Add => (p.ok, alpha, p.primary, Some(("+", p.ok)), rest),
                            LineKind::Del => {
                                (p.error, alpha, p.primary, Some(("-", p.error)), rest)
                            }
                            LineKind::Context => (p.primary, 0, p.primary, None, rest),
                            LineKind::Hunk => (p.info, 0x20, p.info, None, line.as_str()),
                            LineKind::Meta => (p.primary, 0, p.secondary, None, line.as_str()),
                        };
                        // Fragments without hunk headers have no real numbers;
                        // fall back to the display index so rows stay addressable.
                        let (old, new) = match (info.kind, info.old, info.new) {
                            (LineKind::Add | LineKind::Del | LineKind::Context, None, None) => {
                                (None, u32::try_from(i + 1).ok())
                            }
                            (_, old, new) => (old, new),
                        };
                        Some(
                            div()
                                .w(px(patch.width))
                                .min_w_full()
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .font_family(s.prefs.ty.editor.render_family())
                                .bg(rgba((tint << 8) | alpha))
                                .text_color(rgb(body_fg))
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .relative()
                                        .left(-x)
                                        .w(px(76.))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .pr_2()
                                        .border_r_1()
                                        .border_color(rgba(p.hairline))
                                        .flex_none()
                                        .text_size(px(forge_ui::TEXT_CAPTION))
                                        .text_color(rgb(p.secondary))
                                        .child(num(old))
                                        .child(num(new)),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .left(-x)
                                        .flex()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .w(px(12.))
                                                .flex_none()
                                                .when_some(marker, |d, (sign, fg)| {
                                                    d.text_color(rgb(fg)).child(sign)
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .relative()
                                                        .left(x)
                                                        .child(body.replace('\t', "    ")),
                                                ),
                                        ),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        // A nested x-only div maps unhandled wheel Y to X, even at a Y edge.
        // One two-axis list consumes the dominant axis exactly once.
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained);
        d.child(self.git_list(list, &patch.scroll, cx))
    }
}
