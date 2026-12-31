use super::*;

impl Workspace {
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
        let probe_seq = super::super::navigation::next_aosp_probe_seq();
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
                if super::super::navigation::current_aosp_probe_seq() != probe_seq {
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
}
