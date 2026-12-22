//! Session receive tap. The real terminal still sees every original
//! byte. A bounded text history and an optional independent writer must not
//! block the device on disk I/O or retain an entire recording in memory.
use super::Screen;
use std::{
    collections::VecDeque,
    io::{self, BufWriter, Write},
    sync::{
        Arc, Mutex, Weak,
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

impl SerialLine {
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
        self.latest = line.number;
        self.bytes += line.text.len();
        self.lines.push_back(line);
        while self.bytes > MAX_BYTES || self.lines.len() > MAX_ROWS {
            self.bytes -= self.lines.pop_front().unwrap().text.len();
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
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let mut state = self.0.history.lock().unwrap();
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
        }
    }

    // Keep the log writer running across a UART reconnect, but flush any
    // partial text and discard unfinished ANSI decoder state from the old port.
    pub(super) fn end_stream(&self) {
        self.0.history.lock().unwrap().end_stream();
    }

    pub(super) fn finish(&self) {
        let mut state = self.0.history.lock().unwrap();
        state.end_stream();
        state.ended = true;
        if let Some(writer) = &mut state.writer {
            writer.tx = None;
        }
    }

    pub fn writing(&self) -> bool {
        self.0.history.lock().unwrap().writer.is_some()
    }

    pub fn recording(&self) -> bool {
        self.0.history.lock().unwrap().recording()
    }

    pub(super) fn take_error(&self) -> Option<&'static str> {
        self.0.history.lock().unwrap().error.take()
    }

    /// Clone only newly completed rows. A partial line is provisional and
    /// never advances the caller's cursor.
    pub fn since(&self, after: u64) -> SerialPage {
        let state = self.0.history.lock().unwrap();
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
        let mut state = self.0.history.lock().unwrap();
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
                let mut state = log.0.history.lock().unwrap();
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
        let mut state = self.0.history.lock().unwrap();
        let pending = state
            .writer
            .as_ref()
            .and_then(|w| w.first_live.as_ref())
            .unwrap_or(&state.decoder)
            .pending(state.latest + 1);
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

#[cfg(test)]
mod tests;
