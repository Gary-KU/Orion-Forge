use super::*;

impl Workspace {
    pub(super) fn append_tool_hints_and_managed(
        &self,
        mut card: Div,
        ctx: &PanelCtx<'_>,
        tool: Tool,
        deployed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = ctx.p;
        let root = ctx.root;
        let catalog = ctx.catalog;
        let idle = ctx.idle;
        let id = tool_card_id(tool);

        if let Some(c) = catalog
            && root.is_some()
        {
            let hints = c.report.hints.for_tool(tool);
            if tool == Tool::Clangd && !hints.is_empty() {
                let mut panel = div()
                    .mx(px(30.))
                    .mb_2()
                    .px_2()
                    .py(px(6.))
                    .rounded(px(R_MD))
                    .bg(rgb(p.elevated))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(p.accent)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.primary))
                                    .child("工程自带 clangd（与编译工具链同版本，免部署）"),
                            )
                            .when(hints.len() > 1, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(rgb(p.muted))
                                        .child(format!("共 {} 个候选", hints.len())),
                                )
                            }),
                    );
                for (n, path) in hints.iter().enumerate() {
                    let tip = path.clone();
                    let mut line = div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_h(px(30.))
                        .child(
                            div()
                                .id(("tool-hint-path", id + 50 + n))
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_family(fonts::mono())
                                .text_size(px(11.5))
                                .text_color(rgb(p.secondary))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| FindHint {
                                        text: tip.clone(),
                                        palette: p,
                                    })
                                    .into()
                                })
                                .child(path.clone()),
                        );
                    if idle {
                        if n == 0 && !deployed {
                            line = line.child(
                                div()
                                    .id(("setting", id + 50 + n))
                                    .h(px(28.))
                                    .px(px(10.))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(R_SM))
                                    .bg(rgba(p.soft))
                                    .border_1()
                                    .border_color(rgba((p.accent << 8) | 0x55))
                                    .text_color(rgb(p.accent))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .active(|d| d.opacity(0.78))
                                    .child("一键复用…")
                                    .setting_click(self, cx, move |s, cx| {
                                        s.style_choice(Choice::Index(Op::Suggest(tool, n)), cx);
                                    }),
                            );
                        } else {
                            line = line.child(self.chip(
                                id + 50 + n,
                                if n == 0 {
                                    "切换复用…"
                                } else {
                                    "复用此版本…"
                                },
                                false,
                                Choice::Index(Op::Suggest(tool, n)),
                                cx,
                            ));
                        }
                    }
                    panel = panel.child(line);
                }
                card = card.child(panel);
            } else if idle {
                for (n, path) in hints.iter().enumerate() {
                    card = card.child(
                        row(32.)
                            .child(note(p, format!("AOSP 候选：{path}")))
                            .child(self.chip(
                                id + 50 + n,
                                "填入路径",
                                false,
                                Choice::Index(Op::Suggest(tool, n)),
                                cx,
                            )),
                    );
                }
            }
        }

        if let Some(status) = catalog.map(|c| c.report.get(tool)) {
            for (n, version) in status.managed.iter().enumerate() {
                let mut managed =
                    row(34.).child(note(p, format!("已托管 {}   {version}", tool.name())));
                if idle {
                    managed = managed.child(self.chip(
                        id + 2 + n,
                        "卸载…",
                        false,
                        Choice::Index(Op::Remove(tool, n)),
                        cx,
                    ));
                }
                card = card.child(managed);
            }
        }

        card
    }
}
