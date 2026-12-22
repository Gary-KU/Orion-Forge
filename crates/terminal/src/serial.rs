//! Windows COM sessions sharing the same VT parser and input budget as PTY sessions.

use super::{Input, Screen, SerialLog, Size, Terminal};
use serial2::{CharSize, FlowControl, Parity, SerialPort, Settings, StopBits};
use std::{
    io::{self, ErrorKind, Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, sync_channel},
    },
    thread,
    time::Duration,
};

const POLL: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_millis(500);

impl Terminal {
    /// Discovery only. Do not open or probe devices (including occupied ports).
    pub fn serial_ports() -> io::Result<Vec<String>> {
        SerialPort::available_ports()
            .map(|ports| sorted_ports(ports.iter().filter_map(|path| path.to_str())))
    }

    pub fn serial_reconnecting(&self) -> bool {
        !self.exited()
            && self
                .screen
                .serial
                .get()
                .is_some_and(|link| !link.connected())
    }
}

fn sorted_ports<'a>(ports: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut numbers: Vec<_> = ports.filter_map(port_number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers.into_iter().map(|n| format!("COM{n}")).collect()
}

fn port_number(port: &str) -> Option<u16> {
    let prefix = port.get(..3)?;
    let number = &port[3..];
    if !prefix.eq_ignore_ascii_case("COM")
        || number.starts_with('0')
        || !number.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    number.parse().ok().filter(|n| (1..=4096).contains(n))
}

fn validate(port: &str, baud: u32) -> Result<String, String> {
    if port_number(port).is_none() {
        return Err("请输入 COM1 至 COM4096 格式的串口名".into());
    }
    if !(50..=12_000_000).contains(&baud) {
        return Err("波特率范围为 50 至 12000000，实际支持值取决于串口驱动".into());
    }
    Ok(port.to_ascii_uppercase())
}

fn configure(name: &str, baud: u32) -> io::Result<(SerialPort, SerialPort)> {
    let mut port = SerialPort::open(name, |mut settings: Settings| {
        settings.set_raw();
        settings.set_baud_rate(baud)?;
        settings.set_char_size(CharSize::Bits8);
        settings.set_parity(Parity::None);
        settings.set_stop_bits(StopBits::One);
        // serial2 on Windows sets DTR_CONTROL_DISABLE and RTS_CONTROL_DISABLE
        // together in this DCB. Never pulse either line after opening.
        settings.set_flow_control(FlowControl::None);
        Ok(settings)
    })?;
    port.set_read_timeout(POLL)?;
    port.set_write_timeout(Duration::from_millis(500))?;
    let writer = port.try_clone()?;
    Ok((port, writer))
}

struct State {
    connected: bool,
    changed: bool,
}

pub(super) struct Link {
    pub(super) log: SerialLog,
    name: String,
    state: Mutex<State>,
}

impl Link {
    pub(super) fn new(screen: &Arc<Screen>, name: String) -> Self {
        Self {
            log: SerialLog::new(Arc::downgrade(screen)),
            name,
            state: Mutex::new(State {
                connected: true,
                changed: false,
            }),
        }
    }

    fn connected(&self) -> bool {
        self.state.lock().unwrap().connected
    }

    fn change(&self, screen: &Screen, connected: bool) {
        let mut state = self.state.lock().unwrap();
        if state.connected != connected && !screen.exited.load(Ordering::Acquire) {
            state.connected = connected;
            state.changed = true;
            screen.mark_changed();
        }
    }

    pub(super) fn take_notice(&self) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        if !std::mem::take(&mut state.changed) {
            return None;
        }
        let message = if state.connected {
            "已重新连接"
        } else {
            "串口断开，正在重连。未完成的输入不会重发"
        };
        Some(format!("{} · {message}", self.name))
    }
}

impl Screen {
    // Serialize only UART submissions with disconnect. A key or an entire
    // paste must either belong to the old queue or be rejected while offline.
    pub(super) fn queue_input(&self, submit: impl FnOnce() -> bool) -> bool {
        if let Some(link) = self.serial.get() {
            let state = link.state.lock().unwrap();
            state.connected && submit()
        } else {
            submit()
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
            match self.reader.read(buf) {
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

fn pump_input(
    mut writer: impl Write,
    rx: &Receiver<Vec<u8>>,
    pending: &AtomicUsize,
    screen: &Screen,
    link: &Link,
    baud: u32,
) -> io::Result<()> {
    // 8N1 uses ten bits per byte. Check shutdown between ~100 ms of wire data.
    let block = (baud as usize / 100).clamp(1, 4096);
    while !screen.exited.load(Ordering::Acquire) && link.connected() {
        let data = match rx.recv_timeout(POLL) {
            Ok(data) => data,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        pending.fetch_sub(data.len(), Ordering::Relaxed);
        for chunk in data.chunks(block) {
            if screen.exited.load(Ordering::Acquire) || !link.connected() {
                return Ok(());
            }
            writer.write_all(chunk)?;
        }
    }
    Ok(())
}

// The reader owns each generation. A scoped writer must release the previous
// handle before another exclusive Windows COM open can succeed. No thread is
// spawned for failed retries, and no port is chosen by enumeration order.
fn supervise<R: Read, W: Write + Send>(
    screen: &Screen,
    mut rx: Receiver<Vec<u8>>,
    pending: &AtomicUsize,
    baud: u32,
    mut pair: (R, W),
    mut reopen: impl FnMut(&str, u32) -> io::Result<(R, W)>,
    retry: Duration,
) {
    let link = screen.serial.get().expect("serial session");
    'session: while !screen.exited.load(Ordering::Acquire) {
        let (reader, writer) = pair;
        let queue = &mut rx;
        let started = thread::scope(|scope| {
            let task = thread::Builder::new()
                .name("serial-write".into())
                .spawn_scoped(scope, move || {
                    if pump_input(writer, queue, pending, screen, link, baud).is_err() {
                        link.change(screen, false);
                        screen.write_failed();
                    }
                });
            if task.is_err() {
                screen.write_failed();
                return false;
            }
            // EOF and non-idle read errors both end this device generation.
            let _ = screen.read_stream(
                SerialReader {
                    reader,
                    screen,
                    link,
                },
                false,
            );
            link.change(screen, false);
            true
        });
        if !started || screen.exited.load(Ordering::Acquire) {
            break;
        }

        // The parser has stopped producing replies and the gate is closed.
        // Discard unsent bytes instead of replaying commands on a new device.
        for unsent in rx.try_iter() {
            pending.fetch_sub(unsent.len(), Ordering::Relaxed);
        }
        link.log.end_stream();
        pair = loop {
            let mut remaining = retry;
            while !remaining.is_zero() {
                if screen.exited.load(Ordering::Acquire) {
                    break 'session;
                }
                let step = POLL.min(remaining);
                thread::sleep(step);
                remaining -= step;
            }
            if screen.exited.load(Ordering::Acquire) {
                break 'session;
            }
            if let Ok(pair) = reopen(&link.name, baud) {
                link.change(screen, true);
                break pair;
            }
        };
    }
    screen.finish();
}

pub(super) fn open(port: &str, baud: u32, size: Size) -> Result<Terminal, String> {
    let name = validate(port, baud)?;
    let pair = configure(&name, baud).map_err(|e| format!("{name} ({baud} 8N1) {e}"))?;
    let (sender, rx) = sync_channel(128);
    let pending = Arc::new(AtomicUsize::new(0));
    let input = Input {
        sender,
        pending: pending.clone(),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let screen = Screen::new(size, &input, notify);
    screen.serial.get_or_init(|| Link::new(&screen, name));
    let incoming = screen.clone();
    thread::Builder::new()
        .name("serial-read".into())
        .spawn(move || {
            supervise(&incoming, rx, &pending, baud, pair, configure, RETRY);
        })
        .map_err(|e| e.to_string())?;

    Ok(Terminal {
        screen,
        master: Arc::new(Mutex::new(None)),
        killer: None,
        input,
        wakeups,
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session() -> (Terminal, Receiver<Vec<u8>>) {
        let (sender, rx) = sync_channel(8);
        let input = Input {
            sender,
            pending: Arc::default(),
        };
        let (notify, wakeups) = async_channel::bounded(1);
        let size = Size(80, 6);
        let screen = Screen::new(size, &input, notify);
        screen
            .serial
            .get_or_init(|| Link::new(&screen, "COM17".into()));
        (
            Terminal {
                screen,
                master: Arc::default(),
                killer: None,
                input,
                wakeups,
                size,
            },
            rx,
        )
    }

    #[test]
    fn enumerated_ports_are_strict_deduplicated_and_numerically_sorted() {
        let ports = [
            "COM10",
            "com1",
            "COM2",
            "COM01",
            "CoM2",
            "COM4096",
            "COM4097",
            "COM1:",
            "LPT7",
            "串口",
            "/dev/ttyUSB0",
            r"\\.\COM6",
            "COM8\n",
        ];
        assert_eq!(
            sorted_ports(ports.into_iter()),
            ["COM1", "COM2", "COM10", "COM4096"]
        );
        assert!(sorted_ports(std::iter::empty()).is_empty());
    }

    #[test]
    fn accepts_com_names_only_and_bounds_baud() {
        assert_eq!(validate("com12", 115_200).unwrap(), "COM12");
        assert!(validate("COM4096", 1_500_000).is_ok());
        for port in [
            "",
            "COM",
            "COM0",
            "COM01",
            "COM4097",
            "COM+3",
            "COM1:",
            "COM1\n",
            r"\\.\COM1",
            "LPT1",
            "test.txt",
        ] {
            assert!(validate(port, 115_200).is_err(), "{port:?}");
        }
        for baud in [0, 49, 12_000_001, u32::MAX] {
            assert!(validate("COM1", baud).is_err());
        }
    }

    #[test]
    fn idle_timeout_then_input_then_close() {
        struct Quiet(bool);
        impl Read for Quiet {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if !self.0 {
                    self.0 = true;
                    return Err(ErrorKind::TimedOut.into());
                }
                buf[0] = b'x';
                Ok(1)
            }
        }
        let (term, _) = test_session();
        let mut input = SerialReader {
            reader: Quiet(false),
            screen: &term.screen,
            link: term.screen.serial.get().unwrap(),
        };
        let mut buf = [0];
        assert_eq!(input.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'x');
        term.screen.exited.store(true, Ordering::Release);
        assert_eq!(input.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn serial_writer_preserves_bytes_and_releases_budget() {
        let (tx, rx) = sync_channel(2);
        tx.send(b"abc".to_vec()).unwrap();
        tx.send(vec![0, 255]).unwrap();
        drop(tx);
        let pending = AtomicUsize::new(5);
        let mut bytes = Vec::new();
        let (term, _) = test_session();
        pump_input(
            &mut bytes,
            &rx,
            &pending,
            &term.screen,
            term.screen.serial.get().unwrap(),
            100,
        )
        .unwrap();
        assert_eq!(bytes, b"abc\0\xff");
        assert_eq!(pending.load(Ordering::Relaxed), 0);
    }

    #[cfg(windows)]
    #[test]
    fn cancelled_windows_transfer_is_not_an_idle_timeout() {
        struct Cancelled(bool);
        impl Read for Cancelled {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                assert!(!self.0, "driver cancellation must end the current read");
                self.0 = true;
                Err(io::Error::from_raw_os_error(995))
            }
        }
        let (term, _) = test_session();
        let mut input = SerialReader {
            reader: Cancelled(false),
            screen: &term.screen,
            link: term.screen.serial.get().unwrap(),
        };
        assert_eq!(
            input.read(&mut [0]).unwrap_err().kind(),
            ErrorKind::NotConnected
        );
    }

    #[test]
    fn read_failure_retries_same_port_keeps_grid_and_recording_and_resets_parsers() {
        struct Boot(Arc<Screen>, u8);
        impl Read for Boot {
            fn read(&mut self, mut buf: &mut [u8]) -> io::Result<usize> {
                self.1 += 1;
                match self.1 {
                    1 => buf.write(b"first boot\r\nunfinished\x1b]52;c;ignored"),
                    2 => Err(ErrorKind::BrokenPipe.into()),
                    3 => {
                        let link = self.0.serial.get().unwrap();
                        assert!(link.take_notice().unwrap().contains("已重新连接"));
                        assert!(link.log.recording());
                        buf.write(b"\r\nsecond boot\r\n")
                    }
                    _ => {
                        self.0.exited.store(true, Ordering::Release);
                        Ok(0)
                    }
                }
            }
        }
        let (mut term, rx) = test_session();
        let screen = term.screen.clone();
        let pending = term.input.pending.clone();
        let log = term.serial_log().unwrap();
        log.export(io::sink(), true, false, String::new()).unwrap();
        let mut attempts = 0;
        supervise(
            &screen,
            rx,
            &pending,
            1_500_000,
            (Boot(screen.clone(), 0), io::sink()),
            |name, baud| {
                attempts += 1;
                assert_eq!((name, baud), ("COM17", 1_500_000));
                assert!(term.serial_reconnecting());
                assert!(!term.exited() && log.recording());
                assert!(!term.send(b"must not replay"));
                assert!(term.paste("nor this", false).is_err());
                if attempts == 1 {
                    assert!(term.take_io_error().unwrap().contains("正在重连"));
                    return Err(ErrorKind::NotFound.into());
                }
                assert!(term.take_io_error().is_none());
                Ok((Boot(screen.clone(), 2), io::sink()))
            },
            Duration::ZERO,
        );
        assert_eq!(attempts, 2);
        let rows = term.recent_rows().join("\n");
        assert!(rows.contains("first boot") && rows.contains("second boot"));
        let page = log.since(0);
        assert!(page.ended && !page.recording);
        let text: Vec<_> = page.lines.iter().map(|line| &*line.text).collect();
        assert_eq!(text, ["first boot", "unfinished", "", "second boot"]);
    }

    #[test]
    fn writer_failure_stops_quiet_reader_and_releases_unsent_budget_before_retry() {
        struct Quiet(std::time::Instant);
        impl Read for Quiet {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                assert!(self.0.elapsed() < Duration::from_secs(3));
                thread::sleep(Duration::from_millis(1));
                Err(ErrorKind::TimedOut.into())
            }
        }
        struct Unplugged;
        impl Write for Unplugged {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (mut term, rx) = test_session();
        assert!(term.send(b"one"));
        assert!(term.send(b"two"));
        let screen = term.screen.clone();
        let pending = term.input.pending.clone();
        let mut attempts = 0;
        supervise(
            &screen,
            rx,
            &pending,
            115_200,
            (Quiet(std::time::Instant::now()), Unplugged),
            |_, _| {
                attempts += 1;
                assert_eq!(pending.load(Ordering::Relaxed), 0);
                assert!(term.take_io_error().unwrap().contains("写入失败"));
                assert!(term.serial_reconnecting());
                screen.exited.store(true, Ordering::Release);
                Err(ErrorKind::NotFound.into())
            },
            Duration::ZERO,
        );
        assert_eq!(attempts, 1);
        assert!(term.exited());
    }
}
