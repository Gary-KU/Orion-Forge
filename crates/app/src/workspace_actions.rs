use super::*;

impl Workspace {
    pub(crate) fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if !matches!(action, Action::Welcome) {
            self.status.clear();
            self.prompt = None;
            self.dismiss();
        }
        match action {
            Action::Breakpoint => self.toggle_breakpoint(),
            Action::ClearBreakpoints => self.clear_breakpoints(),
            Action::Debug => self.debug_command(false, cx),
            Action::Step => self.debug_command(true, cx),
            Action::EndDebug => self.end_debug(),
            Action::OpenRemote => self.remote_prompt(cx),
            Action::SwitchPeer => self.switch_peer(cx),
            Action::Follow => self.ask_follow(),
            Action::Switch => {
                if self.tabs.is_empty() {
                    self.status = "还没有打开的标签".into();
                } else {
                    self.ask(Mode::Switch(0));
                }
            }
            Action::RemoteIntel(definition) => self.ask_intel(definition, cx),
            Action::RemoteSearch => self.directory_search(),
            Action::RemoteParent => {
                if self.panels.section == Section::Remote
                    && let Some(d) = self.desk()
                    && let Some(f) = &d.folder
                {
                    if f.path.starts_with('/') {
                        self.status =
                            "挂载项目请在远程侧栏打开文件，暂不支持在此目录批量传输".into();
                    } else {
                        self.browse(d.host.clone(), f.path.clone(), cx);
                    }
                } else if let Some(file) = self.tabs.get(self.active).and_then(Tab::remote_file) {
                    let dir = file.path.rsplit_once('/').map_or(".", |(d, _)| d);
                    if dir.starts_with('/') {
                        self.status =
                            "挂载项目请在远程侧栏打开文件，暂不支持在此目录批量传输".into();
                    } else {
                        self.browse(file.host.clone(), dir.to_owned(), cx);
                    }
                }
            }
            Action::Welcome => {
                if self.prompt.is_some()
                    || self.debugger.active()
                    || self.picker.is_some()
                    || self.jobs.operation.is_some()
                    || self.layout.restoring
                    || self.layout.saving_layout
                    || self.jobs.copying
                    || self.jobs.preparing_upload
                    || self.jobs.transfers.pending() > 0
                {
                    self.status = "请先完成当前操作，再打开欢迎页".into();
                } else {
                    self.interaction.marked.clear();
                    self.welcome = Some(
                        welcome::Guide::new(self.powershell, true)
                            .with_right(self.panels.right_tools),
                    );
                }
            }
            Action::SaveLayout => self.save_layout(cx),
            Action::RestoreLayout => self.review_layout(cx),
            Action::NewSession => self.new_session(session_dialog::Kind::Ssh, cx),
            Action::Disconnect => self.disconnect_session(self.active, cx),
            Action::Reconnect => self.reconnect_session(self.active, cx),
            Action::Favorites => self.profile_list(remote::profiles::load()),
            Action::AddSsh => self.new_ssh_favorite(None, cx),
            Action::AddSftp => self.begin_sftp_profile(None),
            Action::Browse => {
                // Keep the original destination (including aliases and custom ports).
                // Never derive a connection from the terminal title, prompt, or OSC.
                let host = self.tabs.get(self.active).and_then(|t| match &t.content {
                    Content::Shell(s) => s.reconnect.as_ref().map(|c| c.destination.clone()),
                    Content::Graph(_) => None,
                    Content::Code(_) => t.remote_file().map(|file| file.host.clone()),
                });
                self.prompt = Some(Prompt {
                    mode: Mode::Browse,
                    value: host.unwrap_or_default(),
                });
            }
            Action::Complete => self.language(None, cx),
            Action::Definition
                if self
                    .tabs
                    .get(self.active)
                    .and_then(Tab::remote_file)
                    .is_some() =>
            {
                self.ask_intel(true, cx);
            }
            Action::Definition => {
                self.language(Some(forge_tools::workspace::Feature::Definition), cx)
            }
            Action::References
                if self
                    .tabs
                    .get(self.active)
                    .and_then(Tab::remote_file)
                    .is_some() =>
            {
                self.ask_index(language::index::Op::References, cx)
            }
            Action::References => {
                self.language(Some(forge_tools::workspace::Feature::References), cx)
            }
            Action::Back => self.navigate_back(),
            Action::Transfers => self.show_transfers(),
            Action::NewWindow => {
                let opened = std::env::current_exe().and_then(|exe| {
                    std::process::Command::new(exe)
                        .current_dir(&self.cwd)
                        .spawn()
                });
                match opened {
                    Err(err) => self.status = err.to_string(),
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                }
            }
            Action::Select(i) => {
                if i < self.tabs.len() {
                    self.select(i);
                    self.reveal_active_file_if_enabled(cx);
                }
            }
            Action::Close => self.close_tab(self.active, cx),
            Action::PreferredShell => {
                if let Some((name, cmd)) = startup::extra_shell(self.prefs.shell) {
                    self.launch_local(name, cmd, cx)
                } else {
                    self.status = "未检测到所选 Shell，请在设置中更换".into()
                }
            }
            Action::Cmd | Action::PowerShell => {
                let (name, spec) = startup::shell(matches!(action, Action::PowerShell));
                self.launch_local(name, spec, cx);
            }
            Action::Ssh => self.new_session(session_dialog::Kind::Ssh, cx),
            Action::ShellDialog => self.new_session(session_dialog::Kind::Shell, cx),
            Action::Sftp => self.ask(Mode::Sftp),
            Action::Host(label, host) => self.launch_session(
                label,
                remote::ssh(&host),
                Some((host, bridge::Protocol::Ssh)),
                cx,
            ),
            Action::GitGraph => self.open_current_git(cx),
            Action::DevTools => self.open_dev_tools(cx),
            Action::GitHistory => self.open_git(true, cx),
            Action::Git => self.launch("Git status".into(), Ok(remote::git_status()), cx),
            Action::Adb => self.launch("ADB".into(), Ok(remote::adb_shell()), cx),
            Action::Split => {
                if let Some(shell) = self.project_terminal() {
                    let editor = if shell == self.active {
                        self.peer_index()
                    } else {
                        Some(self.active)
                    };
                    if let Some(editor) = editor {
                        self.split =
                            Some(tiles::Tree::pair(editor, shell, true, self.split_ratio()));
                        self.select(editor);
                    }
                } else if self.split.is_some() {
                    self.single();
                } else {
                    if self.tabs.len() == 1 {
                        self.act(self.new_terminal(), cx);
                    }
                    self.split_here(false);
                }
            }
            Action::Telnet => self.new_session(session_dialog::Kind::Telnet, cx),
            Action::Hex => self.open_hex(),
            Action::Support => {
                self.open_appearance(cx);
                if self.appearance_open() {
                    self.appearance.page = 6;
                }
            }
            Action::SerialLog => self.open_serial_log(),
            Action::RememberBoard => self.board_snapshot(true, cx),
            Action::RestoreBoard => self.board_snapshot(false, cx),
            Action::Serial => self.new_session(session_dialog::Kind::Serial, cx),
            Action::Search => self.ask(Mode::Search),
            Action::Hit(i) => {
                if let Some(hit) = self.project.hits.get(i) {
                    self.open_checked(
                        hit.path.clone(),
                        Some(hit.position.clone()),
                        self.project.has_tree.then(|| self.cwd.clone()),
                        cx,
                    );
                }
            }
            Action::Folder | Action::Open => {
                let folder = matches!(action, Action::Folder);
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: !folder,
                    directories: folder,
                    multiple: false,
                    prompt: None,
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(mut paths))) = paths.await
                        && let Some(path) = paths.pop()
                    {
                        let _ = this.update(cx, |s, cx| {
                            if folder {
                                s.open_project(path, cx);
                            } else {
                                s.open(path, cx);
                            }
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            Action::Save => self.save(cx),
            Action::ReviewRemote => self.start_review(review::Intent::Inspect, cx),
            Action::SaveCopy => self.save_copy(cx),
            Action::Find => {
                if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                ) {
                    self.editor_prompt(Some(false), cx);
                }
            }
            Action::Copy => self.copy(cx),
        }
        cx.notify();
    }
}
impl Workspace {
    pub(crate) fn disconnect_session(&mut self, index: usize, cx: &mut Context<Self>) {
        match self.tabs.get(index) {
            Some(Tab {
                name,
                content: Content::Shell(sh),
            }) => {
                if let Some(config) = sh.term.serial_config() {
                    if sh.term.exited()
                        || sh.term.serial_state() == Some(forge_terminal::SerialState::Disconnected)
                    {
                        self.status = format!("{} 已处于断开状态", config.port);
                    } else {
                        match sh
                            .term
                            .serial_control(forge_terminal::SerialControl::Disconnect)
                        {
                            Ok(()) => {
                                self.status =
                                    format!("已断开：{}（保留历史，可随时重连）", config.port);
                            }
                            Err(err) => self.status = err,
                        }
                    }
                } else if sh.term.exited() {
                    self.status = format!("{name} 已处于断开状态");
                } else {
                    match sh.term.disconnect() {
                        Ok(()) => {
                            self.status = format!("已断开：{name}（保留历史，可随时重连）");
                        }
                        Err(err) => self.status = err,
                    }
                }
            }
            _ => self.status = "当前标签不是会话".into(),
        }
        cx.notify();
    }

    pub(crate) fn reconnect_session(&mut self, index: usize, cx: &mut Context<Self>) {
        let relaunch = match self.tabs.get(index) {
            Some(Tab {
                name,
                content: Content::Shell(sh),
            }) => {
                if let Some(config) = sh.term.serial_config() {
                    if sh.term.exited() {
                        self.status = format!("串口会话已结束：{}", config.port);
                    } else if matches!(
                        sh.term.serial_state(),
                        Some(
                            forge_terminal::SerialState::Disconnected
                                | forge_terminal::SerialState::Waiting
                        )
                    ) {
                        match sh
                            .term
                            .serial_control(forge_terminal::SerialControl::Reconnect)
                        {
                            Ok(()) => {
                                self.status = format!("正在重连：{}（保留历史）", config.port);
                            }
                            Err(err) => self.status = err,
                        }
                    } else {
                        self.status = "请先断开当前会话再重新连接".into();
                    }
                    None
                } else if !sh.term.exited() {
                    self.status = "请先断开当前会话再重新连接".into();
                    None
                } else if let Some(spec) = sh.reconnect.clone() {
                    let protocol = if sh.desk.is_some() {
                        bridge::Protocol::Ssh
                    } else {
                        bridge::Protocol::Sftp
                    };
                    Some((name.clone(), spec, protocol))
                } else {
                    self.status = "仅已断开的 SSH、SFTP 或串口标签可重新连接".into();
                    None
                }
            }
            _ => {
                self.status = "当前标签不是会话".into();
                None
            }
        };
        if let Some((_name, _spec, _protocol)) = relaunch {
            self.reconnect_tab_in_place(index, cx);
        }
        cx.notify();
    }

    // Native close events and Linux client-side controls must run identical guards.
    pub(crate) fn allow_window_close(&mut self, smoke: bool, cx: &mut Context<Self>) -> bool {
        let s = self;
        if s.session_saving() || s.jobs.device_deleting {
            s.status = "正在更新会话配置，请稍候".into();
            cx.notify();
            false
        } else if s.appearance.saving
            || s.jobs.saving_theme
            || s.jobs.saving_options
            || s.jobs.saving_audio
            || s.jobs.queued_audio
        {
            let msg = "正在保存外观设置，请稍候";
            s.status = msg.into();
            if s.appearance_open() {
                s.appearance.notice = msg.into();
            }
            cx.notify();
            false
        } else if s.jobs.tool_change {
            s.status = "请等待托管工具操作结束".into();
            cx.notify();
            false
        } else if s.layout.saving_layout {
            s.status = "请等待布局保存完成".into();
            cx.notify();
            false
        } else if s.support.downloading() {
            s.status = "更新包正在写入，请稍候".into();
            cx.notify();
            false
        } else if s.jobs.preparing_upload {
            s.status = "正在创建上传快照，请等待完成".into();
            cx.notify();
            false
        } else if s.jobs.copying {
            s.status = "正在另存本地副本，请等待完成".into();
            cx.notify();
            false
        } else if let Some(i) = s.tabs.iter().position(Tab::writing_log) {
            s.reveal_unsaved(i, cx);
            s.status = "会话日志正在写入 · Ctrl+Alt+L 停止记录并等待写入完成".into();
            cx.notify();
            false
        } else if s.jobs.transfers.pending() > 0 {
            s.status = "尚有传输未完成，可在传输队列中取消等待项。".into();
            cx.notify();
            false
        } else if let Some(i) = s.tabs.iter().position(Tab::dirty) {
            s.reveal_unsaved(i, cx);
            s.status = format!(
                "还有未保存的修改。{} 保存，或 {} 后确认放弃。",
                s.keys.hint("Ctrl+S"),
                s.keys.hint("Ctrl+Shift+W")
            );
            cx.notify();
            false
        } else {
            if !smoke && !s.close_drafts(cx) {
                return false;
            }
            if !smoke
                && s.prefs.restore
                && !s.layout.restoring
                && let Err(err) = s.save_resume()
            {
                s.status = format!("自动保存布局失败，原布局已保留。{err}");
                eprintln!("{}", s.status);
            }
            if !smoke && let Err(err) = s.recents.save() {
                eprintln!("未能保存最近记录 · {err}");
            }
            s.audio.shutdown();
            true
        }
    }
}
