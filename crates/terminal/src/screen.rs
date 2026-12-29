use super::*;

#[derive(Default)]
pub(super) struct ShellReports {
    pub(super) directory: Option<String>,
    pub(super) open: Option<OpenTarget>,
}

// All viewport fields are accessed under the term lock. The extra scroll
// distance exists only while a PTY prompt is projected at the top.
pub(super) const NO_CLEAR: usize = usize::MAX;

pub(super) struct Screen {
    pub(super) revealed: AtomicUsize,
    pub(super) last_cut: AtomicUsize,
    pub(super) socket: Option<std::net::TcpStream>,
    pub(super) shell: OnceLock<Mutex<ShellReports>>,
    pub(super) completions: OnceLock<async_channel::Sender<CommandResult>>,
    pub(super) serial: OnceLock<serial::Link>,
    pub(super) ssh_log: OnceLock<SerialLog>,
    pub(super) timestamps: AtomicBool,
    pub(super) keywords: Mutex<Option<Arc<Keywords>>>,
    pub(super) term: Mutex<Term<Replies>>,
    pub(super) palette: Arc<Mutex<Palette>>,
    pub(super) repaint: AtomicBool,
    pub(super) dirty: AtomicBool,
    #[cfg(windows)]
    pub(super) timing: timing::Trace,
    pub(super) errors: Arc<AtomicU8>,
    pub(super) exited: AtomicBool,
    notify: async_channel::Sender<()>,
}
impl Screen {
    pub(super) fn new(size: Size, input: &Input, notify: async_channel::Sender<()>) -> Arc<Self> {
        let errors = Arc::new(AtomicU8::new(0));
        let config = terminal_config(4000);
        let palette = Arc::new(Mutex::new(Palette::default()));
        let replies = Replies(input.clone(), errors.clone(), palette.clone());
        let screen = Arc::new(Self {
            revealed: AtomicUsize::new(NO_CLEAR),
            last_cut: AtomicUsize::new(0),
            socket: None,
            shell: OnceLock::new(),
            completions: OnceLock::new(),
            serial: OnceLock::new(),
            ssh_log: OnceLock::new(),
            timestamps: AtomicBool::new(false),
            keywords: Mutex::default(),
            palette,
            repaint: AtomicBool::new(false),
            term: Mutex::new(Term::new(config, &size, replies)),
            errors,
            dirty: AtomicBool::new(false),
            #[cfg(windows)]
            timing: timing::Trace::new(),
            notify,
            exited: AtomicBool::new(false),
        });
        screen.mark_changed();
        screen
    }

    // Use Alacritty's inactive vi cursor as a tracked grid mark. It follows
    // scrolling even when the history ring is full. Never enable vi mode.
    pub(super) fn anchor(&self, term: &Term<Replies>) -> usize {
        if self.revealed.load(Ordering::Relaxed) == NO_CLEAR {
            return 0;
        }
        let line = term.vi_mode_cursor.point.line.0;
        if line <= 0
            || line > term.grid().cursor.point.line.0
            || term.mode().intersects(TermMode::ALT_SCREEN | TermMode::VI)
        {
            self.revealed.store(NO_CLEAR, Ordering::Relaxed);
            return 0;
        }
        line as usize
    }

    pub(super) fn cut(&self, term: &Term<Replies>) -> usize {
        let anchor = self.anchor(term);
        if term.grid().display_offset() > 0 {
            return 0;
        }
        anchor.saturating_sub(self.revealed.load(Ordering::Relaxed))
    }

    pub(super) fn mark_changed(&self) {
        self.mark_output(false);
    }

    pub(super) fn mark_output(&self, open: bool) {
        // A navigation request matters even when a pending frame is dirty and
        // its notification has already been consumed. The channel holds one.
        #[cfg(windows)]
        let open = self
            .errors
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |flags| {
                (flags != 0 && flags & ERROR_NOTIFIED == 0).then_some(flags | ERROR_NOTIFIED)
            })
            .is_ok()
            || open;
        if !self.dirty.swap(true, Ordering::AcqRel) || open {
            let _ = self.notify.try_send(());
        }
    }

    pub(super) fn write_failed(&self) {
        if !self.exited.load(Ordering::Acquire) {
            self.errors.fetch_or(WRITE_FAILED, Ordering::Release);
            self.mark_changed();
        }
    }

    pub(super) fn observe(&self, observer: &mut cwd::Observer, bytes: &[u8]) -> bool {
        let Some(shell) = self.shell.get() else {
            return false;
        };
        #[cfg(windows)]
        let (directory, completed) = {
            let mut completed = false;
            let directory = observer.advance_with_results(bytes, |event| {
                if let Some(tx) = self.completions.get() {
                    completed |= tx.force_send(event).is_ok();
                }
            });
            (directory, completed)
        };
        #[cfg(not(windows))]
        let directory = observer.advance(bytes);
        #[cfg(not(windows))]
        let completed =
            if let (Some(c), Some(tx)) = (observer.completion.take(), self.completions.get()) {
                tx.force_send(c).is_ok()
            } else {
                false
            };
        let open = observer.open.take();
        if directory.is_none() && open.is_none() {
            return completed;
        }
        let mut reports = shell.lock();
        if let Some(path) = directory {
            reports.directory = path;
        }
        if let Some(target) = open {
            reports.open = Some(target);
            return true;
        }
        completed
    }

    pub(super) fn log(&self) -> Option<&SerialLog> {
        self.serial
            .get()
            .map(|link| &link.log)
            .or_else(|| self.ssh_log.get())
    }

    pub(super) fn read(&self, output: impl Read, pty: bool) {
        if self.read_stream(output, pty).is_err() && !self.exited.load(Ordering::Acquire) {
            self.errors.fetch_or(READ_FAILED, Ordering::Release);
        }
        self.finish();
    }

    // A re-enumerated UART starts a fresh VT stream on the same screen.
    // Never carry a partial escape sequence across device lifetimes.
    pub(super) fn read_stream(&self, mut output: impl Read, pty: bool) -> std::io::Result<()> {
        let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
        let mut observer = cwd::Observer::default();
        let mut attached = false;
        #[cfg(not(windows))]
        let mut buf = [0; 16384];
        #[cfg(windows)]
        let mut buf = vec![0; if pty { 64 * 1024 } else { 16384 }];
        let result = loop {
            match output.read(&mut buf) {
                Ok(0) => break Ok(()),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                // Windows ConPTY closes its output pipe when the child exits.
                Err(e) if pty && e.kind() == ErrorKind::BrokenPipe => break Ok(()),
                Err(e) => break Err(e),
                Ok(n) => {
                    let tap = self.log();
                    let received = tap.map(|_| serial_log::now_millis());
                    if !attached && let Some(log) = tap {
                        let prefix = observer.control_prefix();
                        if !prefix.is_empty() {
                            log.receive(prefix);
                        }
                        attached = true;
                    }
                    let open = self.observe(&mut observer, &buf[..n]);
                    parser.advance(&mut *self.term.lock(), &buf[..n]);
                    if let (Some(log), Some(stamp)) = (tap, received) {
                        log.receive_at(&buf[..n], stamp);
                    }
                    self.mark_output(open);
                }
            }
        };
        parser.stop_sync(&mut *self.term.lock());
        result
    }

    pub(super) fn finish(&self) {
        self.exited.store(true, Ordering::Release);
        if let Some(log) = self.log() {
            log.finish();
        }
        self.mark_changed();
    }
}
