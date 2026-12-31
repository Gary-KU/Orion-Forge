use super::executor::{Endpoint, execute};
use super::*;

impl Workspace {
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
                super::super::navigation::clear_failed_ctags_for_host_root(
                    &key.host,
                    root.physical(),
                );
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
                            super::super::navigation::clear_failed_ctags_for_host_root(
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
}
