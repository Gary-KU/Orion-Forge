use super::preferences::{heading, row};
use super::*;
use crate::appearance::SelectionPart;
use crate::theme::Palette;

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
        for (i, color) in Palette::SELECTION_PALETTE.into_iter().enumerate() {
            let active = selected == Some(color);
            let managed = self
                .config_file
                .manages(Choice::SelectionSet(part, Some(color)));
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
                    .when(managed, |d| d.cursor_not_allowed().opacity(0.62))
                    .when(!managed, |d| {
                        d.cursor_pointer().hover(move |d| d.bg(rgb(p.hover)))
                    })
                    .child(
                        div()
                            .size(px(22.))
                            .rounded(px(R_SM))
                            .border_1()
                            .border_color(rgba(p.edge))
                            .bg(rgb(color)),
                    )
                    .setting_click(self, cx, move |s, cx| {
                        s.style_choice(Choice::SelectionSet(part, Some(color)), cx);
                    }),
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
        let managed = self.config_file.manages(Choice::SelectionEdit(part));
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
            .when(managed, |d| d.cursor_not_allowed().opacity(0.62))
            .when(!managed, |d| {
                d.cursor_pointer().hover(move |d| d.bg(rgb(p.hover)))
            })
            .text_size(px(12.))
            .text_color(rgb(p.primary))
            .when(active, |d| d.bg(rgba(p.soft)))
            .child(
                div()
                    .size(px(14.))
                    .rounded(px(forge_ui::R_XS))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .bg(rgb(swatch)),
            )
            .child(format!(
                "{title} {}",
                value.map_or_else(|| "跟随主题".into(), |c| format!("#{c:06X}"))
            ))
            .when(managed, |d| d.child(managed_badge(p)))
            .setting_click(self, cx, move |s, cx| {
                s.style_choice(Choice::SelectionEdit(part), cx);
            })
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
                        .rounded(px(forge_ui::R_XS))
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
