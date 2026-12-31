use super::preferences::{description, heading, row};
use super::*;
use crate::icons::IconSize;

const MCP_CONFIG_JSON: &str =
    r#"{ "mcpServers": { "forgeterm": { "command": "forgeterm-ctl.exe", "args": ["mcp"] } } }"#;

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    fn diag_toggle(
        &self,
        id: &'static str,
        h: f32,
        title: &'static str,
        hint: &'static str,
        enabled: bool,
        p: Palette,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        row(h)
            .id(id)
            .gap(px(forge_ui::SPACE_3))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .py(px(3.))
                    .line_height(px(18.))
                    .child(title)
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child(hint),
                    ),
            )
            .child(
                div()
                    .w(px(32.))
                    .flex_none()
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .px(px(3.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(if enabled {
                        (p.accent << 8) | 0xff
                    } else {
                        p.edge
                    }))
                    .bg(rgb(if enabled { p.accent } else { p.active }))
                    .when(enabled, |d| d.justify_end())
                    .child(div().size(px(12.)).rounded_full().bg(rgb(if enabled {
                        p.canvas
                    } else {
                        p.secondary
                    }))),
            )
            .setting_click(self, cx, on_click)
    }

    #[allow(clippy::too_many_arguments)]
    fn diag_action_button(
        &self,
        id: &'static str,
        glyph: &'static str,
        title: &'static str,
        disabled: bool,
        p: Palette,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(30.))
            .flex_none()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(R_SM))
            .bg(rgb(p.elevated))
            .text_size(px(12.))
            .text_color(rgb(if disabled { p.muted } else { p.primary }))
            .when(disabled, |d| d.cursor_not_allowed().opacity(0.55))
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .active(|d| d.opacity(0.76))
            })
            .child(icon(
                glyph,
                IconSize::Small,
                if disabled { p.muted } else { p.secondary },
            ))
            .child(title)
            .setting_click(self, cx, on_click)
    }

    pub(super) fn diagnostics_preferences(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let h = if compact { 40. } else { 44. };
        let endpoint = self.diag.endpoint.as_deref();
        let endpoint_text = endpoint.unwrap_or("未启动").to_owned();
        let has_endpoint = endpoint.is_some();
        let last_error = self.diag.last_error.clone();
        let status_color = if last_error.is_some() {
            p.error
        } else if has_endpoint {
            p.ok
        } else {
            p.muted
        };

        let status_box = div()
            .flex_1()
            .min_w(px(180.))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(R_MD))
            .bg(rgb(p.canvas))
            .child(
                div()
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(status_color)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .when(has_endpoint, |d| d.font_family(fonts::mono()))
                    .text_color(rgb(if has_endpoint { p.primary } else { p.secondary }))
                    .child(endpoint_text),
            );

        group(p)
            .child(heading("开发者诊断与 MCP"))
            .child(self.diag_toggle(
                "diag-toggle-enabled",
                h,
                "启用本机诊断通道",
                "仅本机命名管道/Unix Socket，不开网络端口；也可用 --diag 参数临时启动",
                self.diag.enabled,
                p,
                cx,
                |s, cx| {
                    s.set_diag_enabled(!s.diag.enabled, cx);
                },
            ))
            .child(self.diag_toggle(
                "diag-toggle-control",
                h,
                "允许模拟点击与按键",
                "关闭时为纯只读排查；开启后允许本机 MCP/CLI 操作标签、按键、点击与开关",
                self.diag.allow_control,
                p,
                cx,
                |s, cx| {
                    s.set_diag_control(!s.diag.allow_control, cx);
                },
            ))
            .child(
                row(h)
                    .flex_wrap()
                    .gap(px(8.))
                    .child(status_box)
                    .child(self.diag_action_button(
                        "diag-copy-endpoint",
                        "copy",
                        "复制管道路径",
                        !has_endpoint,
                        p,
                        cx,
                        |s, cx| {
                            if let Some(path) = s.diag.endpoint.clone() {
                                cx.write_to_clipboard(ClipboardItem::new_string(path));
                                s.appearance.notice = "已复制诊断管道路径".into();
                                cx.notify();
                            }
                        },
                    ))
                    .child(self.diag_action_button(
                        "diag-copy-mcp",
                        "code",
                        "复制 MCP 配置",
                        false,
                        p,
                        cx,
                        |s, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                MCP_CONFIG_JSON.into(),
                            ));
                            s.appearance.notice = "已复制 MCP 配置 JSON".into();
                            cx.notify();
                        },
                    )),
            )
            .when_some(last_error, |d, err| {
                d.child(
                    div()
                        .px(px(12.))
                        .pb(px(6.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(p.error))
                        .child(err),
                )
            })
            .child(
                row(36.)
                    .gap(px(6.))
                    .items_start()
                    .child(div().flex_none().pt(px(2.)).child(icon(
                        "info",
                        IconSize::Small,
                        p.secondary,
                    )))
                    .child(description(
                        p,
                        "诊断快照默认脱敏，不包含密码、私钥、剪贴板或完整文档内容。",
                    )),
            )
    }
}
