#[cfg(not(windows))]
use portable_pty::{CommandBuilder, native_pty_system};
use std::{io::Write, path::Path};

use super::{
    Arc, AtomicUsize, ChildKiller, Input, MasterPty, Mutex, Ordering, Processor, RemoteControl,
    RemoteInput, RemoteOutput, Screen, SerialConfig, SerialControl, SerialLog, SerialState, Size,
    Terminal, cwd, remote_io, sync_channel, telnet, thread,
};
#[cfg(windows)]
use super::win_pty;

/// Adapts a local PTY child killer into [`RemoteControl`] so
/// [`Terminal::disconnect`] and [`Drop`] share one non-blocking teardown slot
/// without changing the `Terminal` struct layout.
struct LocalChildControl {
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    killer: Mutex<Option<Box<dyn ChildKiller + Send + Sync>>>,
}

impl RemoteControl for LocalChildControl {
    fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
        Ok(())
    }

    fn close(&self) {
        if self.master.lock().is_none() {
            return;
        }
        let killer = self.killer.lock().take();
        if let Some(mut killer) = killer {
            let _ = killer.kill();
        }
    }
}

impl Terminal {
    pub fn is_telnet(&self) -> bool {
        self.screen.socket.is_some()
    }

    /// Plaintext Telnet. DNS resolution and connection run on the caller's thread.
    pub fn telnet(host: &str, port: u16, cols: u16, rows: u16) -> Result<Self, String> {
        telnet::open(
            host,
            port,
            Size::bounded(cols, rows),
            telnet::Options::LEGACY,
        )
    }

    /// Plaintext Telnet with an explicit RFC 1091 terminal type. The timeout
    /// in seconds covers TCP connection attempts after hostname resolution.
    pub fn telnet_with_options(
        host: &str,
        port: u16,
        cols: u16,
        rows: u16,
        terminal: &str,
        timeout: u8,
    ) -> Result<Self, String> {
        let options = telnet::Options::new(terminal, timeout)?;
        telnet::open(host, port, Size::bounded(cols, rows), options)
    }

    pub fn serial(port: &str, baud: u32, cols: u16, rows: u16) -> Result<Self, String> {
        Self::open_serial(
            SerialConfig {
                port: port.into(),
                baud,
                ..Default::default()
            },
            cols,
            rows,
        )
    }

    pub fn serial_log(&self) -> Option<SerialLog> {
        self.screen.serial.get().map(|link| link.log.clone())
    }

    pub fn serial_recording(&self) -> bool {
        self.screen
            .serial
            .get()
            .is_some_and(|link| link.log.recording())
    }

    /// PTYs only acquire a bounded receive history on explicit request.
    /// Serial ports already have a tap so boot output is available immediately.
    pub fn session_log(&self) -> Option<SerialLog> {
        self.screen.log().cloned()
    }

    pub fn enable_session_log(&self) -> SerialLog {
        let log = self.screen.log().unwrap_or_else(|| {
            self.screen
                .ssh_log
                .get_or_init(|| SerialLog::ssh(Arc::downgrade(&self.screen)))
        });
        if self.exited() {
            log.finish();
        }
        log.clone()
    }

    pub const DEFAULT_TERM: &'static str = "xterm-256color";
    pub const TERM_NAMES: [&'static str; 3] = [Self::DEFAULT_TERM, "xterm", "vt100"];

    pub fn spawn(
        program: &str,
        args: &[String],
        cwd: &Path,
        cols: u16,
        rows: u16,
    ) -> Result<Self, String> {
        Self::spawn_with_term(program, args, cwd, (cols, rows), Self::DEFAULT_TERM, false)
    }

    /// Opt in before the reader starts, so an SSH login prompt cannot race the observer.
    pub fn spawn_with_directory_tracking(
        program: &str,
        args: &[String],
        cwd: &Path,
        cols: u16,
        rows: u16,
    ) -> Result<Self, String> {
        Self::spawn_with_term(program, args, cwd, (cols, rows), Self::DEFAULT_TERM, true)
    }

    /// Set TERM only for this child. Directory tracking must be enabled
    /// before the PTY reader can observe the first prompt.
    pub fn spawn_with_term(
        program: &str,
        args: &[String],
        cwd: &Path,
        grid: (u16, u16),
        term: &str,
        track: bool,
    ) -> Result<Self, String> {
        if !Self::TERM_NAMES.contains(&term) {
            return Err("不支持的 TERM 类型".into());
        }
        let size = Size::bounded(grid.0, grid.1);
        #[cfg(windows)]
        let master = win_pty::Master::open(size.pty()).map_err(|e| e.to_string())?;
        #[cfg(not(windows))]
        let (master, slave) = {
            let pair = native_pty_system()
                .openpty(size.pty())
                .map_err(|e| e.to_string())?;
            (pair.master, pair.slave)
        };
        let reader = master.try_clone_reader().map_err(|e| e.to_string())?;
        let mut writer = master.take_writer().map_err(|e| e.to_string())?;
        let (sender, rx) = sync_channel::<Vec<u8>>(128);
        let pending = Arc::new(AtomicUsize::new(0));
        let input = Input {
            sender,
            pending: pending.clone(),
        };
        let (notify, wakeups) = async_channel::bounded(1);
        let screen = Screen::new(size, &input, notify);
        if track {
            screen.shell.get_or_init(Default::default);
        }
        let outgoing = Arc::downgrade(&screen);
        let stream = screen.clone();
        #[cfg(windows)]
        let wake_writer = input.sender.clone();
        thread::Builder::new()
            .name("pty-read".into())
            .spawn(move || {
                #[cfg(windows)]
                {
                    stream.read_pty(reader);
                    // Keeping an exited tab preserves its Input sender. Release
                    // the sleeping writer on EOF anyway. A full queue already
                    // guarantees the receiver will observe the exit flag.
                    let _ = wake_writer.try_send(Vec::new());
                }
                #[cfg(not(windows))]
                stream.read(reader, true);
            })
            .map_err(|e| e.to_string())?;
        thread::Builder::new()
            .name("pty-write".into())
            .spawn(move || {
                for data in rx {
                    pending.fetch_sub(data.len(), Ordering::Relaxed);
                    #[cfg(windows)]
                    if outgoing
                        .upgrade()
                        .is_none_or(|s| s.exited.load(Ordering::Acquire))
                    {
                        break;
                    }
                    if writer
                        .write_all(&data)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        if let Some(screen) = outgoing.upgrade() {
                            screen.write_failed();
                        }
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        #[cfg(windows)]
        let mut child = master
            .spawn(program, args, cwd, term)
            .map_err(|e| format!("{program}: {e}"))?;
        #[cfg(windows)]
        let master: Box<dyn MasterPty + Send> = Box::new(master);
        #[cfg(not(windows))]
        let mut child = {
            let mut cmd = CommandBuilder::new(program);
            cmd.args(args);
            cmd.cwd(cwd);
            cmd.env("TERM", term);
            if term == Self::DEFAULT_TERM {
                cmd.env("COLORTERM", "truecolor");
            } else {
                // Do not advertise true color to programs in compatibility modes.
                cmd.env_remove("COLORTERM");
            }
            let child = slave
                .spawn_command(cmd)
                .map_err(|e| format!("{program}: {e:#}"))?;
            drop(slave);
            child
        };
        let mut killer = child.clone_killer();
        let master = Arc::new(Mutex::new(Some(master)));
        let handle = master.clone();
        // ConPTY can wait for the output pipe to drain on close. Close it in
        // the reaper while the reader is still alive, never on the UI thread.
        thread::Builder::new()
            .name("pty-wait".into())
            .spawn(move || {
                let _ = child.wait();
                let pty = handle.lock().take();
                drop(pty);
            })
            .map_err(|e| {
                let _ = killer.kill();
                e.to_string()
            })?;
        let remote: Arc<Mutex<Option<Box<dyn RemoteControl>>>> =
            Arc::new(Mutex::new(Some(Box::new(LocalChildControl {
                master: master.clone(),
                killer: Mutex::new(Some(killer)),
            }))));
        Ok(Self {
            screen,
            master,
            remote,
            killer: None,
            input,
            size,
            wakeups,
        })
    }

    /// Create an in-process terminal attached directly to a remote transport
    /// without allocating a local ConPTY or spawning an external binary.
    pub fn open_remote(
        grid: (u16, u16),
        term: &str,
        track: bool,
    ) -> Result<(Self, RemoteOutput, RemoteInput), String> {
        if !Self::TERM_NAMES.contains(&term) {
            return Err("不支持的 TERM 类型".into());
        }
        let size = Size::bounded(grid.0, grid.1);
        let (sender, rx) = sync_channel::<Vec<u8>>(128);
        let pending = Arc::new(AtomicUsize::new(0));
        let input = Input {
            sender,
            pending: pending.clone(),
        };
        let (notify, wakeups) = async_channel::bounded(1);
        let screen = Screen::new(size, &input, notify);
        if track {
            screen.shell.get_or_init(Default::default);
        }
        let remote = Arc::new(Mutex::new(None));
        let output = RemoteOutput {
            screen: screen.clone(),
            remote: remote.clone(),
            wake_writer: input.sender.clone(),
            parser: Processor::new(),
            observer: cwd::Observer::default(),
            attached: false,
            finished: false,
        };
        let remote_input = RemoteInput {
            rx,
            pending,
            screen: Arc::downgrade(&screen),
        };
        Ok((
            Self {
                screen,
                master: Arc::new(Mutex::new(None)),
                remote,
                killer: None,
                input,
                wakeups,
                size,
            },
            output,
            remote_input,
        ))
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let size = Size::bounded(cols, rows);
        if self.size == size {
            return;
        }
        {
            let lock = self.master.lock();
            if lock
                .as_ref()
                .is_some_and(|master| master.resize(size.pty()).is_err())
            {
                return;
            }
        }
        {
            let lock = self.remote.lock();
            if lock
                .as_ref()
                .is_some_and(|remote| remote.resize(size.0, size.1).is_err())
            {
                return;
            }
        }
        self.screen.term.lock().resize(size);
        self.size = size;
        self.screen.mark_changed();
    }

    /// Whether the session can be actively disconnected right now while
    /// keeping the tab and its scrollback open.
    pub fn can_disconnect(&self) -> bool {
        if self.screen.serial.get().is_some() {
            self.serial_state() != Some(SerialState::Disconnected)
        } else {
            !self.exited()
        }
    }

    /// Disconnect the active transport without closing the tab or clearing
    /// scrollback. Serial sessions remain open for live reconnect; remote SSH,
    /// Telnet, and local PTY sessions close their backing transport/process and
    /// mark the screen exited. Calling this when already disconnected or exited
    /// is an idempotent no-op.
    pub fn disconnect(&self) -> Result<(), String> {
        if self.screen.serial.get().is_some() {
            if self.exited() || self.serial_state() == Some(SerialState::Disconnected) {
                return Ok(());
            }
            return self.serial_control(SerialControl::Disconnect);
        }
        if self.exited() {
            return Ok(());
        }
        if let Some(socket) = &self.screen.socket {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        remote_io::disconnect_transport(&self.screen, &self.remote, &self.input.sender);
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.screen.exited.store(true, Ordering::Release);
        if let Some(link) = self.screen.serial.get() {
            link.wake();
        }
        if let Some(socket) = &self.screen.socket {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        if let Some(remote) = self.remote.lock().take() {
            remote.close();
        }
        let _ = self.input.sender.try_send(Vec::new());
        if self.master.lock().is_some()
            && let Some(killer) = self.killer.as_mut()
        {
            let _ = killer.kill();
        }
    }
}
