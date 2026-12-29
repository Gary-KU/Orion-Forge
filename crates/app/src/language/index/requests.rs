use super::*;

impl Workspace {
    pub(crate) fn ask_index(&mut self, op: Op, cx: &mut Context<Self>) {
        if matches!(op, Op::LocalDefinition) {
            if self.local_index_label().is_some() {
                self.close_settings(cx);
                self.language(Some(Feature::Definition), cx);
            }
            return;
        }
        if matches!(op, Op::ImportClangdZip) {
            self.import_clangd_zip_dialog(cx);
            return;
        }
        if matches!(op, Op::ImportJdtlsKit) {
            self.import_jdtls_kit_dialog(cx);
            return;
        }
        if matches!(op, Op::Revoke) {
            if let Some(i) = self.tool_desk_index()
                && let Some(d) = self.tabs[i].desk_mut()
            {
                d.index.revoke();
                self.appearance.error.clear();
                self.index_status("已撤销本次索引授权".into(), false);
            }
            return;
        }
        if matches!(op, Op::Cancel) {
            if let Some(cancel) = self
                .tool_desk_index()
                .and_then(|i| self.tabs[i].desk())
                .and_then(|d| d.index.cancel.as_ref())
            {
                cancel.store(true, Ordering::Release);
                self.appearance.error.clear();
                self.index_status("正在取消索引…".into(), false);
            }
            return;
        }
        match self.index_prompt(op) {
            Ok(Prompt {
                mode: Mode::Index(req),
                value,
            }) if req.op.immediate(req.authorized, &value)
                || (req.tools() && matches!(op, Op::Probe)) =>
            {
                self.run_index(*req, value, cx);
            }
            Ok(prompt) => self.prompt = Some(prompt),
            Err(error) => {
                if matches!(op, Op::Definition) {
                    let sym = self.current_symbol();
                    let status = if self.appearance_open() {
                        error.into()
                    } else {
                        compact_definition_status(error, sym.as_deref())
                    };
                    self.index_status(status, true);
                    self.set_jump_hint(error, sym, true);
                    self.probe_aosp_root_for_hint(cx);
                } else {
                    self.index_status(error.into(), true);
                }
            }
        }
    }

    pub(super) fn index_prompt(&self, op: Op) -> Result<Prompt, &'static str> {
        const PROJECT: &str = "请在关联的 SSH 终端按 Ctrl+Shift+E 确认具体项目目录，再查询代码";
        let i = self.tool_desk_index().ok_or(PROJECT)?;
        let Content::Shell(sh) = &self.tabs[i].content else {
            return Err(PROJECT);
        };
        if sh.term.exited() {
            return Err("SSH 会话已结束，请重新连接");
        }
        let desk = self.tabs[i].desk().ok_or(PROJECT)?;
        let owner = desk.owner();
        let root = desk.bound_project();
        if root.is_none() && !op.account() {
            return Err(PROJECT);
        }
        let state = (desk.index.project.as_ref() == root).then_some(&desk.index);
        if self.is_publishing() || self.jobs.tool_change || desk.index.busy.is_some() {
            return Err("请先等待当前远端操作结束");
        }
        let catalog = state.and_then(|s| s.catalog.as_ref());
        let mut request = Request {
            approval: Approval::new(),
            op,
            return_settings: self.appearance_open(),
            return_tools: self.dev_tools_open(),
            agent: state
                .and_then(|s| s.agent.clone())
                .filter(|_| op.account() || op.lookup() || matches!(op, Op::Build)),
            authorized: state.is_some_and(|s| s.authorized(&owner)),
            binding: Binding {
                owner,
                generation: Rc::downgrade(&desk.index.generation),
                host: desk.host.clone(),
                root: root.cloned(),
                origin: None,
                retry_definition: None,
            },
            file: String::new(),
            symbol: String::new(),
            version: String::new(),
            package: None,
            rename: None,
        };
        let value = match op {
            Op::Authorize => "F12 定义    Ctrl+Shift+O 大纲    Ctrl+T 符号".into(),
            Op::Probe => "forge-remote-agent · clangd · Universal Ctags · JDT LS + JDK".into(),
            Op::InstallAgent => {
                let check = request
                    .agent
                    .as_ref()
                    .filter(|c| c.can_install() && c.for_host(&desk.host))
                    .ok_or("请重新检查代理状态")?;
                let hash = bootstrap::digest().ok_or("本机未内置 Linux 代理")?;
                format!(
                    "Linux {}   ·   forge-remote-agent\n{}/.local/share/forgeterm/agents/{hash}\nSHA-256  {hash}",
                    check.arch, check.home
                )
            }
            Op::Path(t) => state
                .map(|s| s.paths.entry(t).to_owned())
                .unwrap_or_default(),
            Op::Suggest(t, n) => {
                let relative = catalog
                    .and_then(|c| c.report.hints.for_tool(t).get(n))
                    .ok_or("请重新探测项目预置工具")?;
                request.op = Op::Path(t);
                format!("{}/{relative}", root.ok_or(PROJECT)?.physical())
            }
            Op::Deploy(t) => {
                let b = catalog
                    .and_then(|c| c.bundle(t))
                    .ok_or("请先探测匹配的工具包")?;
                if catalog.is_some_and(|c| c.report.get(t).managed.contains(&b.version)) {
                    return Err("该版本已托管，不会覆盖");
                }
                request.package = Some(b.clone());
                format!(
                    "Linux {}   ·   {:.1} MiB   ·   ~/.local/share/forgeterm/tools/{}/{}/\n{}  {}",
                    b.arch,
                    b.bytes() as f64 / 1048576.,
                    b.name,
                    b.version,
                    if matches!(t, Tool::Jdtls) {
                        "整包 SHA-256"
                    } else {
                        "程序 SHA-256"
                    },
                    b.sha256()
                )
            }
            Op::Remove(t, i) => {
                let v = catalog
                    .and_then(|c| c.report.get(t).managed.get(i))
                    .ok_or("请先更新托管版本列表")?;
                request.version = v.clone();
                format!("~/.local/share/forgeterm/tools/{}/{v}/", t.name())
            }
            Op::Build => {
                let selected = desk
                    .folder
                    .as_ref()
                    .and_then(|f| relative(root?, &f.path))
                    .filter(|p| rpc::valid_module(p));
                selected
                    .or_else(|| state.map(|s| s.module.as_str()))
                    .unwrap_or_default()
                    .to_owned()
            }
            Op::Definition
            | Op::Outline
            | Op::Fuzzy
            | Op::Declaration
            | Op::References
            | Op::Preview
            | Op::Rename => {
                let Content::Code(editor) = &self.tabs[self.active].content else {
                    return Err(PROJECT);
                };
                let file = editor.origin.remote().ok_or(PROJECT)?;
                request.binding.origin = Some(Place::at(editor));
                request.file = relative(root.ok_or(PROJECT)?, &file.path)
                    .ok_or(PROJECT)?
                    .to_owned();
                if matches!(op, Op::Outline) {
                    request.file.clone()
                } else {
                    let (row, col) = query_position(editor);
                    let dts = device_tree(&file.path);
                    let symbol = symbol_at(
                        editor.doc.line_chars_from(row, col.saturating_sub(257)),
                        col.min(257),
                        dts,
                    );
                    if matches!(op, Op::Fuzzy) {
                        symbol.unwrap_or_default()
                    } else {
                        request.symbol = symbol.ok_or("请将光标放在符号名称上")?;
                        if !matches!(op, Op::Definition) && !rpc::supports_navigation(&request.file)
                        {
                            return Err(
                                "此文件仅支持 ctags 定义与大纲，语义查询需要 C/C++ 或 Java",
                            );
                        }
                        if matches!(op, Op::Rename) {
                            return Ok(Prompt {
                                mode: Mode::Index(Box::new(request)),
                                value: String::new(),
                            });
                        }
                        format!(
                            "{}    ·    {}:{}    ·    {}",
                            request.symbol,
                            request.file,
                            row + 1,
                            rpc::preferred(&request.file).label()
                        )
                    }
                }
            }
            Op::Cancel
            | Op::Revoke
            | Op::LocalDefinition
            | Op::ApplyRename
            | Op::ImportClangdZip
            | Op::ImportJdtlsKit => unreachable!(),
        };
        Ok(Prompt {
            mode: Mode::Index(Box::new(request)),
            value,
        })
    }

    pub(crate) fn import_jdtls_kit_dialog(&mut self, cx: &mut Context<Self>) {
        if self.jobs.tool_change
            || self.jobs.operation.is_some()
            || self.is_publishing()
            || self
                .tool_desk_index()
                .and_then(|i| self.tabs[i].desk())
                .is_some_and(|d| d.index.busy.is_some())
        {
            self.index_status("请先等待当前远端操作结束".into(), true);
            return;
        }
        self.jobs.tool_change = true;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择官方 jdt-language-server-*.tar.gz 离线包".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = dialog.await else {
                let _ = this.update(cx, |s, cx| {
                    s.jobs.tool_change = false;
                    cx.notify();
                });
                return;
            };
            let Some(tar_path) = paths.into_iter().next() else {
                let _ = this.update(cx, |s, cx| {
                    s.jobs.tool_change = false;
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |s, cx| {
                s.appearance.error.clear();
                s.index_status("正在校验 JDT LS 离线包…".into(), false);
                cx.notify();
            });
            let inspected = cx
                .background_executor()
                .spawn(async move {
                    let meta = std::fs::metadata(&tar_path)
                        .map_err(|e| format!("无法读取离线包：{e}"))?;
                    if meta.len() > 256 * 1024 * 1024 {
                        return Err("离线包超过 256 MiB 上限".to_owned());
                    }
                    let bytes = std::fs::read(&tar_path)
                        .map_err(|e| format!("无法读取离线包：{e}"))?;
                    let summary = crate::language::jdtls_kit::inspect_jdtls_tar_gz_bytes(&bytes)?;
                    let cache_root = crate::language::clangd_cache::default_cache_root()
                        .map_err(|e| format!("无法确定本地缓存目录：{e}"))?;
                    crate::language::clangd_cache::store_file(
                        &cache_root,
                        "jdtls",
                        "noarch",
                        &summary.version,
                        crate::language::clangd_cache::SourceKind::OfficialZip,
                        &tar_path,
                    )
                    .map_err(|e| format!("写入本地缓存失败：{e}"))?;
                    Ok(summary)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.jobs.tool_change = false;
                match inspected {
                    Ok(info) => {
                        s.refresh_local_catalog();
                        let short_sha: String = info.sha256.chars().take(12).collect();
                        s.appearance.error.clear();
                        s.index_status(
                            format!(
                                "已校验并缓存 jdtls {}（{} 个 jar · SHA256 {}…）；仍需单独部署或指定 JDK 21+ 路径后方可启动",
                                info.version, info.jar_count, short_sha
                            ),
                            false,
                        );
                    }
                    Err(err) => {
                        let hint = crate::language::java_hints::hint_for(
                            crate::language::java_hints::classify_java_error(&err),
                            Some(&err),
                        );
                        s.index_status(
                            format!("{} · {}", hint.status_line, err),
                            true,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn import_clangd_zip_dialog(&mut self, cx: &mut Context<Self>) {
        if self.jobs.tool_change
            || self.jobs.operation.is_some()
            || self.is_publishing()
            || self
                .tool_desk_index()
                .and_then(|i| self.tabs[i].desk())
                .is_some_and(|d| d.index.busy.is_some())
        {
            self.index_status("请先等待当前远端操作结束".into(), true);
            return;
        }
        self.jobs.tool_change = true;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择官方 clangd-linux-*.zip 离线包".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = dialog.await else {
                let _ = this.update(cx, |s, cx| {
                    s.jobs.tool_change = false;
                    cx.notify();
                });
                return;
            };
            let Some(zip_path) = paths.into_iter().next() else {
                let _ = this.update(cx, |s, cx| {
                    s.jobs.tool_change = false;
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |s, cx| {
                s.appearance.error.clear();
                s.index_status("正在校验并导入 clangd 离线包…".into(), false);
                cx.notify();
            });
            let imported = cx
                .background_executor()
                .spawn(async move {
                    let config_dir = layout::config_directory()?;
                    let tools_dir = config_dir.join("tools");
                    std::fs::create_dir_all(&tools_dir)
                        .map_err(|e| format!("无法创建工具目录：{e}"))?;
                    let stage_dir = tools_dir.join(format!(
                        ".clangd-import-{}-{}",
                        std::process::id(),
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0)
                    ));
                    let result = crate::language::clangd_zip::import_clangd_zip(
                        &zip_path,
                        &stage_dir,
                        None,
                    );
                    let info = match result {
                        Ok(info) => info,
                        Err(err) => {
                            let _ = std::fs::remove_dir_all(&stage_dir);
                            return Err(err);
                        }
                    };
                    let final_dir = tools_dir.join(format!("clangd-linux-{}", info.arch));
                    let backup_dir = tools_dir.join(format!(
                        ".clangd-old-{}-{}",
                        std::process::id(),
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0)
                    ));
                    let had_old = final_dir.exists();
                    if had_old
                        && let Err(e) = std::fs::rename(&final_dir, &backup_dir)
                    {
                        let _ = std::fs::remove_dir_all(&stage_dir);
                        return Err(format!("无法替换旧离线包：{e}"));
                    }
                    if let Err(e) = std::fs::rename(&stage_dir, &final_dir) {
                        if had_old {
                            let _ = std::fs::rename(&backup_dir, &final_dir);
                        }
                        let _ = std::fs::remove_dir_all(&stage_dir);
                        return Err(format!("无法发布导入的离线包：{e}"));
                    }
                    if had_old {
                        let _ = std::fs::remove_dir_all(&backup_dir);
                    }
                    let cache_error = crate::language::clangd_cache::default_cache_root()
                        .map_err(|e| format!("无法确定本地缓存目录：{e}"))
                        .and_then(|cache_root| {
                            crate::language::clangd_cache::store_file(
                                &cache_root,
                                "clangd",
                                &info.arch,
                                &info.version,
                                crate::language::clangd_cache::SourceKind::OfficialZip,
                                &zip_path,
                            )
                            .map(|_| ())
                            .map_err(|e| format!("写入本地缓存失败：{e}"))
                        })
                        .err();
                    Ok((info, cache_error))
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.jobs.tool_change = false;
                match imported {
                    Ok((info, cache_error)) => {
                        s.refresh_local_catalog();
                        if let Some(err) = cache_error {
                            s.index_status(
                                format!(
                                    "已导入 clangd {} ({}) · {:.1} MiB，但本地缓存未更新：{err}",
                                    info.version,
                                    info.arch,
                                    info.total_bytes as f64 / 1048576.
                                ),
                                true,
                            );
                        } else {
                            s.appearance.error.clear();
                            s.index_status(
                                format!(
                                    "已导入 clangd {} ({}) · {:.1} MiB，可直接点击「部署」",
                                    info.version,
                                    info.arch,
                                    info.total_bytes as f64 / 1048576.
                                ),
                                false,
                            );
                        }
                    }
                    Err(err) => {
                        s.index_status(format!("导入 clangd 离线包失败 · {err}"), true);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn pick_symbol(&mut self, results: Symbols, n: usize, cx: &mut Context<Self>) {
        let Some(hit) = results.hits.items.get(n) else {
            return;
        };
        let key = results.binding;
        if !key.valid(self) || !self.desk().is_some_and(|d| d.index.authorized(&key.owner)) {
            self.status = "会话或文档已变化，已忽略旧结果".into();
            return;
        }
        let Some(root) = &key.root else { return };
        let file = RemoteFile {
            host: root.host().into(),
            path: format!("{}/{}", root.path(), hit.path),
        };
        if self.project_for(&file).as_ref() != Some(root) {
            self.status = "跳转目标超出已确认项目".into();
            return;
        }
        let row = hit.line as usize - 1;
        let location = Some(if results.definition {
            crate::agent::RemoteLocation::Definition(row, hit.name.clone())
        } else {
            crate::agent::RemoteLocation::Line(row)
        });
        if let Some(i) = self
            .tabs
            .iter()
            .position(|tab| tab.remote_file() == Some(&file))
        {
            if i == self.active {
                self.remember_location();
            }
            if self.activate_remote(i, Some(key.owner)) {
                self.reveal_remote_match(location);
                self.reveal_active_file_if_enabled(cx);
            }
        } else {
            self.read_remote(file, location, cx);
        }
    }
}

fn compact_definition_status(error: &str, symbol: Option<&str>) -> String {
    if error.contains("Ctrl+Shift+E") {
        "F12 未就绪（未绑定项目）· 见建议浮窗".to_owned()
    } else if error.contains("SSH 会话已结束") {
        "F12 未就绪（SSH 已断开）· 见建议浮窗".to_owned()
    } else if error.contains("请先等待当前远端操作结束") {
        "F12 未就绪（远端操作中）· 见建议浮窗".to_owned()
    } else if error.contains("请将光标放在符号名称上") {
        "F12 未找到符号 · 见建议浮窗".to_owned()
    } else {
        match symbol {
            Some(sym) => format!("F12 未就绪「{}」· 见建议浮窗", middle_ellipsis(sym, 18)),
            None => "F12 未就绪 · 见建议浮窗".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::compact_definition_status;

    #[test]
    fn definition_precheck_status_stays_short_and_points_to_banner() {
        let project = compact_definition_status(
            "请在关联的 SSH 终端按 Ctrl+Shift+E 确认具体项目目录，再查询代码",
            Some("drm_dev_alloc"),
        );
        assert!(project.contains("未就绪") && project.contains("见建议浮窗"));
        assert!(project.chars().count() <= 24);

        let missing_sym = compact_definition_status("请将光标放在符号名称上", None);
        assert!(missing_sym.contains("未找到") && missing_sym.contains("见建议浮窗"));
    }
}
