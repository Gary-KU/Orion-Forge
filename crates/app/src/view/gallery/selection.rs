use super::preferences::{heading, row};
use super::*;
use crate::appearance::SelectionPart;

const SELECTION_PALETTE: [u32; 24] = [
    0x1E1E1E, 0x3A3A3A, 0x5A5A5A, 0x8A8A8A, 0xB8B8B8, 0xE8E8E8, 0x7A1F1F, 0xB33A3A, 0xE05A5A,
    0xFF7A7A, 0xC24E00, 0xE67E22, 0x9C7A00, 0xD4B106, 0x7A9A1E, 0x4CAF50, 0x1F7A5A, 0x18A999,
    0x0077B6, 0x2F80ED, 0x5B4BC4, 0x8E44AD, 0xB03A83, 0xD81B60,
];

impl Workspace {
    fn selection_palette(
        &self,
        part: SelectionPart,
        selected: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let mut list = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .pb(px(12.));
        for (i, color) in SELECTION_PALETTE.into_iter().enumerate() {
            let active = selected == Some(color);
            list = list.child(
                div()
                    .id(("selection-swatch", i))
                    .size(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(R_SM))
                    .border_1()
                    .border_color(if active { rgb(p.accent) } else { rgba(0) })
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(
                        div()
                            .size(px(22.))
                            .rounded(px(R_SM))
                            .border_1()
                            .border_color(rgba(p.edge))
                            .bg(rgb(color)),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.style_choice(Choice::SelectionSet(part, Some(color)), cx);
                    })),
            );
        }
        list
    }

    fn selection_color_button(
        &self,
        part: SelectionPart,
        title: &'static str,
        swatch: u32,
        value: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.theme.palette();
        let active = self.appearance.color_editor == Some(part);
        let id: usize = if part == SelectionPart::Background {
            2010
        } else {
            2011
        };
        div()
            .id(("selection-color", id))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(8.))
            .rounded(px(R_SM))
            .cursor_pointer()
            .when(self.config_file.manages(Choice::SelectionEdit(part)), |d| {
                d.cursor_not_allowed()
            })
            .text_size(px(12.))
            .text_color(rgb(p.primary))
            .when(active, |d| d.bg(rgba(p.soft)))
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(
                div()
                    .size(px(14.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .bg(rgb(swatch)),
            )
            .child(format!(
                "{title} {}",
                value.map_or_else(|| "跟随主题".into(), |c| format!("#{c:06X}"))
            ))
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.style_choice(Choice::SelectionEdit(part), cx);
            }))
    }

    pub(super) fn selection_controls(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 40. } else { 44. };
        let selection = self.prefs.selection;
        let (fg, bg) = p.selection_colors(selection);
        let preview = row(if compact { 46. } else { 54. }).child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .rounded(px(R_SM))
                .bg(rgb(p.canvas))
                .px_2()
                .py_1()
                .child(
                    div()
                        .bg(rgb(bg))
                        .text_color(rgb(fg))
                        .rounded(px(2.))
                        .px_1()
                        .child("选中的终端文本与代码  123 ABC"),
                ),
        );
        let colors = row(h)
            .flex_wrap()
            .justify_end()
            .child(self.selection_color_button(
                SelectionPart::Background,
                "背景",
                bg,
                selection.bg,
                cx,
            ))
            .child(self.selection_color_button(
                SelectionPart::Foreground,
                "文字",
                fg,
                selection.fg,
                cx,
            ));
        let mut card = group(p)
            .child(heading("选区颜色"))
            .child(preview)
            .child(colors);
        if let Some(part) = self.appearance.color_editor
            && let Some(prompt) = self.prompt.as_ref()
        {
            let controls = row(h)
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .child(self.nested_settings_input(prompt, "#RRGGBB 或点色盘", cx)),
                )
                .child(self.chip(2012, "应用", false, Choice::SelectionCommit(part), cx))
                .child(self.chip(
                    2013,
                    "跟随主题",
                    false,
                    Choice::SelectionSet(part, None),
                    cx,
                ))
                .child(self.chip(2014, "取消", false, Choice::SelectionCancel, cx));
            let selected = match part {
                SelectionPart::Background => selection.bg,
                SelectionPart::Foreground => selection.fg,
            };
            card = card
                .child(controls)
                .child(self.selection_palette(part, selected, cx));
        }
        card
    }
}
