use super::*;

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compact_remote_action(
        &self,
        id: &'static str,
        glyph: &'static str,
        glyph_color: u32,
        label: &'static str,
        shortcut: &'static str,
        action: Action,
        show_hint: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let command = crate::bindings::CommandId::from_action(&action);
        let hint = self.keys.hint(shortcut);
        let tip = if hint == "未设置" {
            label.to_owned()
        } else {
            format!("{label} ({hint})")
        };
        let visible_hint = show_hint
            .then(|| {
                self.keys
                    .visible_hint(shortcut, self.key_context())
                    .unwrap_or_default()
                    .replace("Shift+", "⇧ ")
                    .replace('+', " ")
            })
            .filter(|text| !text.is_empty());
        div()
            .id(id)
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h(px(28.))
            .px(px(8.))
            .gap(px(5.))
            .items_center()
            .when(visible_hint.is_none(), |d| d.justify_center())
            .rounded(px(R_SM))
            .bg(rgba((p.elevated << 8) | 0xb0))
            .border_1()
            .border_color(rgba(p.hairline))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.primary))
            .hover(move |d| d.bg(rgb(p.hover)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, crate::icons::IconSize::Small, glyph_color))
            .child(
                div()
                    .min_w_0()
                    .when(visible_hint.is_some(), |d| d.flex_1())
                    .truncate()
                    .child(label),
            )
            .when_some(visible_hint, |d, text| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(p.secondary))
                        .child(text),
                )
            })
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    text: tip.clone(),
                    palette: p,
                })
                .into()
            })
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    if let Some(id) = command {
                        s.execute_command(id, cx);
                    } else {
                        s.act(action.clone(), cx);
                    }
                })
            })
    }

    pub(super) fn explorer_empty_folder(
        &self,
        mut panel: Div,
        peer: Option<usize>,
        in_shell: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        if peer.is_some() {
            panel = panel.child(
                self.button(
                    94,
                    if in_shell {
                        "返回代码"
                    } else {
                        "切到终端"
                    }
                    .into(),
                    "Ctrl+Shift+J",
                    Action::SwitchPeer,
                    cx,
                ),
            );
        }
        panel
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .mt_1()
                    .pt_1()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .child(self.button(
                        93,
                        "打开远程项目".into(),
                        "Ctrl+Shift+E",
                        Action::OpenRemote,
                        cx,
                    ))
                    .child(self.button(
                        98,
                        "远端开发工具".into(),
                        "Ctrl+Shift+I",
                        Action::DevTools,
                        cx,
                    )),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .mx_4()
                    .mt_3()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(rgb(p.secondary))
                    .child(format!(
                        "打开一个远程目录后，点击文件即可编辑。使用 {} 在代码和当前终端之间切换。",
                        self.keys.hint("Ctrl+Shift+J")
                    )),
            )
    }

    pub(super) fn explorer_footer(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let intel = self
            .tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .is_some_and(|f| forge_remote_agent::intel::supported(&f.path));
        div()
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .pt_1()
            .pb_2()
            .when(intel, |d| {
                d.child(self.button(
                    101,
                    "远程定义".into(),
                    "Ctrl+F12",
                    Action::RemoteIntel(true),
                    cx,
                ))
                .child(self.button(
                    102,
                    "远程补全".into(),
                    "Ctrl+Alt+Space",
                    Action::RemoteIntel(false),
                    cx,
                ))
            })
            .border_t_1()
            .border_color(rgba(p.hairline))
            .child(self.button(
                96,
                "远程搜索".into(),
                "Ctrl+Shift+F",
                Action::RemoteSearch,
                cx,
            ))
            .child(self.button(97, "文件传输".into(), "", Action::RemoteParent, cx))
            .child(self.button(
                98,
                "远端开发工具".into(),
                "Ctrl+Shift+I",
                Action::DevTools,
                cx,
            ))
    }
}
