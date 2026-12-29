use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Ssh,
    Shell,
    Serial,
    Telnet,
}
impl Kind {
    pub(super) const ALL: [Kind; 4] = [Self::Ssh, Self::Shell, Self::Serial, Self::Telnet];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Ssh => "SSH",
            Self::Shell => "Shell",
            Self::Serial => "串口",
            Self::Telnet => "Telnet",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Address,
    User,
    SshPort,
    Port,
    Baud,
    Host,
    TelnetPort,
    Directory,
    Name,
    Group,
    Description,
    None,
}
impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Address => "SSH 主机",
            Self::User => "登录用户",
            Self::SshPort | Self::TelnetPort => "端口",
            Self::Host => "Telnet 主机",
            Self::Port => "串口",
            Self::Baud => "波特率",
            Self::Directory => "启动目录",
            Self::Description => "描述",
            Self::Name => "会话名称",
            Self::Group => "分组",
            Self::None => "输入",
        }
    }
}
#[derive(Default)]
struct Favorite {
    enabled: bool,
    name: String,
    group: String,
    description: String,
}
#[derive(Clone, PartialEq)]
pub(super) enum Intent {
    List(navigation::List),
    Page(Kind),
    Focus(Field),
    Save,
    Connect,
    Cancel,
    SaveToggle,
    Shell(u8),
    Discover,
    Port(String),
    Terminal(&'static str),
    Timeout(u8),
    Keepalive(u8),
    Alias(String),
    Group(String),
    ChooseDirectory,
    Baud(u32),
    Advanced,
    Data(u8),
    Parity(Parity),
    Stop(StopBits),
    Flow(FlowControl),
    Ending(LineEnding),
    Dtr,
    Rts,
    Echo,
    Reconnect,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Plan {
    Ssh(String),
    Device(Target),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Busy {
    Idle,
    Saving,
    Opening,
}

pub(crate) struct Form {
    pub(crate) kind: Kind,
    pub(crate) error: Option<String>,
    pub(crate) caret: usize,
    pub(crate) selected: bool,
    pub(super) nav: navigation::Navigation,
    pub(super) active: Field,
    pub(super) config: SerialConfig,
    pub(super) shell: u8,
    pub(super) ssh: profiles::SshSettings,
    pub(super) original_ssh: Option<Profile>,
    // The favorites entry point must never connect on an ordinary Enter.
    new_ssh_favorite: bool,
    shell_term: String,
    telnet_term: String,
    pub(super) telnet_timeout: u8,
    pub(super) advanced: bool,
    pub(super) editing: Option<String>,
    pub(super) ports: Option<Result<Vec<ports::Port>, String>>,
    pub(super) scan: Rc<()>,
    pub(super) id: Rc<()>,
    pub(super) directory_picker: Rc<()>,
    pub(super) busy: Busy,
    // An invalid insertion leaves the old text intact. Never submit that
    // text accidentally, even after a focus change or protocol switch.
    rejected: Vec<(Kind, Field, &'static str)>,
    // A hidden protocol never supplies a name/group to another protocol.
    favorites: [Favorite; 4],
    text: [String; 8],
}

impl Form {
    pub(super) fn ssh_favorite(group: Option<String>) -> Self {
        let mut form = Self::new(Kind::Ssh, 1);
        form.new_ssh_favorite = true;
        form.favorites[Kind::Ssh as usize] = Favorite {
            enabled: true,
            group: group.unwrap_or_default(),
            ..Default::default()
        };
        form
    }

    pub(crate) fn save_on_enter(&self) -> bool {
        self.new_ssh_favorite || self.original_ssh.is_some()
    }

    pub(super) fn can_switch_protocol(&self) -> bool {
        self.editing.is_none() && !self.new_ssh_favorite
    }

    pub(super) fn new(kind: Kind, shell: u8) -> Self {
        let mut text = std::array::from_fn(|_| String::new());
        text[Field::TelnetPort as usize] = "23".into();
        text[Field::Baud as usize] = "115200".into();
        let mut form = Self {
            kind,
            shell,
            ssh: Default::default(),
            original_ssh: None,
            new_ssh_favorite: false,
            shell_term: "xterm-256color".into(),
            telnet_term: "xterm-256color".into(),
            telnet_timeout: 10,
            text,
            favorites: Default::default(),
            active: Field::None,
            config: Default::default(),
            advanced: false,
            editing: None,
            error: None,
            caret: 0,
            selected: false,
            ports: None,
            scan: Rc::new(()),
            id: Rc::new(()),
            directory_picker: Rc::new(()),
            nav: Default::default(),
            busy: Busy::Idle,
            rejected: Vec::new(),
        };
        form.active = form.first();
        form
    }
    pub(super) fn from_ssh(item: Profile) -> Self {
        let mut f = Self::new(Kind::Ssh, 1);
        f.editing = Some(item.name.clone());
        f.load_destination(&item.destination);
        f.ssh = item.settings.clone();
        f.favorites[Kind::Ssh as usize] = Favorite {
            enabled: true,
            name: item.name.clone(),
            group: item.group.clone().unwrap_or_default(),
            description: std::mem::take(&mut f.ssh.description),
        };
        f.original_ssh = Some(item);
        f
    }

    pub(super) fn terminal(&self) -> &str {
        if self.kind == Kind::Ssh {
            &self.ssh.terminal
        } else if self.kind == Kind::Telnet {
            &self.telnet_term
        } else {
            &self.shell_term
        }
    }

    fn description(&self) -> String {
        if self.save() {
            self.value(Field::Description).trim().into()
        } else {
            String::new()
        }
    }

    pub(super) fn ssh_settings(&self) -> profiles::SshSettings {
        profiles::SshSettings {
            description: self.description(),
            ..self.ssh.clone()
        }
    }
    pub(super) fn extras(&self) -> devices::Extras {
        let mut extras = devices::Extras {
            description: self.description(),
            ..Default::default()
        };
        if self.kind == Kind::Telnet {
            extras.terminal.clone_from(&self.telnet_term);
            extras.telnet_timeout = self.telnet_timeout;
        }
        if self.kind == Kind::Shell {
            extras.terminal.clone_from(&self.shell_term);
            extras.directory = self.value(Field::Directory).trim().to_owned();
        }
        extras
    }
    pub(super) fn choose_directory(&mut self, value: &mut String, selected: &str) {
        self.change(Intent::Focus(Field::Directory), value);
        self.insert(value, selected);
    }
    #[cfg(test)]
    pub(crate) fn ssh_fixture(error: String) -> Self {
        let mut f = Self::new(Kind::Ssh, 1);
        f.error = Some(error);
        f
    }
    pub(super) fn from_device(device: Device, edit: bool) -> Self {
        let Device {
            name,
            group,
            target,
            extras,
        } = device;
        let mut f = Self::new(
            match &target {
                Target::Serial(_) => Kind::Serial,
                Target::Shell(_) => Kind::Shell,
                Target::Telnet { .. } => Kind::Telnet,
            },
            1,
        );
        match target {
            Target::Serial(config) => {
                f.text[Field::Port as usize] = config.port.clone();
                f.text[Field::Baud as usize] = config.baud.to_string();
                f.config = config;
            }
            Target::Telnet { host, port } => {
                f.text[Field::Host as usize] = host;
                f.text[Field::TelnetPort as usize] = port.to_string();
                f.telnet_term = extras.terminal;
                f.telnet_timeout = extras.telnet_timeout;
            }
            Target::Shell(id) => {
                f.shell = id;
                f.shell_term = extras.terminal;
                f.text[Field::Directory as usize] = extras.directory;
            }
        }
        if edit {
            f.editing = Some(name.clone());
            f.favorites[f.kind as usize] = Favorite {
                enabled: true,
                name,
                group: group.unwrap_or_default(),
                description: extras.description,
            };
            if f.kind == Kind::Shell {
                f.active = Field::Name;
            }
        }
        f
    }
    fn first(&self) -> Field {
        match self.kind {
            Kind::Ssh => Field::Address,
            Kind::Shell if self.save() => Field::Name,
            Kind::Shell => Field::Directory,
            Kind::Serial => Field::Port,
            Kind::Telnet => Field::Host,
        }
    }
    pub(crate) fn is_saving(&self) -> bool {
        self.busy == Busy::Saving
    }
    pub(crate) fn editable(&self) -> bool {
        self.busy == Busy::Idle && self.active != Field::None && self.nav.focus.is_none()
    }
    pub(super) fn save(&self) -> bool {
        self.favorites[self.kind as usize].enabled
    }
    fn blocked(&self) -> Option<String> {
        self.rejected
            .iter()
            .rev()
            .find_map(|&(kind, field, reason)| {
                (kind == self.kind
                    && (self.save()
                        || !matches!(field, Field::Name | Field::Group | Field::Description)))
                .then(|| {
                    format!(
                        "{reason}。请重新输入「{}」或按 Ctrl+U 清空该字段",
                        field.label()
                    )
                })
            })
    }
    pub(super) fn corrected(&mut self, field: Field) {
        self.rejected
            .retain(|&(k, f, _)| k != self.kind || f != field);
        self.error = self.blocked();
    }
    fn reject(&mut self, field: Field, reason: &'static str) {
        self.corrected(field);
        self.rejected.push((self.kind, field, reason));
        self.error = self.blocked();
    }
    pub(super) fn insert(&mut self, current: &mut String, text: &str) {
        if !self.editable() || text.is_empty() {
            return;
        }
        let result = hub::field::insert(current, &mut self.caret, &mut self.selected, text);
        self.corrected(self.active);
        if let Err(reason) = result {
            self.reject(self.active, reason);
        } else if text.len() > 1 {
            self.split_port_paste(current);
        }
    }
    pub(super) fn value(&self, key: Field) -> &str {
        let fav = &self.favorites[self.kind as usize];
        match key {
            Field::Name => &fav.name,
            Field::Group => &fav.group,
            Field::Description => &fav.description,
            Field::None => "",
            f => &self.text[f as usize],
        }
    }
    pub(super) fn display<'a>(&'a self, key: Field, current: &'a str) -> &'a str {
        if self.active == key {
            current
        } else {
            self.value(key)
        }
    }
    pub(super) fn flush(&mut self, current: &str) {
        let fav = &mut self.favorites[self.kind as usize];
        let slot = match self.active {
            Field::Name => &mut fav.name,
            Field::Group => &mut fav.group,
            Field::Description => &mut fav.description,
            Field::None => return,
            f => &mut self.text[f as usize],
        };
        if slot != current {
            current.clone_into(slot);
        }
    }
    fn load_field(&mut self, key: Field, current: &mut String, select: bool) {
        self.active = key;
        self.value(key).clone_into(current);
        self.caret = current.len();
        self.selected = select && !current.is_empty();
    }
    pub(super) fn prompt(mut self) -> Prompt {
        let mut value = String::new();
        self.load_field(self.active, &mut value, false);
        Prompt {
            mode: Mode::Connect(Box::new(self)),
            value,
        }
    }
    pub(super) fn launch_failed(&mut self, current: &mut String, reason: String) {
        self.busy = Busy::Idle;
        let saved = self.editing.is_some();
        if saved && self.kind == Kind::Ssh && self.original_ssh.is_none() {
            // Adding an SSH favorite succeeded. Retrying should only connect,
            // not add the same favorite again. The saved fields remain available.
            self.editing = None;
            self.new_ssh_favorite = false;
            if self.save() {
                self.change(Intent::SaveToggle, current);
            }
        }
        self.error = Some(if saved {
            format!("会话已保存 · {reason}")
        } else {
            reason
        });
    }
    pub(super) fn cycle(&mut self, back: bool, current: &mut String) {
        // Before the first layout, only the protocol's fields are known.
        if !self.nav.order.borrow().is_empty() {
            let active = self.active;
            if let Some(field) = self.nav.step(active, back) {
                self.change(Intent::Focus(field), current);
            }
            return;
        }
        let mut fields = match self.kind {
            Kind::Ssh => vec![Field::Address, Field::User, Field::SshPort],
            Kind::Shell => vec![Field::Directory],
            Kind::Serial => vec![Field::Port, Field::Baud],
            Kind::Telnet => vec![Field::Host, Field::TelnetPort],
        };
        if self.save() {
            fields.extend([Field::Name, Field::Group, Field::Description]);
        }
        if let Some(i) = fields.iter().position(|f| *f == self.active) {
            let n = fields.len();
            self.change(
                Intent::Focus(fields[if back { (i + n - 1) % n } else { (i + 1) % n }]),
                current,
            );
        }
    }
    pub(super) fn change(&mut self, intent: Intent, current: &mut String) {
        if self.busy != Busy::Idle {
            return;
        }
        self.flush(current);
        self.error = None;
        match intent {
            Intent::Focus(f) => self.load_field(f, current, true),
            Intent::Page(k) if self.can_switch_protocol() && k != self.kind => {
                self.kind = k;
                self.load_field(self.first(), current, false);
            }
            Intent::Group(group) if self.save() && self.active == Field::Group => {
                self.favorites[self.kind as usize].group = group;
                self.corrected(Field::Group);
                self.load_field(Field::Group, current, false);
            }
            Intent::SaveToggle if self.can_switch_protocol() => {
                let f = &mut self.favorites[self.kind as usize];
                f.enabled = !f.enabled;
                if f.enabled {
                    self.load_field(Field::Name, current, true)
                } else {
                    self.load_field(self.first(), current, false);
                }
            }
            Intent::Shell(id) => self.shell = id,
            Intent::Terminal(term) if self.kind == Kind::Shell => self.shell_term = term.into(),
            Intent::Terminal(term) if self.kind == Kind::Ssh => self.ssh.terminal = term.into(),
            Intent::Terminal(term) if self.kind == Kind::Telnet => self.telnet_term = term.into(),
            Intent::Timeout(seconds) if self.kind == Kind::Telnet => self.telnet_timeout = seconds,
            Intent::Timeout(seconds) if self.kind == Kind::Ssh => self.ssh.timeout = seconds,
            Intent::Keepalive(seconds) => self.ssh.keepalive = seconds,
            Intent::Alias(destination) if self.kind == Kind::Ssh => {
                self.load_destination(&destination);
                self.load_field(Field::Address, current, false);
            }
            Intent::Port(name) => {
                if let Some(p) = self
                    .ports
                    .as_ref()
                    .and_then(|v| v.as_ref().ok())
                    .and_then(|ports| ports.iter().find(|p| p.name == name))
                {
                    self.text[Field::Port as usize] = p.name.clone();
                    self.corrected(Field::Port);
                    self.load_field(Field::Port, current, true);
                } else {
                    self.reject(Field::Port, "设备列表已变化，请重新选择串口");
                    return;
                }
            }
            Intent::Baud(n) => {
                self.text[Field::Baud as usize] = n.to_string();
                self.corrected(Field::Baud);
                self.load_field(Field::Baud, current, true);
            }
            Intent::Advanced => self.advanced = !self.advanced,
            Intent::Data(bits) => self.config.data_bits = bits,
            Intent::Parity(v) => self.config.parity = v,
            Intent::Stop(v) => self.config.stop_bits = v,
            Intent::Flow(v) => {
                self.config.flow_control = v;
                if v == FlowControl::RtsCts {
                    self.config.rts = false;
                }
            }
            Intent::Ending(v) => self.config.line_ending = v,
            Intent::Dtr => self.config.dtr = !self.config.dtr,
            Intent::Rts if self.config.flow_control != FlowControl::RtsCts => {
                self.config.rts = !self.config.rts
            }
            Intent::Echo => self.config.local_echo = !self.config.local_echo,
            Intent::Reconnect => self.config.auto_reconnect = !self.config.auto_reconnect,
            _ => (),
        }
        self.error = self.blocked();
    }
    // A stored or selected endpoint is already validated. Keep the exact
    // spelling (including brackets and leading zeroes in a port) on edit.
    fn load_destination(&mut self, destination: &str) {
        let [address, user, port] = Self::destination_fields(destination);
        for (key, value) in [
            (Field::Address, address),
            (Field::User, user),
            (Field::SshPort, port),
        ] {
            value.clone_into(&mut self.text[key as usize]);
            self.corrected(key);
        }
    }

    pub(super) fn destination_fields(destination: &str) -> [&str; 3] {
        let (user, rest) = destination.split_once('@').unwrap_or(("", destination));
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') || host.ends_with(']') => (host, port),
            _ => (rest, ""),
        };
        [host, user, port]
    }

    fn ssh(&self) -> Result<String, String> {
        let mut host = self.value(Field::Address).trim().to_owned();
        let user = self.value(Field::User).trim();
        let port = self.value(Field::SshPort).trim();
        if !user.is_empty() {
            if host.contains('@') || user.contains('@') {
                return Err("登录用户只需填写一次".into());
            }
            host = format!("{user}@{host}");
        }
        if !port.is_empty() {
            let (userpart, addr) = host.split_once('@').unwrap_or(("", &host));
            if !port.bytes().all(|b| b.is_ascii_digit()) {
                return Err("SSH 端口应为 1–65535 的整数".into());
            }
            if addr.parse::<std::net::Ipv6Addr>().is_ok() {
                let user = if userpart.is_empty() {
                    String::new()
                } else {
                    format!("{userpart}@")
                };
                host = format!("{user}[{addr}]");
            } else if addr.contains(':') && !addr.ends_with(']') {
                return Err("地址中已带端口，请只填写一次".into());
            }
            host.push(':');
            host.push_str(port);
        }
        self.ssh_settings().command(&host)?;
        Ok(host)
    }
    // A pasted legacy pair must populate both visible controls. Never
    // let a value hidden in the port field override a later baud choice.
    pub(super) fn split_port_paste(&mut self, current: &mut String) {
        if self.active != Field::Port {
            return;
        }
        let mut parts = current.split_ascii_whitespace();
        if let (Some(port), Some(baud), None) = (parts.next(), parts.next(), parts.next())
            && baud.bytes().all(|b| b.is_ascii_digit())
        {
            self.text[Field::Port as usize] = port.into();
            self.text[Field::Baud as usize] = baud.into();
            self.corrected(Field::Baud);
            self.load_field(Field::Port, current, false);
        }
    }
    pub(super) fn plan(&self) -> Result<Plan, String> {
        if let Some(error) = self.blocked() {
            return Err(error);
        }
        let target = match self.kind {
            Kind::Ssh => return self.ssh().map(Plan::Ssh),
            Kind::Shell => {
                if startup::extra_shell(self.shell).is_none() {
                    return Err("未检测到该 Shell，请选择可用程序".into());
                }
                Target::Shell(self.shell)
            }
            Kind::Telnet => {
                let raw = self.value(Field::Host).trim();
                let host = raw
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(raw);
                let port = self.value(Field::TelnetPort).trim();
                if !port.bytes().all(|b| b.is_ascii_digit())
                    || port.parse::<u16>().ok().is_none_or(|n| n == 0)
                {
                    return Err("Telnet 端口应为 1–65535 的整数".into());
                }
                let endpoint = if host.parse::<std::net::Ipv6Addr>().is_ok() {
                    format!("[{host}]:{port}")
                } else {
                    if raw.contains([':', '[', ']']) {
                        return Err("Telnet 主机只填主机名或 IP，端口请单独填写".into());
                    }
                    format!("{raw}:{port}")
                };
                let (host, port) = connect::endpoint(&endpoint)?;
                Terminal::validate_telnet(&host, port)?;
                Target::Telnet { host, port }
            }
            Kind::Serial => {
                let mut config = self.config.clone();
                let port = self.value(Field::Port).trim();
                let baud = self.value(Field::Baud).trim();
                if !baud.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("请检查端口和波特率".into());
                }
                config.port = if cfg!(windows) {
                    port.to_ascii_uppercase()
                } else {
                    port.into()
                };
                config.baud = baud.parse().map_err(|_| "波特率应为 50–12000000 的整数")?;
                config.validate()?;
                Target::Serial(config)
            }
        };
        self.extras().validate(&target)?;
        Ok(Plan::Device(target))
    }
    pub(super) fn identity(&self) -> Result<(String, Option<String>), String> {
        let name = self.value(Field::Name).trim();
        let group = self.value(Field::Group).trim();
        if name.is_empty() {
            return Err("请填写会话名称".into());
        }
        profiles::validate_name(name)?;
        profiles::validate_description(self.value(Field::Description).trim())?;
        if !group.is_empty() {
            profiles::validate_group(group)?;
        }
        Ok((name.into(), (!group.is_empty()).then(|| group.to_owned())))
    }
}

#[cfg(test)]
mod form_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn launch_failed_preserves_existing_ssh_favorite_edit_state() {
        let original = Profile {
            name: "Kernel".into(),
            destination: "dev@builder:2201".into(),
            group: Some("Boards".into()),
            sftp: false,
            settings: profiles::SshSettings {
                terminal: "xterm".into(),
                description: "编译机".into(),
                ..Default::default()
            },
        };
        let updated = Profile {
            name: "Kernel-2".into(),
            destination: "dev@builder:2222".into(),
            ..original.clone()
        };
        let mut f = Form::from_ssh(original);
        let mut current = "2222".to_owned();
        f.editing = Some(updated.name.clone());
        f.original_ssh = Some(updated.clone());
        f.busy = Busy::Saving;

        f.launch_failed(&mut current, "PTY unavailable".into());

        assert!(!f.is_saving());
        assert!(f.save() && f.save_on_enter());
        assert_eq!(f.editing.as_deref(), Some("Kernel-2"));
        assert_eq!(f.original_ssh.as_ref(), Some(&updated));
        assert_eq!(f.error.as_deref(), Some("会话已保存 · PTY unavailable"));
    }
}
