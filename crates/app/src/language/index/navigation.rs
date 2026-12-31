use super::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::AtomicU64;

static AOSP_PROBE_SEQ: AtomicU64 = AtomicU64::new(0);
const MAX_FAILED_CTAGS_ENTRIES: usize = 128;

thread_local! {
    static FAILED_CTAGS_BUILDS: RefCell<HashSet<(String, String, String)>> =
        RefCell::new(HashSet::new());
}

pub(super) fn next_aosp_probe_seq() -> u64 {
    AOSP_PROBE_SEQ.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

pub(super) fn current_aosp_probe_seq() -> u64 {
    AOSP_PROBE_SEQ.load(Ordering::Relaxed)
}

pub(super) fn record_failed_ctags_build(host: &str, root: &str, module: &str) {
    if module.is_empty() {
        return;
    }
    FAILED_CTAGS_BUILDS.with(|set| {
        let mut map = set.borrow_mut();
        if map.len() >= MAX_FAILED_CTAGS_ENTRIES {
            map.clear();
        }
        map.insert((host.to_owned(), root.to_owned(), module.to_owned()));
    });
}

pub(super) fn clear_failed_ctags_build(host: &str, root: &str, module: &str) {
    FAILED_CTAGS_BUILDS.with(|set| {
        set.borrow_mut()
            .remove(&(host.to_owned(), root.to_owned(), module.to_owned()));
    });
}

pub(super) fn clear_failed_ctags_for_host_root(host: &str, root: &str) {
    FAILED_CTAGS_BUILDS.with(|set| {
        set.borrow_mut().retain(|(h, r, _)| !(h == host && r == root));
    });
}

fn is_ctags_build_failed(host: &str, root: &str, module: &str) -> bool {
    FAILED_CTAGS_BUILDS.with(|set| {
        set.borrow()
            .contains(&(host.to_owned(), root.to_owned(), module.to_owned()))
    })
}

pub(super) fn is_java_like_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".java") || p.ends_with(".kt") || p.ends_with(".kts") || p.ends_with(".aidl")
}

fn split_hint_clauses(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut depth: usize = 0;
    for ch in raw.chars() {
        match ch {
            '（' | '(' => {
                depth = depth.saturating_add(1);
                buf.push(ch);
            }
            '）' | ')' => {
                depth = depth.saturating_sub(1);
                buf.push(ch);
            }
            '·' | '；' if depth == 0 => {
                let trimmed = buf.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
                buf.clear();
            }
            _ => buf.push(ch),
        }
    }
    let trimmed = buf.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_owned());
    }
    out
}

fn is_specific_java_diagnostic(raw: &str, kind: crate::language::java_hints::JavaHintKind) -> bool {
    use crate::language::java_hints::JavaHintKind;
    let lower = raw.to_ascii_lowercase();
    match kind {
        JavaHintKind::MissingJdk21
        | JavaHintKind::OnlyJre
        | JavaHintKind::LandlockUnsupported
        | JavaHintKind::NoClasspath
        | JavaHintKind::OutOfMemory => true,
        JavaHintKind::MissingJdtls => {
            lower.contains("jdtls")
                || lower.contains("jdt ls")
                || raw.contains("Java 工具包")
                || raw.contains("外置启动器")
                || raw.contains("未找到可信的可执行文件")
                || lower.contains("exec format error")
        }
        JavaHintKind::FastFallbackUsed
        | JavaHintKind::JniMatched
        | JavaHintKind::AidlMatched
        | JavaHintKind::Ready => false,
    }
}

#[cfg(test)]
fn format_hint_card(symbol: Option<&str>, raw: &str) -> (String, Vec<String>) {
    format_hint_card_for(symbol, raw, false)
}

fn format_hint_card_for(symbol: Option<&str>, raw: &str, is_java: bool) -> (String, Vec<String>) {
    let lower = raw.to_ascii_lowercase();
    let has_glibc = raw.contains("GLIBC_") || lower.contains("glibc");
    let has_prebuilts_clang = lower.contains("prebuilts/clang");
    let explicit_clangd = lower.contains("clangd");
    let has_missing_clangd = explicit_clangd
        && (raw.contains("缺")
            || raw.contains("未安装")
            || raw.contains("未找到")
            || raw.contains("未检测")
            || raw.contains("不可用")
            || raw.contains("没有")
            || raw.contains("找不到")
            || raw.contains("FORGETERM_CLANGD")
            || lower.contains("not found")
            || lower.contains("missing"))
        && !raw.contains("未找到当前文档内的定义")
        && !raw.contains("compile_commands.json");

    if has_glibc {
        let is_ctags_only = lower.contains("ctags") && !explicit_clangd && !lower.contains("jdtls");
        let is_jdtls =
            (lower.contains("jdtls") || lower.contains("jdt ls") || is_java) && !explicit_clangd;
        if is_jdtls && !is_ctags_only {
            let title = "服务器 glibc 版本过旧，当前 jdtls 无法运行".to_owned();
            let lines = vec![
                "请更换低 glibc / 静态离线 jdtls 包后重新部署（远端开发工具 → 导入或指定路径）"
                    .to_owned(),
                "或切换兼容性更好的 JDK 21+ 运行环境".to_owned(),
                "临时跳转可点「快速索引此模块」(ctags) 或搜索符号".to_owned(),
            ];
            return (title, lines);
        }
        if is_ctags_only {
            let title = "服务器 glibc 版本过旧，当前 ctags 无法运行".to_owned();
            let lines = if is_java {
                vec![
                    "请更换低 glibc / 静态 ctags 离线包后重新部署（远端开发工具 → 指定路径）"
                        .to_owned(),
                    "或配置兼容的 JDK 21+ 与 jdtls 进行 Java 语义跳转".to_owned(),
                    "临时跳转可点击下方「搜索」查找符号".to_owned(),
                ]
            } else {
                vec![
                    "优先复用 AOSP 自带 prebuilts/clang/host/linux-x86/... 里的 clangd（远端开发工具 → 指定路径）".to_owned(),
                    "或更换低 glibc / 静态离线包后重新部署".to_owned(),
                    "临时跳转可点「无代理直找定义」或「快速索引此模块」(ctags)".to_owned(),
                ]
            };
            return (title, lines);
        }
        let title = "服务器 glibc 版本过旧，当前 clangd 无法运行".to_owned();
        let lines = vec![
            "优先复用 AOSP 自带 prebuilts/clang/host/linux-x86/... 里的 clangd（远端开发工具 → 指定路径）".to_owned(),
            "或更换低 glibc / 静态离线包后重新部署".to_owned(),
            "临时跳转可点「无代理直找定义」或「快速索引此模块」(ctags)".to_owned(),
        ];
        return (title, lines);
    }

    if (has_prebuilts_clang || has_missing_clangd) && (!is_java || explicit_clangd || has_prebuilts_clang) {
        let title = if has_prebuilts_clang && !has_missing_clangd {
            "可复用 AOSP prebuilts/clang".to_owned()
        } else {
            "未检测到可用 clangd".to_owned()
        };
        let first_line = if has_prebuilts_clang {
            "优先复用工程内 prebuilts/clang/host/linux-x86/... 里的 clangd（远端开发工具 → 指定路径）"
        } else {
            "若为 AOSP 工程，优先复用 prebuilts/clang/host/linux-x86/... 里的 clangd（远端开发工具 → 指定路径）"
        };
        let lines = vec![
            first_line.to_owned(),
            "或更换低 glibc / 静态 clangd 离线包，也可在代理环境设置 FORGETERM_CLANGD".to_owned(),
            "临时跳转可点「无代理直找定义」或「快速索引此模块」(ctags)".to_owned(),
        ];
        return (title, lines);
    }

    if is_java && !raw.contains("未部署代理") {
        let kind = crate::language::java_hints::classify_java_error(raw);
        if is_specific_java_diagnostic(raw, kind) {
            let jhint = crate::language::java_hints::hint_for(kind, None);
            let mut lines = split_hint_clauses(&jhint.detail);
            if lines.is_empty() {
                lines.push(jhint.detail);
            }
            return (jhint.status_line, lines);
        }
    }

    let title = match symbol.filter(|s| !s.is_empty()) {
        Some(sym) => format!("未找到「{}」", middle_ellipsis(sym, 22)),
        None => "无法跳转定义".to_owned(),
    };
    let mut lines = Vec::new();
    let has_no_compdb = !is_java && raw.contains("compile_commands.json") && raw.contains("缺少");
    let tried_fallback = raw.contains("已尝试无编译库推断") || raw.contains("跨模块符号");
    let no_ctags = raw.contains("没有 ctags 索引");

    if has_no_compdb {
        lines.push(if tried_fallback {
            "未找到编译库 compile_commands.json（已尝试免编译库推断）".to_owned()
        } else {
            "未找到编译库 compile_commands.json".to_owned()
        });
        if no_ctags {
            lines.push("当前模块暂无 ctags 索引，可点「快速索引此模块」".to_owned());
        }
        if raw.contains("AOSP") || raw.contains("SOONG_GEN_COMPDB") {
            lines.push("AOSP 跨模块符号需 SOONG_GEN_COMPDB=1 生成编译库".to_owned());
        } else if raw.contains("KERNEL_OBJ") {
            lines.push("内核 out-of-tree 编译请加 -d <KERNEL_OBJ>".to_owned());
        }
    } else {
        let exact_title_prefix = symbol
            .filter(|s| !s.is_empty())
            .map(|sym| format!("未找到「{sym}」"));
        for part in split_hint_clauses(raw) {
            let cleaned = if part == title {
                ""
            } else if let Some(prefix) = exact_title_prefix.as_deref()
                && let Some(rest) = part.strip_prefix(prefix)
            {
                rest.trim()
            } else {
                part.as_str()
            };
            if !cleaned.is_empty() {
                lines.push(cleaned.to_owned());
            }
        }
    }
    if lines.is_empty() && !raw.trim().is_empty() {
        lines.push(raw.trim().to_owned());
    }
    (title, lines)
}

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
                self.appearance.error.clear();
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
            self.interaction.jump_hint = None;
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
        // Invalidate any in-flight AOSP root probe belonging to an earlier hint.
        next_aosp_probe_seq();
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
                let state = self
                    .tool_desk_index()
                    .and_then(|i| self.tabs[i].desk())
                    .and_then(|d| d.index.for_root(Some(&root)));
                let module = compdb::detect_module_dir(root.physical(), &path).filter(|m| {
                    let already_indexed = state.is_some_and(|st| {
                        st.modules().iter().any(|existing| existing == m)
                            || (st.source == Some(Provider::Ctags)
                                && (st.module.is_empty() || st.module == *m))
                    });
                    let failed_build = is_ctags_build_failed(root.host(), root.physical(), m);
                    !already_indexed && !failed_build
                });
                let kernel = is_kernel_path(root.login(), &path);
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
        _height: f32,
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if self.prompt.is_some()
            || self.picker.is_some()
            || self.hub_open()
            || self.appearance_open()
            || self.session_open()
        {
            return None;
        }
        let hint = self.interaction.jump_hint.as_ref()?;
        let recovery = recovery_for(hint.code);
        let p = self.theme.palette();
        let top = f32::from(active_bounds.origin.y) + 12.;
        let pane_right_gap = (room - f32::from(active_bounds.right())).max(0.);
        let inset = if minimap_width > 0. {
            minimap_width + 16.
        } else {
            16.
        };
        let right = pane_right_gap + inset;
        let pane_w = f32::from(active_bounds.size.width);
        let max_w = (pane_w - inset - 16.).clamp(0., 380.);
        let is_java = self
            .tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .is_some_and(|f| is_java_like_path(&f.path));
        let busy = self.jobs.operation.is_some() || self.jobs.tool_change || self.is_publishing();
        let selected = select_hint_actions_for(hint, recovery, is_java);
        let action_btn = |id: &'static str, primary: bool, disabled: bool| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(R_SM))
                .border_1()
                .text_size(px(forge_ui::TEXT_META))
                .when(disabled, |d| {
                    d.bg(rgb(p.hover))
                        .border_color(rgba(p.hairline))
                        .text_color(rgb(p.muted))
                        .opacity(0.65)
                        .cursor_not_allowed()
                })
                .when(!disabled, |d| {
                    d.cursor_pointer()
                        .when(primary, |d| {
                            d.bg(rgba(p.soft))
                                .border_color(rgba((p.accent << 8) | 0x77))
                                .text_color(rgb(p.accent))
                                .font_weight(FontWeight::MEDIUM)
                                .hover(move |d| {
                                    d.bg(rgba((p.accent << 8) | 0x30))
                                        .border_color(rgb(p.accent))
                                })
                        })
                        .when(!primary, |d| {
                            d.bg(rgb(p.hover))
                                .border_color(rgba(p.hairline))
                                .text_color(rgb(p.secondary))
                                .hover(move |d| d.bg(rgb(p.active)).text_color(rgb(p.primary)))
                        })
                })
        };
        let actions = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .pt_1()
            .children(selected.into_iter().map(|(action, primary)| {
                match action {
                    HintAction::AospRoot(aosp) => {
                        let label = if aosp.has_compdb {
                            format!(
                                "关联 AOSP 根「{}」并重试 F12",
                                middle_ellipsis(&aosp.label, 12)
                            )
                        } else {
                            format!("关联 AOSP 根「{}」", middle_ellipsis(&aosp.label, 12))
                        };
                        action_btn("jump-hint-aosp-root", primary, busy)
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus);
                                s.rebind_aosp_root_keeping_explorer(aosp.clone(), cx);
                                cx.notify();
                            }))
                    }
                    HintAction::Agentless(sym) => {
                        action_btn("jump-hint-agentless", primary, busy)
                            .child("无代理直找定义")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus);
                                s.agentless_definition(sym.clone(), cx);
                                cx.notify();
                            }))
                    }
                    HintAction::CompileRun => action_btn("jump-hint-compile-run", primary, busy)
                        .child("一键生成编译库")
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.generate_compdb_one_click(true, cx);
                            cx.notify();
                        })),
                    HintAction::CtagsModule(module) => {
                        action_btn("jump-hint-ctags-module", primary, busy)
                            .child("快速索引此模块")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus);
                                s.quick_ctags_module(module.clone());
                                cx.notify();
                            }))
                    }
                    HintAction::Search(sym) => {
                        let label = format!("搜索「{}」", middle_ellipsis(&sym, 14));
                        action_btn("jump-hint-search", primary, false)
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                w.focus(&s.focus);
                                s.directory_search_prefill(sym.clone());
                                if s.prompt
                                    .as_ref()
                                    .is_some_and(|p| matches!(p.mode, Mode::AgentSearch(_)))
                                {
                                    s.interaction.jump_hint = None;
                                }
                                cx.notify();
                            }))
                    }
                    HintAction::DevTools => action_btn("jump-hint-devtools", primary, busy)
                        .child("远端开发工具")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.open_dev_tools(cx);
                        })),
                    HintAction::CompileCmd => {
                        let login = self
                            .desk()
                            .and_then(|d| d.bound_project())
                            .map_or("", ProjectRoot::login);
                        let is_kernel = self
                            .tabs
                            .get(self.active)
                            .and_then(Tab::remote_file)
                            .is_some_and(|f| is_kernel_path(login, &f.path));
                        let (label, cmd, msg) = if is_kernel {
                            (
                                "复制内核命令",
                                KERNEL_COMPDB_CMD,
                                "已复制内核命令：若产出 [] 会自动查找 ../out/KERNEL_OBJ 重跑",
                            )
                        } else {
                            (
                                "复制 AOSP 命令",
                                AOSP_COMPDB_CMD,
                                "已复制 AOSP 编译库命令（请在 alps/ 根目录粘贴执行，无需全编镜像）",
                            )
                        };
                        action_btn("jump-hint-compile-cmd", primary, false)
                            .child(label)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(cmd.into()));
                                s.status = msg.into();
                                s.interaction.jump_hint = None;
                                cx.notify();
                            }))
                    }
                }
            }));
        let (card_title, card_lines) =
            format_hint_card_for(hint.symbol.as_deref(), &hint.message, is_java);
        let raw_tip = hint.message.clone();
        Some(
            div()
                .id("jump-hint-banner")
                .absolute()
                .top(px(top))
                .right(px(right))
                .max_w(px(max_w))
                .px_3()
                .py_2()
                .rounded(px(crate::view::R_LG))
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
                                .id("jump-hint-body")
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| crate::view::FindHint {
                                        text: raw_tip.clone(),
                                        palette: p,
                                    })
                                    .into()
                                })
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .line_height(px(17.))
                                        .text_color(rgb(p.primary))
                                        .child(card_title),
                                )
                                .children(card_lines.into_iter().map(|line| {
                                    div()
                                        .flex()
                                        .items_start()
                                        .gap(px(5.))
                                        .text_size(px(11.5))
                                        .line_height(px(16.))
                                        .text_color(rgb(p.secondary))
                                        .child(div().flex_none().child("·"))
                                        .child(div().flex_1().min_w_0().child(line))
                                })),
                        )
                        .child(
                            div()
                                .id("jump-hint-close")
                                .flex_none()
                                .size(px(forge_ui::metrics::HIT_COMPACT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(R_SM))
                                .cursor_pointer()
                                .text_color(rgb(p.secondary))
                                .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| crate::view::FindHint {
                                        text: "关闭 (Esc)".into(),
                                        palette: p,
                                    })
                                    .into()
                                })
                                .child(crate::icons::icon(
                                    "close",
                                    crate::icons::IconSize::Marker,
                                    p.secondary,
                                ))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.interaction.jump_hint = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(actions)
                .when(busy, |d| {
                    d.child(
                        div()
                            .pt(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(p.muted))
                            .child("远端操作进行中，请完成后再试"),
                    )
                }),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

fn is_kernel_path(login: &str, path: &str) -> bool {
    if device_tree(path) {
        return true;
    }
    if rpc::preferred(path) == Provider::Jdtls || is_java_like_path(path) {
        return false;
    }
    let scoped = path
        .strip_prefix(login.trim_end_matches('/'))
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path);
    scoped.rsplit_once('/').is_some_and(|(dir, _)| {
        dir.split('/')
            .any(|seg| seg == "kernel" || seg.starts_with("kernel-") || seg.starts_with("linux-"))
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HintAction {
    AospRoot(compdb::AospRoot),
    CompileRun,
    Agentless(String),
    CtagsModule(String),
    Search(String),
    CompileCmd,
    DevTools,
}

impl HintAction {
    fn kind(&self) -> u8 {
        match self {
            Self::AospRoot(_) => 0,
            Self::CompileRun => 1,
            Self::Agentless(_) => 2,
            Self::CtagsModule(_) => 3,
            Self::Search(_) => 4,
            Self::CompileCmd => 5,
            Self::DevTools => 6,
        }
    }
}

#[cfg(test)]
fn select_hint_actions(hint: &JumpHint, recovery: Recovery) -> Vec<(HintAction, bool)> {
    select_hint_actions_for(hint, recovery, false)
}

fn select_hint_actions_for(
    hint: &JumpHint,
    recovery: Recovery,
    is_java: bool,
) -> Vec<(HintAction, bool)> {
    let show_compile_cmd = recovery == Recovery::CompileDatabase && hint.is_kernel && !is_java;
    let valid_sym = (!is_java)
        .then(|| {
            hint.symbol
                .as_ref()
                .filter(|s| agentless::valid_symbol(s))
                .cloned()
        })
        .flatten();
    let raw_sym = hint.symbol.clone();
    let module = hint.ctags_module.clone();

    let primary = if let Some(aosp) = hint.aosp_root.clone() {
        Some(HintAction::AospRoot(aosp))
    } else if show_compile_cmd {
        Some(HintAction::CompileRun)
    } else if recovery == Recovery::Module {
        module
            .clone()
            .map(HintAction::CtagsModule)
            .or_else(|| valid_sym.clone().map(HintAction::Agentless))
            .or_else(|| raw_sym.clone().map(HintAction::Search))
    } else {
        valid_sym
            .clone()
            .map(HintAction::Agentless)
            .or_else(|| module.clone().map(HintAction::CtagsModule))
            .or_else(|| raw_sym.clone().map(HintAction::Search))
    }
    .or_else(|| hint.show_dev_tools.then_some(HintAction::DevTools));

    let mut secondary_pool = Vec::new();
    if show_compile_cmd {
        if let Some(sym) = valid_sym {
            secondary_pool.push(HintAction::Agentless(sym));
        }
        secondary_pool.push(HintAction::CompileCmd);
        if hint.show_dev_tools {
            secondary_pool.push(HintAction::DevTools);
        }
        if let Some(sym) = raw_sym {
            secondary_pool.push(HintAction::Search(sym));
        }
    } else if recovery == Recovery::Agentless {
        if hint.show_dev_tools {
            secondary_pool.push(HintAction::DevTools);
        }
        if let Some(sym) = raw_sym {
            secondary_pool.push(HintAction::Search(sym));
        }
        if let Some(m) = module {
            secondary_pool.push(HintAction::CtagsModule(m));
        }
    } else if hint.aosp_root.is_some() {
        if let Some(sym) = valid_sym {
            secondary_pool.push(HintAction::Agentless(sym));
        }
        if hint.show_dev_tools {
            secondary_pool.push(HintAction::DevTools);
        }
        if let Some(sym) = raw_sym {
            secondary_pool.push(HintAction::Search(sym));
        }
    } else {
        if let Some(sym) = valid_sym {
            secondary_pool.push(HintAction::Agentless(sym));
        }
        if let Some(m) = module {
            secondary_pool.push(HintAction::CtagsModule(m));
        }
        if hint.show_dev_tools {
            secondary_pool.push(HintAction::DevTools);
        }
        if let Some(sym) = raw_sym {
            secondary_pool.push(HintAction::Search(sym));
        }
    }

    let mut out = Vec::with_capacity(3);
    let primary_kind = primary.as_ref().map(HintAction::kind);
    if let Some(action) = primary {
        out.push((action, true));
    }
    for action in secondary_pool {
        if out.len() >= 3 {
            break;
        }
        if primary_kind == Some(action.kind())
            || out
                .iter()
                .any(|(existing, _)| existing.kind() == action.kind())
        {
            continue;
        }
        out.push((action, false));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        ErrorCode, HintAction, JumpHint, Recovery, is_kernel_path, recovery_for,
        select_hint_actions,
    };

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

    #[test]
    fn is_kernel_path_matches_real_kernel_dirs_and_dts_only() {
        assert!(is_kernel_path(
            "/home/dev",
            "/home/dev/alps/kernel-5.10/drivers/gpu/msm.c"
        ));
        assert!(is_kernel_path(
            "/home/dev",
            "/home/dev/alps/vendor/board/rk3566.dts"
        ));
        assert!(is_kernel_path(
            "/home/dev",
            "/home/dev/alps/vendor/board/rk3566.dtsi"
        ));
        assert!(!is_kernel_path(
            "/home/dev",
            "/home/dev/alps/vendor/mediatek/kernel_helper.c"
        ));
        assert!(!is_kernel_path(
            "/home/kernel",
            "/home/kernel/app/src/main.c"
        ));
        assert!(!is_kernel_path(
            "/home/dev",
            "/home/dev/alps/kernel-5.10/tools/App.java"
        ));
    }

    #[test]
    fn jump_hint_actions_stay_capped_at_one_primary_and_two_secondary() {
        let hint = JumpHint {
            message: "missing compile_commands.json".into(),
            symbol: Some("drm_dev_alloc".into()),
            show_dev_tools: true,
            code: ErrorCode::DatabaseMissing,
            ctags_module: Some("drivers/gpu/drm".into()),
            is_kernel: true,
            aosp_root: None,
        };
        let actions = select_hint_actions(&hint, Recovery::CompileDatabase);
        assert_eq!(actions.len(), 3);
        assert_eq!(actions.iter().filter(|(_, primary)| *primary).count(), 1);
        assert_eq!(actions[0].0, HintAction::CompileRun);
        assert!(actions.iter().any(|(a, _)| *a == HintAction::CompileCmd));
    }

    #[test]
    fn format_hint_card_splits_run_on_aosp_error() {
        let raw = "缺少 compile_commands.json：请放在项目根或子工程根目录（如 kernel-5.10）；内核若为 out-of-tree 编译请加 -d <KERNEL_OBJ目录>，AOSP 设置 SOONG_GEN_COMPDB=1（已尝试无编译库推断，跨模块符号仍需完整编译库） · 当前项目没有 ctags 索引，请先选择具体模块并确认构建";
        let (title, lines) = super::format_hint_card(Some("AServiceManager_addService"), raw);
        assert!(title.contains("未找到"));
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("compile_commands.json"));
        assert!(lines[1].contains("ctags"));
        assert!(lines[2].contains("SOONG_GEN_COMPDB=1"));
    }

    #[test]
    fn format_hint_card_formats_glibc_mismatch() {
        let raw = "clangd: /lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.38' not found";
        let (title, lines) = super::format_hint_card(Some("drm_dev_alloc"), raw);
        assert_eq!(title, "服务器 glibc 版本过旧，当前 clangd 无法运行");
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("prebuilts/clang/host/linux-x86/"));
        assert!(lines[1].contains("glibc"));
        assert!(lines[2].contains("ctags"));

        let (ctags_title, ctags_lines) =
            super::format_hint_card(None, "ctags: version 'GLIBC_2.34' not found");
        assert_eq!(ctags_title, "服务器 glibc 版本过旧，当前 ctags 无法运行");
        assert_eq!(ctags_lines.len(), 3);
    }

    #[test]
    fn format_hint_card_formats_missing_clangd_and_prebuilts_reuse() {
        let (title, lines) = super::format_hint_card(
            Some("foo_bar"),
            "请在代理环境将 FORGETERM_CLANGD 指向工程外的可信 clangd 绝对路径",
        );
        assert_eq!(title, "未检测到可用 clangd");
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("prebuilts/clang/host/linux-x86/"));
        assert!(lines[1].contains("FORGETERM_CLANGD"));
        assert!(lines[2].contains("ctags"));

        let (reuse_title, reuse_lines) = super::format_hint_card(
            Some("foo_bar"),
            "prebuilts/clang/host/linux-x86/clang-r42/bin/clangd",
        );
        assert_eq!(reuse_title, "可复用 AOSP prebuilts/clang");
        assert_eq!(reuse_lines.len(), 3);
        assert!(reuse_lines[0].contains("prebuilts/clang/host/linux-x86/"));

        let (not_missing_title, not_missing_lines) =
            super::format_hint_card(Some("foo_bar"), "clangd 未找到当前文档内的定义");
        assert!(not_missing_title.contains("未找到「foo_bar」"));
        assert_eq!(not_missing_lines, vec!["clangd 未找到当前文档内的定义"]);
    }

    #[test]
    fn format_hint_card_preserves_parentheses_and_avoids_duplicate_title() {
        let raw = "未找到「MyActivity」定义（已尝试免 JDT LS 快速跳转与 ctags；JDK/跨类方法调用需完整 JDT LS 与 .classpath）";
        let (title, lines) = super::format_hint_card(Some("MyActivity"), raw);
        assert_eq!(title, "未找到「MyActivity」");
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains('（') && lines[0].contains('）'));
        assert!(!lines[0].starts_with("未找到「MyActivity」"));

        let clean = "已尝试免 JDT LS 快速跳转与 ctags · JDK/跨类方法调用需完整 JDT LS 与 .classpath";
        let (_, clean_lines) = super::format_hint_card(Some("MyActivity"), clean);
        assert_eq!(clean_lines.len(), 2);
        assert_eq!(clean_lines[0], "已尝试免 JDT LS 快速跳转与 ctags");
    }

    #[test]
    fn format_hint_card_routes_java_errors_without_clangd_advice() {
        let (jdtls_title, jdtls_lines) =
            super::format_hint_card_for(None, "jdtls: version 'GLIBC_2.34' not found", true);
        assert_eq!(jdtls_title, "服务器 glibc 版本过旧，当前 jdtls 无法运行");
        assert!(jdtls_lines.iter().all(|l| !l.contains("prebuilts/clang")));
        assert!(jdtls_lines.iter().all(|l| !l.contains("无代理直找定义")));

        let (jdk_title, _) = super::format_hint_card_for(
            Some("onCreate"),
            "JDT LS 需要 JDK 21 或更高版本，请选择兼容的 JAVA_HOME",
            true,
        );
        assert_eq!(jdk_title, "需要 JDK 21 或更高版本");

        let (ll_title, _) = super::format_hint_card_for(
            Some("onCreate"),
            "jdtls 需要 Linux Landlock ABI ≥3 以保护工程文件",
            true,
        );
        assert_eq!(ll_title, "系统不支持 Landlock 沙箱");
    }

    #[test]
    fn java_hints_suppress_agentless_and_suppressed_ctags_is_omitted() {
        let hint = JumpHint {
            message: "missing".into(),
            symbol: Some("onCreate".into()),
            show_dev_tools: true,
            code: ErrorCode::Other,
            ctags_module: None,
            is_kernel: false,
            aosp_root: None,
        };
        let actions = super::select_hint_actions_for(&hint, Recovery::Module, true);
        assert!(
            actions
                .iter()
                .all(|(a, _)| !matches!(a, HintAction::Agentless(_)))
        );
        assert!(
            actions
                .iter()
                .all(|(a, _)| !matches!(a, HintAction::CtagsModule(_)))
        );
        assert!(actions.iter().any(|(a, _)| *a == HintAction::DevTools));
        assert!(
            actions
                .iter()
                .any(|(a, _)| *a == HintAction::Search("onCreate".into()))
        );
    }

    #[test]
    fn failed_ctags_build_tracking_records_and_clears() {
        super::record_failed_ctags_build("h1", "/r1", "mod/a");
        assert!(super::is_ctags_build_failed("h1", "/r1", "mod/a"));
        assert!(!super::is_ctags_build_failed("h1", "/r1", "mod/b"));
        super::clear_failed_ctags_build("h1", "/r1", "mod/a");
        assert!(!super::is_ctags_build_failed("h1", "/r1", "mod/a"));
    }
}
