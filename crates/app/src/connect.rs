use super::*;

#[cfg(windows)]
impl Session {
    /// Called only from the active or split pane during Workspace::render.
    /// A terminal canvas retains paint data, never an Rc to this frame.
    pub(crate) fn pull_frame(&mut self) -> bool {
        if !self.term.changed() {
            if let Some(frame) = Rc::get_mut(&mut self.frame) {
                frame.timing = None;
            }
            return false;
        }
        // An external reader may still hold a snapshot (e.g. a test). Rebuild
        // from the live grid in that case, never deep-clone the old frame.
        if Rc::get_mut(&mut self.frame).is_none() {
            self.frame = Rc::default();
        }
        let frame = Rc::get_mut(&mut self.frame).expect("exclusive visible frame");
        self.term.update_frame(frame);
        if let Some(desk) = &mut self.desk {
            desk.check_ft_output(frame);
        }
        true
    }
}

/// Accept one endpoint, never a shell command or configuration flags.
pub(crate) fn endpoint(raw: &str) -> Result<(String, u16), String> {
    let raw = raw.trim();
    let invalid = || "请输入主机、主机:端口或 [IPv6]:端口".to_owned();
    if raw.is_empty() || raw.contains(char::is_whitespace) {
        return Err(invalid());
    }
    if raw.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok((raw.into(), 23));
    }
    let (host, port) = if let Some(v) = raw.strip_prefix('[') {
        let (addr, rest) = v.split_once(']').ok_or_else(invalid)?;
        addr.parse::<std::net::Ipv6Addr>().map_err(|_| invalid())?;
        (
            addr,
            if rest.is_empty() {
                "23"
            } else {
                rest.strip_prefix(':').ok_or_else(invalid)?
            },
        )
    } else {
        let (addr, p) = raw.split_once(':').unwrap_or((raw, "23"));
        if addr.is_empty()
            || !addr
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return Err(invalid());
        }
        (addr, p)
    };
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(invalid)?;
    Ok((host.to_owned(), port))
}
fn decode(raw: &str) -> Result<Vec<u8>, String> {
    if raw.len() > 1024 {
        return Err("HEX 输入上限为 1024 个字符".into());
    }
    let mut digits = raw.bytes().filter(|b| !b.is_ascii_whitespace());
    let mut out = Vec::new();
    let hex = |d: u8| (d as char).to_digit(16).ok_or("需要十六进制数字");
    while let Some(a) = digits.next() {
        let b = digits.next().ok_or("需要偶数个十六进制数字")?;
        out.push((hex(a)? * 16 + hex(b)?) as u8);
    }
    if out.is_empty() {
        return Err("尚未输入字节".into());
    }
    Ok(out)
}
// Bind each PTY and its capabilities to the originating session before handling events.
impl Workspace {
    pub(super) fn launch_local(&mut self, name: &str, spec: CommandSpec, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        self.launch_local_at(name, spec, &cwd, Terminal::DEFAULT_TERM, cx);
    }
    pub(super) fn launch_local_at(
        &mut self,
        name: &str,
        spec: CommandSpec,
        cwd: &std::path::Path,
        term: &str,
        cx: &mut Context<Self>,
    ) {
        // portable-pty falls back to HOME for an invalid cwd. Do not bind
        // links in that shell to a different, missing session directory.
        if !cwd.is_absolute() || !cwd.is_dir() {
            self.status = "本地启动目录不可用，请选择有效的绝对路径".into();
            return;
        }
        let result =
            Terminal::spawn_with_term(&spec.program, &spec.args, cwd, self.grid, term, true);
        let before = self.tabs.len();
        self.attach(name.into(), result, cx);
        if let Some(Tab {
            content: Content::Shell(sh),
            ..
        }) = self.tabs.get_mut(before)
        {
            sh.local_root = Some(cwd.to_owned());
        }
    }
    pub(super) fn mark_local(&mut self, index: usize) {
        if let Some(Tab {
            content: Content::Shell(sh),
            ..
        }) = self.tabs.get_mut(index)
        {
            sh.term.enable_directory_tracking();
            sh.local_root = Some(self.cwd.clone());
        }
    }
    pub(super) fn launch(
        &mut self,
        name: String,
        spec: Result<CommandSpec, String>,
        cx: &mut Context<Self>,
    ) {
        self.launch_session(name, spec, None, cx);
    }
    pub(super) fn launch_session(
        &mut self,
        name: String,
        spec: Result<CommandSpec, String>,
        destination: Option<(String, bridge::Protocol)>,
        cx: &mut Context<Self>,
    ) {
        self.launch_session_with_term(name, spec, destination, Terminal::DEFAULT_TERM, cx);
    }
    fn spawn_session(
        &mut self,
        ssh: bool,
        spec: Result<CommandSpec, String>,
        reconnect: Option<&Connection>,
        term: &str,
    ) -> (Result<Terminal, String>, Option<String>) {
        // Keep the plain SSH spec for reconnect. Re-evaluate the per-host
        // preference each time, without duplicating a remote command.
        let mut ft_warning = None;
        let spec = if ssh && let Some(conn) = reconnect {
            match ft_hosts::Hosts::load() {
                Ok(hosts) => self.ft_hosts = hosts,
                Err(error) => {
                    self.ft_hosts = Default::default();
                    ft_warning = Some(format!("ft 自动加载已停用 · {error}"));
                }
            }
            spec.and_then(|cmd| self.ft_hosts.prepare(&conn.destination, cmd))
                .map(|mut spec| {
                    if smoke::live_ssh_enabled() {
                        spec.args.splice(
                            0..0,
                            [
                                "-oBatchMode=yes",
                                "-oStrictHostKeyChecking=yes",
                                "-oClearAllForwardings=yes",
                                "-oConnectTimeout=6",
                            ]
                            .map(str::to_owned),
                        );
                    }
                    spec
                })
        } else {
            spec
        };
        let bridge_fixture = std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new("--smoke-bridge"))
            && !smoke::live_ssh_enabled();
        let result = spec.and_then(|cmd| {
            if ssh
                && !bridge_fixture
                && let Some(conn) = reconnect
                && let remote::native_ssh::LaunchPlan::Native(cfg) =
                    remote::native_ssh::plan_interactive(&conn.destination, &cmd, term)?
            {
                return remote::native_ssh::connect_terminal(*cfg, self.grid);
            }
            let cwd = self.cwd.as_path();
            // Native CreateProcessW needs a valid local start directory even
            // for SSH/SFTP. Preserve remote reconnect after a local project
            // disappears. launch_local_at still rejects stale local roots.
            #[cfg(windows)]
            let fallback = (reconnect.is_some() && !cwd.is_dir())
                .then(|| std::env::var_os("USERPROFILE").map(std::path::PathBuf::from))
                .flatten()
                .filter(|p| p.is_absolute() && p.is_dir());
            #[cfg(windows)]
            let cwd = fallback.as_deref().unwrap_or(cwd);
            Terminal::spawn_with_term(&cmd.program, &cmd.args, cwd, self.grid, term, ssh)
        });
        (result, ft_warning)
    }
    fn prepare_terminal(&self, term: &Terminal) {
        term.set_history(self.prefs.history);
        term.set_palette(self.theme.palette().terminal());
        if self.prefs.terminal_timestamps {
            let _ = term.enable_session_log();
        }
        term.set_serial_timestamps(self.prefs.terminal_timestamps);
    }
    fn watch_terminal(&self, term: &Terminal, owner: std::rc::Weak<()>, cx: &mut Context<Self>) {
        let wakeups = term.wakeups();
        let results = term.subscribe_results();
        cx.spawn(async move |this, cx| {
            while wakeups.recv().await.is_ok() {
                // Drain coalesced PTY notifications; GPUI schedules the actual presentation.
                while wakeups.try_recv().is_ok() {}
                if this
                    .update(cx, |s, cx| {
                        if let Some(rx) = &results {
                            while let Ok(result) = rx.try_recv() {
                                s.command_finished(&owner, result, cx);
                            }
                        }
                        if let Some(Tab {
                            content: Content::Shell(sh),
                            ..
                        }) = s.tabs.get(s.active)
                            && wakeups.same_channel(&sh.term.wakeups())
                            && let Some(target) = sh.term.take_open_target()
                        {
                            if let Some(d) = s.tabs[s.active].desk_mut() {
                                d.ft_seen = true;
                                d.retry_ft = false;
                            }
                            s.open_hint(target, cx);
                            cx.notify();
                        }
                        for i in s.visible().into_iter().flatten() {
                            if let Some(Tab {
                                content: Content::Shell(sess),
                                ..
                            }) = s.tabs.get_mut(i)
                                && wakeups.same_channel(&sess.term.wakeups())
                                && sess.term.is_dirty()
                            {
                                // Windows leaves dirty set until GPUI renders. More
                                // output before then needs no further wake or snapshot.
                                #[cfg(windows)]
                                sess.term.record_wakeup();
                                #[cfg(not(windows))]
                                if sess.term.changed() {
                                    if i == s.active {
                                        s.interaction.link_hover = None;
                                    }
                                    sess.term.update_frame(Rc::make_mut(&mut sess.frame));
                                    if let Some(d) = &mut sess.desk {
                                        d.check_ft_output(&sess.frame);
                                    }
                                }
                                if let Some(error) = sess.term.take_io_error() {
                                    s.status = error;
                                }
                                cx.notify();
                                // A dirty edge raised after pull_frame runs here
                                // on the foreground executor after WM_PAINT's
                                // ValidateRect. Never invalidate inside render.
                                #[cfg(windows)]
                                s.paint.output_paint.wake();
                                break;
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub(crate) fn reconnect_tab_in_place(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((name, ssh, spec)) = (match self.tabs.get(index) {
            Some(Tab {
                name,
                content: Content::Shell(s),
            }) if s.term.exited() => s
                .reconnect
                .clone()
                .map(|spec| (name.clone(), s.desk.is_some(), spec)),
            _ => None,
        }) else {
            self.status = "仅已断开的 SSH 或 SFTP 标签可重新连接".into();
            return;
        };
        let (result, ft_warning) =
            self.spawn_session(ssh, Ok(spec.command.clone()), Some(&spec), &spec.term);
        let term = match result {
            Ok(term) => term,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        self.prepare_terminal(&term);
        let owner = {
            let Some(Tab {
                content: Content::Shell(session),
                ..
            }) = self.tabs.get_mut(index)
            else {
                return;
            };
            let id = Rc::new(());
            let owner = Rc::downgrade(&id);
            let frame = Rc::new(term.snapshot());
            session.id = id;
            session.log_pending = false;
            session.log_path = None;
            session.diagnostic = None;
            session.timing = Default::default();
            session.term = term;
            session.frame = frame;
            if let Some(desk) = &mut session.desk {
                desk.ft_seen = false;
                desk.missing_ft = false;
                desk.retry_ft = false;
                desk.set_fast_save(self.prefs.fast_save);
            }
            if ssh {
                let _ = session.term.enable_session_log();
                self.logging.apply(session);
            }
            owner
        };
        if index == self.active {
            self.interaction.link_hover = None;
        }
        if let Some(Tab {
            content: Content::Shell(session),
            ..
        }) = self.tabs.get(index)
        {
            self.watch_terminal(&session.term, owner, cx);
        }
        if ssh && index == self.active {
            self.track_peer();
        }
        self.status = ft_warning.unwrap_or_else(|| format!("已重新连接：{name}"));
        #[cfg(windows)]
        self.paint.output_paint.wake();
        cx.notify();
    }
    pub(super) fn launch_session_with_term(
        &mut self,
        name: String,
        spec: Result<CommandSpec, String>,
        destination: Option<(String, bridge::Protocol)>,
        term: &str,
        cx: &mut Context<Self>,
    ) {
        let ssh = matches!(destination, Some((_, bridge::Protocol::Ssh)));
        let reconnect = destination
            .zip(spec.as_ref().ok())
            .map(|((destination, _), command)| Connection {
                destination,
                command: command.clone(),
                term: term.to_owned(),
            });
        let (result, ft_warning) = self.spawn_session(ssh, spec, reconnect.as_ref(), term);
        let before = self.tabs.len();
        self.attach(name, result, cx);
        if let Some(Tab {
            content: Content::Shell(session),
            name,
            ..
        }) = self.tabs.get_mut(before)
        {
            if ssh && let Some(conn) = &reconnect {
                self.hub.expand_for_host(name, &conn.destination);
                self.recents
                    .host(&self.hub.entries, name, &conn.destination);
                let mut desk = bridge::Desk::new(conn.destination.clone());
                desk.set_fast_save(self.prefs.fast_save);
                session.desk = Some(Box::new(desk));
                let _ = session.term.enable_session_log();
                self.logging.apply(session);
            }
            session.reconnect = reconnect;
            if ssh {
                // attach() selects the tab before it has an SSH owner.
                self.track_peer();
            }
            if let Some(warning) = ft_warning {
                self.status = warning;
            } else if ssh
                && self
                    .ft_destination()
                    .is_some_and(|host| self.ft_hosts.should_suggest(host))
            {
                self.suggest_ft(cx);
            }
        }
    }
    pub(super) fn attach(
        &mut self,
        name: String,
        result: Result<Terminal, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Err(e) => self.status = e,
            Ok(term) => {
                self.prepare_terminal(&term);
                let id = Rc::new(());
                let owner = Rc::downgrade(&id);
                let frame = Rc::new(term.snapshot());
                self.tabs.push(Tab {
                    name,
                    content: Content::Shell(Box::new(Session {
                        hex: Default::default(),
                        recall: Default::default(),
                        timing: Default::default(),
                        id,
                        log_pending: false,
                        log_path: None,
                        diagnostic: None,
                        local_root: None,
                        term,
                        frame,
                        desk: None,
                        reconnect: None,
                    })),
                });
                self.select(self.tabs.len() - 1);
                self.configure_log(self.active, cx);
                if let Some(Tab {
                    content: Content::Shell(session),
                    ..
                }) = self.tabs.get(self.active)
                {
                    self.watch_terminal(&session.term, owner, cx);
                }
            }
        }
    }

    pub(super) fn send_hex(
        &mut self,
        owner: std::rc::Weak<()>,
        generation: Option<u64>,
        value: String,
    ) {
        let result = decode(&value).and_then(|data| self.queue_hex(&owner, generation, &data));
        if let Err(error) = result {
            self.prompt = Some(Prompt {
                mode: Mode::Hex {
                    owner,
                    generation,
                    error: Some(error),
                },
                value,
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{decode, endpoint};
    #[test]
    fn valid_endpoint() {
        assert_eq!(endpoint("[::1]:2323").unwrap(), ("::1".into(), 2323));
        assert_eq!(endpoint("board").unwrap().1, 23);
        for bad in ["host:0", "bad name", "h:99999", "x:2:3", "[::]oops"] {
            assert!(endpoint(bad).is_err())
        }
    }
    #[test]
    fn hex_is_atomic() {
        assert_eq!(decode("00 FF 6a").unwrap(), [0, 255, 106]);
        assert_eq!(decode("0D0A 0a 0d 00").unwrap(), [13, 10, 10, 13, 0]);
        assert!(decode("").is_err());
        assert!(decode("0D 0A 00 81 时间").is_err());
        assert!(decode(&"ff".repeat(513)).is_err());
        assert_eq!(decode(&"ff".repeat(512)).unwrap().len(), 512);
        assert!(decode("41 0").is_err());
        assert!(decode("41 zz").is_err());
    }
}
