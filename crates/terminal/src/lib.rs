//! PTY ownership and terminal emulation. No dependency on a GUI runtime.
mod cwd;
mod keywords;
mod lifecycle;
mod open;
mod paste;
pub use paste::forbidden_paste_char;
mod prompt;
mod remote_io;
pub use remote_io::{RemoteInput, RemoteOutput};
mod render;
mod screen;
use screen::Screen;
mod scrollback;
pub use scrollback::{ScrollState, SearchHit};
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
use std::{
    io::{ErrorKind, Read},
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

impl Terminal {
    pub fn set_keywords(&self, keywords: Option<Arc<Keywords>>) {
        *self.screen.keywords.lock() = keywords;
        self.screen.repaint.store(true, Ordering::Release);
        self.screen.mark_changed();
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

#[cfg(test)]
mod prompt_tests {
    use super::prompt::{extract_prompt_command, looks_like_prompt};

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
mod disconnect_tests;
#[cfg(test)]
mod pty_options_tests;
#[cfg(test)]
mod tests;
