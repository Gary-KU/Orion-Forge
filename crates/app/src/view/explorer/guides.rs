use super::*;

pub(crate) struct Tip {
    pub(crate) text: String,
    pub(crate) palette: Palette,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .max_w(px(360.))
            .rounded(px(R_SM))
            .bg(rgb(self.palette.elevated))
            .border_1()
            .border_color(rgba(self.palette.edge))
            .font_family(fonts::mono())
            .text_size(px(11.5))
            .text_color(rgb(self.palette.primary))
            .child(self.text.clone())
    }
}

pub(super) fn child_guide_state(
    parent_depth: usize,
    parent_rails: u16,
    parent_last: bool,
) -> (usize, u16) {
    let child_depth = (parent_depth + 1).min(GUIDE_LEVELS);
    let child_rails = if parent_depth > 0 && parent_depth < GUIDE_LEVELS && !parent_last {
        parent_rails | (1 << (parent_depth - 1))
    } else {
        parent_rails
    };
    (child_depth, child_rails)
}

pub(super) fn inline_guides(
    depth: usize,
    rails: u16,
    p: Palette,
    elbow_y: f32,
    indent: f32,
) -> Div {
    let depth = depth.min(GUIDE_LEVELS);
    let guide_color = rgba((p.secondary << 8) | 0x2a);
    let mut guides = div().absolute().top_0().left_0().w_full().h_full();
    for column in 0..depth {
        let elbow = column + 1 == depth;
        if elbow || rails & (1 << column) != 0 {
            let x = TREE_PAD + 6. + column as f32 * indent;
            guides = guides.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(x))
                    .w(px(1.))
                    .when(elbow, |d| d.h(px(elbow_y)))
                    .when(!elbow, |d| d.h_full())
                    .bg(guide_color),
            );
            if elbow {
                guides = guides.child(
                    div()
                        .absolute()
                        .top(px(elbow_y))
                        .left(px(x))
                        .h(px(1.))
                        .w(px((indent - 6.).max(4.)))
                        .bg(guide_color),
                );
            }
        }
    }
    guides
}

pub(super) fn tree_guides(row: &TreeRow, p: Palette, row_h: f32, indent: f32) -> Div {
    let depth = row.depth.min(GUIDE_LEVELS);
    let guide_color = rgba((p.secondary << 8) | 0x2a);
    let mut guides = div().absolute().top_0().left_0().w_full().h_full();
    for column in 0..depth {
        let elbow = column + 1 == depth;
        if elbow || row.rails & (1 << column) != 0 {
            let x = TREE_PAD + 6. + column as f32 * indent;
            guides = guides.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(x))
                    .w(px(1.))
                    .h(px(if elbow && row.last {
                        row_h / 2.
                    } else {
                        row_h
                    }))
                    .bg(guide_color),
            );
            if elbow {
                guides = guides.child(
                    div()
                        .absolute()
                        .top(px(row_h / 2.))
                        .left(px(x))
                        .h(px(1.))
                        .w(px((indent - 6.).max(4.)))
                        .bg(guide_color),
                );
            }
        }
    }
    guides
}
