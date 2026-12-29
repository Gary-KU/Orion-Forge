use super::*;
mod replay;
#[cfg(debug_assertions)]
mod smoke;

// Only work items with a new explicit grant can reach deployment. The
// manifest is pinned across the dialog and verified again before any SSH.
enum Work {
    InstallAgent,
    Deploy(Bundle, Arc<AtomicU64>),
    Remove(Tool, String),
    Query(Query),
    Definition(
        String,
        String,
        Option<(SyntaxInput, usize, usize)>,
        Option<rpc::Navigation>,
    ),
}
enum Output {
    Changed {
        note: &'static str,
        reprobe: bool,
        agent_installed: bool,
    },
    Probed(Option<bootstrap::Check>, Result<(Catalog, String), String>),
    Indexed(String, String),
    Hits(Matches),
    Rename(rpc::RenamePlan),
}

fn is_aosp_hint_error(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::DatabaseMissing | ErrorCode::DatabaseInvalid | ErrorCode::CompileEntryMissing
    )
}

fn is_cpp_path(path: &str) -> bool {
    rpc::preferred(path) == Provider::Clangd
}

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

fn local_catalog(report: Box<Report>) -> (Catalog, String) {
    let mut bundles = Vec::new();
    let mut warnings = Vec::new();
    match layout::config_directory() {
        Ok(dir) => {
            for t in [Tool::Clangd, Tool::Ctags, Tool::Jdtls] {
                match install::available(&dir, t.name(), &report.arch) {
                    Ok(Some(b)) => bundles.push(b),
                    Ok(None) => {}
                    Err(e) => warnings.push(format!("{} · {e}", t.name())),
                }
            }
        }
        Err(e) => warnings.push(e),
    }
    (Catalog { report, bundles }, warnings.join(" · "))
}

impl Workspace {
    pub(super) fn refresh_local_catalog(&mut self) {
        if let Some(i) = self.tool_desk_index()
            && let Some(d) = self.tabs[i].desk_mut()
            && let Some(current) = d.index.catalog.take()
        {
            let (updated, warnings) = local_catalog(current.report);
            d.index.catalog = Some(updated);
            if !warnings.is_empty() {
                self.index_status(warnings, true);
            }
        }
    }
}
// This endpoint can identify a login without manufacturing a project root.
// Only a verified ProjectRoot ever reaches the source-query pipe.
struct Endpoint {
    host: String,
    root: Option<ProjectRoot>,
    agent: Option<bootstrap::Check>,
}
impl Endpoint {
    fn login(&self) -> Result<&str, String> {
        self.root
            .as_ref()
            .map(ProjectRoot::login)
            .or_else(|| {
                self.agent
                    .as_ref()
                    .filter(|a| a.for_host(&self.host) && a.installed.is_some())
                    .map(|a| a.home.as_str())
            })
            .ok_or_else(|| "请先检查配套代理".into())
    }
    fn probe(
        &self,
        client: &mut Client,
        paths: &Paths,
        cancel: impl Fn() -> bool,
    ) -> Result<Output, String> {
        let mut warning = String::new();
        let agent = if bootstrap::digest().is_some()
            && forge_remote::native_ssh::has_live_mux(&self.host)
        {
            let a = bootstrap::probe(&self.host)?;
            if self.root.as_ref().is_some_and(|r| r.login() != a.home) {
                return Err("SSH 账号与项目登录目录不符，请重新连接".into());
            }
            Some(a)
        } else {
            warning = "未启用配套代理部署，请使用含 Linux 代理的客户端及内置 SSH 连接。".into();
            None
        };
        if cancel() {
            return Err("已取消".into());
        }
        let paired = agent.as_ref().is_some_and(|a| a.installed.is_some());
        let result = if let Some(root) = &self.root {
            let action = if paired {
                Query::ProbeProject
            } else {
                Query::Probe
            };
            client
                .request(root, paths, action, cancel)
                .and_then(|reply| match reply {
                    ResultSet::Probe(report) => Ok(report),
                    _ => Err("工具探测响应不匹配".into()),
                })
        } else if let Some(a) = agent.as_ref().filter(|_| paired) {
            install::probe_account(&self.host, &a.home)
        } else if agent.is_some() {
            Err("未部署配套代理。请先确认部署，再检查账号工具。".into())
        } else {
            return Err(warning);
        };
        let tools = result.and_then(|report| {
            if paired && agent.as_ref().is_some_and(|a| a.arch != report.arch) {
                return Err("探测架构不一致，请重新连接 SSH".into());
            }
            let (catalog, detail) = local_catalog(report);
            warning.push_str(&detail);
            Ok((catalog, warning))
        });
        Ok(Output::Probed(agent, tools))
    }
}

fn execute(
    client: Arc<Mutex<Client>>,
    endpoint: Endpoint,
    paths: Paths,
    work: Work,
    cancel: impl Fn() -> bool,
) -> Result<Output, IndexError> {
    let mut client = client
        .try_lock()
        .map_err(|_| "上次查询尚在退出，请稍后再试")?;
    if cancel() {
        return Err("索引已取消".into());
    }
    let query = match work {
        Work::Query(Query::Probe) => {
            return endpoint
                .probe(&mut client, &paths, cancel)
                .map_err(Into::into);
        }
        Work::InstallAgent => {
            client.reset();
            let check = endpoint
                .agent
                .as_ref()
                .filter(|c| c.for_host(&endpoint.host))
                .ok_or("请重新检查代理")?;
            check.install()?;
            return Ok(Output::Changed {
                note: "配套代理已部署，原代理不变。请重新检查",
                reprobe: true,
                agent_installed: true,
            });
        }
        Work::Deploy(b, progress) => {
            client.reset();
            install::deploy_account(&endpoint.host, endpoint.login()?, &b, |n| {
                progress.store(n, Ordering::Relaxed)
            })?;
            return Ok(Output::Changed {
                note: "部署与版本自检通过，请重新探测",
                reprobe: true,
                agent_installed: false,
            });
        }
        Work::Remove(t, v) => {
            client.reset();
            install::uninstall_account(&endpoint.host, endpoint.login()?, t.name(), &v)?;
            return Ok(Output::Changed {
                note: "已卸载托管版本，请重新探测",
                reprobe: true,
                agent_installed: false,
            });
        }
        Work::Definition(file, symbol, input, operation) => {
            let doc = input.map(|(input, row, col)| rpc::Document {
                text: input.into_text(),
                row,
                col,
            });
            if let Some(operation) = operation {
                Query::Navigate {
                    file,
                    doc: doc.ok_or("语义查询需要 1 MiB 以内的完整文档")?,
                    operation,
                }
            } else {
                Query::Definition { file, symbol, doc }
            }
        }
        Work::Query(q) => q,
    };
    let module = if let Query::Build(ref m) = query {
        m.clone()
    } else {
        String::new()
    };
    let root = endpoint.root.ok_or("未确认项目目录，不能查询代码")?;
    if bootstrap::digest().is_some()
        && forge_remote::native_ssh::has_live_mux(&endpoint.host)
        && bootstrap::ensure_installed(&endpoint.host).unwrap_or(false)
    {
        client.reset();
    }
    if cancel() {
        return Err("索引已取消".into());
    }
    let response = client.request_detailed(&root, &paths, query, cancel).map_err(|error| {
        if error.code == ErrorCode::AgentUnavailable
            && endpoint
                .agent
                .as_ref()
                .is_some_and(|a| a.for_host(&endpoint.host) && a.installed.is_none())
        {
            IndexError::new(ErrorCode::AgentNotInstalled,"当前账号尚未部署配套工具代理。请按 Ctrl+Shift+I 打开「远端开发工具」，点击「部署代理…」并完成确认后重新检查；不会替换原代理 ~/.local/bin/forge-remote-agent")
        } else {
            error
        }
    })?;
    match response {
        ResultSet::Built(summary) => Ok(Output::Indexed(module, summary)),
        ResultSet::Matches(hits) => Ok(Output::Hits(hits)),
        ResultSet::Rename(plan) => Ok(Output::Rename(plan)),
        ResultSet::Probe(_)
        | ResultSet::TextSearch(_)
        | ResultSet::Git(_)
        | ResultSet::GitLink(_)
        | ResultSet::GitAt { .. } => Err("索引服务返回了不匹配的响应".into()),
    }
}

impl Workspace {
    /// Zero-deployment, zero-upload SSH symbol definition search using the
    /// remote host's existing `rg`/`grep`, ranking `.c` definitions ahead of
    /// `extern` declarations.
    pub(crate) fn agentless_definition(&mut self, symbol: String, cx: &mut Context<Self>) {
        if self.jobs.operation.is_some() || self.jobs.tool_change || self.is_publishing() {
            self.index_status("请先等待当前远端操作结束".into(), true);
            return;
        }
        let Some(desk_idx) = self.tool_desk_index() else {
            self.index_status("未找到关联的 SSH 会话，请先连接服务器".into(), true);
            return;
        };
        let Some(desk) = self.tabs[desk_idx].desk() else {
            return;
        };
        let host = desk.host.clone();
        let owner = desk.owner();
        let generation = Rc::downgrade(&desk.index.generation);
        let Some(project) = desk.bound_project().cloned() else {
            self.index_status("请先在原 SSH 标签按 Ctrl+Shift+E 确认项目目录".into(), true);
            return;
        };
        if !forge_remote::native_ssh::has_live_mux(&host) {
            self.index_status(
                "当前不是内置原生 SSH 会话，无法直接执行无代理搜索".into(),
                true,
            );
            return;
        }
        let auth_root = project.physical().to_owned();
        let active_file = self
            .tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .and_then(|f| physical_file(&project, &f.path));
        let search_root = compdb::detect_kernel_dir(&auth_root, active_file.as_deref())
            .unwrap_or_else(|| auth_root.clone());
        let prefix = search_root
            .strip_prefix(auth_root.trim_end_matches('/'))
            .and_then(|s| s.strip_prefix('/'))
            .unwrap_or_default()
            .to_owned();
        let cmd = match agentless::build_search_command(&search_root, &symbol) {
            Ok(c) => c,
            Err(err) => {
                self.index_status(err.into(), true);
                return;
            }
        };
        let binding = Binding {
            owner: owner.clone(),
            generation,
            host: host.clone(),
            root: Some(project),
            origin: None,
            retry_definition: None,
        };
        self.interaction.jump_hint = None;
        let ticket = self.ticket(&format!("无代理搜索「{symbol}」定义中…   Esc 取消"));
        let guard = ticket.clone();
        let sym = symbol.clone();
        let job = cx.background_executor().spawn(async move {
            let out = forge_remote::native_ssh::exec_stdout(
                &host,
                &cmd,
                Duration::from_secs(15),
                256 * 1024,
                move || guard.upgrade().is_none(),
            )
            .ok_or_else(|| "SSH 会话已断开".to_owned())??;
            Ok::<_, String>(agentless::parse_and_rank(&out, &sym, &prefix))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                let items = match result {
                    Ok(items) => items,
                    Err(err) => {
                        s.index_status(err, true);
                        cx.notify();
                        return;
                    }
                };
                if items.is_empty() {
                    s.index_status(
                        format!("无代理搜索未找到「{symbol}」的定义（零上传未改动服务器）"),
                        false,
                    );
                    cx.notify();
                    return;
                }
                let count = items.len();
                let results = Symbols {
                    definition: true,
                    binding,
                    hits: Matches {
                        fallback: None,
                        source: Provider::Ctags,
                        note: "无代理搜索".into(),
                        items,
                    },
                };
                // Grant in-memory read scope for jump only if still same SSH owner.
                if let Some(i) = s.tool_desk_index()
                    && let Some(d) = s.tabs[i].desk_mut()
                    && d.owner().ptr_eq(&owner)
                    && d.index.grant.is_none()
                {
                    d.index.grant = Some(owner.clone());
                }
                if count == 1 {
                    s.pick_symbol(results, 0, cx);
                    s.status = "无代理直跳定义 · 零上传".into();
                } else {
                    s.picker = Some(Picker::new(Choices::Symbols(Box::new(results))));
                    s.status = format!("无代理定义搜索 · {count} 项（已优先 .c 定义，零上传）");
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Lightweight read-only background check: when a non-kernel workspace lacks
    /// `compile_commands.json`, probe intermediate subdirectories between the
    /// bound project root and the active file first (e.g. `operation` ->
    /// `operation/alps`), then walk upward for an enclosing AOSP/MTK root
    /// (`out*/soong/...`) and attach a one-click rebind button to the jump hint
    /// banner.
    pub(in crate::language) fn probe_aosp_root_for_hint(&mut self, cx: &mut Context<Self>) {
        let Some(hint) = self.interaction.jump_hint.as_ref() else {
            return;
        };
        let Some(active_remote) = self.tabs.get(self.active).and_then(Tab::remote_file) else {
            return;
        };
        if hint.is_kernel
            || hint.aosp_root.is_some()
            || !is_cpp_path(&active_remote.path)
            || !is_aosp_hint_error(hint.code)
        {
            return;
        }
        let Some(desk_idx) = self.tool_desk_index() else {
            return;
        };
        let Some(desk) = self.tabs[desk_idx].desk() else {
            return;
        };
        let host = desk.host.clone();
        if !forge_remote::native_ssh::has_live_mux(&host) {
            return;
        }
        let owner = desk.owner();
        let Some(root) = desk.bound_project() else {
            return;
        };
        let current_root = root.physical().to_owned();
        let file_path = physical_file(root, &active_remote.path);
        let script =
            match compdb::detect_aosp_root_for_file_script(&current_root, file_path.as_deref()) {
                Ok(s) => s,
                Err(_) => return,
            };
        let probe_seq = super::navigation::next_aosp_probe_seq();
        let expected_tab = self.active;
        let expected_file = file_path.clone();
        let expected_sym = hint.symbol.clone();
        let expected_code = hint.code;
        let expected_msg = hint.message.clone();
        let probe_root = current_root.clone();
        let job = cx.background_executor().spawn(async move {
            forge_remote::native_ssh::exec_stdout(
                &host,
                &script,
                Duration::from_secs(5),
                4096,
                || false,
            )
            .and_then(Result::ok)
            .and_then(|out| {
                compdb::parse_aosp_root_for_file(&probe_root, file_path.as_deref(), &out)
            })
        });
        cx.spawn(async move |this, cx| {
            let Some(found) = job.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if super::navigation::current_aosp_probe_seq() != probe_seq {
                    return;
                }
                if s.active != expected_tab {
                    return;
                }
                let Some(desk_idx) = s.tool_desk_index() else {
                    return;
                };
                let Some(desk) = s.tabs[desk_idx].desk() else {
                    return;
                };
                if !desk.owner().ptr_eq(&owner) {
                    return;
                }
                let cur_file = desk.bound_project().and_then(|root| {
                    s.tabs
                        .get(s.active)
                        .and_then(Tab::remote_file)
                        .and_then(|f| physical_file(root, &f.path))
                });
                if cur_file != expected_file {
                    return;
                }
                if let Some(hint) = s.interaction.jump_hint.as_mut()
                    && hint.symbol == expected_sym
                    && hint.code == expected_code
                    && hint.message == expected_msg
                    && hint.aosp_root.is_none()
                {
                    let cur = current_root.trim_end_matches('/');
                    let dir_kind = if found
                        .root
                        .strip_prefix(cur)
                        .is_some_and(|rest| rest.starts_with('/'))
                    {
                        "子目录"
                    } else {
                        "上级目录"
                    };
                    let extra = if found.has_compdb {
                        let rel = found
                            .compdb_rel
                            .as_deref()
                            .unwrap_or("out/soong/.../compile_commands.json");
                        format!(
                            "已在{dir_kind}「{}」发现 {rel}：点下方按钮一键关联（左侧文件树保持不变）。",
                            found.label
                        )
                    } else {
                        format!(
                            "已在{dir_kind}发现 AOSP 根「{}」：点下方按钮一键关联并重试（左侧文件树保持不变；生成 compdb 可设置 SOONG_GEN_COMPDB=1）。",
                            found.label
                        )
                    };
                    hint.message = extra;
                    hint.aosp_root = Some(found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Re-bind the SSH desk's project root upward to an enclosing AOSP root
    /// (e.g. `alps/`) while keeping the left explorer folder on the user's
    /// focused subdirectory (e.g. `vendor/mediatek`).
    pub(crate) fn rebind_aosp_root_keeping_explorer(
        &mut self,
        aosp: compdb::AospRoot,
        cx: &mut Context<Self>,
    ) {
        if self.jobs.operation.is_some() || self.jobs.tool_change || self.is_publishing() {
            self.index_status("请先等待当前远端操作结束".into(), true);
            return;
        }
        let Some(desk_idx) = self.tool_desk_index() else {
            self.index_status("未找到关联的 SSH 会话，请先连接服务器".into(), true);
            return;
        };
        let Some(desk) = self.tabs[desk_idx].desk() else {
            return;
        };
        let host = desk.host.clone();
        let owner = desk.owner();
        let dest = host.clone();
        let target = aosp.root.clone();
        let label = aosp.label.clone();
        let has_compdb = aosp.has_compdb;
        let current_folder_name = desk
            .folder
            .as_ref()
            .and_then(|f| f.path.rsplit('/').next())
            .unwrap_or("当前目录")
            .to_owned();
        self.interaction.jump_hint = None;
        self.file_request_with_context(
            crate::files::Request::Read,
            &format!("正在关联 AOSP 根「{label}」…   Esc 取消"),
            move |session| session.resolve_project(&dest, &target),
            move |s, result, cx| {
                let Some(idx) = s
                    .tabs
                    .iter()
                    .position(|t| t.desk().is_some_and(|d| d.owner().ptr_eq(&owner)))
                else {
                    s.status = "原 SSH 会话已关闭，未关联".into();
                    return;
                };
                let root = match result {
                    Ok(root) => root,
                    Err(e) => {
                        s.index_status(e, true);
                        return;
                    }
                };
                if root.host() != host {
                    s.index_status("SSH 会话已变化，未关联".into(), true);
                    return;
                }
                let save_err =
                    crate::project_grants::remember(root.host(), root.physical(), root.login())
                        .err();
                let Some(d) = s.tabs[idx].desk_mut() else {
                    return;
                };
                // Rebind scope & index to `alps/` while preserving `d.folder`
                // and `d.tree` so the sidebar stays cleanly on `vendor/mediatek`.
                d.rebind_scope(root.clone());
                d.index.project = Some(root);
                d.index.grant = Some(owner.clone());
                let msg = match (save_err.is_some(), has_compdb) {
                    (true, true) => format!(
                        "已临时关联 AOSP 根「{label}」（侧栏保留 {current_folder_name}），正在重新查找定义…"
                    ),
                    (false, true) => format!(
                        "已关联 AOSP 根「{label}」（侧栏保留 {current_folder_name}），正在重新查找定义…"
                    ),
                    (true, false) => format!(
                        "已临时关联 AOSP 根「{label}」（侧栏保留 {current_folder_name}，按 AOSP 头文件路径回退），正在重新查找定义…"
                    ),
                    (false, false) => format!(
                        "已关联 AOSP 根「{label}」（侧栏保留 {current_folder_name}，按 AOSP 头文件路径回退），正在重新查找定义…"
                    ),
                };
                s.index_status(msg, false);
                if matches!(
                    s.tabs.get(s.active).map(|t| &t.content),
                    Some(Content::Code(_))
                ) {
                    s.ask_index(Op::Definition, cx);
                }
            },
            cx,
        );
    }

    /// One-click remote `compile_commands.json` generator/synchronizer over the
    /// live native SSH session (zero terminal paste, auto-discovers KERNEL_OBJ,
    /// and optionally auto-retries F12 on success).
    pub(crate) fn generate_compdb_one_click(&mut self, retry_f12: bool, cx: &mut Context<Self>) {
        if self.jobs.operation.is_some() || self.jobs.tool_change || self.is_publishing() {
            self.index_status("请先等待当前远端操作结束".into(), true);
            return;
        }
        let Some(desk_idx) = self.tool_desk_index() else {
            self.index_status("未找到关联的 SSH 会话，请先连接服务器".into(), true);
            return;
        };
        let Some(desk) = self.tabs[desk_idx].desk() else {
            return;
        };
        let host = desk.host.clone();
        let owner = desk.owner();
        let Some(root) = desk.bound_project() else {
            self.index_status(
                "请先在关联的 SSH 终端按 Ctrl+Shift+E 确认项目目录".into(),
                true,
            );
            return;
        };
        let active_file = self
            .tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .and_then(|file| physical_file(root, &file.path));
        let Some(kernel_dir) = compdb::detect_kernel_dir(root.physical(), active_file.as_deref())
        else {
            cx.write_to_clipboard(ClipboardItem::new_string(AOSP_COMPDB_CMD.into()));
            self.index_status(
                "当前不是内核目录（kernel-*）：已自动复制 AOSP 编译库命令，请在 alps/ 根目录粘贴执行"
                    .into(),
                true,
            );
            return;
        };
        let script = match compdb::build_script(&kernel_dir) {
            Ok(s) => s,
            Err(err) => {
                self.index_status(err.into(), true);
                return;
            }
        };
        if !forge_remote::native_ssh::has_live_mux(&host) {
            cx.write_to_clipboard(ClipboardItem::new_string(KERNEL_COMPDB_CMD.into()));
            self.index_status(
                "当前不是内置原生 SSH 会话，已复制自动生成命令，请粘贴到内核终端执行".into(),
                true,
            );
            return;
        }
        let name = kernel_dir.rsplit('/').next().unwrap_or("kernel").to_owned();
        self.interaction.jump_hint = None;
        let ticket = self.ticket(&format!(
            "正在为 {name} 自动检测并准备 compile_commands.json…   Esc 取消"
        ));
        let guard = ticket.clone();
        let job = cx.background_executor().spawn(async move {
            forge_remote::native_ssh::exec_stdout(
                &host,
                &script,
                Duration::from_secs(180),
                65536,
                move || guard.upgrade().is_none(),
            )
            .ok_or_else(|| "SSH 会话已断开，未能执行自动生成".to_owned())?
            .and_then(|out| compdb::parse_output(&out))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                let still_same_desk = s
                    .tool_desk_index()
                    .and_then(|i| s.tabs[i].desk())
                    .is_some_and(|d| d.owner().ptr_eq(&owner));
                match result {
                    Ok(summary) => {
                        s.index_status(summary.status_text(), false);
                        if still_same_desk
                            && retry_f12
                            && s.prompt.is_none()
                            && s.picker.is_none()
                            && matches!(
                                s.tabs.get(s.active).map(|t| &t.content),
                                Some(Content::Code(_))
                            )
                        {
                            s.ask_index(Op::Definition, cx);
                        }
                    }
                    Err(err) => {
                        s.index_status(err, true);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Confirm a build against the current project. A missing cached probe
    /// says nothing about whether the remote agent can resolve Ctags.
    pub(crate) fn quick_ctags_module(&mut self, module: String) {
        let mut prompt = match self.index_prompt(Op::Build) {
            Ok(prompt) => prompt,
            Err(error) => {
                self.index_status(error.into(), true);
                return;
            }
        };
        let symbol = self.current_symbol();
        let (Mode::Index(req), Some(Content::Code(editor))) = (
            &mut prompt.mode,
            self.tabs.get(self.active).map(|tab| &tab.content),
        ) else {
            return;
        };
        let current_module = req.binding.root.as_ref().and_then(|root| {
            let file = editor.origin.remote()?;
            let path = physical_file(root, &file.path)?;
            compdb::detect_module_dir(root.physical(), &path)
        });
        if current_module.as_deref() != Some(&module) {
            self.index_status("当前文件或模块已变化，请重新查找定义".into(), true);
            return;
        }

        req.binding.origin = Some(Place::at(editor));
        req.binding.retry_definition = symbol;
        prompt.value = module;
        self.interaction.jump_hint = None;
        self.prompt = Some(prompt);
    }

    /// A welcome preference can only bring up the existing, owner-bound
    /// read prompt. Executing an install still requires its own confirmation.
    pub(crate) fn offer_project_tools(&mut self, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.picker.is_some() || self.jobs.tool_change {
            return;
        }
        let mask = match crate::welcome::kits::preferred() {
            Ok(0) => return,
            Ok(mask) => mask,
            Err(reason) => {
                self.index_status(reason, true);
                return;
            }
        };
        if let Some(i) = self.desk_index()
            && let Some(d) = self.tabs[i].desk_mut()
            && d.bound_project().is_some()
        {
            d.index.suggested_tools = mask;
            self.ask_index(Op::Probe, cx);
        }
    }

    pub(crate) fn run_index(&mut self, req: Request, value: String, cx: &mut Context<Self>) {
        // The welcome flow also probes tools, but it never opened Settings.
        // Keep its confirmation over the workspace and leave focus there.
        let setup = !req.op.lookup();
        if req.tools() {
            self.ask(Mode::DevTools);
        } else if req.settings() {
            self.ask(Mode::Appearance);
        }
        if let Err(e) = self.start_index(req, value, setup, cx) {
            self.index_status(e, true);
        }
    }

    fn start_index(
        &mut self,
        req: Request,
        value: String,
        setup: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        const STALE: &str = "原 SSH 会话、项目或文档已变化，未发送";
        let changing = req.changes_tools();
        if req.requires_click() && !req.approval.fresh() {
            return Err("确认已过期，未发送。请重新检查后再操作".into());
        }
        let key = req.binding;
        if !key.valid(self) || self.is_publishing() || self.jobs.tool_change {
            return Err(STALE.into());
        }
        let i = key.locate(self).ok_or(STALE)?;
        let definition = matches!(req.op, Op::Definition | Op::Declaration);
        let semantic_nav = matches!(
            req.op,
            Op::Definition | Op::Declaration | Op::References | Op::Preview
        );
        let build = matches!(req.op, Op::Build);
        let state = &mut self.tabs[i].desk_mut().ok_or(STALE)?.index;
        if state.busy.is_some() {
            return Err("请等待当前操作结束".into());
        }
        if (key.root.is_none() && !req.op.account())
            || (state.project.is_some() && state.project != key.root)
            || (changing && state.agent != req.agent)
            || (req.authorized && req.op.lookup() && !state.authorized(&key.owner))
        {
            return Err(STALE.into());
        }
        state.project.clone_from(&key.root);
        if matches!(req.op, Op::ApplyRename) {
            let plan = req.rename.filter(|_| req.authorized).ok_or(STALE)?;
            let Content::Code(editor) = &mut self.tabs[self.active].content else {
                return Err(STALE.into());
            };
            editor
                .doc
                .apply_identifier_rename(&plan.old, &plan.new, &plan.offsets)?;
            editor.reveal(self.grid, &self.prefs);
            self.status = format!("已重命名 {} 处，尚未保存", plan.offsets.len());
            return Ok(());
        }
        if matches!(req.op, Op::Authorize) {
            state.grant = Some(key.owner);
            self.index_status(
                "已允许本 SSH 项目会话查询代码，切换主机或重绑后失效".into(),
                false,
            );
            return Ok(());
        }
        if let Op::Path(t) = req.op {
            state.paths.set(t, value.trim())?;
            state.revoke();
            state.catalog = None;
            state.source = None;
            if t == Tool::Ctags
                && let Some(root) = key.root.as_ref()
            {
                super::navigation::clear_failed_ctags_for_host_root(&key.host, root.physical());
            }
            self.index_status(
                format!("{} 已更新，仅当前项目会话生效，请重新探测", t.label()),
                false,
            );
            return Ok(());
        }
        if changing {
            state.revoke();
        }
        let client = state.client.clone();
        let paths = state.paths.clone();
        let endpoint = Endpoint {
            host: key.host.clone(),
            root: key.root.clone(),
            agent: req.agent,
        };
        let req_symbol_for_trace = req.symbol.clone();
        let mut build_module = None;
        let (label, work) = match req.op {
            Op::Probe => {
                state.agent = None;
                state.catalog = None;
                ("正在探测工具", Work::Query(Query::Probe))
            }
            Op::InstallAgent => ("正在部署配套代理", Work::InstallAgent),
            Op::Deploy(t) => {
                let b = req.package.filter(|b| b.name == t.name()).ok_or(STALE)?;
                let progress = Arc::new(AtomicU64::new(u64::MAX));
                state.transfer = Some((progress.clone(), b.bytes()));
                let weak = Arc::downgrade(&progress);
                cx.spawn(async move |this, cx| {
                    let mut last = u64::MAX;
                    loop {
                        gpui::Timer::after(Duration::from_millis(150)).await;
                        let Some(p) = weak.upgrade() else { break };
                        let n = p.load(Ordering::Relaxed);
                        if n != last
                            && this
                                .update(cx, |s, cx| {
                                    if s.dev_tools_open() || s.appearance_open() {
                                        cx.notify();
                                    }
                                })
                                .is_err()
                        {
                            break;
                        }
                        last = n;
                    }
                })
                .detach();
                ("正在校验并部署", Work::Deploy(b, progress))
            }
            Op::Remove(t, _) => ("正在卸载托管版本", Work::Remove(t, req.version)),
            Op::Build => {
                let module = value.trim_end_matches('/');
                if !rpc::valid_module(module) {
                    return Err("请选择项目内的可见子目录，禁止整树、上级或构建目录".into());
                }
                build_module = Some(module.to_owned());
                ("ctags 索引中", Work::Query(Query::Build(module.into())))
            }
            Op::Outline => ("读取大纲", Work::Query(Query::Outline(req.file))),
            Op::Fuzzy => {
                if value.trim().is_empty() || value.len() > 256 {
                    return Err("请输入 1 到 256 字节的符号名".into());
                }
                ("查询符号", Work::Query(Query::Fuzzy(value.trim().into())))
            }
            Op::Definition | Op::Declaration | Op::References | Op::Preview | Op::Rename => {
                let Content::Code(editor) = &self.tabs[self.active].content else {
                    return Err(STALE.into());
                };
                let (row, col) = query_position(editor);
                let (label, operation) = match req.op {
                    Op::Declaration => ("查询远程声明", Some(rpc::Navigation::Declaration)),
                    Op::References => ("查找引用", Some(rpc::Navigation::References)),
                    Op::Preview => ("预览定义", Some(rpc::Navigation::Preview)),
                    Op::Rename => {
                        let same = value == req.symbol;
                        let op = rpc::Navigation::Rename(value);
                        if same || !op.valid() {
                            return Err("请输入不同的有效标识符".into());
                        }
                        ("预览重命名", Some(op))
                    }
                    _ => ("查询远程定义", None),
                };
                let input = if rpc::preferred(&req.file) == Provider::Ctags {
                    None
                } else {
                    editor.doc.syntax_input().map(|s| (s, row, col))
                };
                if operation.is_some() && input.is_none() {
                    return Err("语义查询需要 1 MiB 以内的完整文档".into());
                }
                (
                    label,
                    Work::Definition(req.file, req.symbol, input, operation),
                )
            }
            _ => return Err(STALE.into()),
        };
        // Index builds and installs survive tab switches. Lightweight symbol
        // requests instead share the normal Esc/revision-cancel semantics.
        let cancel = Arc::new(AtomicBool::new(false));
        let ticket = if setup {
            let state = &mut self.tabs[i].desk_mut().ok_or(STALE)?.index;
            state.busy = Some(label);
            state.cancel = build.then(|| cancel.clone());
            self.jobs.tool_change = changing;
            self.index_status(format!("{label}…"), false);
            None
        } else {
            // Only after validating the request and its bound document.
            // Probe/build/deploy confirmations never imply a lookup grant.
            let state = &mut self.tabs[i].desk_mut().ok_or(STALE)?.index;
            state.grant = Some(key.owner.clone());
            let ticket = self.ticket(&format!("{label}…   Esc 取消"));
            let tick_guard = ticket.clone();
            let started = std::time::Instant::now();
            cx.spawn(async move |this, cx| {
                loop {
                    Timer::after(std::time::Duration::from_millis(250)).await;
                    if tick_guard.upgrade().is_none() {
                        break;
                    }
                    let elapsed = started.elapsed().as_secs_f32();
                    let next = if elapsed >= 6.0 {
                        format!("{label} · {elapsed:.1}s · 耗时较长，可按 Esc 取消")
                    } else if elapsed >= 2.0 {
                        format!("{label} · {elapsed:.1}s · 正在扫描头文件/索引…   Esc 取消")
                    } else {
                        format!("{label} · {elapsed:.1}s…   Esc 取消")
                    };
                    if this
                        .update(cx, |s, cx| {
                            if s.jobs.operation.is_some() {
                                s.status = next;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            Some(ticket)
        };
        let guard = ticket.clone();
        let trace_started = std::time::Instant::now();
        let trace_op = label;
        let trace_sym = req_symbol_for_trace.clone();
        let job = cx.background_executor().spawn(async move {
            use forge_remote::diagnostics::{Operation, Timer};
            Timer::start(Operation::IndexQuery).index_result(execute(
                client,
                endpoint,
                paths,
                work,
                || {
                    cancel.load(Ordering::Acquire)
                        || guard.as_ref().is_some_and(|t| t.upgrade().is_none())
                },
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            if ticket.is_some_and(|t| t.upgrade().is_none()) {
                return;
            }
            let elapsed_ms = trace_started.elapsed().as_millis() as u64;
            let (trace_mode, trace_hits, trace_note) = match &result {
                Ok(Output::Hits(m)) => (m.source.label().to_owned(), m.items.len(), m.note.clone()),
                Ok(Output::Indexed(module, _)) => ("ctags".to_owned(), 0, module.clone()),
                Ok(Output::Changed { note, .. }) => ("changed".to_owned(), 0, (*note).to_owned()),
                Ok(Output::Rename(plan)) => {
                    ("rename".to_owned(), plan.offsets.len(), String::new())
                }
                Ok(Output::Probed(..)) => ("probe".to_owned(), 0, String::new()),
                Err(e) => ("error".to_owned(), 0, e.message.clone()),
            };
            let _ =
                this.update(cx, |s, cx| {
                    s.record_diag_trace(
                        trace_op,
                        &trace_sym,
                        &trace_mode,
                        elapsed_ms,
                        trace_hits,
                        &trace_note,
                    );
                    if changing {
                        s.jobs.tool_change = false;
                    }
                    if setup {
                        if let Some(d) = s.tabs.iter_mut().filter_map(Tab::desk_mut).find(|d| {
                            d.owner().ptr_eq(&key.owner) && d.index.current(&key.generation)
                        }) {
                            d.index.busy = None;
                            d.index.cancel = None;
                            d.index.transfer = None;
                            if changing && result.is_ok() {
                                d.index.catalog = None;
                                d.index.source = None;
                            }
                        }
                        if changing
                            && result.is_ok()
                            && let Some(root) = key.root.as_ref()
                        {
                            super::navigation::clear_failed_ctags_for_host_root(
                                &key.host,
                                root.physical(),
                            );
                        }
                    } else {
                        s.jobs.operation = None;
                        s.jobs.operation_started = None;
                    }
                    s.finish_index_with(
                        key,
                        result,
                        definition,
                        semantic_nav,
                        changing,
                        setup,
                        build_module,
                        cx,
                    );
                    cx.notify();
                });
        })
        .detach();
        Ok(())
    }

    fn finish_index(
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
    fn finish_index_with(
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
                    super::navigation::record_failed_ctags_build(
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
                } else {
                    if key.root.is_some() {
                        "已检查工具和项目配置。查询代码仍需单独授权。".into()
                    } else {
                        "已检查账号工具路径，未读取项目或启动语言服务。".into()
                    }
                }
            }
            Ok(Output::Indexed(module, summary)) => {
                if let Some(ref root) = key.root {
                    super::navigation::clear_failed_ctags_build(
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
                        active_path.is_some_and(super::navigation::is_java_like_path);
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

#[cfg(test)]
mod tests {
    use super::{ErrorCode, is_aosp_hint_error, is_cpp_path};

    #[test]
    fn aosp_hint_error_only_matches_compdb_codes() {
        assert!(is_aosp_hint_error(ErrorCode::DatabaseMissing));
        assert!(is_aosp_hint_error(ErrorCode::DatabaseInvalid));
        assert!(is_aosp_hint_error(ErrorCode::CompileEntryMissing));
        assert!(!is_aosp_hint_error(ErrorCode::Other));
        assert!(!is_aosp_hint_error(ErrorCode::AgentNotInstalled));
        assert!(!is_aosp_hint_error(ErrorCode::AgentUnavailable));
    }

    #[test]
    fn is_cpp_path_excludes_java_and_other_languages() {
        assert!(is_cpp_path("drivers/gpu/msm.c"));
        assert!(is_cpp_path("include/foo.hpp"));
        assert!(!is_cpp_path("src/Main.java"));
        assert!(!is_cpp_path("src/Main.kt"));
        assert!(!is_cpp_path("aidl/IFoo.aidl"));
        assert!(!is_cpp_path("src/lib.rs"));
    }
}
