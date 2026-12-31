use super::*;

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
}
