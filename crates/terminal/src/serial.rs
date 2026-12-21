//! Windows COM sessions sharing the same VT parser and input budget as PTY sessions.

use super::{Input, Screen, Size, Terminal};
use serial2::{CharSize, FlowControl, Parity, SerialPort, Settings, StopBits};
use std::{
    io::{self, ErrorKind, Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, sync_channel},
    },
    thread,
    time::Duration,
};

const POLL: Duration = Duration::from_millis(100);

fn validate(port: &str, baud: u32) -> Result<String, String> {
    let name = port.to_ascii_uppercase();
    let number = name.strip_prefix("COM").unwrap_or_default();
    if number.starts_with('0')
        || !number.bytes().all(|c| c.is_ascii_digit())
        || !matches!(number.parse::<u16>(), Ok(1..=4096))
    {
        return Err("请输入 COM1 至 COM4096 格式的串口名".into());
    }
    if !(50..=12_000_000).contains(&baud) {
        return Err("波特率范围为 50 至 12000000，实际支持值取决于串口驱动".into());
    }
    Ok(name)
}

fn configure(name: &str, baud: u32) -> io::Result<SerialPort> {
    let mut port = SerialPort::open(name, |mut settings: Settings| {
        settings.set_raw();
        settings.set_baud_rate(baud)?;
        settings.set_char_size(CharSize::Bits8);
        settings.set_parity(Parity::None);
        settings.set_stop_bits(StopBits::One);
        settings.set_flow_control(FlowControl::None);
        Ok(settings)
    })?;
    port.set_read_timeout(POLL)?;
    port.set_write_timeout(Duration::from_millis(500))?;
    Ok(port)
}

/// A quiet serial device has not reached EOF. Periodically check for tab closure.
struct SerialReader<'a, R> {
    reader: R,
    exited: &'a AtomicBool,
}

impl<R: Read> Read for SerialReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while !self.exited.load(Ordering::Acquire) {
            match self.reader.read(buf) {
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                result => return result,
            }
        }
        Ok(0)
    }
}

fn pump_input(
    mut writer: impl Write,
    rx: Receiver<Vec<u8>>,
    pending: &AtomicUsize,
    exited: &AtomicBool,
    baud: u32,
) -> io::Result<()> {
    // 8N1 uses ten bits per byte. Check shutdown between ~100 ms of wire data.
    let block = (baud as usize / 100).clamp(1, 4096);
    while !exited.load(Ordering::Acquire) {
        let data = match rx.recv_timeout(POLL) {
            Ok(data) => data,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        pending.fetch_sub(data.len(), Ordering::Relaxed);
        for chunk in data.chunks(block) {
            if exited.load(Ordering::Acquire) {
                return Ok(());
            }
            writer.write_all(chunk)?;
        }
    }
    Ok(())
}

pub(super) fn open(port: &str, baud: u32, size: Size) -> Result<Terminal, String> {
    let name = validate(port, baud)?;
    let reader = configure(&name, baud).map_err(|e| format!("{name} ({baud} 8N1) {e}"))?;
    let writer = reader.try_clone().map_err(|e| format!("{name} {e}"))?;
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
        .get_or_init(|| super::SerialLog::new(Arc::downgrade(&screen)));
    let incoming = screen.clone();
    thread::Builder::new()
        .name("serial-read".into())
        .spawn(move || {
            incoming.read(
                SerialReader {
                    reader,
                    exited: &incoming.exited,
                },
                false,
            );
        })
        .map_err(|e| e.to_string())?;
    let outgoing = screen.clone();
    thread::Builder::new()
        .name("serial-write".into())
        .spawn(move || {
            if pump_input(writer, rx, &pending, &outgoing.exited, baud).is_err() {
                outgoing.write_failed();
                outgoing.exited.store(true, Ordering::Release);
                outgoing.mark_changed();
            }
        })
        .map_err(|e| {
            screen.exited.store(true, Ordering::Release);
            e.to_string()
        })?;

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
        let exited = AtomicBool::new(false);
        let mut input = SerialReader {
            reader: Quiet(false),
            exited: &exited,
        };
        let mut buf = [0];
        assert_eq!(input.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'x');
        exited.store(true, Ordering::Release);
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
        pump_input(&mut bytes, rx, &pending, &AtomicBool::new(false), 100).unwrap();
        assert_eq!(bytes, b"abc\0\xff");
        assert_eq!(pending.load(Ordering::Relaxed), 0);
    }
}
