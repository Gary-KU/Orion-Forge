use super::*;
impl Workspace {
    pub(super) fn git_patch(&self, g: &Rc<Repo>, m: &Model, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let patch = m.patch.as_ref().unwrap();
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
        let d = div().size_full().flex().flex_col().child(bar);
        if patch.lines.is_empty() {
            return d.child(label("没有可显示的文本差异", p.secondary).p_3());
        }
        let g = g.clone();
        let list = uniform_list(
            ("git-diff", patch.lines.as_ptr() as usize),
            patch.lines.len(),
            cx.processor(move |s, range: Range<usize>, _, _| {
                let m = g.model.borrow();
                let Some(patch) = &m.patch else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| {
                        let line = patch.lines.get(i)?;
                        let (fg, alpha) = match line.as_bytes().first() {
                            Some(b'+') => (p.ok, 0x16),
                            Some(b'-') => (p.error, 0x16),
                            Some(b'@') => (p.info, 0x20),
                            _ => (p.primary, 0),
                        };
                        Some(
                            div()
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .font_family(s.prefs.ty.editor.render_family())
                                .bg(rgba((fg << 8) | alpha))
                                .text_color(rgb(fg))
                                .whitespace_nowrap()
                                .child(
                                    label(format!("{:>5}", i + 1), p.secondary)
                                        .w(px(54.))
                                        .flex_none()
                                        .text_size(px(11.)),
                                )
                                .child(div().flex_none().child(line.replace('\t', "    "))),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(patch.scroll.clone())
        .h_full()
        .min_w_full()
        .w(px(patch.width));
        d.child(
            div()
                .id("diff-x")
                .overflow_x_scroll()
                .flex_1()
                .min_h_0()
                .child(list),
        )
    }
}
