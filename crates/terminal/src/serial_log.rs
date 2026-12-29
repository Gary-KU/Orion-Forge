//! Session receive tap. The real terminal still sees every original
//! byte. A bounded text history and an optional independent writer must not
//! block the device on disk I/O or retain an entire recording in memory.
use super::{Mutex, Screen};
use std::{
    collections::VecDeque,
    io::{self, BufWriter, Write},
    sync::{
        Arc, Weak,
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod decode;

const MAX_ROWS: usize = 4096;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const DISK_LIMIT: usize = 256 * 1024 * 1024;
const SLOW: &str = "会话日志写入队列已满，已停止记录，文件可能不完整";
const FAILED: &str = "会话日志写入失败，已停止记录，请检查磁盘空间";

#[derive(Clone)]
pub struct SerialLine {
    pub number: u64,
    pub text: Arc<str>,
    millis: u64,
}

/// Compact UTC receive-time gutter. Log files retain their established Z suffix.
pub fn serial_timestamp(millis: u64) -> String {
    format!(
        "[{:02}:{:02}:{:02}.{:03}]",
        millis / 3_600_000 % 24,
        millis / 60_000 % 60,
        millis / 1000 % 60,
        millis % 1000
    )
}

// Convert the receipt instant, including its historical daylight-saving rule.
// Reuse the last whole second across bursts of rows without locking the reader.
fn local_clock(millis: u64) -> u64 {
    thread_local! {
        static LAST: std::cell::Cell<Option<(u64,u64)>> = const { std::cell::Cell::new(None) };
    }
    let sec = millis / 1000;
    let sub = millis % 1000;
    if let Some((key, local)) = LAST.get()
        && key == sec
    {
        return local + sub;
    }
    let Ok(t) = sec.try_into() else {
        return millis;
    };
    let mut result = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: both pointers live through this call. Only read a successful result.
    #[cfg(windows)]
    let ok = unsafe { libc::localtime_s(result.as_mut_ptr(), &t) == 0 };
    #[cfg(unix)]
    let ok = unsafe { !libc::localtime_r(&t, result.as_mut_ptr()).is_null() };
    if !ok {
        return millis;
    }
    // SAFETY: the platform converter initialized result on success.
    let tm = unsafe { result.assume_init() };
    let local = ((tm.tm_hour * 60 + tm.tm_min) * 60 + tm.tm_sec) as u64 * 1000;
    LAST.set(Some((sec, local)));
    local + sub
}

pub fn local_serial_timestamp(millis: u64) -> String {
    serial_timestamp(local_clock(millis))
}

pub(super) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl SerialLine {
    pub fn local_timestamp(&self) -> String {
        let t = local_clock(self.millis);
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            t / 3_600_000 % 24,
            t / 60_000 % 60,
            t / 1000 % 60,
            t % 1000
        )
    }

    /// UTC wall time at receipt of the first byte, not time of rendering.
    pub fn timestamp(&self) -> String {
        let t = self.millis;
        format!(
            "{:02}:{:02}:{:02}.{:03}Z",
            t / 3_600_000 % 24,
            t / 60_000 % 60,
            t / 1000 % 60,
            t % 1000
        )
    }

    /// 'filter' is already ASCII-lowercased. Non-ASCII text matches literally.
    pub fn matches(&self, filter: &str) -> bool {
        filter.is_empty() || self.text.to_ascii_lowercase().contains(filter)
    }
}

pub struct SerialPage {
    pub first: u64,
    pub latest: u64,
    pub lines: Vec<SerialLine>,
    pub pending: Option<SerialLine>,
    pub recording: bool,
    pub busy: bool,
    pub ended: bool,
    pub message: &'static str,
}

#[derive(Clone)]
pub struct SerialLog(Arc<Shared>);

struct Shared {
    screen: Weak<Screen>,
    live_only: bool,
    history: Mutex<History>,
}

struct Writer {
    tx: Option<SyncSender<SerialLine>>,
    overflow: bool,
    // Only while the panel's pending line straddles a new SSH recording.
    first_live: Option<decode::Decoder>,
}

impl Writer {
    fn queue(&mut self, line: &SerialLine) {
        if let Some(tx) = &self.tx
            && tx.try_send(line.clone()).is_err()
        {
            self.tx = None;
            self.overflow = true;
        }
    }
}

#[derive(Default)]
struct History {
    decoder: decode::Decoder,
    // RX and local echo contribute to one visual sequence of logical lines.
    // Store (visual row, last completed RX number before the first local
    // glyph). Alacritty owns all cell contents and flags.
    visual_line: i64,
    echoed: VecDeque<(i64, u64)>,
    // CR-only progress updates belong in exports but occupy a single VT row.
    last_visual: Option<i64>,
    overwritten: VecDeque<u64>,
    lines: VecDeque<SerialLine>,
    bytes: usize,
    latest: u64,
    ended: bool,
    writer: Option<Writer>,
    message: &'static str,
    error: Option<&'static str>,
}

impl History {
    fn end_stream(&mut self) {
        if let Some(line) = std::mem::take(&mut self.decoder).pending(self.latest + 1) {
            self.push(line);
        }
    }

    fn push(&mut self, line: SerialLine) {
        if let Some(writer) = &mut self.writer
            && writer.tx.is_some()
        {
            if let Some(tail) = writer.first_live.take() {
                if let Some(new) = tail.pending(line.number) {
                    writer.queue(&new);
                }
            } else {
                writer.queue(&line);
            }
            if writer.overflow {
                // A blocked disk thread may not return for a long time.
                self.message = SLOW;
                self.error = Some(SLOW);
            }
        }
        if self.last_visual.replace(self.visual_line) == Some(self.visual_line) {
            self.overwritten.push_back(self.latest);
        }
        self.latest = line.number;
        self.bytes += line.text.len();
        self.lines.push_back(line);
        while self.bytes > MAX_BYTES || self.lines.len() > MAX_ROWS {
            let expired = self.lines.pop_front().unwrap();
            self.bytes -= expired.text.len();
            if self.overwritten.front() == Some(&expired.number) {
                self.overwritten.pop_front();
            }
        }
    }
    fn recording(&self) -> bool {
        self.writer.as_ref().is_some_and(|w| w.tx.is_some())
    }
}

impl SerialLog {
    pub(super) fn new(screen: Weak<Screen>) -> Self {
        Self::with_policy(screen, false)
    }

    pub(super) fn ssh(screen: Weak<Screen>) -> Self {
        Self::with_policy(screen, true)
    }

    fn with_policy(screen: Weak<Screen>, live_only: bool) -> Self {
        Self(Arc::new(Shared {
            screen,
            live_only,
            history: Mutex::default(),
        }))
    }

    pub(super) fn receive(&self, bytes: &[u8]) {
        self.receive_at(bytes, now_millis());
    }

    pub(super) fn note_echo(&self, breaks: i64, partial: bool) {
        let mut state = self.0.history.lock();
        let next = state.visual_line + breaks;
        let before = state.latest;
        for line in state.visual_line..next + i64::from(partial) {
            if state.echoed.back().map(|pair| pair.0) != Some(line) {
                if state.echoed.len() == MAX_ROWS {
                    state.echoed.pop_front();
                }
                state.echoed.push_back((line, before));
            }
        }
        state.visual_line = next;
    }

    pub(super) fn receive_at(&self, bytes: &[u8], stamp: u64) {
        let mut state = self.0.history.lock();
        if state.ended {
            return;
        }
        // The first fragment has its own edit/escape state. Once a newline
        // arrives, subsequent rows can share the normal receive decoder.
        if let Some(tail) = state.writer.as_mut().and_then(|w| w.first_live.as_mut()) {
            for &byte in bytes {
                if tail.feed(byte, stamp) {
                    break;
                }
            }
        }
        for &byte in bytes {
            if state.decoder.feed(byte, stamp) {
                let next = state.latest + 1;
                let line = state.decoder.take(next);
                state.push(line);
            }
            // Seal the old row before advancing on either LF or CRLF.
            if byte == b'\n' {
                state.visual_line += 1;
            }
        }
    }

    // Keep the log writer running across a UART reconnect, but flush any
    // partial text and discard unfinished ANSI decoder state from the old port.
    pub(super) fn end_stream(&self) {
        self.0.history.lock().end_stream();
    }

    pub(super) fn finish(&self) {
        let mut state = self.0.history.lock();
        state.end_stream();
        state.ended = true;
        if let Some(writer) = &mut state.writer {
            writer.tx = None;
        }
    }

    pub fn writing(&self) -> bool {
        self.0.history.lock().writer.is_some()
    }

    pub fn recording(&self) -> bool {
        self.0.history.lock().recording()
    }

    pub(super) fn take_error(&self) -> Option<&'static str> {
        self.0.history.lock().error.take()
    }

    /// Clone only newly completed rows. A partial line is provisional and
    /// never advances the caller's cursor.
    pub fn since(&self, after: u64) -> SerialPage {
        let state = self.0.history.lock();
        let count = state
            .latest
            .saturating_sub(after)
            .min(state.lines.len() as u64) as usize;
        SerialPage {
            first: state.latest + 1 - state.lines.len() as u64,
            latest: state.latest,
            lines: state
                .lines
                .range(state.lines.len() - count..)
                .cloned()
                .collect(),
            pending: state.decoder.pending(state.latest + 1),
            recording: state.recording(),
            busy: state.writer.is_some(),
            ended: state.ended,
            message: state.message,
        }
    }

    /// A snapshot always includes the panel history. Serial recordings include
    /// boot output. SSH recordings begin at the writer attachment boundary.
    pub fn export(
        &self,
        writer: impl Write + Send + 'static,
        follow: bool,
        timestamps: bool,
        filter: String,
    ) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(2048);
        let mut state = self.0.history.lock();
        if state.writer.is_some() {
            return Err("请先停止上一次记录并等待写入完成".into());
        }
        if follow && state.ended {
            return Err("会话已断开，仅可导出已有日志".into());
        }
        let live_only = follow && self.0.live_only;
        let mut rows = if live_only {
            VecDeque::new()
        } else {
            state.lines.clone()
        };
        if !follow && let Some(line) = state.decoder.pending(state.latest + 1) {
            rows.push_back(line);
        }
        let log = self.clone();
        std::thread::Builder::new()
            .name("session-log".into())
            .spawn(move || {
                let result = write_log(writer, rows, rx, timestamps, &filter.to_ascii_lowercase());
                let mut state = log.0.history.lock();
                let overflow = state.writer.take().is_some_and(|w| w.overflow);
                let error = match result {
                    Err(e) if e.kind() == io::ErrorKind::FileTooLarge => {
                        Some("会话日志已达到 256 MiB，已停止记录")
                    }
                    Err(_) => Some(FAILED),
                    Ok(()) if overflow => Some(SLOW),
                    Ok(()) => None,
                };
                state.message = error.unwrap_or("已写入本地日志");
                if !overflow || error != Some(SLOW) {
                    state.error = error;
                }
                drop(state);
                if let Some(screen) = log.0.screen.upgrade() {
                    screen.mark_changed();
                }
            })
            .map_err(|_| "无法启动会话日志写入线程")?;
        state.writer = Some(Writer {
            tx: follow.then_some(tx),
            overflow: false,
            first_live: if live_only {
                state.decoder.new_suffix()
            } else {
                None
            },
        });
        state.message = if follow {
            "正在记录，关闭面板后继续"
        } else {
            "正在导出"
        };
        drop(state);
        if let Some(screen) = self.0.screen.upgrade() {
            screen.mark_changed();
        }
        Ok(())
    }

    /// Flush the current partial row once. The underlying device stays open.
    pub fn stop(&self) {
        let mut state = self.0.history.lock();
        let pending = state
            .writer
            .as_ref()
            .and_then(|w| w.first_live.as_ref())
            .unwrap_or(&state.decoder)
            .pending(state.latest + 1);
        let mut changed = false;
        if let Some(writer) = &mut state.writer
            && writer.tx.is_some()
        {
            if let Some(line) = pending {
                writer.queue(&line);
            }
            writer.tx = None;
            writer.first_live = None;
            if writer.overflow {
                state.message = SLOW;
                state.error = Some(SLOW);
            } else {
                state.message = "正在完成写入";
            }
            changed = true;
        }
        drop(state);
        if changed && let Some(screen) = self.0.screen.upgrade() {
            screen.mark_changed();
        }
    }
}

fn write_log(
    writer: impl Write,
    rows: VecDeque<SerialLine>,
    rx: Receiver<SerialLine>,
    timestamps: bool,
    filter: &str,
) -> io::Result<()> {
    use mpsc::RecvTimeoutError;
    let mut out = BufWriter::new(writer);
    let mut remaining = DISK_LIMIT;
    let mut append = |out: &mut BufWriter<_>, line: SerialLine| -> io::Result<()> {
        if !line.matches(filter) {
            return Ok(());
        }
        let stamp = if timestamps {
            format!("{} ", line.timestamp())
        } else {
            String::new()
        };
        remaining = remaining
            .checked_sub(stamp.len() + line.text.len() + 1)
            .ok_or(io::ErrorKind::FileTooLarge)?;
        writeln!(out, "{stamp}{}", line.text)
    };
    for line in rows {
        append(&mut out, line)?;
    }
    out.flush()?;
    let mut flushed = Instant::now();
    loop {
        // No periodic wakeups while the port is quiet and nothing needs flushing.
        let received = if out.buffer().is_empty() {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(Duration::from_millis(250))
        };
        match received {
            Ok(line) => append(&mut out, line)?,
            Err(RecvTimeoutError::Timeout) => (),
            Err(RecvTimeoutError::Disconnected) => return out.flush(),
        }
        if flushed.elapsed() >= Duration::from_millis(250) {
            out.flush()?;
            flushed = Instant::now();
        }
    }
}

impl crate::Terminal {
    pub(super) fn serial_overlay(
        &self,
        term: &crate::Term<crate::Replies>,
        frame: &mut crate::Frame,
        cut: usize,
    ) {
        // Refresh the cached fingerprints after the UART overlay is known,
        // including the first frame after timestamps are turned off.
        #[cfg(windows)]
        let had_stamps = !frame.serial_timestamps.is_empty();
        self.stamp_rows(term, frame, cut);
        #[cfg(windows)]
        if had_stamps || !frame.serial_timestamps.is_empty() {
            for (i, (hash, line)) in frame.line_hashes.iter_mut().zip(&frame.lines).enumerate() {
                *hash = crate::line_fingerprint(
                    line,
                    frame.serial_timestamps.get(i).copied().flatten(),
                );
            }
        }
    }

    fn stamp_rows(&self, term: &crate::Term<crate::Replies>, frame: &mut crate::Frame, cut: usize) {
        use alacritty_terminal::{
            grid::Dimensions,
            index::Line,
            term::{TermMode, cell::Flags},
        };
        frame.serial_timestamps.clear();
        if !self.serial_timestamps() || term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let Some(log) = self.screen.log() else {
            return;
        };
        let grid = term.grid();
        let first = cut as i32 - grid.display_offset() as i32;
        let oldest = -(grid.history_size() as i32);
        let mut bottom = grid.cursor.point.line.0;
        let mut text = String::new();
        frame.serial_timestamps.resize(frame.lines.len(), None);
        let state = log.0.history.lock();
        let pending = state.decoder.pending(state.latest + 1);
        let mut visual_line = state.visual_line;
        // A trailing LF leaves a blank cursor row with no received text.
        // A bare CR returns to column zero without necessarily clearing it.
        if pending.is_none() && grid[Line(bottom)].into_iter().all(|c| c.c == ' ') {
            bottom -= 1;
            visual_line -= 1;
        }
        let replacing = pending.is_some() && state.last_visual == Some(state.visual_line);
        // Both histories are ordered by RX number. Walk them in lockstep
        // so a long sequence of progress updates needs no per-line search.
        let mut overwritten = state.overwritten.iter().rev().copied().peekable();
        let latest = state.latest;
        let visible_rx = state.lines.iter().rev().filter(move |line| {
            !(replacing && line.number == latest) && overwritten.next_if_eq(&line.number).is_none()
        });
        let mut rows = pending.iter().chain(visible_rx).peekable();
        let mut echoes = state.echoed.iter().rev().copied().peekable();
        while bottom >= first && rows.peek().is_some() {
            let mut top = bottom;
            while top > oldest
                && grid[Line(top - 1)][term.last_column()]
                    .flags
                    .contains(Flags::WRAPLINE)
            {
                top -= 1;
            }
            if top < first {
                break;
            }
            // An echo can equal an older RX line byte for byte. Exclude that
            // visual row before matching, even when it is below the viewport.
            // Mixed rows are conservatively left without a receive timestamp.
            while echoes.peek().is_some_and(|&(row, _)| row > visual_line) {
                echoes.next();
            }
            let echoed = echoes.next_if(|&(row, _)| row == visual_line);
            visual_line -= 1;
            if let Some((_, before)) = echoed {
                // RX text appended to an echoed prefix belongs to the mixed
                // row, never an earlier line which happens to have that text.
                while rows.peek().is_some_and(|line| line.number > before) {
                    rows.next();
                }
                bottom = top - 1;
                continue;
            }
            let visible = (top - first) as usize;
            if visible < frame.lines.len() {
                text.clear();
                let end = ((bottom - first) as usize).min(frame.lines.len() - 1);
                for row in &frame.lines[visible..=end] {
                    for run in row {
                        text.push_str(&run.text);
                    }
                    if text.len() > 8192 {
                        break;
                    }
                }
                // Boot logs are append-only but a VT can also rewrite rows,
                // print a local echo or clear the screen. Never guess a time
                // for text that cannot be matched to the receive-only tap.
                let visible_text = text.trim();
                let matched = rows.clone().take(4).position(|line| {
                    line.text.trim() == visible_text
                        || line
                            .text
                            .split_whitespace()
                            .eq(visible_text.split_whitespace())
                        || ((bottom - first) as usize >= frame.lines.len()
                            && !visible_text.is_empty()
                            && line.text.trim_start().starts_with(visible_text))
                });
                // Keep reconciliation of other VT rewrites bounded.
                if let Some(skip) = matched
                    && let Some(line) = rows.nth(skip)
                    && !visible_text.is_empty()
                {
                    frame.serial_timestamps[visible] = Some(line.millis);
                }
            } else {
                rows.next();
            }
            bottom = top - 1;
        }
    }
}

#[cfg(test)]
mod tests;
