//! Serial sessions share PTY rendering and input limits. One supervisor owns
//! device lifetime. User disconnect and unplug both close the generation gate.
use super::{Input, Screen, SerialLog, Size, Terminal};
use parking_lot::{Condvar, Mutex};
use serial2::{SerialPort, Settings};
use std::{
    borrow::Cow,
    io::{self, ErrorKind, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

mod config;
use config::configure;
#[cfg(any(windows, test))]
use config::sorted_ports;
#[cfg(any(not(windows), test))]
use config::sorted_unix_ports;
pub use config::{
    BaudPreset, FlowControl, LineEnding, Parity, SERIAL_BAUD_PRESETS, SerialConfig, StopBits,
    validate_baud,
};

const POLL: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialState {
    Connected,
    Waiting,
    Disconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialControl {
    Disconnect,
    Reconnect,
    StopRetry,
    Dtr(bool),
    Rts(bool),
    LocalEcho(bool),
    Baud(u32),
}

impl Terminal {
    pub fn serial_ports() -> io::Result<Vec<String>> {
        let ports = SerialPort::available_ports()?;
        let names = ports.iter().filter_map(|p| p.to_str());
        #[cfg(windows)]
        return Ok(sorted_ports(names));
        #[cfg(not(windows))]
        Ok(sorted_unix_ports(names))
    }
    pub fn open_serial(config: SerialConfig, cols: u16, rows: u16) -> Result<Self, String> {
        config.validate()?;
        #[cfg(windows)]
        let config = SerialConfig {
            port: config.port.to_ascii_uppercase(),
            ..config
        };
        open(config, Size::bounded(cols, rows))
    }
    pub fn serial_config(&self) -> Option<SerialConfig> {
        self.screen
            .serial
            .get()
            .map(|l| l.state.lock().config.clone())
    }
    pub fn serial_state(&self) -> Option<SerialState> {
        self.screen.serial.get().map(|l| {
            let phase = l.state.lock().phase;
            if self.exited() {
                SerialState::Disconnected
            } else {
                phase
            }
        })
    }
    /// Bind delayed UI actions to the current device, including while offline.
    /// A new physical connection always invalidates the previous generation.
    pub fn serial_generation(&self) -> Option<u64> {
        self.screen
            .serial
            .get()
            .map(|link| link.state.lock().generation)
    }
    pub fn serial_control(&self, control: SerialControl) -> Result<(), String> {
        let link = self.screen.serial.get().ok_or("当前标签不是串口")?;
        if self.exited() {
            return Err("串口会话已结束".into());
        }
        link.control(&self.screen, control)
    }
    pub fn serial_reconnecting(&self) -> bool {
        self.serial_state() == Some(SerialState::Waiting)
    }
    pub fn set_serial_timestamps(&self, enabled: bool) {
        if enabled && self.screen.log().is_none() {
            let _ = self.enable_session_log();
        }
        if self.screen.timestamps.swap(enabled, Ordering::AcqRel) != enabled {
            self.screen.repaint.store(true, Ordering::Release);
            self.screen.mark_changed();
        }
    }
    pub fn serial_timestamps(&self) -> bool {
        self.screen.timestamps.load(Ordering::Acquire)
    }
}

struct State {
    config: SerialConfig,
    phase: SerialState,
    notice: Option<Cow<'static, str>>,
    generation: u64,
    immediate: bool,
    pending_baud: Option<u32>,
}

pub(super) struct Link {
    pub(super) log: SerialLog,
    state: Mutex<State>,
    changed: Condvar,
}

impl Link {
    #[cfg(test)]
    pub(super) fn new(screen: &Arc<Screen>, name: String) -> Self {
        Self::with_config(
            screen,
            SerialConfig {
                port: name,
                ..Default::default()
            },
        )
    }
    fn with_config(screen: &Arc<Screen>, config: SerialConfig) -> Self {
        Self {
            log: SerialLog::new(Arc::downgrade(screen)),
            state: Mutex::new(State {
                config,
                phase: SerialState::Connected,
                notice: None,
                generation: 0,
                immediate: false,
                pending_baud: None,
            }),
            changed: Condvar::new(),
        }
    }

    // Call under the state mutex to avoid a lost wakeup between a disconnected
    // supervisor checking the shutdown flag and parking on the condvar.
    pub(super) fn wake(&self) {
        let _guard = self.state.lock();
        self.changed.notify_one();
    }

    pub(super) fn line_ending(&self) -> LineEnding {
        self.state.lock().config.line_ending
    }

    fn connected(&self) -> bool {
        self.state.lock().phase == SerialState::Connected
    }

    fn control(&self, screen: &Screen, control: SerialControl) -> Result<(), String> {
        let mut state = self.state.lock();
        match control {
            // The device can finish reconnecting while a stale button click
            // is being dispatched. Test and act under the same state lock.
            SerialControl::Reconnect if state.phase == SerialState::Connected => return Ok(()),
            SerialControl::Reconnect if state.phase == SerialState::Waiting && state.immediate => {
                return Ok(());
            }
            SerialControl::Disconnect if state.phase == SerialState::Disconnected => return Ok(()),
            SerialControl::StopRetry if state.phase != SerialState::Waiting => return Ok(()),
            SerialControl::Disconnect | SerialControl::Reconnect | SerialControl::StopRetry => {
                let connecting = control == SerialControl::Reconnect;
                state.generation = state.generation.wrapping_add(1);
                state.immediate = connecting;
                state.pending_baud = None;
                state.phase = if connecting {
                    SerialState::Waiting
                } else {
                    SerialState::Disconnected
                };
                state.notice = Some(Cow::Borrowed(if connecting {
                    "正在重连"
                } else if control == SerialControl::StopRetry {
                    "已停止重试，可手动重连"
                } else {
                    "已手动断开，未发送的输入不会重发"
                }));
                self.changed.notify_one();
            }
            SerialControl::LocalEcho(value) => state.config.local_echo = value,
            SerialControl::Baud(baud) => {
                validate_baud(baud)?;
                if state.config.baud == baud {
                    return Ok(());
                }
                state.config.baud = baud;
                if state.phase == SerialState::Connected {
                    state.pending_baud = Some(baud);
                } else {
                    state.pending_baud = None;
                    state.notice = Some(Cow::Owned(format!("已切换波特率 {baud}")));
                }
            }
            SerialControl::Rts(_) if state.config.flow_control == FlowControl::RtsCts => {
                return Err("硬件流控已接管 RTS".into());
            }
            _ if state.phase != SerialState::Connected => {
                return Err("串口尚未连接，不能切换控制线".into());
            }
            SerialControl::Dtr(on) => state.config.dtr = on,
            SerialControl::Rts(on) => state.config.rts = on,
        }
        screen.mark_changed();
        Ok(())
    }

    fn lost(&self, screen: &Screen) {
        let mut state = self.state.lock();
        if state.phase != SerialState::Connected || screen.exited.load(Ordering::Acquire) {
            return;
        }
        state.generation = state.generation.wrapping_add(1);
        state.pending_baud = None;
        if state.config.auto_reconnect {
            state.phase = SerialState::Waiting;
            state.notice = Some(Cow::Borrowed("串口断开，正在重连。未完成的输入不会重发"));
        } else {
            state.phase = SerialState::Disconnected;
            state.notice = Some(Cow::Borrowed("串口断开，请手动重连。未完成的输入不会重发"));
        }
        screen.mark_changed();
    }

    fn reopen<T>(
        &self,
        screen: &Screen,
        retry: Duration,
        mut open: impl FnMut(&SerialConfig) -> io::Result<T>,
    ) -> Option<T> {
        let mut state = self.state.lock();
        let mut failures = 0u32;
        let mut last_generation = state.generation;
        loop {
            if state.generation != last_generation {
                last_generation = state.generation;
                failures = 0;
            }
            let wait_until = Instant::now() + retry;
            while !screen.exited.load(Ordering::Acquire) {
                if state.phase == SerialState::Disconnected {
                    self.changed.wait(&mut state);
                } else if !state.immediate && Instant::now() < wait_until {
                    self.changed.wait_until(&mut state, wait_until);
                } else {
                    break;
                }
            }
            if screen.exited.load(Ordering::Acquire) {
                state.phase = SerialState::Disconnected;
                return None;
            }
            if state.generation != last_generation {
                last_generation = state.generation;
                failures = 0;
            }
            let config = state.config.clone();
            let generation = state.generation;
            state.immediate = false;
            drop(state);
            let result = open(&config);
            state = self.state.lock();
            if generation != state.generation
                || state.config.baud != config.baud
                || screen.exited.load(Ordering::Acquire)
            {
                if screen.exited.load(Ordering::Acquire) {
                    state.phase = SerialState::Disconnected;
                } else if state.config.baud != config.baud {
                    state.immediate = true;
                }
                // Even closing a stale device can block inside a driver.
                drop(state);
                drop(result);
                state = self.state.lock();
                continue;
            }
            if let Ok(pair) = result {
                state.generation = state.generation.wrapping_add(1);
                state.pending_baud = None;
                state.phase = SerialState::Connected;
                state.notice = Some(Cow::Borrowed("已重新连接"));
                screen.mark_changed();
                return Some(pair);
            }
            if !config.auto_reconnect {
                state.phase = SerialState::Disconnected;
                state.notice = Some(Cow::Borrowed("重连失败，请检查设备和端口占用"));
                screen.mark_changed();
            } else {
                failures = failures.saturating_add(1);
                if failures == 2 {
                    state.notice = Some(Cow::Borrowed("重连失败，正在继续重试，请检查设备和端口占用"));
                    screen.mark_changed();
                }
            }
        }
    }

    pub(super) fn take_notice(&self) -> Option<String> {
        let mut state = self.state.lock();
        state
            .notice
            .take()
            .map(|s| format!("{} · {s}", state.config.port))
    }
}

impl Screen {
    // Serialize only UART submissions with disconnect. A key or an entire
    // paste must either belong to the old queue or be rejected while offline.
    pub(super) fn queue_input_for(
        &self,
        expected: Option<u64>,
        submit: impl FnOnce() -> bool,
    ) -> bool {
        if let Some(link) = self.serial.get() {
            let state = link.state.lock();
            state.phase == SerialState::Connected
                && expected.is_none_or(|id| id == state.generation)
                && submit()
        } else {
            expected.is_none() && submit()
        }
    }
}

struct SerialReader<'a, R> {
    reader: R,
    screen: &'a Screen,
    link: &'a Link,
}

impl<R: Read> Read for SerialReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while !self.screen.exited.load(Ordering::Acquire) && self.link.connected() {
            let result = self.reader.read(buf);
            if self.screen.exited.load(Ordering::Acquire) || !self.link.connected() {
                return Ok(0);
            }
            match result {
                // Rust on Windows maps ERROR_OPERATION_ABORTED to TimedOut.
                // serial2 idle timeouts have no OS code. A driver cancelling
                // pending reads on unplug must not leave us spinning forever.
                #[cfg(windows)]
                Err(e) if e.raw_os_error() == Some(995) => {
                    return Err(ErrorKind::NotConnected.into());
                }
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                result => return result,
            }
        }
        Ok(0)
    }
}

trait DeviceWriter: Write {
    fn set_line(&self, pin: SerialControl) -> io::Result<()>;
    fn set_baud(&self, _baud: u32) -> io::Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
}

impl DeviceWriter for SerialPort {
    fn set_line(&self, pin: SerialControl) -> io::Result<()> {
        match pin {
            SerialControl::Dtr(on) => self.set_dtr(on),
            SerialControl::Rts(on) => self.set_rts(on),
            _ => Err(ErrorKind::InvalidInput.into()),
        }
    }

    fn set_baud(&self, baud: u32) -> io::Result<()> {
        let mut settings = self.get_configuration()?;
        settings.set_baud_rate(baud)?;
        self.set_configuration(&settings)
    }
}

fn write_block(config: &SerialConfig) -> usize {
    let bits = 2
        + usize::from(config.data_bits)
        + usize::from(config.stop_bits == StopBits::Two)
        + usize::from(config.parity != Parity::None);
    (config.baud as usize / (10 * bits)).clamp(1, 4096)
}

fn sync_baud(writer: &impl DeviceWriter, screen: &Screen, link: &Link, block: &mut usize) {
    let baud = {
        let state = link.state.lock();
        if state.phase != SerialState::Connected {
            return;
        }
        let Some(baud) = state.pending_baud else {
            return;
        };
        baud
    };
    match writer.set_baud(baud) {
        Ok(()) => {
            let mut state = link.state.lock();
            if state.phase != SerialState::Connected {
                return;
            }
            if state.pending_baud == Some(baud) {
                state.pending_baud = None;
                *block = write_block(&state.config);
                state.notice = Some(Cow::Owned(format!("已切换波特率 {baud}")));
                screen.mark_changed();
            }
        }
        Err(_) => {
            let mut state = link.state.lock();
            if state.phase != SerialState::Connected {
                return;
            }
            let target = state.config.baud;
            state.pending_baud = None;
            state.generation = state.generation.wrapping_add(1);
            state.immediate = true;
            state.phase = SerialState::Waiting;
            state.notice = Some(Cow::Owned(format!(
                "驱动不支持在线切换波特率，正在以 {target} 重新打开"
            )));
            screen.mark_changed();
            link.changed.notify_one();
        }
    }
}

// Control lines share the writer's exclusive device lifetime. Never perform
// a driver call on the UI thread or while holding a shared mutex.
fn sync_lines(
    writer: &impl DeviceWriter,
    screen: &Screen,
    link: &Link,
    applied: &mut (bool, bool),
) {
    let (dtr, rts) = {
        let state = link.state.lock();
        if state.phase != SerialState::Connected {
            return;
        }
        (state.config.dtr, state.config.rts)
    };
    for (pin, current, wanted) in [
        (SerialControl::Dtr(dtr), &mut applied.0, dtr),
        (SerialControl::Rts(rts), &mut applied.1, rts),
    ] {
        if *current == wanted {
            continue;
        }
        if writer.set_line(pin).is_ok() {
            *current = wanted;
        } else {
            let mut state = link.state.lock();
            if state.phase != SerialState::Connected {
                continue;
            }
            if matches!(pin, SerialControl::Dtr(_)) {
                state.config.dtr = *current;
                state.notice = Some(Cow::Borrowed("DTR 切换失败，已恢复原设置"));
            } else {
                state.config.rts = *current;
                state.notice = Some(Cow::Borrowed("RTS 切换失败，已恢复原设置"));
            }
            screen.mark_changed();
        }
    }
}

fn echo(screen: &Screen, data: &[u8]) {
    // Render text only. A locally echoed ESC query must never produce a UART
    // reply or put the receive parser in the middle of a control sequence.
    use alacritty_terminal::vte::ansi::Handler;
    let text = String::from_utf8_lossy(data);
    let mut chars = text.chars().peekable();
    let mut cr = false;
    while chars.peek().is_some() && !screen.exited.load(Ordering::Acquire) {
        let mut term = screen.term.lock();
        let mut breaks = 0;
        let mut partial = false;
        for ch in chars.by_ref().take(1024) {
            match ch {
                '\r' | '\n' if ch == '\r' || !cr => {
                    term.carriage_return();
                    term.linefeed();
                    breaks += 1;
                    partial = false;
                }
                '\u{8}' | '\u{7f}' => term.backspace(),
                '\t' => term.put_tab(1),
                _ if !ch.is_control() => {
                    term.input(ch);
                    partial = true;
                }
                _ => {}
            }
            cr = ch == '\r';
        }
        // One update per chunk, while the renderer still cannot see the new
        // cells. Never put local text into the receive log or its writer.
        if let Some(link) = screen.serial.get() {
            link.log.note_echo(breaks, partial);
        }
    }
    screen.mark_changed();
}

// Keep in-flight large packets in the bounded budget until the writer has
// either delivered them or discarded their tail on cancellation/error.
struct InFlight<'a>(&'a AtomicUsize, usize);
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::Relaxed);
    }
}

fn pump_input(
    mut writer: impl DeviceWriter,
    rx: &Receiver<Vec<u8>>,
    pending: &AtomicUsize,
    screen: &Screen,
    link: &Link,
    mut applied: (bool, bool),
) -> io::Result<()> {
    let mut block = write_block(&link.state.lock().config);
    while !screen.exited.load(Ordering::Acquire) && link.connected() {
        sync_baud(&writer, screen, link, &mut block);
        if !link.connected() {
            return Ok(());
        }
        sync_lines(&writer, screen, link, &mut applied);
        let data = match rx.recv_timeout(POLL) {
            Ok(data) => data,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let _in_flight = InFlight(pending, data.len());
        for chunk in data.chunks(block) {
            if screen.exited.load(Ordering::Acquire) || !link.connected() {
                return Ok(());
            }
            sync_baud(&writer, screen, link, &mut block);
            if !link.connected() {
                return Ok(());
            }
            sync_lines(&writer, screen, link, &mut applied);
            // write_all would retry short writes and EINTR internally even
            // after Disconnect had already closed this generation.
            let mut remaining = chunk;
            while !remaining.is_empty() {
                if screen.exited.load(Ordering::Acquire) || !link.connected() {
                    return Ok(());
                }
                match writer.write(remaining) {
                    Ok(0) => return Err(ErrorKind::WriteZero.into()),
                    Ok(n) => remaining = &remaining[n..],
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            }
        }
        let local_echo = {
            let state = link.state.lock();
            state.phase == SerialState::Connected && state.config.local_echo
        };
        if local_echo {
            echo(screen, &data);
        }
    }
    Ok(())
}

// The scoped writer releases its exclusive handle before any reconnect.
// Terminal replies and input from the old generation must never be replayed.
fn supervise<R: Read, W: DeviceWriter + Send>(
    screen: &Screen,
    mut rx: Receiver<Vec<u8>>,
    pending: &AtomicUsize,
    mut initial: (bool, bool),
    mut pair: (R, W),
    mut reopen: impl FnMut(&SerialConfig) -> io::Result<(R, W)>,
    retry: Duration,
) {
    let link = screen.serial.get().expect("serial session");
    while !screen.exited.load(Ordering::Acquire) {
        let (reader, writer) = pair;
        let queue = &mut rx;
        let started = thread::scope(|scope| {
            let task = thread::Builder::new()
                .name("serial-write".into())
                .spawn_scoped(scope, move || {
                    if pump_input(writer, queue, pending, screen, link, initial).is_err() {
                        let was_connected = link.connected();
                        link.lost(screen);
                        if was_connected {
                            screen.write_failed();
                        }
                    }
                });
            if task.is_err() {
                screen.write_failed();
                return false;
            }
            let _ = screen.read_stream(
                SerialReader {
                    reader,
                    screen,
                    link,
                },
                false,
            );
            link.lost(screen);
            true
        });
        if !started || screen.exited.load(Ordering::Acquire) {
            break;
        }
        for unsent in rx.try_iter() {
            pending.fetch_sub(unsent.len(), Ordering::Relaxed);
        }
        link.log.end_stream();
        let Some(next) = link.reopen(screen, retry, |config| {
            let pair = reopen(config)?;
            Ok(((config.dtr, config.rts), pair))
        }) else {
            break;
        };
        (initial, pair) = next;
    }
    link.state.lock().phase = SerialState::Disconnected;
    screen.finish();
}

fn open(config: SerialConfig, size: Size) -> Result<Terminal, String> {
    let pair = configure(&config).map_err(|e| {
        format!(
            "{} ({} {}) {e}",
            config.port,
            config.baud,
            config.protocol()
        )
    })?;
    let initial = (config.dtr, config.rts);
    let (sender, rx) = sync_channel(128);
    let pending = Arc::new(AtomicUsize::new(0));
    let input = Input {
        sender,
        pending: pending.clone(),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let screen = Screen::new(size, &input, notify);
    screen
        .serial
        .get_or_init(|| Link::with_config(&screen, config));
    let incoming = screen.clone();
    thread::Builder::new()
        .name("serial-read".into())
        .spawn(move || {
            supervise(&incoming, rx, &pending, initial, pair, configure, RETRY);
        })
        .map_err(|e| e.to_string())?;
    Ok(Terminal {
        screen,
        master: Arc::new(Mutex::new(None)),
        remote: Arc::new(Mutex::new(None)),
        killer: None,
        input,
        wakeups,
        size,
    })
}

#[cfg(test)]
mod tests;
