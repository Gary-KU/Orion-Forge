//! Prompt footer action controls (cancel, line-by-line paste, and guarded submit).
use super::*;

impl Workspace {
    pub(super) fn prompt_actions(
        &self,
        p: &Prompt,
        submit: &'static str,
        unsafe_paste: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let mount_consent = p.mount_consent();
        let tool_confirmation = p.tool_confirmation();
        let approval = p.approval();
        let reload = matches!(p.mode, Mode::ReloadLocal(_));
        let paste = matches!(p.mode, Mode::Paste(_));
        let destructive = matches!(p.mode, Mode::Discard(_) | Mode::DeleteProfile);
        let raw_paste = p.raw_paste();
        let shortcut = if tool_confirmation {
            "点击"
        } else if mount_consent {
            "Ctrl+Shift+Enter"
        } else if raw_paste
            || destructive
            || matches!(
                p.mode,
                Mode::DropUpload(_) | Mode::ConfirmFtProject(_) | Mode::ReloadLocal(_)
            )
        {
            "Ctrl+Enter"
        } else {
            "Enter"
        };
        let mut actions = div().flex().flex_none().flex_wrap().justify_end().gap_2();
        let line_count = if paste {
            board::split_commands(&p.value).len()
        } else {
            0
        };
        actions = actions.child(
            div()
                .id("escape")
                .flex_none()
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(12.))
                .gap(px(9.))
                .cursor_pointer()
                .rounded(px(R_SM))
                .text_color(rgb(skin.secondary))
                .hover(move |s| s.bg(rgb(skin.hover)).text_color(rgb(skin.primary)))
                .active(move |s| s.bg(rgb(skin.active)))
                .child("取消")
                .child(
                    div()
                        .font_family(fonts::mono())
                        .text_size(px(forge_ui::TEXT_CAPTION))
                        .child("Esc"),
                )
                .on_click(cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus);
                    s.prompt_key("escape", cx);
                })),
        );
        if paste && line_count >= 2 {
            actions = actions.child(
                div()
                    .id("paste-by-line")
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(12.))
                    .gap(px(9.))
                    .rounded(px(R_SM))
                    .border_1()
                    .border_color(rgba(skin.edge))
                    .when(unsafe_paste, |d| {
                        d.opacity(0.42).text_color(rgb(skin.muted))
                    })
                    .when(!unsafe_paste, |d| {
                        d.cursor_pointer()
                            .text_color(rgb(skin.primary))
                            .hover(move |s| s.bg(rgb(skin.hover)))
                            .active(move |s| s.bg(rgb(skin.active)))
                            .on_click(cx.listener(|s, click: &gpui::ClickEvent, w, cx| {
                                if click.click_count() != 1 {
                                    return;
                                }
                                w.focus(&s.focus);
                                if s.prompt.as_ref().is_some_and(|prompt| {
                                    prompt
                                        .value
                                        .chars()
                                        .any(forge_terminal::forbidden_paste_char)
                                }) {
                                    return;
                                }
                                if let Some(prompt) = s.prompt.take()
                                    && let Mode::Paste(p) = prompt.mode
                                {
                                    s.confirm_paste_lines(p, &prompt.value, cx);
                                }
                                cx.notify();
                            }))
                    })
                    .child(format!("逐行发送 ({line_count})"))
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(11.))
                            .opacity(0.8)
                            .child("Shift+Enter"),
                    ),
            );
        }
        {
            let (key, title, shortcut, primary) = (
                "enter",
                if paste && line_count >= 2 {
                    "全部发送"
                } else {
                    submit
                },
                shortcut,
                true,
            );
            let on_danger = if skin.is_light() {
                forge_ui::CLOSE_ICON_ON_DANGER
            } else {
                skin.canvas
            };
            let approval = approval.clone();
            actions = actions.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(12.))
                    .gap(px(9.))
                    .rounded(px(R_SM))
                    .when(primary && destructive, |d| {
                        forge_ui::danger_button_style(d, skin.error, on_danger)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(primary && !destructive, |d| {
                        d.bg(rgb(skin.primary)).text_color(rgb(skin.canvas))
                    })
                    .when(!primary, |d| d.text_color(rgb(skin.secondary)))
                    .when(unsafe_paste, |d| d.opacity(0.42))
                    .id(key)
                    .when(!unsafe_paste, |d| {
                        d.cursor_pointer()
                            .when(primary, |d| {
                                d.hover(|s| s.opacity(0.9)).active(|s| s.opacity(0.78))
                            })
                            .when(!primary, |d| {
                                d.hover(move |s| {
                                    s.bg(rgb(skin.hover)).text_color(rgb(skin.primary))
                                })
                                .active(move |s| s.bg(rgb(skin.active)))
                            })
                            .on_click(cx.listener(move |s, click: &gpui::ClickEvent, w, cx| {
                                // A stale callback or the second half of a double-click
                                // on the path check must not accept the new write grant.
                                if primary
                                    && (mount_consent
                                        != s.prompt.as_ref().is_some_and(Prompt::mount_consent)
                                        || tool_confirmation
                                            != s.prompt
                                                .as_ref()
                                                .is_some_and(Prompt::tool_confirmation)
                                        || approval != s.prompt.as_ref().and_then(Prompt::approval)
                                        || reload
                                            != matches!(
                                                s.prompt.as_ref().map(|p| &p.mode),
                                                Some(Mode::ReloadLocal(_))
                                            )
                                        || paste
                                            != matches!(
                                                s.prompt.as_ref().map(|p| &p.mode),
                                                Some(Mode::Paste(_))
                                            )
                                        || (paste
                                            && s.prompt.as_ref().is_some_and(|prompt| {
                                                prompt
                                                    .value
                                                    .chars()
                                                    .any(forge_terminal::forbidden_paste_char)
                                            }))
                                        || destructive
                                            != matches!(
                                                s.prompt.as_ref().map(|p| &p.mode),
                                                Some(Mode::Discard(_) | Mode::DeleteProfile)
                                            )
                                        || raw_paste
                                            != s.prompt.as_ref().is_some_and(Prompt::raw_paste)
                                        || ((mount_consent
                                            || tool_confirmation
                                            || reload
                                            || paste
                                            || destructive)
                                            && click.click_count() != 1))
                                {
                                    return;
                                }
                                w.focus(&s.focus);
                                s.prompt_key(key, cx);
                            }))
                    })
                    .child(title)
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .text_size(px(11.))
                            .opacity(0.8)
                            .child(shortcut),
                    ),
            );
        }
        actions
    }
}
