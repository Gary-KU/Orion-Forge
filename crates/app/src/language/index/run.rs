use super::*;
#[cfg(debug_assertions)]
mod smoke;

// Only work items with a new explicit grant can reach deployment. The
// manifest is pinned across the dialog and verified again before any SSH.
enum Work {
    Deploy(Bundle),
    Remove(Tool, String),
    Query(Query),
    Definition(String, String, Option<(SyntaxInput, usize, usize)>),
}
enum Output {
    Changed(&'static str),
    Probed(Catalog, String),
    Indexed(String, String),
    Hits(Matches),
}

fn local_catalog(report: Box<Report>) -> (Catalog, String) {
    let mut bundles = Vec::new();
    let mut warnings = Vec::new();
    match layout::config_directory() {
        Ok(dir) => {
            for t in [Tool::Clangd, Tool::Ctags] {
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
            return Ok(Output::Changed("部署与版本自检通过，请重新探测"));
        }
        Work::Remove(t, v) => {
            client.reset();
            install::uninstall(&root, t.name(), &v)?;
            return Ok(Output::Changed("已卸载托管版本，请重新探测"));
        }
        Work::Definition(file, symbol, input) => Query::Definition {
            file,
            symbol,
            doc: input.map(|(input, row, col)| rpc::Document {
                text: input.into_text(),
                row,
                col,
            }),
        },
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
        ResultSet::Git(_) | ResultSet::GitAt { .. } => Err("索引服务返回了不匹配的响应".into()),
    }
}

impl Workspace {
    pub(crate) fn run_index(&mut self, req: Request, value: String, cx: &mut Context<Self>) {
        let setup = req.settings();
        if setup {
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
        let definition = matches!(req.op, Op::Definition);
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
            Op::Definition => {
                let Content::Code(editor) = &self.tabs[self.active].content else {
                    return Err(STALE.into());
                };
                let (row, col) = editor.doc.cursor();
                let input = if rpc::preferred(&req.file) == Provider::Ctags {
                    None
                } else {
                    editor.doc.syntax_input().map(|s| (s, row, col))
                };
                (
                    "查询远程定义",
                    Work::Definition(req.file, req.symbol, input),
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
                        Ok(Output::Changed(s)) => s.to_owned(),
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
            Ok(Output::Changed(note)) => note.to_owned(),
            Ok(Output::Probed(catalog, warning)) => {
                state.catalog = Some(catalog);
                state.source = None;
                if !warning.is_empty() {
                    warning
                } else {
                    "已核对当前项目工具，路径仅在本会话生效".into()
                }
            }
            Ok(Output::Indexed(module, summary)) => {
                state.module = module;
                state.source = Some(Provider::Ctags);
                summary
            }
            Ok(Output::Hits(hits)) => {
                if !visible {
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
