use super::*;
use form::Busy;
use std::rc::Weak;

enum Saved {
    Ssh {
        items: Vec<Profile>,
        saved: Profile,
        previous: Option<Profile>,
    },
    Device(devices::Library),
}

fn ssh_title_matches(name: &str, destination: Option<&str>, previous: &Profile) -> bool {
    destination == Some(previous.destination.as_str())
        && (name == previous.name
            || name == previous.destination
            || name == format!("SSH  {}", previous.destination))
}

fn sync_ssh_tab_titles(tabs: &mut [Tab], previous: &Profile, updated: &Profile) {
    if previous.name == updated.name {
        return;
    }
    for tab in tabs {
        let Content::Shell(sh) = &tab.content else {
            continue;
        };
        if sh.desk.is_none() {
            continue;
        }
        let destination = sh
            .reconnect
            .as_ref()
            .map(|c| c.destination.as_str())
            .or_else(|| sh.desk.as_ref().map(|d| d.host.as_str()));
        if ssh_title_matches(&tab.name, destination, previous) {
            tab.name.clone_from(&updated.name);
        }
    }
}

fn infer_error_field(form: &Form, error: &str, from_identity: bool) -> Option<Field> {
    for field in [
        Field::Address,
        Field::User,
        Field::SshPort,
        Field::Host,
        Field::TelnetPort,
        Field::Port,
        Field::Baud,
        Field::Directory,
        Field::Name,
        Field::Group,
        Field::Description,
    ] {
        let tag = match field {
            Field::Address => "「SSH 主机」",
            Field::User => "「登录用户」",
            Field::SshPort if form.kind == Kind::Ssh => "「端口」",
            Field::TelnetPort if form.kind == Kind::Telnet => "「端口」",
            Field::Host => "「Telnet 主机」",
            Field::Port => "「串口」",
            Field::Baud => "「波特率」",
            Field::Directory => "「启动目录」",
            Field::Name => "「会话名称」",
            Field::Group => "「分组」",
            Field::Description => "「描述」",
            _ => continue,
        };
        if error.contains(tag) {
            return Some(field);
        }
    }
    if from_identity {
        let name = form.value(Field::Name).trim();
        if name.is_empty() || profiles::validate_name(name).is_err() {
            return Some(Field::Name);
        }
        if profiles::validate_description(form.value(Field::Description).trim()).is_err() {
            return Some(Field::Description);
        }
        let group = form.value(Field::Group).trim();
        if !group.is_empty() && profiles::validate_group(group).is_err() {
            return Some(Field::Group);
        }
        return Some(Field::Name);
    }
    match form.kind {
        Kind::Ssh => {
            let host = form.value(Field::Address).trim();
            let user = form.value(Field::User).trim();
            let port = form.value(Field::SshPort).trim();
            if error.contains("用户") || (!user.is_empty() && user.contains('@')) {
                Some(Field::User)
            } else if error.contains("端口")
                || (!port.is_empty()
                    && (!port.bytes().all(|b| b.is_ascii_digit())
                        || port.parse::<u16>().ok().is_none_or(|n| n == 0)))
            {
                Some(Field::SshPort)
            } else if host.is_empty() || !error.contains("窗口") {
                Some(Field::Address)
            } else {
                None
            }
        }
        Kind::Telnet => {
            let port = form.value(Field::TelnetPort).trim();
            if (error.contains("端口") && !error.contains("主机"))
                || !port.bytes().all(|b| b.is_ascii_digit())
                || port.parse::<u16>().ok().is_none_or(|n| n == 0)
            {
                Some(Field::TelnetPort)
            } else {
                Some(Field::Host)
            }
        }
        Kind::Serial => {
            let port = form.value(Field::Port).trim();
            let baud = form.value(Field::Baud).trim();
            if port.is_empty() {
                Some(Field::Port)
            } else if error.contains("波特率")
                || !baud.bytes().all(|b| b.is_ascii_digit())
                || baud
                    .parse::<u32>()
                    .ok()
                    .is_none_or(|n| !(50..=12_000_000).contains(&n))
            {
                Some(Field::Baud)
            } else {
                Some(Field::Port)
            }
        }
        Kind::Shell => {
            (error.contains("目录") || error.contains("路径")).then_some(Field::Directory)
        }
    }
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
        let Some(f) = self
            .discovery()
            .filter(|f| f.kind == Kind::Shell && f.busy == Busy::Idle)
        else {
            return;
        };
        if Rc::strong_count(&f.directory_picker) > 1 {
            return;
        }
        let guard = Rc::clone(&f.directory_picker);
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
            drop(guard);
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
        if form.error.is_some() {
            form.nav.error_field = Some((form.kind, form.active));
        } else if form.nav.error_field == Some((form.kind, form.active)) {
            form.nav.error_field = None;
        }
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
                if form.nav.order.borrow().is_empty() && form.nav.focus.is_some() {
                    form.nav.focus = None;
                    form.nav.reveal.set(true);
                } else {
                    form.cycle(m.shift, value);
                }
            }
            "up" | "down" | "home" | "end"
                if form.busy == Busy::Idle && !m.modified() && form.nav.move_row(k) => {}
            "left" | "right"
                if form.busy == Busy::Idle && !m.modified() && form.nav.focus.is_some() =>
            {
                let back = k == "left";
                if let Some(next) = form.nav.step_group(back, form.can_switch_protocol()) {
                    self.apply_group_step(next, cx);
                } else {
                    form.cycle(back, value);
                }
            }
            "up" | "down"
                if form.busy == Busy::Idle && !m.modified() && form.nav.focus.is_some() =>
            {
                form.cycle(k == "up", value)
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
                if form.error.is_none() && form.nav.error_field == Some((form.kind, form.active)) {
                    form.nav.error_field = None;
                }
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" if form.editable() => {
                let before = value.len();
                hub::field::edit(value, &mut form.caret, &mut form.selected, k);
                if before != value.len() {
                    form.corrected(form.active);
                    if form.error.is_none()
                        && form.nav.error_field == Some((form.kind, form.active))
                    {
                        form.nav.error_field = None;
                    }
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
                let is_port = matches!(intent, Intent::Port(_));
                form.change(intent, value);
                if form.error.is_none() {
                    form.nav.error_field = None;
                } else if is_port {
                    form.nav.error_field = Some((form.kind, Field::Port));
                }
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

    fn apply_group_step(&mut self, next: Intent, cx: &mut Context<Self>) {
        if matches!(next, Intent::Page(_)) {
            self.session_action(next.clone(), cx);
            if let Some(Prompt {
                mode: Mode::Connect(form),
                ..
            }) = &mut self.prompt
                && form.busy == Busy::Idle
            {
                form.nav.focus = Some(next);
                form.nav.reveal.set(true);
            }
            return;
        }
        if let Some(Prompt {
            mode: Mode::Connect(form),
            value,
        }) = &mut self.prompt
            && form.busy == Busy::Idle
        {
            form.change(next.clone(), value);
            if form.error.is_none() {
                form.nav.error_field = None;
            }
            form.nav.focus = Some(next);
            form.nav.reveal.set(true);
        }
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
        if let Err((e, field)) = self.prepare_session(saving, save_only, cx) {
            self.session_error_at(e, field);
        }
    }
    fn session_error(&mut self, e: String) {
        self.session_error_at(e, None);
    }
    fn session_error_at(&mut self, e: String, field: Option<Field>) {
        if let Some(Prompt {
            mode: Mode::Connect(f),
            value,
        }) = &mut self.prompt
        {
            f.busy = Busy::Idle;
            if let Some(target) = field {
                if f.active != target || f.nav.focus.is_some() {
                    f.change(Intent::Focus(target), value);
                }
                f.nav.focus = None;
                f.nav.error_field = Some((f.kind, target));
                f.nav.reveal.set(true);
            } else {
                f.nav.error_field = None;
            }
            f.error = Some(e);
        }
    }
    fn prepare_session(
        &mut self,
        saving: bool,
        save_only: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), (String, Option<Field>)> {
        let form = self
            .discovery()
            .ok_or_else(|| ("窗口已关闭".into(), None))?;
        let plan = form.plan().map_err(|e| {
            let field = infer_error_field(form, &e, false);
            (e, field)
        })?;
        if !saving {
            self.launch_plan(plan, None, cx);
            return Ok(());
        }
        if !self.can_edit_device() {
            return Err(("请等待上一次设备操作完成".into(), None));
        }
        let (name, group) = form.identity().map_err(|e| {
            let field = infer_error_field(form, &e, true);
            (e, field)
        })?;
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
                    let saved = item.clone();
                    let previous = original_ssh;
                    match &previous {
                        Some(old) => profiles::replace(old, item),
                        None => profiles::add(item),
                    }
                    .map(|items| Saved::Ssh {
                        items,
                        saved,
                        previous,
                    })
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
            f.nav.error_field = None;
        }
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            let _ = this.update(cx, |s, cx| {
                let current = s.same_form(&id);
                match saved {
                    Ok(result) => {
                        let saved_ssh = match result {
                            Saved::Ssh {
                                items,
                                saved,
                                previous,
                            } => {
                                s.saved.install(items);
                                if let Some(previous) = &previous {
                                    sync_ssh_tab_titles(&mut s.tabs, previous, &saved);
                                }
                                Some(saved)
                            }
                            Saved::Device(library) => {
                                s.devices = library;
                                None
                            }
                        };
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
                                    if f.original_ssh.is_some()
                                        && let Some(saved_item) = saved_ssh
                                    {
                                        f.original_ssh = Some(saved_item);
                                    }
                                }
                                s.launch_plan(plan, Some(title), cx);
                            }
                        }
                    }
                    Err(e) if current => {
                        let field =
                            (e.contains("名称") || e.contains("同名") || e.contains("已存在"))
                                .then_some(Field::Name);
                        s.session_error_at(e, field);
                    }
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
                        self.session_error_at(
                            format!("启动目录不可用 · {e}"),
                            Some(Field::Directory),
                        );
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
                form.nav.error_field = None;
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

#[cfg(test)]
mod tests {
    use super::ssh_title_matches;
    use forge_remote::profiles::Profile;

    fn profile(name: &str, destination: &str) -> Profile {
        Profile {
            name: name.into(),
            destination: destination.into(),
            group: None,
            sftp: false,
            settings: Default::default(),
        }
    }

    #[test]
    fn ssh_title_matches_only_old_name_or_destination_on_same_host() {
        let old = profile("Kernel", "dev@builder:2201");
        assert!(ssh_title_matches("Kernel", Some("dev@builder:2201"), &old));
        assert!(ssh_title_matches(
            "dev@builder:2201",
            Some("dev@builder:2201"),
            &old
        ));
        assert!(ssh_title_matches(
            "SSH  dev@builder:2201",
            Some("dev@builder:2201"),
            &old
        ));
        assert!(!ssh_title_matches("Kernel", Some("dev@other:2201"), &old));
        assert!(!ssh_title_matches("Kernel", None, &old));
        assert!(!ssh_title_matches(
            "SFTP  dev@builder:2201",
            Some("dev@builder:2201"),
            &old
        ));
    }
}
