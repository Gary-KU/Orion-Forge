//! PTY ownership and terminal emulation. No dependency on a GUI runtime.
mod cwd;
mod keywords;
mod open;
mod paste;
pub use paste::forbidden_paste_char;
mod render;
mod serial;
mod serial_log;
mod telnet;
#[cfg(windows)]
mod timing;
#[cfg(windows)]
mod win_pipe;
#[cfg(windows)]
mod win_pty;
pub use cwd::CommandResult;
pub use keywords::{KeywordColor, KeywordRule, Keywords};
pub use open::{OpenKind, OpenTarget};
#[cfg(windows)]
pub use render::line_fingerprint;
pub use render::{Frame, Palette, Run};
pub use serial::{
    BaudPreset, FlowControl, LineEnding, Parity, SERIAL_BAUD_PRESETS, SerialConfig, SerialControl,
    SerialState, StopBits, validate_baud,
};
pub use serial_log::{SerialLine, SerialLog, SerialPage};
pub use serial_log::{local_serial_timestamp, serial_timestamp};
#[cfg(windows)]
pub use timing::FrameTiming;

use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    term::{Config, Osc52, TermMode},
    vte::ansi::{ClearMode, Handler, Processor, Rgb},
};
// A panic in a worker must not poison subsequent UI reads or Drop.
// Keep blocking I/O outside the screen guard and validate generation changes
// under the serial state guard before publishing them.
use parking_lot::Mutex;
use portable_pty::{ChildKiller, MasterPty, PtySize};
#[cfg(not(windows))]
use portable_pty::{CommandBuilder, native_pty_system};
use std::{
    io::{ErrorKind, Read, Write},
    path::Path,
    sync::{
        Arc, OnceLock,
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
const MAX_HISTORY: usize = 50_000;

/// Result and remaining directions for a vertical viewport movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub raw: i32,
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollState {
    pub moved: bool,
    pub can_up: bool,
    pub can_down: bool,
}

fn terminal_config(history: usize) -> Config {
    Config {
        scrolling_history: history.min(MAX_HISTORY),
        // Also disable OSC 52 on live updates. Config::default permits writes.
        osc52: Osc52::Disabled,
        ..Config::default()
    }
}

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
        self.enqueue_packet(bytes)
    }
    fn enqueue_packet(&self, bytes: impl AsRef<[u8]> + Into<Vec<u8>>) -> bool {
        let len = bytes.as_ref().len();
        if self
            .pending
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n + len <= 2 * MAX_INPUT).then_some(n + len)
            })
            .is_err()
        {
            return false;
        }
        if self.sender.try_send(bytes.into()).is_err() {
            self.pending.fetch_sub(len, Ordering::Relaxed);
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
// One outstanding error notification per unread batch, even for a hidden
// session. Cleared together with the error bits by take_io_error.
#[cfg(windows)]
const ERROR_NOTIFIED: u8 = 1 << 7;

struct Replies(Input, Arc<AtomicU8>, Arc<Mutex<Palette>>);
impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(s) => s,
            Event::ColorRequest(idx, format) => {
                let [_, r, g, b] = self.2.lock().color(idx).to_be_bytes();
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

mod screen;
use screen::Screen;


pub struct Terminal {
    screen: Arc<Screen>,
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    remote: Arc<Mutex<Option<Box<dyn RemoteControl>>>>,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    input: Input,
    wakeups: async_channel::Receiver<()>,
    size: Size,
}

/// Lifecycle and window-size hooks for an in-process remote transport (e.g.
/// native SSH2) that feeds decrypted VT bytes directly into [`Screen`] without
/// spawning a local ConPTY or external `ssh` process.
pub trait RemoteControl: Send {
    fn resize(&self, cols: u16, rows: u16) -> Result<(), String>;
    fn close(&self);
}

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

mod remote_io;
pub use remote_io::{RemoteInput, RemoteOutput};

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

    pub fn set_keywords(&self, keywords: Option<Arc<Keywords>>) {
        *self.screen.keywords.lock() = keywords;
        self.screen.repaint.store(true, Ordering::Release);
        self.screen.mark_changed();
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

    /// Observe future reports only, without writing any bytes to the terminal.
    pub fn enable_directory_tracking(&self) {
        self.screen.shell.get_or_init(Default::default);
    }

    /// A shell-reported POSIX path, never a trusted host or an instruction to do I/O.
    pub fn working_directory(&self) -> Option<String> {
        self.screen.shell.get()?.lock().directory.clone()
    }

    /// Take the latest complete navigation hint once. A burst coalesces into one
    /// slot per tracked shell. Never use this hint to choose a host or run commands.
    pub fn take_open_target(&self) -> Option<OpenTarget> {
        self.screen.shell.get()?.lock().open.take()
    }

    /// Optional display events for shells with directory tracking enabled.
    /// The bounded queue never blocks PTY output. Consume on wakeup.
    pub fn subscribe_results(&self) -> Option<async_channel::Receiver<CommandResult>> {
        let (tx, rx) = async_channel::bounded(8);
        self.screen.completions.set(tx).ok()?;
        Some(rx)
    }

    /// Coalesced readiness notifications. Use one receiver per terminal.
    pub fn wakeups(&self) -> async_channel::Receiver<()> {
        self.wakeups.clone()
    }

    /// False means no bytes were accepted. Limit a single paste to 1 MiB.
    pub fn send(&mut self, bytes: &[u8]) -> bool {
        self.send_for(bytes, None)
    }

    /// For delayed actions, bind submission to the UART shown in the preview.
    pub fn send_for(&mut self, bytes: &[u8], generation: Option<u64>) -> bool {
        if let Some(link) = self.screen.serial.get() {
            let Some(encoded) = link.line_ending().encode(bytes) else {
                return false;
            };
            return self.send_raw_for(&encoded, generation);
        }
        self.send_raw_for(bytes, generation)
    }

    /// Binary payloads (including HEX) must never pass through newline conversion.
    pub fn send_raw(&mut self, bytes: &[u8]) -> bool {
        self.send_raw_for(bytes, None)
    }

    pub fn send_raw_for(&mut self, bytes: &[u8], generation: Option<u64>) -> bool {
        if self.exited()
            || !self
                .screen
                .queue_input_for(generation, || self.input.enqueue(bytes))
        {
            return false;
        }
        self.follow_input();
        true
    }
    fn follow_input(&self) {
        {
            let mut term = self.screen.term.lock();
            let anchor = self.screen.anchor(&term);
            if term.grid().display_offset() != 0
                || (anchor != 0 && self.screen.revealed.load(Ordering::Relaxed) > 0)
            {
                if anchor != 0 {
                    self.screen.revealed.store(0, Ordering::Relaxed);
                }
                term.scroll_display(Scroll::Bottom);
                self.screen.mark_changed();
            }
        }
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
    /// Apply after preferences are committed. Shrinking the primary history
    /// discards its oldest lines even when an alternate screen is active.
    pub fn set_history(&self, history: usize) {
        self.screen
            .term
            .lock()
            .set_options(terminal_config(history));
        self.screen.mark_changed();
    }

    /// Local viewport operation only. Retain scrollback and refuse to erase
    /// the alternate screen owned by a full-screen application.
    pub fn clear_view(&self) -> bool {
        let pty = self.master.lock().is_some() || self.remote.lock().is_some();
        self.clear_display(pty)
    }

    fn clear_display(&self, pty: bool) -> bool {
        use alacritty_terminal::{index::Line, term::cell::Flags};
        let mut term = self.screen.term.lock();
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        term.scroll_display(Scroll::Bottom);
        if pty {
            // ConPTY can repaint using absolute positions after any key. Keep
            // both ends' cursor and all pending input intact, including wraps.
            let mut start = term.grid().cursor.point;
            while start.line.0 > 0
                && term.grid()[Line(start.line.0 - 1)][term.last_column()]
                    .flags
                    .contains(Flags::WRAPLINE)
            {
                start.line.0 -= 1;
            }
            term.vi_mode_cursor.point = start;
            self.screen.revealed.store(0, Ordering::Relaxed);
        } else {
            term.clear_screen(ClearMode::All);
            term.goto(0, 0);
        }
        self.screen.repaint.store(true, Ordering::Release);
        drop(term);
        self.screen.mark_changed();
        true
    }

    pub fn recent_rows(&self) -> Vec<String> {
        render::recent_rows(&self.screen.term.lock())
    }
    pub fn scroll(&mut self, lines: i32) {
        self.scroll_with_edges(lines);
    }

    /// Top row and last possible top row for a transient scrollback thumb.
    /// Match scroll_with_edges, including the locally cleared area.
    pub fn scroll_position(&self) -> (usize, usize) {
        let term = self.screen.term.lock();
        let anchor = self.screen.anchor(&term);
        let shown = self.screen.revealed.load(Ordering::Relaxed).min(anchor);
        let last = term.history_size() + anchor;
        (
            last.saturating_sub(term.grid().display_offset() + shown),
            last,
        )
    }

    /// Absolute scrollback row shown at the top of the viewport. Computed
    /// directly from `cut` and `display_offset` so it always matches
    /// `Frame::paint` even after `clear_view()` (`Ctrl+L`) or jump scrolling.
    pub fn viewport_top_row(&self) -> usize {
        let term = self.screen.term.lock();
        (term.history_size() + self.screen.cut(&term))
            .saturating_sub(term.grid().display_offset())
    }

    /// Text between two absolute `(row, column)` positions (see
    /// [`Self::viewport_top_row`]), spanning scrollback beyond one screen.
    /// Mirrors `Frame::selected_text`: wrapped rows join without a newline,
    /// unwrapped rows drop trailing padding, hidden cells mask to spaces, and
    /// wide-char spacers are skipped.
    pub fn scrollback_text(&self, from: (usize, usize), to: (usize, usize)) -> String {
        use alacritty_terminal::{index::Line, term::cell::Flags};
        use unicode_width::UnicodeWidthChar;
        let (a, b) = (from.min(to), from.max(to));
        if a == b {
            return String::new();
        }
        let term = self.screen.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i64;
        let screen = term.screen_lines() as i64;
        let max_abs = (history + screen - 1).max(0) as usize;
        if a.0 > max_abs {
            return String::new();
        }
        let end_abs = b.0.min(max_abs);
        let mut text = String::new();
        for abs in a.0..=end_abs {
            let raw = abs as i64 - history;
            if raw < -history || raw >= screen {
                continue;
            }
            let row = &grid[Line(raw as i32)];
            let left = if abs == a.0 { a.1 } else { 0 };
            let right = if abs == b.0 { b.1 } else { usize::MAX };
            let start = text.len();
            let mut x = 0usize;
            let mut occupied = 0usize;
            let mut wrapped = false;
            for cell in row {
                if cell.flags.contains(Flags::WRAPLINE) {
                    wrapped = true;
                }
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let hidden = cell.flags.contains(Flags::HIDDEN);
                let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    cell.c.width().unwrap_or(1).max(1)
                };
                let selected = x < right && x + width > left;
                x += width;
                if !hidden && cell.c != ' ' {
                    occupied = x;
                }
                if selected {
                    if hidden {
                        for _ in 0..width {
                            text.push(' ');
                        }
                    } else {
                        text.push(cell.c);
                        if let Some(extra) = cell.zerowidth() {
                            text.extend(extra.iter().copied());
                        }
                    }
                }
            }
            if !wrapped {
                if right >= occupied {
                    text.truncate(start + text[start..].trim_end_matches(' ').len());
                }
                if abs < end_abs {
                    text.push_str("\r\n");
                }
            }
        }
        text
    }

    /// First 1-based terminal line and visible row count for the line-number
    /// gutter. Scrollback line numbers stay stable while scrolling; full-screen
    /// applications simply draw their own cells into the same numbered rows.
    pub fn line_number_range(&self) -> (usize, usize) {
        let term = self.screen.term.lock();
        let anchor = self.screen.anchor(&term);
        let shown = self.screen.revealed.load(Ordering::Relaxed).min(anchor);
        let last = term.history_size() + anchor;
        let top = last.saturating_sub(term.grid().display_offset() + shown);
        (top + 1, term.screen_lines())
    }

    /// Width in decimal digits for the current scrollback capacity.
    pub fn line_number_digits(&self) -> usize {
        let term = self.screen.term.lock();
        let anchor = self.screen.anchor(&term);
        (term.history_size() + anchor + term.screen_lines())
            .max(1)
            .to_string()
            .len()
            .clamp(3, 6)
    }

    /// Query with zero rows, or move and report the edges under the same
    /// lock. A cleared PTY still has rows between its projected and real top.
    pub fn scroll_with_edges(&mut self, lines: i32) -> ScrollState {
        let mut term = self.screen.term.lock();
        let offset = term.grid().display_offset();
        let anchor = self.screen.anchor(&term);
        let shown = self.screen.revealed.load(Ordering::Relaxed).min(anchor);
        if lines == 0 {
            return ScrollState {
                moved: false,
                can_up: shown < anchor || offset < term.history_size(),
                can_down: shown > 0 || offset > 0,
            };
        }
        let wanted = (offset + shown)
            .saturating_add_signed(lines.clamp(-(MAX_HISTORY as i32), MAX_HISTORY as i32) as isize)
            .min(term.history_size() + anchor);
        let delta = wanted.saturating_sub(anchor) as i32 - offset as i32;
        let mark = term.vi_mode_cursor.point;
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
        }
        if anchor > 0 {
            // scroll_display normally clamps the vi mark to the visible rows.
            term.vi_mode_cursor.point = mark;
            self.screen
                .revealed
                .store(wanted.min(anchor), Ordering::Relaxed);
        }
        let after = term.grid().display_offset();
        let revealed = wanted.min(anchor);
        let moved = offset != after || shown != revealed;
        if moved {
            self.screen.mark_changed();
        }
        ScrollState {
            moved,
            can_up: revealed < anchor || after < term.history_size(),
            can_down: revealed > 0 || after > 0,
        }
    }

    /// Scroll scrollback to the previous (`up == true`) or next shell prompt
    /// row using lightweight heuristics that require no remote shell integration.
    pub fn scroll_to_prompt(&mut self, up: bool) -> bool {
        let mut term = self.screen.term.lock();
        let (history, offset, target) = {
            let grid = term.grid();
            let history = grid.history_size() as i32;
            if history == 0 {
                return false;
            }
            let offset = grid.display_offset() as i32;
            let current_top = -offset;
            let is_prompt = |line: alacritty_terminal::index::Line| -> bool {
                let mut s = String::new();
                for cell in &grid[line] {
                    if cell
                        .flags
                        .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
                    {
                        continue;
                    }
                    s.push(cell.c);
                    if s.len() >= 120 {
                        break;
                    }
                }
                looks_like_prompt(s.trim_end())
            };
            let target = if up {
                (-history..current_top)
                    .rev()
                    .find(|&raw| is_prompt(alacritty_terminal::index::Line(raw)))
            } else {
                let limit = term.screen_lines() as i32;
                ((current_top + 1)..limit)
                    .find(|&raw| is_prompt(alacritty_terminal::index::Line(raw)))
                    .map(|raw| raw.min(0))
            };
            (history, offset, target)
        };
        let Some(row) = target else {
            return false;
        };
        let desired_offset = (-row).clamp(0, history);
        let delta = desired_offset - offset;
        if delta == 0 {
            return false;
        }
        let anchor = self.screen.anchor(&term);
        term.scroll_display(Scroll::Delta(delta));
        if anchor > 0 && term.grid().display_offset() > 0 {
            self.screen.revealed.store(anchor, Ordering::Relaxed);
        }
        self.screen.mark_changed();
        true
    }

    /// Scan scrollback from newest to oldest for prompt lines containing a
    /// non-empty command, returning `(raw_line_index, command_text)`.
    /// Works on every SSH / Linux / PowerShell host without remote setup.
    pub fn scan_commands(&self, limit: usize) -> Vec<(i32, String)> {
        let term = self.screen.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let screen = term.screen_lines() as i32;
        let mut out = Vec::new();
        let mut row_text = String::new();
        for raw in (-history..screen).rev() {
            row_text.clear();
            for cell in &grid[alacritty_terminal::index::Line(raw)] {
                if cell
                    .flags
                    .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
                {
                    continue;
                }
                row_text.push(cell.c);
                if row_text.len() >= 200 {
                    break;
                }
            }
            if let Some(cmd) = extract_prompt_command(row_text.trim_end()) {
                out.push((raw, cmd.to_owned()));
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// Scroll the terminal viewport so `raw` appears near the top of the screen.
    pub fn scroll_to_raw_line(&mut self, raw: i32) -> bool {
        let mut term = self.screen.term.lock();
        let (history, offset) = {
            let grid = term.grid();
            (grid.history_size() as i32, grid.display_offset() as i32)
        };
        let desired_offset = (1 - raw).clamp(0, history);
        let delta = desired_offset - offset;
        if delta == 0 {
            return false;
        }
        let anchor = self.screen.anchor(&term);
        term.scroll_display(Scroll::Delta(delta));
        if anchor > 0 && term.grid().display_offset() > 0 {
            self.screen.revealed.store(anchor, Ordering::Relaxed);
        }
        self.screen.mark_changed();
        true
    }

    /// Search scrollback from newest to oldest for `query`, returning cell spans.
    pub fn search_scrollback(
        &self,
        query: &str,
        case_sensitive: bool,
        limit: usize,
    ) -> Vec<SearchHit> {
        use unicode_width::UnicodeWidthChar;
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let needle = if case_sensitive {
            query.to_owned()
        } else {
            query.to_lowercase()
        };
        let term = self.screen.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let screen = term.screen_lines() as i32;
        let mut out = Vec::new();
        let mut row_text = String::new();
        let mut cols = Vec::new();
        for raw in (-history..screen).rev() {
            row_text.clear();
            cols.clear();
            let mut x = 0usize;
            for cell in &grid[alacritty_terminal::index::Line(raw)] {
                if cell
                    .flags
                    .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let w = cell.c.width().unwrap_or(1);
                cols.push((row_text.len(), x, w));
                row_text.push(cell.c);
                x += w;
            }
            let total_cols = x;
            let lower;
            let hay = if case_sensitive {
                row_text.as_str()
            } else {
                lower = row_text.to_lowercase();
                lower.as_str()
            };
            let mut from = 0;
            while from <= hay.len().saturating_sub(needle.len()) {
                let Some(rel) = hay[from..].find(&needle) else {
                    break;
                };
                let start_byte = from + rel;
                let end_byte = start_byte + needle.len();
                let sc = if case_sensitive {
                    cols.binary_search_by_key(&start_byte, |c| c.0)
                        .ok()
                        .map(|i| cols[i].1)
                } else {
                    let char_idx = hay[..start_byte].chars().count();
                    cols.get(char_idx).map(|c| c.1)
                };
                let ec = if case_sensitive {
                    if end_byte == row_text.len() {
                        Some(total_cols)
                    } else {
                        cols.binary_search_by_key(&end_byte, |c| c.0)
                            .ok()
                            .map(|i| cols[i].1)
                    }
                } else {
                    let char_idx = hay[..end_byte].chars().count();
                    cols.get(char_idx).map(|c| c.1).or(Some(total_cols))
                };
                if let (Some(start_col), Some(end_col)) = (sc, ec)
                    && end_col > start_col
                {
                    out.push(SearchHit {
                        raw,
                        start_col,
                        end_col,
                    });
                    if out.len() >= limit {
                        return out;
                    }
                }
                from = start_byte + needle.len().max(1);
            }
        }
        out
    }
    pub fn is_dirty(&self) -> bool {
        self.screen.dirty.load(Ordering::Acquire)
    }
    /// Coalesce repeated failures by kind until the UI takes them.
    pub fn take_io_error(&self) -> Option<String> {
        let flags = self.screen.errors.swap(0, Ordering::AcqRel);
        let log = self.screen.log().and_then(SerialLog::take_error);
        let notice = self.screen.serial.get().and_then(serial::Link::take_notice);
        if flags == 0 && notice.is_none() {
            return log.map(str::to_owned);
        }
        let mut messages = Vec::with_capacity(3);
        messages.extend(notice.as_deref());
        messages.extend(log);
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
    pub fn alternate_screen(&self) -> bool {
        self.screen
            .term
            .lock()
            .mode()
            .contains(TermMode::ALT_SCREEN)
    }
    pub fn exited(&self) -> bool {
        self.screen.exited.load(Ordering::Acquire)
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

    /// Record UI dispatch only when the optional Windows probe is active.
    #[cfg(windows)]
    pub fn record_wakeup(&self) {
        self.screen.timing.wake();
    }

    pub fn changed(&self) -> bool {
        self.screen.dirty.swap(false, Ordering::AcqRel)
    }
    /// Changing theme invalidates previous damage-based frames, even for idle tabs.
    pub fn set_palette(&self, palette: Palette) {
        *self.screen.palette.lock() = palette;
        self.screen.repaint.store(true, Ordering::Release);
        self.screen.mark_changed();
    }

    /// Reuse this terminal's previous frame, or start with Frame::default().
    /// This consumes the damage log. Independent readers should use snapshot().
    pub fn update_frame(&self, frame: &mut Frame) {
        #[cfg(windows)]
        let mut timing = self.screen.timing.pull();
        let mut term = self.screen.term.lock();
        let cut = self.screen.cut(&term);
        let moved = self.screen.last_cut.swap(cut, Ordering::Relaxed) != cut;
        if self.screen.repaint.swap(false, Ordering::AcqRel) || moved {
            frame.lines.clear();
        }
        let palette = *self.screen.palette.lock();
        frame.refresh_shifted(
            &mut term,
            self.screen.exited.load(Ordering::Acquire),
            &palette,
            cut,
            self.screen.keywords.lock().as_deref(),
        );
        self.serial_overlay(&term, frame, cut);
        #[cfg(windows)]
        {
            drop(term);
            if let Some(t) = &mut timing {
                t.ready = std::time::Instant::now();
            }
            frame.timing = timing;
        }
    }

    pub fn snapshot(&self) -> Frame {
        let term = self.screen.term.lock();
        let palette = *self.screen.palette.lock();
        let mut frame = Frame::default();
        frame.paint(
            &term,
            self.screen.exited.load(Ordering::Acquire),
            None,
            &palette,
            self.screen.cut(&term),
            self.screen.keywords.lock().as_deref(),
        );
        self.serial_overlay(&term, &mut frame, self.screen.cut(&term));
        frame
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

mod prompt;
use prompt::{extract_prompt_command, looks_like_prompt};

#[cfg(test)]
mod prompt_tests {
    use super::{extract_prompt_command, looks_like_prompt};

    #[test]
    fn recognizes_common_ssh_and_local_prompts() {
        assert!(looks_like_prompt("guhuanfa@xx-113-PowerEdge-R740xd:~$ ls"));
        assert!(looks_like_prompt("root@rk3566:/#"));
        assert!(looks_like_prompt(r"PS C:\Users\11238> dir"));
        assert!(looks_like_prompt("❯ git status"));
        assert!(!looks_like_prompt("Cloning into 'operation'..."));
        assert!(!looks_like_prompt("remote: Counting objects: 6, done."));
        assert!(!looks_like_prompt(""));
        assert_eq!(
            extract_prompt_command("guhuanfa@xx-113-PowerEdge-R740xd:~$ git clone foo"),
            Some("git clone foo")
        );
        assert_eq!(
            extract_prompt_command("guhuanfa@xx-113-PowerEdge-R740xd:~$"),
            None
        );
        assert_eq!(
            extract_prompt_command(r"PS C:\Users\11238> cargo test"),
            Some("cargo test")
        );
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod disconnect_tests {
    use super::*;

    struct SpyClose(Arc<AtomicUsize>);
    impl RemoteControl for SpyClose {
        fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
            Ok(())
        }
        fn close(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn snapshot_text(term: &Terminal) -> String {
        term.snapshot()
            .lines
            .iter()
            .flatten()
            .map(|run| run.text.as_str())
            .collect()
    }

    #[test]
    fn disconnect_marks_remote_exited_preserves_scrollback_and_is_idempotent() {
        let (term, mut output, input) =
            Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
        output.feed_local(b"line-1\r\nline-2\r\nline-3");
        let closed = Arc::new(AtomicUsize::new(0));
        output.install_control(Box::new(SpyClose(closed.clone())));

        assert!(term.can_disconnect());
        assert!(!term.exited());
        assert_eq!(term.disconnect(), Ok(()));
        assert!(term.exited());
        assert!(!term.can_disconnect());
        assert_eq!(closed.load(Ordering::SeqCst), 1);
        assert_eq!(input.rx.try_recv().unwrap(), Vec::<u8>::new());

        let text = snapshot_text(&term);
        assert!(text.contains("line-1"), "{text}");
        assert!(text.contains("line-2"), "{text}");
        assert!(text.contains("line-3"), "{text}");

        // Second call is an idempotent no-op.
        assert_eq!(term.disconnect(), Ok(()));
        assert_eq!(closed.load(Ordering::SeqCst), 1);
        assert!(snapshot_text(&term).contains("line-3"));
    }

    #[test]
    fn scrollback_text_spans_history_and_survives_scrolling() {
        let (mut term, mut output, _input) =
            Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
        let mut feed = String::new();
        for i in 0..30 {
            feed.push_str(&format!("row-{i:02}\r\n"));
        }
        output.feed_local(feed.as_bytes());
        let bottom_top = term.viewport_top_row();
        // Anchor on the viewport's first row, scroll up ten rows into history.
        let anchor = (bottom_top, 0);
        term.scroll_with_edges(10);
        let top = term.viewport_top_row();
        assert_eq!(top + 10, bottom_top);
        let text = term.scrollback_text((top, 0), (anchor.0, 6));
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines.len(), 11, "{text}");
        assert!(lines[0].starts_with("row-"), "{text}");
        assert!(lines[10].starts_with("row-"), "{text}");
        // Reversed endpoints produce the same text.
        assert_eq!(term.scrollback_text((anchor.0, 6), (top, 0)), text);
        assert!(term.scrollback_text((top, 3), (top, 3)).is_empty());
    }

    #[test]
    fn disconnect_before_install_control_closes_late_control() {
        let (term, output, _input) =
            Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
        let closed = Arc::new(AtomicUsize::new(0));
        assert_eq!(term.disconnect(), Ok(()));
        output.install_control(Box::new(SpyClose(closed.clone())));
        assert_eq!(closed.load(Ordering::SeqCst), 1);
        assert!(term.remote.lock().is_none());
    }

    #[test]
    fn disconnect_serial_keeps_session_alive_and_is_idempotent() {
        let (term, mut output, _input) =
            Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
        term.screen
            .serial
            .get_or_init(|| serial::Link::new(&term.screen, "COM1".into()));
        output.feed_local(b"boot ok");

        assert!(term.can_disconnect());
        assert_eq!(term.serial_state(), Some(SerialState::Connected));
        assert_eq!(term.disconnect(), Ok(()));
        assert_eq!(term.serial_state(), Some(SerialState::Disconnected));
        assert!(!term.exited());
        assert!(!term.can_disconnect());
        assert!(snapshot_text(&term).contains("boot ok"));

        let generation = term.serial_generation();
        assert_eq!(term.disconnect(), Ok(()));
        assert_eq!(term.serial_generation(), generation);
        assert_eq!(term.serial_state(), Some(SerialState::Disconnected));
    }
}

#[cfg(test)]
mod pty_options_tests {
    use super::Terminal;

    #[test]
    fn unsupported_term_is_rejected_before_launch() {
        for term in [
            "",
            "XTERM",
            "xterm ",
            "vt100\n",
            "xterm\0",
            "screen",
            "xterm;echo hi",
        ] {
            let error = Terminal::spawn_with_term(
                "not-a-program",
                &[],
                &std::env::temp_dir(),
                (80, 12),
                term,
                false,
            )
            .err();
            assert_eq!(error.as_deref(), Some("不支持的 TERM 类型"));
        }
    }

    #[test]
    fn child_receives_only_its_own_term_and_start_directory() {
        use std::time::{Duration, Instant};
        let parent_cwd = std::env::current_dir().unwrap();
        let parent_term = std::env::var_os("TERM");
        #[cfg(windows)]
        let (program, args) = (
            std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32")
                .join("cmd.exe"),
            ["/d", "/q", "/k"].map(String::from),
        );
        #[cfg(not(windows))]
        let (program, args) = (
            std::path::PathBuf::from("/bin/sh"),
            ["-c", r#"printf 'FTTERM=%s#\n' "$TERM"; pwd -P"#].map(String::from),
        );
        for term in Terminal::TERM_NAMES {
            let dir = tempfile::Builder::new()
                .prefix("ft pty ")
                .tempdir()
                .unwrap();
            let leaf = dir.path().file_name().unwrap().to_str().unwrap();
            let child = Terminal::spawn_with_term(
                program.to_str().unwrap(),
                &args,
                dir.path(),
                (256, 16),
                term,
                term == "xterm",
            )
            .unwrap();
            // A PTY command builder quotes multi-word argv for CreateProcessW.
            // cmd /c reparses those quotes as shell syntax. Send fixed commands
            // to interactive cmd instead, exactly as a terminal would.
            #[cfg(windows)]
            let child = {
                let mut child = child;
                assert!(child.send(b"echo FTTERM=%TERM%#\rcd\rexit\r"));
                child
            };
            let deadline = Instant::now() + Duration::from_secs(10);
            while !child.exited() {
                assert!(Instant::now() < deadline, "test PTY did not exit");
                std::thread::sleep(Duration::from_millis(5));
            }
            let frame = child.snapshot();
            let text: String = frame
                .lines
                .iter()
                .flatten()
                .map(|run| run.text.as_str())
                .collect();
            assert!(text.contains(&format!("FTTERM={term}#")), "{text}");
            assert!(text.contains(leaf), "{text}");
        }
        assert_eq!(std::env::current_dir().unwrap(), parent_cwd);
        assert_eq!(std::env::var_os("TERM"), parent_term);
    }
}
