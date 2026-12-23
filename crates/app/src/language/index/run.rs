use super::*;
mod replay;
#[cfg(debug_assertions)]
mod smoke;

// Only work items with a new explicit grant can reach deployment. The
// manifest is pinned across the dialog and verified again before any SSH.
enum Work {
    Deploy(Bundle),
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
    Changed { note: &'static str, reprobe: bool },
    Probed(Catalog, String),
    Indexed(String, String),
    Hits(Matches),
    Rename(rpc::RenamePlan),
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
fn execute(
    client: Arc<Mutex<Client>>,
    root: ProjectRoot,
    paths: Paths,
    work: Work,
    cancel: impl Fn() -> bool,
) -> Result<Output, String> {
    let mut client = client
        .try_lock()
        .map_err(|_| "上次查询尚在退出，请稍后再试")?;
    if cancel() {
        return Err("索引已取消".into());
    }
    let query = match work {
        Work::Deploy(b) => {
            client.reset();
            install::deploy(&root, &b)?;
            return Ok(Output::Changed {
                note: "部署与版本自检通过，请重新探测",
                reprobe: true,
            });
        }
        Work::Remove(t, v) => {
            client.reset();
            install::uninstall(&root, t.name(), &v)?;
            return Ok(Output::Changed {
                note: "已卸载托管版本，请重新探测",
                reprobe: false,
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
    match client.request(&root, &paths, query, cancel)? {
        ResultSet::Probe(report) => {
            let (catalog, warning) = local_catalog(report);
            Ok(Output::Probed(catalog, warning))
        }
        ResultSet::Built(summary) => Ok(Output::Indexed(module, summary)),
        ResultSet::Matches(hits) => Ok(Output::Hits(hits)),
        ResultSet::Rename(plan) => Ok(Output::Rename(plan)),
        ResultSet::Git(_) | ResultSet::GitAt { .. } => Err("索引服务返回了不匹配的响应".into()),
    }
}

impl Workspace {
    /// A welcome preference can only bring up the existing, owner-bound
    /// read prompt. Executing an install still requires its own confirmation.
    pub(crate) fn offer_project_tools(&mut self, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.picker.is_some() || self.tool_change {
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
        if req.settings() {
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
        let key = req.binding;
        if !key.valid(self) || self.is_publishing() || self.tool_change {
            return Err(STALE.into());
        }
        let i = key.locate(self).ok_or(STALE)?;
        let definition = matches!(req.op, Op::Definition | Op::Declaration);
        let build = matches!(req.op, Op::Build);
        let changing = matches!(req.op, Op::Deploy(_) | Op::Remove(..));
        let state = &mut self.tabs[i].desk_mut().ok_or(STALE)?.index;
        if state.busy.is_some() {
            return Err("请等待当前操作结束".into());
        }
        if state.project.get_or_insert_with(|| key.root.clone()) != &key.root
            || (req.authorized && req.op.lookup() && !state.authorized(&key.owner))
        {
            return Err(STALE.into());
        }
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
        let root = key.root.clone();
        let (label, work) = match req.op {
            Op::Probe => ("正在探测工具", Work::Query(Query::Probe)),
            Op::Deploy(t) => {
                let b = req.package.filter(|b| b.name == t.name()).ok_or(STALE)?;
                ("正在校验并部署", Work::Deploy(b))
            }
            Op::Remove(t, _) => ("正在卸载托管版本", Work::Remove(t, req.version)),
            Op::Build => {
                let module = value.trim_end_matches('/');
                if !rpc::valid_module(module) {
                    return Err("请选择项目内的可见子目录，禁止整树、上级或构建目录".into());
                }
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
            self.tool_change = changing;
            self.index_status(format!("{label}…"), false);
            None
        } else {
            // Only after validating the request and its bound document.
            // Probe/build/deploy confirmations never imply a lookup grant.
            let state = &mut self.tabs[i].desk_mut().ok_or(STALE)?.index;
            state.grant = Some(key.owner.clone());
            Some(self.ticket(&format!("{label}…   Esc 取消")))
        };
        let guard = ticket.clone();
        let job = cx.background_executor().spawn(async move {
            execute(client, root, paths, work, || {
                cancel.load(Ordering::Acquire)
                    || guard.as_ref().is_some_and(|t| t.upgrade().is_none())
            })
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            if ticket.is_some_and(|t| t.upgrade().is_none()) {
                return;
            }
            let _ =
                this.update(cx, |s, cx| {
                    if changing {
                        s.tool_change = false;
                    }
                    if setup {
                        if let Some(d) = s.tabs.iter_mut().filter_map(Tab::desk_mut).find(|d| {
                            d.owner().ptr_eq(&key.owner) && d.index.current(&key.generation)
                        }) {
                            d.index.busy = None;
                            d.index.cancel = None;
                            if changing {
                                d.index.catalog = None;
                                d.index.source = None;
                            }
                        }
                    } else {
                        s.operation = None;
                    }
                    s.finish_index(key, result, definition, changing, cx);
                    cx.notify();
                });
        })
        .detach();
        Ok(())
    }

    fn finish_index(
        &mut self,
        key: Binding,
        result: Result<Output, String>,
        definition: bool,
        changing: bool,
        cx: &mut Context<Self>,
    ) {
        let visible = key.valid(self);
        if !visible && changing {
            self.index_status(
                format!(
                    "{} · {}",
                    key.root.host(),
                    match result {
                        Ok(Output::Changed { note, .. }) => note.to_owned(),
                        Err(e) => e,
                        _ => "请重新探测".into(),
                    }
                ),
                false,
            );
            return;
        }
        let Some(i) = key.locate(self) else {
            return;
        };
        // Only continue in the originating project, in the workspace or on
        // the remote settings page. Never displace another modal on completion.
        let follow_up = visible
            && self.picker.is_none()
            && self.operation.is_none()
            && self.welcome.is_none()
            && !self.tool_change
            && !self.is_publishing()
            && (self.prompt.is_none()
                || (self.appearance.page == 5
                    && matches!(
                        self.prompt.as_ref().map(|p| &p.mode),
                        Some(Mode::Appearance)
                    )));
        let Some(d) = self.tabs[i].desk_mut() else {
            return;
        };
        let state = &mut d.index;
        let message = match result {
            Err(e) => {
                if visible {
                    self.index_status(e, true);
                }
                return;
            }
            Ok(Output::Changed { note, reprobe }) => {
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
            Ok(Output::Probed(catalog, warning)) => {
                let mut detail = warning;
                let mut offer = None;
                for (bit, tool) in [
                    (crate::welcome::kits::CLANG, Tool::Clangd),
                    (crate::welcome::kits::JAVA, Tool::Jdtls),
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
                    "已核对当前项目工具，路径仅在本会话生效".into()
                }
            }
            Ok(Output::Indexed(module, summary)) => {
                state.module = module;
                state.source = Some(Provider::Ctags);
                summary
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
                    .and_then(|f| relative(&key.root, &f.path))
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
                        op: Op::ApplyRename,
                        return_settings: false,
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
                    self.status = format!("{source} · 暂无匹配符号   {note}");
                    return;
                }
                let results = Symbols { binding: key, hits };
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
