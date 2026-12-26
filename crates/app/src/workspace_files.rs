use super::*;

impl Workspace {
    pub(crate) fn apply_history(&self) {
        for t in &self.tabs {
            if let Content::Shell(s) = &t.content {
                s.term.set_history(self.prefs.history)
            }
        }
    }
    pub(crate) fn integration_status(&self) -> &'static str {
        if let Some(idx) = self.desk_index()
            && let Content::Shell(sh) = &self.tabs[idx].content
        {
            if sh.frame.exited {
                return "SSH 已结束";
            }
            if sh.term.working_directory().is_some() {
                return "已检测到目录报告 · ft 需确认项目";
            }
            return "SSH 未收到目录报告";
        }
        "请在 SSH 终端中启用"
    }
    pub(crate) fn reveal_unsaved(&mut self, index: usize, cx: &mut Context<Self>) {
        // Cancel any outstanding picker without undoing saved preferences.
        if self.appearance_open() {
            self.close_settings(cx);
        }
        self.welcome = None;
        self.select(index);
    }
    pub(crate) fn select(&mut self, index: usize) {
        self.panels.region = focus::Region::Content;
        self.clear_jump_mark();
        if index != self.active {
            self.stop_tail();
            self.dismiss_autocomplete();
        }
        self.board.scroll = None;
        self.paint.bars.hide();
        self.pick_tile(index);
        if index != self.active
            && let Some(Tab {
                content: Content::Shell(sh),
                ..
            }) = self.tabs.get(index)
        {
            // Never replay an OSC sent while this PTY was in the background.
            sh.term.take_open_target();
        }
        self.interaction.link_hover = None;
        self.interaction.terminal_drag = false;
        self.interaction.edit_drag = None;
        self.minimap.drag = false;
        self.minimap.hover = false;
        self.minimap.grab = None;
        self.interaction.crumb_menu = false;
        self.interaction.jump_hint = None;
        self.active = index;
        if !self.panels.sidebar_hidden && self.active_git().is_some() {
            self.reveal_section(Section::Git);
        }
        self.layout.reveal_layout = true;
        self.track_peer();
        self.dismiss();
        self.interaction.selection = None;
        self.prompt = None;
        self.interaction.marked.clear();
        self.status.clear();
    }
    pub(crate) fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_at(path, None, cx);
    }
    pub(crate) fn goto(&mut self, row: Option<usize>) {
        self.focus_local(row.map(|r| project::LocalPosition::caret(r, 0)), None);
    }
    pub(crate) fn focus_local(
        &mut self,
        position: Option<project::LocalPosition>,
        link: Option<usize>,
    ) {
        if let Some(shell) = link {
            self.show_pair(shell);
        }
        self.layout.reveal_layout = true;
        if let Some(position) = position
            && let Content::Code(e) = &mut self.tabs[self.active].content
            && !position.reveal(e, self.grid, &self.prefs)
        {
            self.status = "搜索结果与当前文档不符，请重新搜索".into();
        }
    }
    pub(crate) fn open_at(&mut self, path: PathBuf, row: Option<usize>, cx: &mut Context<Self>) {
        self.open_checked(
            path,
            row.map(|r| project::LocalPosition::caret(r, 0)),
            None,
            cx,
        );
    }
    pub(crate) fn open_checked(
        &mut self,
        path: PathBuf,
        position: Option<project::LocalPosition>,
        project: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.load_position(path, position, project, None, cx)
    }
    pub(crate) fn open_local_position(
        &mut self,
        path: PathBuf,
        line: Option<usize>,
        col: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Content::Shell(sh) = &self.tabs[self.active].content else {
            return;
        };
        let Some(root) = sh.local_root.clone() else {
            return;
        };
        self.load_position(
            path,
            line.map(|n| {
                project::LocalPosition::caret(
                    n.saturating_sub(1),
                    col.unwrap_or(1).saturating_sub(1),
                )
            }),
            None,
            Some(root),
            cx,
        )
    }
    pub(crate) fn load_position(
        &mut self,
        path: PathBuf,
        position: Option<project::LocalPosition>,
        project: Option<PathBuf>,
        linked: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let link = linked.is_some().then_some(self.active);
        let path = if path.is_absolute() {
            path
        } else {
            std::path::absolute(&path).unwrap_or(path)
        };
        let key = layout::local_key(&path);
        if linked.is_none()
            && let Some(i) = self
                .tabs
                .iter()
                .position(|t| t.local_key().as_ref() == Some(&key))
        {
            self.remember_location();
            self.select(i);
            self.focus_local(position, link);
            self.recents.file(&path);
            return;
        }
        let ticket = self.ticket("正在读取文件…");
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    if let Some(root) = &project {
                        forge_project::tree::check_file(root, &p)?;
                    }
                    if let Some(root) = linked {
                        links::load_local(&root, &p)
                    } else {
                        Document::open(&p)
                    }
                })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                match loaded {
                    Ok(doc) => {
                        // Never derive home shortcuts from PTY-reported paths.
                        if link.is_none() {
                            s.recents.file(&path);
                        }
                        let i = s
                            .tabs
                            .iter()
                            .position(|t| t.local_key().as_ref() == Some(&key))
                            .unwrap_or_else(|| {
                                s.tabs.push(Tab::local_document(path, doc));
                                s.tabs.len() - 1
                            });
                        s.remember_location();
                        s.select(i);
                        s.focus_local(position, link);
                    }
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn ask(&mut self, mode: Mode) {
        self.prompt = Some(Prompt {
            mode,
            value: String::new(),
        });
    }
    pub(crate) fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(Prompt { mode, value }) = self.prompt.take() else {
            return;
        };
        match mode {
            Mode::Hub => {
                self.prompt = Some(Prompt { mode, value });
                self.accept_hub(cx);
            }
            Mode::AgentSearch(panel) => self.search_remote(*panel, value, cx),
            Mode::Mkdir(picker) => self.create_directory(*picker, value, cx),
            Mode::Restore(snapshot) => self.restore_layout(*snapshot, cx),
            Mode::Keys | Mode::Appearance => self.close_settings(cx),
            Mode::Switch(index) => self.commit_switcher(&value, index, cx),
            Mode::Publish(review) => self.accept_review(*review, false, cx),
            Mode::Replace(review) => {
                if value == "SAVE" {
                    self.accept_review(*review, true, cx);
                } else {
                    self.status = "未输入 SAVE，未写入远端".into();
                }
            }
            Mode::Intel(request) => self.request_intel(*request, cx),
            Mode::Index(request) => self.run_index(*request, value, cx),
            Mode::GitLink(request) => self.confirm_git_link(*request, cx),
            Mode::DevTools => self.ask(Mode::DevTools),
            Mode::DropUpload(offer) => self.confirm_drop(offer, value, cx),
            Mode::Upload(file, source, picker) => {
                self.picker = Some(*picker);
                self.upload(file, source, cx);
            }
            Mode::AddSftp => self.store_sftp_profile(&value),
            Mode::DeleteProfile => self.profile_list(remote::profiles::remove(&value)),
            Mode::FilterProfiles => self.saved.set_filter(value),
            Mode::ConfirmFollow => self.enable_follow(),
            Mode::RemoteDirectory { host, .. } => self.select_directory(host, value, cx),
            Mode::Browse => self.browse(value, ".".into(), cx),
            Mode::Connect(form) => {
                let save_only = form.save_on_enter();
                self.submit_session(form, value, save_only, cx)
            }
            Mode::Hex {
                owner, generation, ..
            } => self.send_hex(owner, generation, value),
            Mode::SerialTools(_) => {}
            Mode::Search => self.search(value, cx),
            Mode::GitFilter(path) => self.git_filter(path, value, cx),
            Mode::Sftp => self.launch_session(
                format!("SFTP  {value}"),
                remote::sftp(&value),
                Some((value, bridge::Protocol::Sftp)),
                cx,
            ),
            Mode::EnableFt(id) => self.start_ft(id),
            Mode::ConfirmFtProject(request) => self.confirm_ft_project(*request, cx),
            Mode::ReloadLocal(target) => self.reload_local(*target, cx),
            Mode::Paste(paste) => self.confirm_paste(paste, &value),
            Mode::Quick(files) => self.open_quick(files, &value, cx),
            Mode::SerialLog(_) => {}
            Mode::Discard => self.remove(),
        }
    }
    pub(crate) fn remove(&mut self) {
        if !self.tabs.is_empty() {
            self.paint
                .tab_names
                .groups
                .remember(self.active, self.split.as_ref());
            self.paint.tab_names.groups.close(self.active);
            self.tabs.remove(self.active);
        }
        if self.split.is_some() {
            self.detach_pane(true);
        } else {
            self.select(self.active.min(self.tabs.len().saturating_sub(1)));
        }
    }
    pub(crate) fn zoom_pane(&mut self, index: usize, delta: i8, reset: bool) {
        let editor = matches!(
            self.tabs.get(index).map(|t| &t.content),
            Some(Content::Code(_))
        );
        let role = usize::from(editor);
        let base = if reset {
            None
        } else {
            self.layout.split_faces[role]
        };
        let target = if editor {
            &mut self.prefs.ty.editor
        } else {
            &mut self.prefs.ty.terminal
        };
        if reset {
            target.reset_zoom(editor);
        } else {
            if let Some(fitted) = base {
                *target = fitted;
            }
            target.zoom(delta);
        }
        let size = target.size;
        if self.split.is_some() && !self.layout.maximized {
            self.layout.split_zoom_manual[role] = true;
            self.layout.split_faces[role] = None;
        }
        self.layout.reveal_layout = true;
        self.status = if reset {
            format!(
                "{}字号已还原 ({size})",
                if editor { "代码" } else { "终端" }
            )
        } else {
            format!("{}字号 {size}", if editor { "代码" } else { "终端" })
        };
    }

    pub(crate) fn toggle_minimap(&mut self, cx: &mut Context<Self>) {
        self.minimap.hidden = !self.minimap.hidden;
        if self.minimap.hidden {
            self.minimap.drag = false;
            self.minimap.hover = false;
            self.minimap.grab = None;
            self.minimap.rect.set(None);
            self.minimap.layout.set(None);
            self.minimap.cache.clear();
            self.status = "已隐藏代码缩略图 · 按 Ctrl+Shift+M 或点右侧按钮恢复".into();
        } else {
            self.status = "已显示代码缩略图".into();
        }
        cx.notify();
    }
}
