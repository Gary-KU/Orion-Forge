use super::*;

impl Workspace {
    pub(super) fn index_tools_card(&self, ctx: &PanelCtx<'_>, cx: &Context<Self>) -> Div {
        let p = ctx.p;
        let indexing = is_indexing_active(ctx.state);
        // Daily tools first (clangd -> Ctags -> JDT LS).
        let mut s3 = group(p).child(section_title(p, "语言工具", "常用操作优先"));
        for tool in [Tool::Clangd, Tool::Ctags, Tool::Jdtls] {
            s3 = s3.child(self.index_tool_card(ctx, tool, indexing, cx));
        }
        s3
    }

    fn index_tool_card(
        &self,
        ctx: &PanelCtx<'_>,
        tool: Tool,
        indexing: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = ctx.p;
        let root = ctx.root;
        let state = ctx.state;
        let catalog = ctx.catalog;
        let idle = ctx.idle;

        let title = match tool {
            Tool::Clangd => "C/C++ · clangd",
            Tool::Jdtls => "Java · JDT LS + JDK",
            Tool::Ctags => "符号索引 · Universal Ctags",
            Tool::Java => unreachable!(),
        };
        let id = tool_card_id(tool);
        let status = catalog.map(|c| c.report.get(tool));
        let custom = state.paths.entry(tool);
        let java_status = (tool == Tool::Jdtls)
            .then(|| catalog.map(|c| c.report.get(Tool::Java)))
            .flatten();
        let java_ok = java_status.is_some_and(|s| s.found.is_ok());
        let java_custom = state.paths.entry(Tool::Java);
        let tool_found = status.is_some_and(|s| s.found.is_ok());
        let deployed = is_tool_ready(tool, tool_found, java_ok);
        let (state_text, state_color, detail, detail_tip) = match status.map(|s| &s.found) {
            Some(Ok(f)) if deployed => (
                "已可用",
                p.ok,
                format!("{}  ·  {}", f.source.label(), short_version(&f.version)),
                Some(format!(
                    "{}  ·  {}  ·  {}",
                    f.source.label(),
                    f.version,
                    f.path
                )),
            ),
            Some(Ok(f)) => (
                "缺少 JDK",
                p.warn,
                format!("{}  ·  {}", f.source.label(), short_version(&f.version)),
                Some(format!(
                    "{}  ·  {}  ·  {}",
                    f.source.label(),
                    f.version,
                    f.path
                )),
            ),
            Some(Err(e)) => ("未安装或未找到", p.warn, e.clone(), Some(e.clone())),
            None if !custom.is_empty() || (tool == Tool::Jdtls && !java_custom.is_empty()) => {
                let detail = if !custom.is_empty() {
                    format!("自定义路径：{custom}")
                } else {
                    format!("JDK 自定义路径：{java_custom}")
                };
                ("等待重新检查", p.secondary, detail.clone(), Some(detail))
            }
            None => (
                "未检查",
                p.secondary,
                "点击「检查环境」后显示版本与来源".into(),
                None,
            ),
        };

        let mut card = div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(rgba(p.hairline))
            .child(
                row(30.)
                    .child(div().size(px(6.)).rounded_full().bg(rgb(state_color)))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.primary))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(state_color))
                            .child(state_text),
                    )
                    .when(tool == Tool::Ctags && indexing, |d| {
                        d.child(indexing_badge(p))
                    }),
            );

        // Keep the semantic-clarity text on separate compact rows.
        let mut detail_el = div()
            .id(("tool-detail", id))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(12.))
            .text_color(rgb(p.secondary))
            .child(detail);
        if let Some(tip) = detail_tip {
            detail_el = detail_el.tooltip(move |_, cx| {
                cx.new(|_| FindHint {
                    text: tip.clone(),
                    palette: p,
                })
                .into()
            });
        }
        let mut actions = row(36.).child(detail_el);
        if idle && root.is_some() {
            actions = actions.child(self.chip(
                id,
                if custom.is_empty() {
                    "指定路径…"
                } else {
                    "更换路径…"
                },
                !custom.is_empty(),
                Choice::Index(Op::Path(tool)),
                cx,
            ));
        }

        if tool == Tool::Jdtls {
            let java_missing = java_status.is_some_and(|s| s.found.is_err());
            let (java_text, java_tip) = match java_status.map(|s| &s.found) {
                Some(Ok(f)) => (
                    format!(
                        "JDK：{}  ·  {}  ·  {}",
                        f.source.label(),
                        short_version(&f.version),
                        f.path
                    ),
                    Some(format!(
                        "JDK：{}  ·  {}  ·  {}",
                        f.source.label(),
                        f.version,
                        f.path
                    )),
                ),
                Some(Err(e)) => (format!("JDK：{e}"), Some(format!("JDK：{e}"))),
                None if !java_custom.is_empty() => (
                    format!("JDK：自定义路径 {java_custom}"),
                    Some(format!("JDK：自定义路径 {java_custom}")),
                ),
                None => ("JDK：随 JDT LS 一起部署".into(), None),
            };
            let mut java_el = div()
                .id("tool-detail-java")
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(if java_missing { p.warn } else { p.secondary }))
                .child(java_text);
            if let Some(tip) = java_tip {
                java_el = java_el.tooltip(move |_, cx| {
                    cx.new(|_| FindHint {
                        text: tip.clone(),
                        palette: p,
                    })
                    .into()
                });
            }
            card = card.child(row(32.).child(java_el).when(idle && root.is_some(), |d| {
                d.child(self.chip(
                    6390,
                    "JDK 路径…",
                    !java_custom.is_empty(),
                    Choice::Index(Op::Path(Tool::Java)),
                    cx,
                ))
            }));
        }

        if idle
            && root.is_some()
            && !deployed
            && let Some(c) = catalog
        {
            match c.bundle(tool) {
                Some(b) if !c.report.get(tool).managed.contains(&b.version) => {
                    actions = actions.child(self.chip(
                        id + 1,
                        &format!("部署 {:.1} MiB", b.bytes() as f64 / 1048576.),
                        true,
                        Choice::Index(Op::Deploy(tool)),
                        cx,
                    ));
                }
                None if tool == Tool::Clangd
                    && !c.report.hints.for_tool(Tool::Clangd).is_empty() =>
                {
                    actions = actions.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.accent))
                            .child("免部署 · 工程自带"),
                    );
                }
                None => {
                    actions = actions.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.warn))
                            .child("无匹配离线包"),
                    );
                }
                _ => {}
            }
            if tool == Tool::Clangd {
                actions = actions.child(self.chip(
                    id + 30,
                    "导入 zip…",
                    false,
                    Choice::Index(Op::ImportClangdZip),
                    cx,
                ));
            }
            if tool == Tool::Jdtls {
                actions = actions.child(self.chip(
                    id + 31,
                    "导入包…",
                    false,
                    Choice::Index(Op::ImportJdtlsKit),
                    cx,
                ));
            }
        }
        card = card.child(actions);

        if tool == Tool::Clangd
            && !deployed
            && let Some(c) = catalog
            && root.is_some()
            && c.report.hints.for_tool(Tool::Clangd).is_empty()
        {
            let deploy_hint = match c.bundle(Tool::Clangd) {
                Some(b) => format!(
                    "未检测到工程 prebuilts/clang；可点「部署 {:.1} MiB」安装离线包，或用「指定路径…」接入远端 clangd。",
                    b.bytes() as f64 / 1048576.
                ),
                None => {
                    "未检测到工程 prebuilts/clang；点「导入 zip…」选择官方 clangd-linux-*.zip，或用「指定路径…」复用已有 clangd。"
                        .to_owned()
                }
            };
            card = card.child(
                div()
                    .px(px(30.))
                    .pb_2()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(rgb(p.secondary))
                    .child(deploy_hint),
            );
        }

        if tool == Tool::Ctags {
            card = self.append_ctags_section(card, ctx, deployed, cx);
        }

        let show_compdb_helper =
            tool == Tool::Clangd && !catalog.is_some_and(|c| c.report.hints.compile_commands);
        let guidance = match (catalog, root) {
            (Some(c), Some(_)) => match tool {
                Tool::Clangd if c.report.hints.compile_commands => {
                    "已发现 compile_commands.json，按 F12 跳转".to_owned()
                }
                Tool::Clangd => "未找到 compile_commands.json（已启用免编译库推断）".to_owned(),
                Tool::Jdtls => match c.report.hints.java_project {
                    Some(true) if deployed => "已发现 Java 项目配置，首次 F12 自动启动".into(),
                    Some(true) => "已发现 Java 项目配置，需同时就绪 JDT LS 与 JDK 后启用 F12".into(),
                    Some(false) => "缺 pom.xml / build.gradle（纯 Android.bp 请用 Ctags）".into(),
                    None => "旧代理未报告 Java 项目状态".into(),
                },
                Tool::Ctags => "用于 Ctrl+Shift+O 大纲 / Ctrl+T 搜符号".into(),
                Tool::Java => String::new(),
            },
            _ => String::new(),
        };
        if !guidance.is_empty() || show_compdb_helper {
            card = card.child(
                div()
                    .px(px(30.))
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(!guidance.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(forge_ui::TEXT_CAPTION))
                                .line_height(px(17.))
                                .text_color(rgb(p.secondary))
                                .child(guidance),
                        )
                    })
                    .when(show_compdb_helper, |d| {
                        d.child(self.compdb_helper_row(ctx, cx))
                    }),
            );
        }

        self.append_tool_hints_and_managed(card, ctx, tool, deployed, cx)
    }
}
