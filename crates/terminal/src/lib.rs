//! PTY ownership and terminal emulation. No dependency on a GUI runtime.
mod render;
mod serial;
mod telnet;
pub use render::{Frame, Run};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    term::{Config, Osc52},
    vte::ansi::{Processor, Rgb},
};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{ErrorKind, Read, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Size(u16, u16);

impl Size {
    fn bounded(cols: u16, rows: u16) -> Self {
        Self(cols.clamp(2, 512), rows.clamp(1, 256))
    }
    fn pty(self) -> PtySize {
        PtySize {
            cols: self.0,
            rows: self.1,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        self.1.into()
    }
    fn columns(&self) -> usize {
        self.0.into()
    }
}

const MAX_INPUT: usize = 1024 * 1024;

#[derive(Clone)]
struct Input {
    sender: SyncSender<Vec<u8>>,
    pending: Arc<AtomicUsize>,
}
impl Input {
    // Reserve the entire paste before enqueuing it. No partial commands on overflow.
    fn enqueue(&self, bytes: &[u8]) -> bool {
        if bytes.len() > MAX_INPUT {
            return false;
        }
        if self
            .pending
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n + bytes.len() <= 2 * MAX_INPUT).then_some(n + bytes.len())
            })
            .is_err()
        {
            return false;
        }
        if self.sender.try_send(bytes.to_vec()).is_err() {
            self.pending.fetch_sub(bytes.len(), Ordering::Relaxed);
            return false;
        }
        true
    }
}
// Bounded even if the remote process sends millions of terminal queries.
// Never expose the rejected input, output or a raw system error to the UI.
const READ_FAILED: u8 = 1;
const WRITE_FAILED: u8 = 2;
const REPLY_FAILED: u8 = 4;

struct Replies(Input, Arc<AtomicU8>);
impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(s) => s,
            Event::ColorRequest(idx, format) => {
                let [_, r, g, b] = render::palette(idx).to_be_bytes();
                format(Rgb { r, g, b })
            }
            _ => return,
        };
        // Never block the reader behind a child flooding its own query pipe.
        if !self.0.enqueue(reply.as_bytes()) {
            // The parser's caller calls mark_changed after consuming the batch.
            self.1.fetch_or(REPLY_FAILED, Ordering::Release);
        }
    }
}

struct Screen {
    socket: Option<std::net::TcpStream>,
    term: Mutex<Term<Replies>>,
    dirty: AtomicBool,
    errors: Arc<AtomicU8>,
    exited: AtomicBool,
    notify: async_channel::Sender<()>,
}
impl Screen {
    fn new(size: Size, input: &Input, notify: async_channel::Sender<()>) -> Arc<Self> {
        let errors = Arc::new(AtomicU8::new(0));
        let config = Config {
            scrolling_history: 4000,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let replies = Replies(input.clone(), errors.clone());
        let screen = Arc::new(Self {
            socket: None,
            term: Mutex::new(Term::new(config, &size, replies)),
            errors,
            dirty: AtomicBool::new(false),
            notify,
            exited: AtomicBool::new(false),
        });
        screen.mark_changed();
        screen
    }

    fn mark_changed(&self) {
        if !self.dirty.swap(true, Ordering::AcqRel) {
            let _ = self.notify.try_send(());
        }
    }

    fn write_failed(&self) {
        if !self.exited.load(Ordering::Acquire) {
            self.errors.fetch_or(WRITE_FAILED, Ordering::Release);
            self.mark_changed();
        }
    }

    fn read(&self, mut output: impl Read, pty: bool) {
        let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
        let mut buf = [0; 16384];
        loop {
            match output.read(&mut buf) {
                Ok(0) => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                // Windows ConPTY closes its output pipe when the child exits.
                Err(e) if pty && e.kind() == ErrorKind::BrokenPipe => break,
                Err(_) => {
                    if !self.exited.load(Ordering::Acquire) {
                        self.errors.fetch_or(READ_FAILED, Ordering::Release);
                    }
                    break;
                }
                Ok(n) => {
                    parser.advance(&mut *self.term.lock().unwrap(), &buf[..n]);
                    self.mark_changed();
                }
            }
        }
        parser.stop_sync(&mut *self.term.lock().unwrap());
        self.exited.store(true, Ordering::Release);
        self.mark_changed();
    }
}

pub struct Terminal {
    screen: Arc<Screen>,
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    input: Input,
    wakeups: async_channel::Receiver<()>,
    size: Size,
}

impl Terminal {
    /// Plaintext Telnet. DNS resolution and connection run on the caller's thread.
    pub fn telnet(host: &str, port: u16, cols: u16, rows: u16) -> Result<Self, String> {
        telnet::open(host, port, Size::bounded(cols, rows))
    }

    pub fn serial(port: &str, baud: u32, cols: u16, rows: u16) -> Result<Self, String> {
        serial::open(port, baud, Size::bounded(cols, rows))
    }
    pub fn spawn(
        program: &str,
        args: &[String],
        cwd: &Path,
        cols: u16,
        rows: u16,
    ) -> Result<Self, String> {
        let size = Size::bounded(cols, rows);
        let pair = native_pty_system()
            .openpty(size.pty())
            .map_err(|e| e.to_string())?;
        let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let (sender, rx) = sync_channel::<Vec<u8>>(128);
        let pending = Arc::new(AtomicUsize::new(0));
        let input = Input {
            sender,
            pending: pending.clone(),
        };
        let (notify, wakeups) = async_channel::bounded(1);
        let screen = Screen::new(size, &input, notify);
        let outgoing = Arc::downgrade(&screen);
        let stream = screen.clone();
        thread::Builder::new()
            .name("pty-read".into())
            .spawn(move || stream.read(reader, true))
            .map_err(|e| e.to_string())?;
        thread::Builder::new()
            .name("pty-write".into())
            .spawn(move || {
                for data in rx {
                    pending.fetch_sub(data.len(), Ordering::Relaxed);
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

        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("{program}: {e:#}"))?;
        drop(pair.slave);
        let mut killer = child.clone_killer();
        let master = Arc::new(Mutex::new(Some(pair.master)));
        let handle = master.clone();
        // ConPTY can wait for the output pipe to drain on close. Close it in
        // the reaper while the reader is still alive, never on the UI thread.
        thread::Builder::new()
            .name("pty-wait".into())
            .spawn(move || {
                let _ = child.wait();
                let pty = handle.lock().unwrap().take();
                drop(pty);
            })
            .map_err(|e| {
                let _ = killer.kill();
                e.to_string()
            })?;
        Ok(Self {
            screen,
            master,
            killer: Some(killer),
            input,
            size,
            wakeups,
        })
    }

    /// Coalesced readiness notifications. Use one receiver per terminal.
    pub fn wakeups(&self) -> async_channel::Receiver<()> {
        self.wakeups.clone()
    }

    /// False means no bytes were accepted. Limit a single paste to 1 MiB.
    pub fn send(&mut self, bytes: &[u8]) -> bool {
        if self.screen.exited.load(Ordering::Acquire) || !self.input.enqueue(bytes) {
            return false;
        }
        {
            let mut term = self.screen.term.lock().unwrap();
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
                self.screen.mark_changed();
            }
        }
        true
    }
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let size = Size::bounded(cols, rows);
        if self.size == size {
            return;
        }
        let lock = self.master.lock().unwrap();
        if lock
            .as_ref()
            .is_some_and(|master| master.resize(size.pty()).is_err())
        {
            return;
        }
        self.screen.term.lock().unwrap().resize(size);
        self.size = size;
        self.screen.mark_changed();
    }
    pub fn scroll(&mut self, lines: i32) {
        let mut term = self.screen.term.lock().unwrap();
        let offset = term.grid().display_offset();
        term.scroll_display(Scroll::Delta(lines.clamp(-4000, 4000)));
        if offset != term.grid().display_offset() {
            self.screen.mark_changed();
        }
    }
    pub fn is_dirty(&self) -> bool {
        self.screen.dirty.load(Ordering::Acquire)
    }
    /// Coalesce repeated failures by kind until the UI takes them.
    pub fn take_io_error(&self) -> Option<String> {
        let flags = self.screen.errors.swap(0, Ordering::AcqRel);
        if flags == 0 {
            return None;
        }
        let mut messages = Vec::with_capacity(3);
        if flags & READ_FAILED != 0 {
            messages.push("读取失败，终端已断开");
        }
        if flags & WRITE_FAILED != 0 {
            messages.push("写入失败，部分输入可能未送达");
        }
        if flags & REPLY_FAILED != 0 {
            messages.push("队列已满或关闭，终端控制响应未发送");
        }
        Some(messages.join("。"))
    }
    pub fn changed(&self) -> bool {
        self.screen.dirty.swap(false, Ordering::AcqRel)
    }
    /// Reuse this terminal's previous frame, or start with Frame::default().
    /// This consumes the damage log. Independent readers should use snapshot().
    pub fn update_frame(&self, frame: &mut Frame) {
        frame.refresh(
            &mut *self.screen.term.lock().unwrap(),
            self.screen.exited.load(Ordering::Acquire),
        );
    }

    pub fn snapshot(&self) -> Frame {
        Frame::capture(
            &self.screen.term.lock().unwrap(),
            self.screen.exited.load(Ordering::Acquire),
        )
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        self.screen.exited.store(true, Ordering::Release);
        if let Some(socket) = &self.screen.socket {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        if self.master.lock().unwrap().is_some()
            && let Some(killer) = self.killer.as_mut()
        {
            let _ = killer.kill();
        }
    }
}

#[cfg(test)]
mod tests;
