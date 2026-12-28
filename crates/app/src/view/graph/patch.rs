use super::*;
impl Workspace {
    pub(super) fn git_patch(
        &self,
        g: &Rc<Repo>,
        patch: &crate::git::Patch,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let count = patch.hunks.len();
        let mut bar = div()
            .h(px(40.))
            .flex_none()
            .px_1()
            .flex()
            .items_center()
            .gap_1()
            .bg(rgb(p.surface))
            .child(control("git-back", "返回", p, g, Op::Back, cx).flex_none())
            .child(label(patch.path.clone(), p.primary).flex_1());
        if count > 0 {
            bar = bar
                .child(control("git-prev", "↑", p, g, Op::Hunk(false), cx).flex_none())
                .child(label(format!("{} / {count}", patch.current + 1), p.secondary).flex_none())
                .child(control("git-next", "↓", p, g, Op::Hunk(true), cx).flex_none());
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
                // pinned and clip the translated code to the right of the gutter.
                let x = patch.scroll.0.borrow().base_handle.offset().x;
                range
                    .filter_map(|i| {
                        let line = patch.lines.get(i)?;
                        let (tint, alpha, body_fg, marker) = match line.as_bytes().first() {
                            Some(b'+') => (p.ok, 0x16, p.primary, Some(("+", p.ok, &line[1..]))),
                            Some(b'-') => {
                                (p.error, 0x16, p.primary, Some(("-", p.error, &line[1..])))
                            }
                            Some(b'@') => (p.info, 0x20, p.info, None),
                            _ => (p.primary, 0, p.primary, None),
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
                                        .w(px(54.))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .pr_2()
                                        .border_r_1()
                                        .border_color(rgba(p.hairline))
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(rgb(p.secondary))
                                        .child(format!("{:>5}", i + 1)),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .left(-x)
                                        .flex()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .child(match marker {
                                            Some((sign, sign_fg, rest)) => div()
                                                .flex()
                                                .flex_none()
                                                .relative()
                                                .left(x)
                                                .child(div().text_color(rgb(sign_fg)).child(sign))
                                                .child(rest.replace('\t', "    ")),
                                            None => div()
                                                .flex_none()
                                                .relative()
                                                .left(x)
                                                .child(line.replace('\t', "    ")),
                                        }),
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
