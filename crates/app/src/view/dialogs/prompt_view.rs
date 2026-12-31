//! Single-field and confirmation prompt dialog assembly.
use super::prompt_meta::{PromptMeta, paste_preview};
use super::*;

impl Workspace {
    pub(in crate::view) fn prompt_view(&self, p: &Prompt, cx: &mut Context<Self>) -> Div {
        if self.inline_entry_prompt(p) {
            return div().absolute().w_0().h_0();
        }
        let skin = self.theme.palette();
        let PromptMeta {
            glyph,
            label,
            hint,
            submit,
            discard_name,
            unsafe_paste,
            note,
            target,
        } = self.prompt_meta(p);
        let destructive = matches!(p.mode, Mode::Discard(_) | Mode::DeleteProfile);
        let input = if p.editable() {
            self.prompt_input(p, hint, cx)
        } else {
            let is_paste = matches!(p.mode, Mode::Paste(_));
            let value = match &p.mode {
                Mode::Paste(_) => paste_preview(&p.value),
                Mode::Discard(_) => match discard_name {
                    Some(name) => format!("将放弃「{name}」中未保存的修改并关闭文件。"),
                    None => "确认后将放弃未保存修改并关闭文件。".to_owned(),
                },
                _ => p.value.clone(),
            };
            div().bg(rgb(skin.canvas)).rounded(px(R_SM)).p_3().child(
                div()
                    .id("prompt-summary")
                    .max_h(px(if p.tool_confirmation() || is_paste {
                        180.
                    } else {
                        88.
                    }))
                    .overflow_y_scroll()
                    .when(is_paste, |d| {
                        d.font_family(fonts::mono())
                            .text_size(px(12.))
                            .line_height(px(18.))
                    })
                    .child(div().w_full().whitespace_normal().child(value)),
            )
        };
        let actions = self.prompt_actions(p, submit, unsafe_paste, cx);
        let hex = matches!(p.mode, Mode::Hex { .. });
        let gap = if hex { 8. } else { 12. };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .text_size(px(15.))
            .line_height(px(21.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(crate::icons::icon(
                glyph,
                crate::icons::IconSize::Control,
                if destructive { skin.error } else { skin.accent },
            ))
            .child(div().flex_1().min_w_0().child(label));
        let replace_mismatch = matches!(&p.mode, Mode::Replace(_))
            && !p.value.is_empty()
            && p.value != "SAVE";
        let body = div()
            .flex()
            .flex_col()
            .gap(px(gap))
            .when_some(note, |d, text| {
                let drop_error =
                    matches!(&p.mode, Mode::DropUpload(offer) if offer.note_is_error());
                d.child(
                    div()
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(if unsafe_paste || drop_error {
                            skin.error
                        } else if matches!(p.mode, Mode::Hex { .. }) {
                            skin.warn
                        } else {
                            skin.secondary
                        }))
                        .line_height(px(18.))
                        .child(text.to_owned()),
                )
            })
            .when_some(target, |d, path| {
                d.child(
                    div()
                        .id("prompt-target")
                        .max_h(px(40.))
                        .overflow_y_scroll()
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(if matches!(p.mode, Mode::DropUpload(_)) {
                            skin.primary
                        } else {
                            skin.secondary
                        }))
                        .line_height(px(18.))
                        .child(div().w_full().whitespace_normal().child(path)),
                )
            })
            .child(input)
            .when_some(self.hex_history(p, cx), |d, choices| d.child(choices))
            .when_some(
                p.field_error().or_else(|| {
                    (matches!(
                        p.mode,
                        Mode::NewRemoteEntry { .. } | Mode::NewLocalEntry { .. }
                    ) && !self.status.is_empty())
                    .then_some(self.status.as_str())
                }),
                |d, error| {
                    d.child(
                        div()
                            .text_color(rgb(skin.error))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(error.to_owned()),
                    )
                },
            )
            .when(replace_mismatch, |d| {
                d.child(
                    div()
                        .text_color(rgb(skin.error))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child("需精确输入大写 SAVE（不含空格），否则确认后将关闭弹窗且不写入远端"),
                )
            })
            .when(matches!(p.mode, Mode::AddSftp), |d| {
                d.child(self.profile_group_choices(p, cx))
            })
            .when(matches!(p.mode, Mode::FilterProfiles), |d| {
                d.child(self.profile_matches())
            });
        // A confirmation's controls stay reachable even when a long target,
        // command preview or validation message takes several lines.
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(relative(1.))
            .gap(px(gap))
            .bg(rgb(skin.elevated))
            .p(px(14.))
            .rounded(px(R_XL))
            .when(!hex, |d| {
                d.shadow_md().border_1().border_color(rgba(skin.edge))
            })
            .child(header)
            .child(
                div()
                    .id("prompt-body")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(actions)
    }
}
