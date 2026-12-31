//! Modal picker dialog container: header, trust paths, file tools, transfer empty state, and footer.
use super::*;

impl Workspace {
    pub(in crate::view) fn picker_view(
        &self,
        p: &picker::Picker,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let total = p.len();
        let base = p.selected / 6 * 6;
        let trust = matches!(
            &p.items,
            picker::Choices::Trust(_) | picker::Choices::Launch(_)
        );
        let mut menu = div()
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(relative(1.))
            .bg(rgb(skin.elevated))
            .p_2()
            .shadow_md()
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(skin.edge));
        let mut body = div()
            .id("picker-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let details = match &p.items {
            picker::Choices::Trust(prompt) => {
                Some((["服务", "目录"].as_slice(), prompt.paths().to_vec()))
            }
            picker::Choices::Launch(request) => Some((
                ["调试器", "程序", "断点"].as_slice(),
                request.paths().to_vec(),
            )),
            _ => None,
        };
        if let Some((labels, paths)) = details {
            menu = menu.child(
                div()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .whitespace_normal()
                    .line_height(px(18.))
                    .text_color(rgb(skin.warn))
                    .child(p.title()),
            );
            for (i, path) in paths.into_iter().enumerate() {
                body = body.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_start()
                        .gap_2()
                        .rounded(px(R_SM))
                        .bg(rgb(skin.canvas))
                        .px_2()
                        .py_1()
                        .mb_1()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(skin.secondary))
                                .child(labels[i]),
                        )
                        .child(
                            div()
                                .id(("trust-path", i))
                                .flex_1()
                                .min_w_0()
                                .max_h(px(if compact { 34. } else { 51. }))
                                .overflow_y_scroll()
                                .child(div().w_full().whitespace_normal().child(path)),
                        ),
                );
            }
        } else {
            menu = menu.child(
                div()
                    .flex()
                    .flex_none()
                    .px_2()
                    .items_center()
                    .h(px(32.))
                    .gap_2()
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(rgb(skin.primary))
                            .child(p.title()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(skin.secondary))
                            .child(format!(
                                "{} / {}    Esc",
                                if total == 0 {
                                    0
                                } else {
                                    p.selected.min(total - 1) + 1
                                },
                                total
                            )),
                    ),
            );
        }
        let files = matches!(&p.items, picker::Choices::Files { .. });
        if files {
            let mut tools = div()
                .flex()
                .flex_none()
                .flex_wrap()
                .px_2()
                .items_center()
                .gap_2()
                .min_h(px(28.));
            for (id, key, title) in [
                (0, "u", "上传 U"),
                (1, "r", "刷新 R"),
                (2, "n", "新建 N"),
                (3, "s", self.jobs.file_worker.sort_label()),
                (5, "f", "远程搜索 F"),
                (4, "d", "断开 D"),
            ] {
                tools = tools.child(
                    div()
                        .id(("file-tool", id as usize))
                        .cursor_pointer()
                        .text_color(rgb(skin.secondary))
                        .hover(|s| s.text_color(rgb(skin.primary)))
                        .child(title)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.picker_key(key, cx);
                        })),
                );
            }
            menu = menu.child(tools);
        }
        let is_transfers = matches!(&p.items, picker::Choices::Transfers(_));
        let transfers_waiting = match &p.items {
            picker::Choices::Transfers(rows) => {
                rows.get(p.selected).is_some_and(|r| r.state == "等待中")
            }
            _ => false,
        };
        if is_transfers && total == 0 {
            body = body.child(
                div()
                    .id("transfers-empty")
                    .flex_none()
                    .py_6()
                    .px_4()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(crate::icons::icon(
                        "transfer",
                        crate::icons::IconSize::Feature,
                        skin.secondary,
                    ))
                    .child(
                        div()
                            .text_size(px(forge_ui::TEXT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(skin.primary))
                            .child("当前没有进行中或历史传输任务"),
                    )
                    .child(
                        div()
                            .text_size(px(forge_ui::TEXT_META))
                            .text_color(rgb(skin.secondary))
                            .child("拖入文件到远程面板即可上传"),
                    ),
            );
        }
        for i in base..(base + 6).min(total) {
            body = body.child(self.picker_row(p, i, cx));
        }
        menu.child(body).child(
            div()
                .flex_none()
                .pt_1()
                .px_2()
                .text_color(rgb(skin.secondary))
                .text_size(px(forge_ui::TEXT_CAPTION))
                .child(if trust {
                    "滚轮查看路径 · Enter 确认"
                } else if files {
                    "↵ 进入或下载 · E 编辑 · L 日志"
                } else if is_transfers {
                    if total == 0 {
                        "Esc 关闭"
                    } else if transfers_waiting {
                        "↑ ↓ 选择 · Delete 取消等待项 · Esc 关闭"
                    } else {
                        "↑ ↓ 选择 · Esc 关闭"
                    }
                } else {
                    "↑ ↓ 选择 · Enter 确认"
                }),
        )
    }
}
