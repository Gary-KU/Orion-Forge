use super::preferences::row;
use super::*;
use crate::appearance::Face;
use std::sync::OnceLock;

fn has_family(face: Face, cx: &App) -> bool {
    // Font enumeration may involve the OS. Cache a flag per preset, not the font list.
    static PRESENT: OnceLock<[bool; Face::FAMILIES.len()]> = OnceLock::new();
    let present = PRESENT.get_or_init(|| {
        let fonts = cx.text_system().all_font_names();
        Face::FAMILIES.map(|name| fonts.iter().any(|f| f.eq_ignore_ascii_case(name)))
    });
    present.get(face.family as usize).copied().unwrap_or(false)
}

fn step(mut face: Face, line_height: bool, delta: i8) -> Face {
    if line_height {
        face.height = face
            .height
            .saturating_add_signed(delta)
            .clamp(face.size + 2, 48);
    } else {
        face.zoom(delta);
    }
    face
}

const GLYPHS: &str = "0O  1Il  5S  8B";
const COMMAND: &str = "dmesg | grep i2c";
type Parts = Vec<(String, u32)>;
static KERNEL: LazyLock<[Parts; 2]> = LazyLock::new(|| {
    ["u32 v = readl(reg);", &format!("// {GLYPHS}")]
        .map(|line| forge_editor::highlight_for_path(std::path::Path::new("device.c"), line))
});

// Use the workspace's text painter and logical grid. StyledText would use the
// unrounded advance and make the caret drift away from its real column.
fn sample(p: Palette, face: Face, editor: bool, numbers: bool, cursor: u8) -> Div {
    let cell = face.cell();
    let height = f32::from(face.height);
    div()
        .flex_1()
        .min_w_0()
        .h(px(height * 2.))
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, cx| {
                    let at = |row: usize, col: usize| {
                        bounds.origin + point(px(cell * col as f32), px(height * row as f32))
                    };
                    if editor {
                        for (i, parts) in KERNEL.iter().enumerate() {
                            let mut col = 0;
                            if numbers {
                                paint_text(
                                    &(46 + i).to_string(),
                                    p.secondary,
                                    at(i, 0),
                                    face,
                                    w,
                                    cx,
                                );
                                col = 3;
                            }
                            for (part, class) in parts {
                                paint_text(part, p.ink(*class, true), at(i, col), face, w, cx);
                                col += part.len(); // ASCII-only sample.
                            }
                        }
                    } else {
                        let a = p.ansi();
                        paint_text("i2c:", a[12], at(0, 0), face, w, cx);
                        paint_text(GLYPHS, p.primary, at(0, 5), face, w, cx);
                        paint_text("$", a[10], at(1, 0), face, w, cx);
                        paint_text(COMMAND, p.primary, at(1, 2), face, w, cx);
                        let pos = at(1, COMMAND.len() + 2);
                        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
                        let caret = match cursor {
                            1 => fill(
                                box_at(x, y + 1., cell, height - 2.),
                                rgba((p.accent << 8) | 0x99),
                            ),
                            2 => fill(box_at(x, y + height - 3., cell, 2.), rgb(p.accent)),
                            _ => fill(box_at(x, y + 2., 2., height - 3.), rgb(p.accent)),
                        };
                        w.paint_quad(caret);
                    }
                },
            )
            .size_full(),
        )
}

impl Workspace {
    fn metric(&self, face: Face, editor: bool, line_height: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let value = if line_height { face.height } else { face.size };
        let button = |delta| {
            let next = step(face, line_height, delta);
            let id = (line_height as usize) * 2 + usize::from(delta > 0);
            div()
                .id(("type-step", id))
                .size(px(26.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(16.))
                .child(if delta < 0 { "−" } else { "+" })
                .when(next == face, |d| d.text_color(rgb(p.muted)))
                .when(next != face, |d| {
                    d.cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .active(|d| d.opacity(0.72))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.style_choice(Choice::Face(editor, next), cx);
                        }))
                })
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(if line_height { "行高" } else { "字号" })
            .child(
                div()
                    .flex()
                    .items_center()
                    .rounded(px(7.))
                    .bg(rgb(p.canvas))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .child(button(-1))
                    .child(
                        div()
                            .w(px(56.))
                            .flex()
                            .justify_center()
                            .text_size(px(12.))
                            .child(format!("{value} px")),
                    )
                    .child(button(1)),
            )
    }

    pub(super) fn type_controls(&self, editor: bool, compact: bool, cx: &mut Context<Self>) -> Div {
        let ty = self.prefs.ty;
        let face = if editor { ty.editor } else { ty.terminal };
        let p = self.theme.palette();
        let h = if compact { 35. } else { 38. };
        let height = f32::from(face.height);
        let preview = row(p, height * 2. + if compact { 12. } else { 24. }, false)
            .bg(rgb(p.canvas))
            .rounded_t(px(9.))
            .child(sample(p, face, editor, ty.numbers, self.prefs.cursor))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .text_color(rgb(p.secondary))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(if !has_family(face, cx) {
                        "本机缺少该字体，使用系统替代"
                    } else if editor {
                        "编辑器预览"
                    } else {
                        "终端预览"
                    })
                    .child(format!("每格 {} × {} px", face.cell(), face.height)),
            );
        let mut controls = group(p).child(preview);
        for (line, names) in Face::FAMILIES.chunks(4).enumerate() {
            let mut families = row(p, h, line == 0).child(
                div()
                    .w(px(if compact { 40. } else { 68. }))
                    .child(if line == 0 { "字体" } else { "" }),
            );
            for (column, name) in names.iter().enumerate() {
                let i = line * 4 + column;
                let selected = Face {
                    family: i as u8,
                    ..face
                };
                families = families.child(self.chip(
                    100 + i,
                    name,
                    face == selected,
                    Choice::Face(editor, selected),
                    cx,
                ));
            }
            controls = controls.child(families);
        }
        let metrics = row(p, h, true)
            .child(self.metric(face, editor, false, cx))
            .child(div().w(px(if compact { 22. } else { 42. })))
            .child(self.metric(face, editor, true, cx))
            .child(div().flex_1())
            .child(self.chip(
                111,
                "紧凑 · 13/15",
                face == Face::COMPACT,
                Choice::Face(editor, Face::COMPACT),
                cx,
            ))
            .child(self.chip(
                110,
                "还原字体",
                face == Face::for_pane(editor),
                Choice::Face(editor, Face::for_pane(editor)),
                cx,
            ));
        controls.child(metrics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn steppers_follow_zoom_and_preserve_valid_line_height() {
        let mut face = Face::default();
        for family in 0..Face::FAMILIES.len() {
            face.family = family as u8;
            for delta in [1, -1] {
                for _ in 0..55 {
                    face = step(face, false, delta);
                    face = step(face, true, delta);
                    assert_eq!(face.family as usize, family);
                    assert!((10..=30).contains(&face.size));
                    assert!((face.size + 2..=48).contains(&face.height));
                }
                assert_eq!(step(face, true, delta), face);
                assert_eq!(step(face, false, delta), face);
            }
        }
    }
}
