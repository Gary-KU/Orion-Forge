use super::*;

impl Workspace {
    // Cached diagnostics only. Never probe SSH or start a language server as
    // a side effect of displaying the context menu.
    pub(crate) fn semantic_unavailable(&self) -> Option<&'static str> {
        let tab = self.tabs.get(self.active)?;
        let file = tab.remote_file()?;
        let Content::Code(editor) = &tab.content else {
            return None;
        };
        if editor.doc.syntax_input().is_none() {
            return Some("文档过大");
        }
        let provider = rpc::preferred(&file.path);
        if !rpc::supports_navigation(&file.path) {
            return Some("需 C/C++ 或 Java");
        }
        let Some(desk) = self.desk() else {
            return Some("需重连 SSH");
        };
        let Some(root) = desk.bound_project().filter(|p| p.contains(&file.path)) else {
            return Some("需绑定项目");
        };
        let report = &desk.index.for_root(Some(root))?.catalog.as_ref()?.report;
        match provider {
            Provider::Clangd if report.get(Tool::Clangd).found.is_err() => Some("缺 clangd"),
            Provider::Jdtls if report.get(Tool::Java).found.is_err() => Some("缺 JDK"),
            Provider::Jdtls if report.get(Tool::Jdtls).found.is_err() => Some("缺 jdtls"),
            Provider::Jdtls if report.hints.java_project == Some(false) => Some("缺 Java 项目配置"),
            _ => None,
        }
    }

    pub(crate) fn local_index_label(&self) -> Option<String> {
        let Content::Code(e) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let Origin::Local(path) = &e.origin else {
            return None;
        };
        let root = self.navigation.root.as_ref()?;
        if !path.starts_with(root) {
            return None;
        }
        if css_path(path) {
            return Some("CSS · 本地".into());
        }
        let language = workspace::language(path)?;
        let provider = match language {
            "c" | "cpp" => "clangd",
            "rust" => "rust-analyzer",
            _ => "TypeScript",
        };
        let granted = self
            .navigation
            .access
            .as_ref()
            .is_some_and(|a| &a.root == root && a.language == language);
        Some(format!(
            "{provider} · {}",
            if granted { "已授权" } else { "本地" }
        ))
    }

    pub(crate) fn index_label(&self) -> Option<String> {
        let Some(desk) = self.desk() else {
            return self.local_index_label();
        };
        let owner = self.live_intel_owner()?;
        let root = desk.bound_project()?;
        if self.tabs[self.active]
            .remote_file()
            .is_some_and(|file| !root.contains(&file.path))
        {
            return None;
        }
        if let Some(busy) = desk.index.busy {
            return Some(format!("{busy}…"));
        }
        let Some(state) = desk
            .index
            .for_root(Some(root))
            .filter(|s| s.authorized(&owner))
        else {
            return Some("○ 启用索引".into());
        };
        let provider = self.tabs[self.active]
            .remote_file()
            .map(|file| rpc::preferred(&file.path));
        let source = state
            .source
            .filter(|s| *s == Provider::Ctags || provider.is_none_or(|p| p == *s));
        if let Some(Provider::Ctags) = source {
            let module = state
                .module
                .rsplit('/')
                .next()
                .filter(|m| !m.is_empty())
                .unwrap_or("已查询");
            return Some(format!("ctags · {module}"));
        }
        if let Some(p) = source {
            return Some(format!("{} · 就绪", p.label()));
        }
        if let Some(c) = &state.catalog {
            let found = |tool| c.report.get(tool).found.is_ok();
            match provider {
                Some(Provider::Clangd) if found(Tool::Clangd) => {
                    return Some("clangd · 已探测".into());
                }
                Some(Provider::Jdtls) if c.report.hints.java_project == Some(false) => {
                    return Some("Java · 缺项目配置".into());
                }
                Some(Provider::Jdtls) if found(Tool::Jdtls) && found(Tool::Java) => {
                    return Some("jdtls · 已探测".into());
                }
                _ => {}
            }
        }
        Some("索引 · 已授权".into())
    }

    pub(super) fn index_status(&mut self, message: String, error: bool) {
        self.status = message.clone();
        if self.appearance_open() {
            if error {
                self.appearance.error = message;
            } else {
                self.appearance.notice = message;
            }
        }
    }

    pub(crate) fn dev_tools_open(&self) -> bool {
        matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::DevTools))
    }

    pub(crate) fn release_agent_offer(&mut self) {
        if let Some(i) = self.tool_desk_index()
            && let Some(desk) = self.tabs[i].desk_mut()
            && desk
                .index
                .agent
                .as_ref()
                .is_some_and(bootstrap::Check::can_install)
        {
            desk.index.agent = None;
            self.status = "已关闭代理部署通道，可重新检查环境".into();
        }
    }

    pub(crate) fn open_dev_tools(&mut self, cx: &mut Context<Self>) {
        if self.tool_desk_index().is_some()
            && self.jobs.operation.is_none()
            && self.picker.is_none()
            && self.prompt.is_none()
        {
            self.status.clear();
            self.ask(Mode::DevTools);
        } else {
            self.status = "请切换到已连接的 SSH 标签，完成当前操作后再试".into();
        }
        cx.notify();
    }

    pub(in crate::language) fn current_symbol(&self) -> Option<String> {
        let Content::Code(editor) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let file = editor.origin.remote()?;
        let (row, col) = query_position(editor);
        let dts = device_tree(&file.path);
        symbol_at(
            editor.doc.line_chars_from(row, col.saturating_sub(257)),
            col.min(257),
            dts,
        )
    }

    pub(in crate::language) fn set_jump_hint(
        &mut self,
        error: impl Into<IndexError>,
        symbol: Option<String>,
        show_dev_tools: bool,
    ) {
        let IndexError { code, message: raw } = error.into();
        let (ctags_module, is_kernel) = self
            .tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .map(|file| {
                let Some(root) = self.project_for(file) else {
                    return (None, false);
                };
                let Some(path) = physical_file(&root, &file.path) else {
                    return (None, false);
                };
                let module = compdb::detect_module_dir(root.physical(), &path);
                let kernel = compdb::detect_kernel_dir(root.physical(), Some(&path)).is_some();
                (module, kernel)
            })
            .unwrap_or((None, false));
        let display_message = if code == ErrorCode::AgentNotInstalled {
            "当前主机未部署代理（无需服务器权限）：点「无代理直找定义」可直接用自带 rg/grep 跳过 extern 直跳 .c 定义，零上传零写入。".into()
        } else {
            raw
        };
        self.interaction.jump_hint = Some(JumpHint {
            message: display_message,
            symbol,
            show_dev_tools,
            code,
            ctags_module,
            is_kernel,
            aosp_root: None,
        });
    }

    pub(crate) fn jump_hint_banner(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let hint = self.interaction.jump_hint.as_ref()?;
        let recovery = recovery_for(hint.code);
        let show_compile_cmd = recovery == Recovery::CompileDatabase && hint.is_kernel;
        let aosp_primary = recovery == Recovery::CompileDatabase && hint.aosp_root.is_some();
        if self.prompt.is_some() || self.picker.is_some() {
            return None;
        }
        let p = self.theme.palette();
        let top = f32::from(active_bounds.origin.y) + 12.;
        let pane_right_gap = (room - f32::from(active_bounds.right())).max(0.);
        let inset = if minimap_width > 0. {
            minimap_width + 16.
        } else {
            16.
        };
        let right = pane_right_gap + inset;
        let max_w = (f32::from(active_bounds.size.width) - inset - 16.).clamp(220., 380.);
        let mut actions = div().flex().items_center().flex_wrap().gap(px(6.)).pt_1();
        if let Some(aosp) = hint.aosp_root.clone() {
            let label = if aosp.has_compdb {
                format!("关联 AOSP 根「{}」并重试 F12", middle_ellipsis(&aosp.label, 12))
            } else {
                format!("关联 AOSP 根「{}」", middle_ellipsis(&aosp.label, 12))
            };
            actions = actions.child(
                div()
                    .id("jump-hint-aosp-root")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(if aosp_primary {
                        rgba(p.soft)
                    } else {
                        rgb(p.hover)
                    })
                    .text_color(rgb(if aosp_primary { p.accent } else { p.primary }))
                    .text_size(px(11.5))
                    .when(aosp_primary, |d| d.font_weight(FontWeight::MEDIUM))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.interaction.jump_hint = None;
                        w.focus(&s.focus);
                        s.rebind_aosp_root_keeping_explorer(aosp.clone(), cx);
                        cx.notify();
                    })),
            );
        }
        if let Some(sym) = hint.symbol.clone().filter(|s| agentless::valid_symbol(s)) {
            let primary =
                recovery == Recovery::Agentless || (recovery == Recovery::CompileDatabase && !show_compile_cmd && !aosp_primary);
            actions = actions.child(
                div()
                    .id("jump-hint-agentless")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(if primary { rgba(p.soft) } else { rgb(p.hover) })
                    .text_color(rgb(if primary { p.accent } else { p.primary }))
                    .text_size(px(11.5))
                    .when(primary, |d| d.font_weight(FontWeight::MEDIUM))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                    .child("无代理直找定义")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.interaction.jump_hint = None;
                        w.focus(&s.focus);
                        s.agentless_definition(sym.clone(), cx);
                        cx.notify();
                    })),
            );
        }
        if show_compile_cmd {
            let primary_label = "一键生成编译库";
            actions = actions.child(
                div()
                    .id("jump-hint-compile-run")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(rgba(p.soft))
                    .text_color(rgb(p.accent))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(primary_label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.interaction.jump_hint = None;
                        w.focus(&s.focus);
                        s.generate_compdb_one_click(true, cx);
                        cx.notify();
                    })),
            );
        }
        if let Some(module) = hint.ctags_module.clone() {
            let primary = recovery == Recovery::Module;
            actions = actions.child(
                div()
                    .id("jump-hint-ctags-module")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(if primary { rgba(p.soft) } else { rgb(p.hover) })
                    .text_color(rgb(if primary { p.accent } else { p.primary }))
                    .text_size(px(11.5))
                    .when(primary, |d| d.font_weight(FontWeight::MEDIUM))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                    .child("快速索引此模块")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.interaction.jump_hint = None;
                        w.focus(&s.focus);
                        s.quick_ctags_module(module.clone());
                        cx.notify();
                    })),
            );
        }
        if let Some(sym) = hint.symbol.clone() {
            let label = format!("搜索「{}」", middle_ellipsis(&sym, 14));
            actions = actions.child(
                div()
                    .id("jump-hint-search")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(rgb(p.hover))
                    .text_color(rgb(p.primary))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.interaction.jump_hint = None;
                        w.focus(&s.focus);
                        s.directory_search_prefill(sym.clone());
                        cx.notify();
                    })),
            );
        }
        if hint.show_dev_tools {
            actions = actions.child(
                div()
                    .id("jump-hint-devtools")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(rgb(p.hover))
                    .text_color(rgb(p.secondary))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .hover(move |d| d.text_color(rgb(p.primary)))
                    .child("远端开发工具")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.interaction.jump_hint = None;
                        s.open_dev_tools(cx);
                    })),
            );
        }
        if show_compile_cmd {
            actions = actions.child(
                div()
                    .id("jump-hint-compile-cmd")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .text_color(rgb(p.muted))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .hover(move |d| d.text_color(rgb(p.primary)))
                    .child("复制命令")
                    .on_click(cx.listener(|s, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(KERNEL_COMPDB_CMD.into()));
                        s.status =
                            "已复制自动探测命令：若产出 [] 会自动查找 ../out/KERNEL_OBJ 重跑"
                                .into();
                        s.interaction.jump_hint = None;
                        cx.notify();
                    })),
            );
        }
        Some(
            div()
                .id("jump-hint-banner")
                .absolute()
                .top(px(top))
                .right(px(right))
                .max_w(px(max_w))
                .px_3()
                .py_2()
                .rounded(px(R_SM))
                .bg(rgb(p.elevated))
                .border_1()
                .border_color(rgba(p.edge))
                .shadow_md()
                .occlude()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(rgb(p.primary))
                                .child(hint.message.clone()),
                        )
                        .child(
                            div()
                                .id("jump-hint-close")
                                .flex_none()
                                .px_1()
                                .rounded(px(3.))
                                .cursor_pointer()
                                .text_color(rgb(p.muted))
                                .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                .child(crate::icons::icon(
                                    "close",
                                    crate::icons::IconSize::Marker,
                                    p.muted,
                                ))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.interaction.jump_hint = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(actions),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Recovery {
    Agentless,
    CompileDatabase,
    Module,
}

fn recovery_for(code: ErrorCode) -> Recovery {
    match code {
        ErrorCode::AgentUnavailable | ErrorCode::AgentNotInstalled => Recovery::Agentless,
        ErrorCode::DatabaseMissing | ErrorCode::DatabaseInvalid => Recovery::CompileDatabase,
        ErrorCode::CompileEntryMissing | ErrorCode::Other => Recovery::Module,
    }
}

#[cfg(test)]
mod tests {
    use super::{ErrorCode, Recovery, recovery_for};

    #[test]
    fn database_recovery_is_not_for_a_missing_file_entry() {
        for code in [ErrorCode::DatabaseMissing, ErrorCode::DatabaseInvalid] {
            assert_eq!(recovery_for(code), Recovery::CompileDatabase);
        }
        for code in [ErrorCode::AgentUnavailable, ErrorCode::AgentNotInstalled] {
            assert_eq!(recovery_for(code), Recovery::Agentless);
        }
        for code in [ErrorCode::CompileEntryMissing, ErrorCode::Other] {
            assert_eq!(recovery_for(code), Recovery::Module);
        }
    }
}
