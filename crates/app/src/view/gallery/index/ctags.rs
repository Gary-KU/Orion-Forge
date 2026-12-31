use super::*;

impl Workspace {
    pub(super) fn append_ctags_section(
        &self,
        mut card: Div,
        ctx: &PanelCtx<'_>,
        deployed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = ctx.p;
        let root = ctx.root;
        let state = ctx.state;
        let idle = ctx.idle;
        let module_hint = root
            .and(ctx.desk.folder.as_ref())
            .and_then(|f| f.path.strip_prefix("./"))
            .filter(|p| crate::language::index::valid_module(p))
            .map(str::to_owned)
            .or_else(|| state.last_module());

        let mut idx_row = row(40.).child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child(if !deployed {
                    "完成 Ctags 部署后可按子目录构建模块索引（用于大纲与符号搜索）".to_owned()
                } else {
                    module_hint.as_deref().map_or_else(
                        || "按子目录建立，只扫描所选模块".into(),
                        |m| format!("当前模块：{m} · 仅扫描该子目录"),
                    )
                }),
        );
        if idle && root.is_some() && deployed {
            idx_row = idx_row.child(self.chip(
                6101,
                if module_hint.is_some() {
                    "构建模块索引…"
                } else {
                    "选择模块并构建…"
                },
                false,
                Choice::Index(Op::Build),
                cx,
            ));
        }
        card = card.child(idx_row);

        let saved_modules = state.modules();
        if !saved_modules.is_empty() {
            let mut chips = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .px(px(30.))
                .pb_2();
            let mod_build_ready = idle && root.is_some() && deployed;
            for (idx, m) in saved_modules.iter().enumerate() {
                let name = m.clone();
                let remove_name = m.clone();
                chips = chips.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .max_w(relative(1.))
                        .min_w_0()
                        .pl_2()
                        .pr_1()
                        .py(px(2.))
                        .rounded(px(R_MD))
                        .bg(rgb(p.hover))
                        .border_1()
                        .border_color(rgba(p.hairline))
                        .font_family(fonts::mono())
                        .text_size(px(11.))
                        .text_color(rgb(if mod_build_ready {
                            p.primary
                        } else {
                            p.muted
                        }))
                        .child(
                            div()
                                .id(("ctags-mod-build", idx))
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .h(px(32.))
                                .flex()
                                .items_center()
                                .child(name.clone())
                                .when(mod_build_ready, |d| {
                                    d.cursor_pointer()
                                        .hover(move |d| d.text_color(rgb(p.accent)))
                                        .setting_click(self, cx, move |s, cx| {
                                            if s.jobs.operation.is_some()
                                                || s.jobs.tool_change
                                                || s.is_publishing()
                                                || s.tool_desk_index()
                                                    .and_then(|i| s.tabs[i].desk())
                                                    .is_some_and(|d| d.index.busy.is_some())
                                            {
                                                return;
                                            }
                                            if let Some(i) = s.tool_desk_index()
                                                && let Some(d) = s.tabs[i].desk_mut()
                                            {
                                                d.index.record_module(&name);
                                            }
                                            s.ask_index(Op::Build, cx);
                                            if let Some(prompt) = s.prompt.as_mut() {
                                                prompt.value = name.clone();
                                            }
                                            cx.notify();
                                        })
                                }),
                        )
                        .when(idle, |d| {
                            d.child(
                                div()
                                    .id(("ctags-mod-rm", idx))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(32.))
                                    .flex_none()
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .text_color(rgb(p.muted))
                                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.primary)))
                                    .child(crate::icons::icon(
                                        "close",
                                        crate::icons::IconSize::Small,
                                        p.secondary,
                                    ))
                                    .setting_click(self, cx, move |s, cx| {
                                        if s.jobs.operation.is_some()
                                            || s.jobs.tool_change
                                            || s.is_publishing()
                                            || s.tool_desk_index()
                                                .and_then(|i| s.tabs[i].desk())
                                                .is_some_and(|d| d.index.busy.is_some())
                                        {
                                            return;
                                        }
                                        if let Some(i) = s.tool_desk_index()
                                            && let Some(d) = s.tabs[i].desk_mut()
                                        {
                                            d.index.forget_module(&remove_name);
                                        }
                                        cx.notify();
                                    }),
                            )
                        }),
                );
            }
            card = card.child(chips);
        }

        card.child(
            div()
                .px(px(30.))
                .pb_2()
                .text_size(px(11.))
                .text_color(rgb(p.muted))
                .child("自动跳过 out / build / prebuilts / node_modules"),
        )
    }
}
