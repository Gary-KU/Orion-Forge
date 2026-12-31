use super::*;

fn compact_jump_status(error: &IndexError, symbol: Option<&str>) -> Option<String> {
    let verbose = error.code != ErrorCode::Other || error.message.chars().count() > 40;
    if !verbose {
        return None;
    }
    Some(match error.code {
        ErrorCode::AgentNotInstalled | ErrorCode::AgentUnavailable => {
            "F12 代理未部署 · 见建议浮窗".to_owned()
        }
        ErrorCode::DatabaseMissing | ErrorCode::DatabaseInvalid => {
            "F12 缺失编译库 · 见建议浮窗".to_owned()
        }
        ErrorCode::CompileEntryMissing => "F12 缺失编译项 · 见建议浮窗".to_owned(),
        ErrorCode::Other => match symbol {
            Some(sym) => format!("F12 未找到「{}」· 见建议浮窗", middle_ellipsis(sym, 18)),
            None => "F12 未找到符号 · 见建议浮窗".to_owned(),
        },
    })
}

impl Workspace {
    pub(super) fn finish_index(
        &mut self,
        key: Binding,
        result: Result<Output, IndexError>,
        definition: bool,
        changing: bool,
        cx: &mut Context<Self>,
    ) {
        self.finish_index_with(key, result, definition, definition, changing, false, None, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_index_with(
        &mut self,
        key: Binding,
        result: Result<Output, IndexError>,
        definition: bool,
        semantic_nav: bool,
        changing: bool,
        setup: bool,
        build_module: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            result,
            Ok(Output::Changed {
                agent_installed: true,
                ..
            })
        ) {
            self.jobs.transfers.reset_save_pool();
        }
        let visible = key.valid(self);
        if !visible && changing {
            let is_err = result.is_err();
            self.index_status(
                format!(
                    "{} · {}",
                    key.host,
                    match result {
                        Ok(Output::Changed { note, .. }) => note.to_owned(),
                        Err(e) => e.message,
                        _ => "请重新探测".into(),
                    }
                ),
                is_err,
            );
            return;
        }
        let Some(i) = key.locate(self) else {
            if setup {
                self.status.clear();
            }
            return;
        };
        // Only continue in the originating project, in the workspace or on
        // the remote settings page. Never displace another modal on completion.
        let follow_up = visible
            && self.picker.is_none()
            && self.jobs.operation.is_none()
            && self.welcome.is_none()
            && !self.jobs.tool_change
            && !self.is_publishing()
            && (self.prompt.is_none()
                || self.dev_tools_open()
                || (self.appearance.page == 5
                    && matches!(
                        self.prompt.as_ref().map(|p| &p.mode),
                        Some(Mode::Appearance)
                    )));
        let keep_offer = follow_up && (self.dev_tools_open() || self.appearance_open());
        let Some(d) = self.tabs[i].desk_mut() else {
            return;
        };
        let state = &mut d.index;
        let message = match result {
            Err(e) => {
                if let Some(ref module) = build_module
                    && let Some(ref root) = key.root
                {
                    super::super::navigation::record_failed_ctags_build(
                        &key.host,
                        root.physical(),
                        module,
                    );
                }
                if visible {
                    let sym = self.current_symbol();
                    let is_cpp_file = self
                        .tabs
                        .get(self.active)
                        .and_then(Tab::remote_file)
                        .is_some_and(|f| is_cpp_path(&f.path));
                    let semantic_db_err =
                        semantic_nav && is_cpp_file && sym.is_some() && is_aosp_hint_error(e.code);
                    let show_hint = definition
                        || (key.retry_definition.is_some() && follow_up)
                        || semantic_db_err;
                    let status = if show_hint && !self.appearance_open() {
                        compact_jump_status(&e, sym.as_deref()).unwrap_or_else(|| e.message.clone())
                    } else {
                        e.message.clone()
                    };
                    self.index_status(status, true);
                    if show_hint {
                        self.set_jump_hint(e, sym, true);
                        self.probe_aosp_root_for_hint(cx);
                    }
                }
                return;
            }
            Ok(Output::Changed { note, reprobe, .. }) => {
                if follow_up
                    && reprobe
                    && let Ok(Prompt {
                        mode: Mode::Index(request),
                        value,
                    }) = self.index_prompt(Op::Probe)
                {
                    self.run_index(*request, value, cx);
                    return;
                }
                note.to_owned()
            }
            Ok(Output::Probed(agent, result)) => {
                // A late probe must not reserve an idle SSH exec channel
                // after the user closed the panel or switched owners.
                state.agent = agent.filter(|a| keep_offer || !a.can_install());
                let (catalog, mut detail) = match result {
                    Ok(data) => data,
                    Err(e) => {
                        if visible {
                            self.index_status(e, true);
                        }
                        return;
                    }
                };
                let mut offer = None;
                for (bit, tool) in [
                    (crate::welcome::kits::CLANG, Tool::Clangd),
                    (crate::welcome::kits::JAVA, Tool::Jdtls),
                    (crate::welcome::kits::CTAGS, Tool::Ctags),
                ] {
                    // A probe may finish while a different tab is selected.
                    // Cache its report, but keep pending offers for a new probe.
                    if !follow_up || state.suggested_tools & bit == 0 {
                        continue;
                    }
                    let status = catalog.report.get(tool);
                    if status.found.is_ok()
                        && (tool != Tool::Jdtls || catalog.report.get(Tool::Java).found.is_ok())
                    {
                        state.suggested_tools &= !bit;
                        continue;
                    }
                    let Some(bundle) = catalog.bundle(tool) else {
                        detail.push_str(&format!(
                            "  {} · 缺少 Linux {} 随身包，请检查安装选项",
                            tool.label(),
                            catalog.report.arch
                        ));
                        continue;
                    };
                    if status.managed.contains(&bundle.version) {
                        detail
                            .push_str(&format!("  {} 已安装，需检查路径或运行环境", tool.label()));
                        continue;
                    }
                    offer = Some((bit, tool));
                    break;
                }
                state.catalog = Some(catalog);
                state.source = None;
                if let Some((bit, tool)) = offer
                    && let Ok(prompt) = self.index_prompt(Op::Deploy(tool))
                    && let Some(d) = self.tabs[i].desk_mut()
                {
                    d.index.suggested_tools &= !bit;
                    self.prompt = Some(prompt);
                    return;
                }
                if !detail.is_empty() {
                    detail
                } else if key.root.is_some() {
                    "已检查工具和项目配置。查询代码仍需单独授权。".into()
                } else {
                    "已检查账号工具路径，未读取项目或启动语言服务。".into()
                }
            }
            Ok(Output::Indexed(module, summary)) => {
                if let Some(ref root) = key.root {
                    super::super::navigation::clear_failed_ctags_build(
                        &key.host,
                        root.physical(),
                        &module,
                    );
                }
                state.record_module(&module);
                state.module = module;
                state.source = Some(Provider::Ctags);
                // Clear any stale "请先等待当前远端操作结束" hint left over from
                // an F12 pressed while this ctags build was running.
                if self.interaction.jump_hint.as_ref().is_some_and(|h| {
                    h.message.contains("请先等待当前远端操作结束")
                        || h.message.contains("远端操作中")
                }) {
                    self.interaction.jump_hint = None;
                }
                if follow_up
                    && self.prompt.is_none()
                    && let Some(symbol) = &key.retry_definition
                    && self.current_symbol().as_ref() == Some(symbol)
                {
                    self.index_status(summary, false);
                    self.ask_index(Op::Definition, cx);
                    return;
                }
                format!("{summary} · 可重试 F12")
            }
            Ok(Output::Rename(plan)) => {
                if !visible
                    || !state.authorized(&key.owner)
                    || self.prompt.is_some()
                    || self.picker.is_some()
                {
                    return;
                }
                let Content::Code(editor) = &self.tabs[self.active].content else {
                    return;
                };
                let Some(file) = editor
                    .origin
                    .remote()
                    .and_then(|f| relative(key.root.as_ref()?, &f.path))
                else {
                    return;
                };
                let Ok(text) = editor.doc.completion_text() else {
                    return;
                };
                let (row, col) = query_position(editor);
                if !plan.valid_for(&text, row, col) {
                    self.index_status("重命名选区已变化，请重新查询".into(), true);
                    return;
                }
                let value = rename_preview(&text, &plan);
                self.prompt = Some(Prompt {
                    mode: Mode::Index(Box::new(Request {
                        approval: Approval::new(),
                        op: Op::ApplyRename,
                        return_settings: false,
                        return_tools: false,
                        agent: None,
                        authorized: true,
                        file: file.into(),
                        symbol: plan.old.clone(),
                        package: None,
                        binding: key,
                        version: String::new(),
                        rename: Some(plan),
                    })),
                    value,
                });
                self.status = "重命名预览 · Esc 取消".into();
                return;
            }
            Ok(Output::Hits(hits)) => {
                if !visible || !state.authorized(&key.owner) {
                    return;
                }
                state.source = Some(hits.source);
                let note = hits.note.clone();
                let count = hits.items.len();
                let source = hits.source.label();
                if count == 0 {
                    let active_path = self
                        .tabs
                        .get(self.active)
                        .and_then(Tab::remote_file)
                        .map(|f| f.path.as_str());
                    let is_java_file =
                        active_path.is_some_and(super::super::navigation::is_java_like_path);
                    let is_cpp_file = active_path.is_some_and(is_cpp_path);
                    let note_trimmed = note.trim();
                    let fallback_code = hits.fallback.unwrap_or_default();
                    if definition {
                        let sym = self.current_symbol();
                        self.status = match &sym {
                            Some(s) => {
                                format!("F12 未找到「{}」· 见建议浮窗", middle_ellipsis(s, 18))
                            }
                            None => "F12 未找到符号 · 见建议浮窗".into(),
                        };
                        let msg = if !note_trimmed.is_empty() {
                            note_trimmed.to_owned()
                        } else if is_java_file {
                            "已尝试免 JDT LS 快速跳转与 ctags · JDK/跨类方法调用需完整 JDT LS 与 .classpath".to_owned()
                        } else if is_cpp_file && is_aosp_hint_error(fallback_code) {
                            "可能缺少 compile_commands.json 或当前文件缺少编译项 · 可尝试生成编译库或快速索引此模块".to_owned()
                        } else {
                            format!("{source} · 暂无匹配定义，可尝试快速索引此模块或搜索符号")
                        };
                        self.set_jump_hint(IndexError::new(fallback_code, msg), sym, true);
                        if hits.source == Provider::Ctags
                            && let Some(hint) = self.interaction.jump_hint.as_mut()
                        {
                            hint.ctags_module = None;
                        }
                        self.probe_aosp_root_for_hint(cx);
                    } else if semantic_nav
                        && active_path.is_some()
                        && let Some(sym) = self.current_symbol()
                        && let Some(code) = hits
                            .fallback
                            .filter(|&c| is_aosp_hint_error(c) || (is_java_file && !note_trimmed.is_empty()))
                    {
                        self.status = format!(
                            "{source} · 未找到「{}」· 见建议浮窗",
                            middle_ellipsis(&sym, 18)
                        );
                        let msg = if !note_trimmed.is_empty() {
                            note_trimmed.to_owned()
                        } else if is_java_file {
                            "当前为 Android.bp 模块 · 跨类/JDK 方法需 .classpath 或 JDT LS".to_owned()
                        } else if is_cpp_file {
                            "可能缺少 compile_commands.json 或未关联 AOSP 根目录".to_owned()
                        } else {
                            format!("{source} · 暂无匹配结果")
                        };
                        self.set_jump_hint(IndexError::new(code, msg), Some(sym), true);
                        if hits.source == Provider::Ctags
                            && let Some(hint) = self.interaction.jump_hint.as_mut()
                        {
                            hint.ctags_module = None;
                        }
                        self.probe_aosp_root_for_hint(cx);
                    } else {
                        self.status = format!("{source} · 暂无匹配符号   {note}");
                    }
                    return;
                }
                self.interaction.jump_hint = None;
                let results = Symbols {
                    binding: key,
                    hits,
                    definition,
                };
                if definition && count == 1 {
                    self.pick_symbol(results, 0, cx);
                    if !note.is_empty() {
                        self.status = format!("{source} · {note}");
                    }
                } else {
                    self.picker = Some(Picker::new(Choices::Symbols(Box::new(results))));
                    self.status = format!("{source} · {count} 项   {note}");
                }
                return;
            }
        };
        if visible {
            self.index_status(message, false);
        }
    }
}
