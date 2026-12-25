use super::preferences::row;
use super::*;
use crate::appearance::Face;
use std::sync::OnceLock;

fn has_family(face: Face, cx: &App) -> bool {
    // Font enumeration may involve the OS. Cache the names once per process.
    static PRESENT: OnceLock<Vec<String>> = OnceLock::new();
    let fonts = PRESENT.get_or_init(|| cx.text_system().all_font_names());
    let name = face.name();
    fonts.iter().any(|font| font.eq_ignore_ascii_case(name))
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
fn sample(
    p: Palette,
    face: Face,
    editor: bool,
    numbers: bool,
    cursor: u8,
    shapes: crate::view::Shapes,
) -> Div {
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
                    let mut cache = shapes.borrow_mut();
                    cache.begin(w.scale_factor());
                    let at = |row: usize, col: usize| {
                        bounds.origin + point(px(cell * col as f32), px(height * row as f32))
                    };
                    if editor {
                        for (i, parts) in KERNEL.iter().enumerate() {
                            let mut col = 0;
                            if numbers {
                                cache.paint_text(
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
                                cache.paint_text(
                                    part,
                                    p.ink(*class, true),
                                    at(i, col),
                                    face,
                                    w,
                                    cx,
                                );
                                col += part.len(); // ASCII-only sample.
                            }
                        }
                    } else {
                        let a = p.ansi();
                        cache.paint_text("i2c:", a[12], at(0, 0), face, w, cx);
                        cache.paint_text(GLYPHS, p.primary, at(0, 5), face, w, cx);
                        cache.paint_text("$", a[10], at(1, 0), face, w, cx);
                        cache.paint_text(COMMAND, p.primary, at(1, 2), face, w, cx);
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
            let id =
                usize::from(editor) * 4 + usize::from(line_height) * 2 + usize::from(delta > 0);
            div()
                .id(("type-step", id))
                .size(px(32.))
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
            .gap(px(8.))
            .child(if line_height { "行高" } else { "字号" })
            .child(
                div()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(rgb(p.canvas))
                    .child(button(-1))
                    .child(
                        div()
                            .w(px(46.))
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
        let preview = row(height * 2. + if compact { 12. } else { 24. })
            .bg(rgb(p.canvas))
            .rounded_t(px(R_LG))
            .child(sample(
                p,
                face,
                editor,
                ty.numbers,
                self.prefs.cursor,
                self.shapes.clone(),
            ))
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
                        "字体缺失，已用系统字体"
                    } else if editor {
                        "编辑器预览"
                    } else {
                        "终端预览"
                    })
                    .child(format!("每格 {} × {} px", face.cell(), face.height)),
            );

        let offset = if editor { 120 } else { 100 };
        let mut families = row(h).flex_wrap();
        for (i, name) in Face::FAMILIES.iter().enumerate() {
            let selected = Face {
                family: i as u8,
                ..face
            };
            families = families.child(self.chip(
                offset + i,
                name,
                face == selected,
                Choice::Face(editor, selected),
                cx,
            ));
        }
        let metrics = row(h)
            .gap(px(16.))
            .flex_wrap()
            .child(self.metric(face, editor, false, cx))
            .child(self.metric(face, editor, true, cx));
        let mut custom = row(h).flex_wrap().child(
            self.chip(
                offset + 12,
                &face
                    .custom
                    .map_or_else(|| "自定义字体…".to_owned(), |n| format!("自定义：{n}")),
                face.custom.is_some(),
                Choice::FontEdit(editor),
                cx,
            ),
        );
        if face.custom.is_some() {
            custom = custom.child(self.chip(
                offset + 13,
                "清除自定义",
                false,
                Choice::FontReset(editor),
                cx,
            ));
        }
        if self.appearance.font_editor == Some(editor)
            && let Some(prompt) = self.prompt.as_ref()
        {
            custom = custom
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .child(self.nested_settings_input(prompt, "输入已安装的字体名称", cx)),
                )
                .child(self.chip(offset + 14, "应用", false, Choice::FontCommit(editor), cx))
                .child(self.chip(offset + 15, "取消", false, Choice::FontCancel, cx));
        }
        let presets = row(h)
            .child(self.chip(
                offset + 11,
                "紧凑 · 13/15",
                face == Face::COMPACT && face.custom.is_none(),
                Choice::Face(editor, Face::COMPACT),
                cx,
            ))
            .child(self.chip(
                offset + 10,
                "还原字体",
                face == Face::for_pane(editor) && face.custom.is_none(),
                Choice::Face(editor, Face::for_pane(editor)),
                cx,
            ));
        group(p)
            .child(preview)
            .child(families)
            .child(custom)
            .child(metrics)
            .child(presets)
    }
}

#[cfg(test)]
mod tests {
    use super::{Face, step};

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
