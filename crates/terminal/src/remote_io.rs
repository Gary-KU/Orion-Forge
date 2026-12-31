use super::*;

/// Close any installed [`RemoteControl`] (or local child killer adapter)
/// outside the slot lock, mark the screen exited without clearing scrollback,
/// and wake any idle writer thread.
pub(super) fn disconnect_transport(
    screen: &Screen,
    remote: &Mutex<Option<Box<dyn RemoteControl>>>,
    wake_writer: &SyncSender<Vec<u8>>,
) {
    // Set exited before taking `remote` so `RemoteOutput::install_control`
    // cannot race a new handle into the slot after we drain it.
    screen.finish();
    if let Some(control) = remote.lock().take() {
        control.close();
    }
    let _ = wake_writer.try_send(Vec::new());
}

pub struct RemoteOutput {
    pub(super) screen: Arc<Screen>,
    pub(super) remote: Arc<Mutex<Option<Box<dyn RemoteControl>>>>,
    pub(super) wake_writer: SyncSender<Vec<u8>>,
    pub(super) parser: Processor<alacritty_terminal::vte::ansi::StdSyncHandler>,
    pub(super) observer: cwd::Observer,
    pub(super) attached: bool,
    pub(super) finished: bool,
}

impl RemoteOutput {
    pub fn exited(&self) -> bool {
        self.screen.exited.load(Ordering::Acquire)
    }

    pub fn current_grid(&self) -> (u16, u16) {
        use alacritty_terminal::grid::Dimensions;
        let term = self.screen.term.lock();
        let size = Size::bounded(term.columns() as u16, term.screen_lines() as u16);
        (size.0, size.1)
    }

    pub fn install_control(&self, control: Box<dyn RemoteControl>) {
        let (cols, rows) = self.current_grid();
        let mut slot = self.remote.lock();
        if self.exited() {
            drop(slot);
            control.close();
        } else {
            let _ = control.resize(cols, rows);
            *slot = Some(control);
        }
    }

    /// Feed raw VT bytes directly into the terminal grid without logging them
    /// as remote wire traffic (used for local host-key / auth prompts).
    pub fn feed_local(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || self.finished {
            return;
        }
        #[cfg(windows)]
        let received = self.screen.timing.enabled().then(std::time::Instant::now);
        {
            let mut term = self.screen.term.lock();
            #[cfg(windows)]
            if let Some(at) = received {
                self.screen.timing.received(at);
            }
            self.parser.advance(&mut *term, bytes);
        }
        self.screen.mark_output(false);
    }

    /// Feed decrypted remote PTY bytes straight into the directory observer,
    /// optional session log, and Alacritty VT parser under a single grid lock.
    pub fn feed_remote(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || self.finished {
            return;
        }
        #[cfg(windows)]
        let received = self.screen.timing.enabled().then(std::time::Instant::now);
        if let Some(log) = self.screen.log() {
            let stamp = serial_log::now_millis();
            if !self.attached {
                let prefix = self.observer.control_prefix();
                if !prefix.is_empty() {
                    log.receive(prefix);
                }
                self.attached = true;
            }
            log.receive_at(bytes, stamp);
        }
        let signal = self.screen.observe(&mut self.observer, bytes);
        {
            let mut term = self.screen.term.lock();
            #[cfg(windows)]
            if let Some(at) = received {
                self.screen.timing.received(at);
            }
            self.parser.advance(&mut *term, bytes);
        }
        self.screen.mark_output(signal);
    }

    pub fn mark_read_failed(&mut self) {
        if !self.exited() {
            self.screen.errors.fetch_or(READ_FAILED, Ordering::Release);
        }
    }

    pub fn finish(mut self) {
        self.finish_inner();
    }

    fn finish_inner(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.parser.stop_sync(&mut *self.screen.term.lock());
        let control = self.remote.lock().take();
        drop(control);
        self.screen.finish();
        let _ = self.wake_writer.try_send(Vec::new());
    }
}

impl Drop for RemoteOutput {
    fn drop(&mut self) {
        self.finish_inner();
    }
}

pub struct RemoteInput {
    pub(super) rx: std::sync::mpsc::Receiver<Vec<u8>>,
    pub(super) pending: Arc<AtomicUsize>,
    pub(super) screen: std::sync::Weak<Screen>,
}

impl RemoteInput {
    pub fn exited(&self) -> bool {
        self.screen
            .upgrade()
            .is_none_or(|s| s.exited.load(Ordering::Acquire))
    }

    pub fn recv_timeout(&self, timeout: std::time::Duration) -> Option<Vec<u8>> {
        loop {
            if self.exited() {
                return None;
            }
            match self.rx.recv_timeout(timeout) {
                Ok(data) => {
                    self.pending.fetch_sub(data.len(), Ordering::Relaxed);
                    if data.is_empty() && self.exited() {
                        return None;
                    }
                    if !data.is_empty() {
                        return Some(data);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Some(Vec::new()),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    pub fn recv(&self) -> Option<Vec<u8>> {
        loop {
            if self.exited() {
                return None;
            }
            match self.rx.recv() {
                Ok(data) => {
                    self.pending.fetch_sub(data.len(), Ordering::Relaxed);
                    if data.is_empty() && self.exited() {
                        return None;
                    }
                    if !data.is_empty() {
                        return Some(data);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    pub fn mark_write_failed(&self) {
        if let Some(screen) = self.screen.upgrade() {
            screen.write_failed();
        }
    }
}
