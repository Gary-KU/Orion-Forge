use super::*;
use form::Busy;
use std::rc::Weak;

enum Saved {
    Ssh(Vec<Profile>),
    Device(devices::Library),
}
impl Workspace {
    pub(crate) fn new_ssh_favorite(&mut self, group: Option<String>, cx: &mut Context<Self>) {
        self.present_form(Form::ssh_favorite(group), cx);
    }

    pub(crate) fn session_saving(&self) -> bool {
        self.discovery().is_some_and(Form::is_saving)
    }
    pub(crate) fn session_open(&self) -> bool {
        matches!(
            self.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Connect(_))
        )
    }
    pub(crate) fn new_session(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let shell = match self.prefs.shell {
            0 if self.powershell => 2,
            0 => 1,
            id => id,
        };
        self.present_form(Form::new(kind, shell), cx)
    }
    fn present_form(&mut self, form: Form, cx: &mut Context<Self>) {
        self.blur_drawer_filter();
        self.interaction.marked.clear();
        let scan = form.kind == Kind::Serial;
        self.prompt = Some(form.prompt());
        if scan {
            self.discover_ports(cx)
        }
        cx.notify();
    }
    pub(crate) fn edit_ssh_favorite(&mut self, item: Profile, cx: &mut Context<Self>) {
        if !item.sftp && self.prompt.is_none() && self.picker.is_none() {
            self.present_form(Form::from_ssh(item), cx);
        }
    }

    pub(crate) fn edit_device(&mut self, device: Device, cx: &mut Context<Self>) {
        self.present_form(Form::from_device(device, true), cx)
    }
    pub(crate) fn connect_device(&mut self, device: Device, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.picker.is_some() || self.welcome.is_some() {
            return;
        }
        if let Err(error) = device.validate() {
            self.status = error;
            cx.notify();
            return;
        }
        let form = Form::from_device(device.clone(), false);
        self.prompt = Some(form.prompt());
        self.launch_plan(Plan::Device(device.target), Some(device.name), cx);
    }
    fn discovery(&self) -> Option<&Form> {
        let Mode::Connect(f) = &self.prompt.as_ref()?.mode else {
            return None;
        };
        Some(f)
    }
    fn discover_ports(&mut self, cx: &mut Context<Self>) {
        let Some(Prompt {
            mode: Mode::Connect(form),
            ..
        }) = &mut self.prompt
        else {
            return;
        };
        form.scan = Rc::new(());
        let ticket = Rc::downgrade(&form.scan);
        // One outstanding scan per sheet. Closing or switching pages drops
        // this ticket. An unchanged snapshot never requests a frame.
        cx.spawn(async move |this, cx| {
            while ticket.strong_count() > 0 {
                let rows = cx
                    .background_executor()
                    .spawn(async { ports::discover() })
                    .await;
                if ticket.strong_count() == 0 {
                    break;
                }
                let keep = this.update(cx, |s, cx| {
                    let Some(Prompt {
                        mode: Mode::Connect(f),
                        ..
                    }) = &mut s.prompt
                    else {
                        return false;
                    };
                    if f.kind != Kind::Serial || !ticket.ptr_eq(&Rc::downgrade(&f.scan)) {
                        return false;
                    }
                    if f.ports.as_ref() != Some(&rows) {
                        f.ports = Some(rows);
                        cx.notify();
                    }
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1500))
                    .await;
            }
        })
        .detach();
    }

    fn choose_shell_directory(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.discovery().filter(|f| f.kind == Kind::Shell) else {
            return;
        };
        let ticket = Rc::downgrade(&f.id);
        let pending = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择 Shell 启动目录".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match pending.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    layout::ordinary(&paths[0]).map(str::to_owned)
                }
                Ok(Ok(_)) => return,
                _ => Err("无法选择启动目录".into()),
            };
            let _ = this.update(cx, |s, cx| {
                if !s.same_form(&ticket) {
                    return;
                }
                if let Some(Prompt {
                    mode: Mode::Connect(f),
                    value,
                }) = &mut s.prompt
                    && f.kind == Kind::Shell
                    && f.busy == Busy::Idle
                {
                    match result {
                        Ok(dir) => f.choose_directory(value, &dir),
                        Err(reason) => f.error = Some(reason),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(crate) fn session_insert(&mut self, text: &str) -> bool {
        let Some(Prompt {
            mode: Mode::Connect(form),
            value,
        }) = &mut self.prompt
        else {
            return false;
        };
        form.insert(value, text);
        true
    }
    pub(crate) fn session_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(Prompt {
            mode: Mode::Connect(form),
            value,
        }) = &mut self.prompt
        else {
            return false;
        };
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if !self.interaction.marked.is_empty() {
            if k == "escape" {
                self.interaction.marked.clear();
                cx.notify();
                cx.stop_propagation();
            }
            return true;
        }
        match k {
            "escape" => self.session_action(Intent::Cancel, cx),
            "enter" | "space" if form.nav.focus.is_some() && !event.is_held && !m.modified() => {
                if let Some(intent) = form.nav.selected() {
                    self.session_action(intent, cx);
                }
            }
            "enter" if !event.is_held && !m.modified() => {
                let intent = if form.save_on_enter() {
                    Intent::Save
                } else {
                    Intent::Connect
                };
                self.session_action(intent, cx)
            }
            "s" if m.secondary() && !m.alt && !event.is_held && form.save() => {
                self.session_action(Intent::Save, cx)
            }
            "tab" if m.control && !m.alt && !m.platform && form.can_switch_protocol() => {
                let i = form.kind as usize;
                let n = Kind::ALL.len();
                self.session_action(
                    Intent::Page(Kind::ALL[(i + if m.shift { n - 1 } else { 1 }) % n]),
                    cx,
                );
            }
            "tab" if form.busy == Busy::Idle && !m.control && !m.alt && !m.platform => {
                form.cycle(m.shift, value)
            }
            "up" | "down" | "home" | "end"
                if form.busy == Busy::Idle && !m.modified() && form.nav.move_row(k) => {}
            "up" | "down" | "left" | "right"
                if form.busy == Busy::Idle && !m.modified() && form.nav.focus.is_some() =>
            {
                form.cycle(matches!(k, "left" | "up"), value)
            }
            "v" if m.secondary() && !m.alt && form.editable() => self.paste(cx),
            "a" if m.secondary() && form.editable() => {
                form.selected = !value.is_empty();
                form.caret = value.len();
            }
            "u" if m.control && form.editable() => {
                value.clear();
                form.caret = 0;
                form.selected = false;
                form.corrected(form.active);
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" if form.editable() => {
                let before = value.len();
                hub::field::edit(value, &mut form.caret, &mut form.selected, k);
                if before != value.len() {
                    form.corrected(form.active);
                }
            }
            _ => return true,
        }
        cx.notify();
        cx.stop_propagation();
        true
    }
    pub(super) fn session_action(&mut self, intent: Intent, cx: &mut Context<Self>) {
        let Some(Prompt {
            mode: Mode::Connect(form),
            value,
        }) = &mut self.prompt
        else {
            return;
        };
        if form.is_saving() {
            return;
        }
        if matches!(intent, Intent::Cancel) {
            self.prompt = None;
            self.interaction.marked.clear();
            cx.notify();
            return;
        }
        if form.busy != Busy::Idle || !self.interaction.marked.is_empty() {
            return;
        }
        if matches!(
            intent,
            Intent::Page(_)
                | Intent::Focus(_)
                | Intent::Connect
                | Intent::Save
                | Intent::Alias(_)
                | Intent::Port(_)
                | Intent::Group(_)
                | Intent::SaveToggle
                | Intent::Baud(_)
                | Intent::ChooseDirectory
        ) {
            form.nav.focus = None;
            form.nav.order.borrow_mut().clear();
            form.nav.reveal.set(true);
        }
        match intent {
            Intent::Connect | Intent::Save => {
                if let Some(Prompt {
                    mode: Mode::Connect(f),
                    value,
                }) = self.prompt.take()
                {
                    self.submit_session(f, value, matches!(intent, Intent::Save), cx);
                }
            }
            Intent::Discover => self.discover_ports(cx),
            Intent::ChooseDirectory => self.choose_shell_directory(cx),
            _ => {
                let before = form.kind;
                form.change(intent, value);
                if before == Kind::Serial && form.kind != Kind::Serial {
                    form.scan = Rc::new(());
                }
                if before != form.kind && form.kind == Kind::Serial {
                    self.discover_ports(cx)
                }
            }
        }
        cx.notify();
    }

    // Preserve field contents and focus after validation and I/O errors.
    pub(crate) fn submit_session(
        &mut self,
        mut form: Box<Form>,
        value: String,
        save_only: bool,
        cx: &mut Context<Self>,
    ) {
        form.flush(&value);
        let saving = form.save();
        let ready = form.busy == Busy::Idle && (!save_only || saving);
        self.prompt = Some(Prompt {
            mode: Mode::Connect(form),
            value,
        });
        if !ready {
            return;
        }
        if let Err(e) = self.prepare_session(saving, save_only, cx) {
            self.session_error(e);
        }
    }
    fn session_error(&mut self, e: String) {
        if let Some(Prompt {
            mode: Mode::Connect(f),
            ..
        }) = &mut self.prompt
        {
            f.error = Some(e);
            f.busy = Busy::Idle;
        }
    }
    fn prepare_session(
        &mut self,
        saving: bool,
        save_only: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let form = self.discovery().ok_or("窗口已关闭")?;
        let plan = form.plan()?;
        if !saving {
            self.launch_plan(plan, None, cx);
            return Ok(());
        }
        if !self.can_edit_device() {
            return Err("请等待上一次设备操作完成".into());
        }
        let (name, group) = form.identity()?;
        let old = form.editing.clone();
        let original_ssh = form.original_ssh.clone();
        let settings = form.ssh_settings();
        let extras = form.extras();
        let id = Rc::downgrade(&form.id);
        let title = name.clone();
        let target = plan.clone();
        let mut library = self.devices.clone();
        let work = cx.background_executor().spawn(async move {
            match target {
                Plan::Ssh(destination) => {
                    let item = Profile {
                        name,
                        destination,
                        group,
                        sftp: false,
                        settings,
                    };
                    match original_ssh {
                        Some(old) => profiles::replace(&old, item),
                        None => profiles::add(item),
                    }
                    .map(Saved::Ssh)
                }
                Plan::Device(target) => {
                    library.save(
                        old.as_deref(),
                        Device {
                            name,
                            group,
                            target,
                            extras,
                        },
                    )?;
                    Ok(Saved::Device(library))
                }
            }
        });
        if let Some(Prompt {
            mode: Mode::Connect(f),
            ..
        }) = &mut self.prompt
        {
            f.busy = Busy::Saving;
            f.error = None;
        }
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            let _ = this.update(cx, |s, cx| {
                let current = s.same_form(&id);
                match saved {
                    Ok(result) => {
                        match result {
                            Saved::Ssh(items) => s.saved.install(items),
                            Saved::Device(library) => s.devices = library,
                        }
                        if current {
                            if save_only {
                                s.prompt = None;
                                s.status = format!("已保存会话 · {title}");
                            } else {
                                if let Some(Prompt {
                                    mode: Mode::Connect(f),
                                    ..
                                }) = &mut s.prompt
                                {
                                    f.editing = Some(title.clone());
                                }
                                s.launch_plan(plan, Some(title), cx);
                            }
                        }
                    }
                    Err(e) if current => s.session_error(e),
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
    pub(super) fn same_form(&self, id: &Weak<()>) -> bool {
        self.discovery()
            .is_some_and(|f| id.ptr_eq(&Rc::downgrade(&f.id)))
    }
    // SSH and local PTY creation is synchronous. Preserve the dialog only
    // when spawning the process itself fails. A live SSH tab owns login errors.
    pub(super) fn launch_from_form(&mut self, start: impl FnOnce(&mut Self)) {
        let prompt = self.prompt.take();
        let count = self.tabs.len();
        start(self);
        if self.tabs.len() == count && self.prompt.is_none() {
            self.prompt = prompt;
            if let Some(Prompt {
                mode: Mode::Connect(form),
                value,
            }) = &mut self.prompt
            {
                form.launch_failed(value, self.status.clone());
            }
        }
    }
    fn launch_plan(&mut self, plan: Plan, label: Option<String>, cx: &mut Context<Self>) {
        match plan {
            Plan::Ssh(destination) => {
                let Some(f) = self.discovery() else {
                    return;
                };
                let settings = f.ssh_settings();
                let command = settings.command(&destination);
                self.launch_from_form(|s| {
                    s.launch_session_with_term(
                        label.unwrap_or_else(|| format!("SSH  {destination}")),
                        command,
                        Some((destination, bridge::Protocol::Ssh)),
                        &settings.terminal,
                        cx,
                    )
                });
            }
            Plan::Device(Target::Shell(id)) => {
                let Some((name, cmd)) = startup::extra_shell(id) else {
                    self.session_error("本机没有该 Shell，请重新选择".into());
                    cx.notify();
                    return;
                };
                let Some(f) = self.discovery() else {
                    return;
                };
                let extras = f.extras();
                let cwd = if extras.directory.is_empty() {
                    self.cwd.clone()
                } else {
                    let path = PathBuf::from(&extras.directory);
                    if let Err(e) = layout::check_directory(&path) {
                        self.session_error(format!("启动目录不可用 · {e}"));
                        return;
                    }
                    path
                };
                self.launch_from_form(|s| {
                    s.launch_local_at(
                        label.as_deref().unwrap_or(name),
                        cmd,
                        &cwd,
                        &extras.terminal,
                        cx,
                    )
                });
            }
            Plan::Device(target) => {
                let Some(Prompt {
                    mode: Mode::Connect(form),
                    ..
                }) = &mut self.prompt
                else {
                    return;
                };
                form.busy = Busy::Opening;
                form.error = None;
                let id = Rc::downgrade(&form.id);
                let (cols, rows) = self.grid;
                let extras = form.extras();
                let name = label.unwrap_or_else(|| match &target {
                    Target::Serial(config) => format!("{} {}", config.port, config.baud),
                    Target::Telnet { host, port } => format!("Telnet  {host}:{port}"),
                    Target::Shell(_) => unreachable!(),
                });
                let work = cx.background_executor().spawn(async move {
                    match target {
                        Target::Serial(config) => Terminal::open_serial(config, cols, rows),
                        Target::Telnet { host, port } => Terminal::telnet_with_options(
                            &host,
                            port,
                            cols,
                            rows,
                            &extras.terminal,
                            extras.telnet_timeout,
                        ),
                        Target::Shell(_) => unreachable!(),
                    }
                });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |s, cx| {
                        if !s.same_form(&id) {
                            return;
                        }
                        match result {
                            Ok(terminal) => {
                                s.prompt = None;
                                s.attach(name, Ok(terminal), cx);
                            }
                            Err(e) => {
                                let saved = s.discovery().is_some_and(|f| f.editing.is_some());
                                s.session_error(if saved {
                                    format!("会话已保存 · {e}")
                                } else {
                                    e
                                });
                                if s.discovery()
                                    .is_some_and(|f| f.kind == Kind::Serial && f.ports.is_none())
                                {
                                    s.discover_ports(cx)
                                }
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }
}
