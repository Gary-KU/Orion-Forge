//! ConPTY exposes a blocking Read, not a pipe handle that can be polled.
//! Keep ordinary echoes on the reader. During a burst, overlap reads with
//! parsing using four recycled buffers. Never wait for more input under Term.
use super::{Processor, READ_FAILED, Screen, cwd, serial_log};
use std::{
    io::{self, ErrorKind, Read},
    sync::{atomic::Ordering, mpsc::sync_channel},
    thread,
    time::{Duration, Instant},
};

type Parser = Processor<alacritty_terminal::vte::ansi::StdSyncHandler>;
const BLOCK: usize = 64 * 1024;
const SLOTS: usize = 4;
const BURST: usize = 16 * 1024;
const BURST_WINDOW: Duration = Duration::from_micros(500);
const LOCK_BUDGET: Duration = Duration::from_micros(750);
const IDLE: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Packet {
    bytes: Vec<u8>,
    count: usize,
    signal: bool,
    received: Option<Instant>,
}

// A hidden tab can remain dirty for hours. Count only closely spaced reads.
// Do not pay for another worker when the console host is the slower producer.
#[derive(Default)]
struct BurstWindow {
    start: Option<Instant>,
    bytes: usize,
}

impl BurstWindow {
    fn observe(&mut self, busy: bool, now: Instant, n: usize) -> bool {
        if !busy
            || self
                .start
                .is_none_or(|t| now.duration_since(t) > BURST_WINDOW)
        {
            self.start = Some(now);
            self.bytes = 0;
        }
        self.bytes += n;
        busy && self.bytes >= BURST
    }
}

#[derive(Default)]
struct Reader {
    observer: cwd::Observer,
    attached: bool,
}

impl Reader {
    fn next(
        &mut self,
        screen: &Screen,
        source: &mut impl Read,
        packet: &mut Packet,
    ) -> io::Result<bool> {
        packet.bytes.resize(BLOCK, 0);
        packet.count = loop {
            match source.read(&mut packet.bytes) {
                Ok(0) => return Ok(false),
                Ok(n) => break n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::BrokenPipe => return Ok(false),
                Err(e) => return Err(e),
            }
        };
        packet.received = screen.timing.enabled().then(Instant::now);
        let bytes = &packet.bytes[..packet.count];
        // Tap each read at receipt, never replay queued pre-recording data.
        // Only restore the framing of a control string already in progress.
        if let Some(log) = screen.log() {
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
        packet.signal = screen.observe(&mut self.observer, bytes);
        Ok(true)
    }
}

impl Screen {
    pub(super) fn read_pty(&self, mut source: impl Read + Send) {
        let mut parser = Parser::new();
        let result = self.pump(&mut source, &mut parser);
        parser.stop_sync(&mut *self.term.lock().unwrap());
        if result.is_err() && !self.exited.load(Ordering::Acquire) {
            self.errors.fetch_or(READ_FAILED, Ordering::Release);
        }
        self.finish();
    }

    fn pump(&self, source: &mut impl Read, parser: &mut Parser) -> io::Result<()> {
        let mut reader = Reader::default();
        let mut packet = Packet::default();
        let mut pending = BurstWindow::default();
        let mut parallel = true;
        while reader.next(self, source, &mut packet)? {
            let busy = self.dirty.load(Ordering::Acquire);
            let hot = parallel && pending.observe(busy, Instant::now(), packet.count);
            let _ = self.parse_batch(parser, &packet, || None);
            if hot {
                match self.burst(source, parser, &mut reader, &mut packet)? {
                    BurstEnd::Eof => break,
                    BurstEnd::Idle => pending = BurstWindow::default(),
                    BurstEnd::NoWorker => parallel = false,
                }
            }
        }
        Ok(())
    }

    fn parse_batch<'a>(
        &self,
        parser: &mut Parser,
        first: &Packet,
        mut next: impl FnMut() -> Option<&'a mut Packet>,
    ) -> [Option<&'a mut Packet>; SLOTS - 1] {
        let mut consumed = [const { None }; SLOTS - 1];
        let mut term = self.term.lock().unwrap();
        if let Some(at) = first.received {
            self.timing.received(at);
        }
        let mut signal = first.signal;
        let start = Instant::now();
        parser.advance(&mut *term, &first.bytes[..first.count]);
        for slot in &mut consumed {
            if signal || !self.dirty.load(Ordering::Acquire) || start.elapsed() >= LOCK_BUDGET {
                break;
            }
            let Some(packet) = next() else { break };
            parser.advance(&mut *term, &packet.bytes[..packet.count]);
            signal |= packet.signal;
            *slot = Some(packet);
        }
        drop(term);
        self.mark_output(signal);
        consumed
    }

    fn burst(
        &self,
        source: &mut impl Read,
        parser: &mut Parser,
        reader: &mut Reader,
        first: &mut Packet,
    ) -> io::Result<BurstEnd> {
        let mut extra: [Packet; SLOTS - 1] = std::array::from_fn(|_| Packet::default());
        thread::scope(|scope| {
            let (send, ready) = sync_channel::<&mut Packet>(SLOTS);
            let (recycle, free) = sync_channel(SLOTS);
            for slot in std::iter::once(first).chain(&mut extra) {
                recycle.send(slot).unwrap();
            }
            let worker =
                thread::Builder::new()
                    .name("pty-vt".into())
                    .spawn_scoped(scope, move || {
                        while let Ok(packet) = ready.recv() {
                            let batch = self.parse_batch(parser, packet, || ready.try_recv().ok());
                            // The reader can exit with packets still outstanding.
                            // Continue draining even if the free list has closed.
                            let _ = recycle.send(packet);
                            for packet in batch.into_iter().flatten() {
                                let _ = recycle.send(packet);
                            }
                        }
                    });
            if worker.is_err() {
                return Ok(BurstEnd::NoWorker);
            }
            // Exiting this scope closes send, drains ready and joins the VT
            // worker before the parser is used again, including after errors.
            while let Ok(packet) = free.recv() {
                let start = Instant::now();
                if !reader.next(self, source, packet)? {
                    return Ok(BurstEnd::Eof);
                }
                let idle = start.elapsed() >= IDLE;
                if send.send(packet).is_err() {
                    break;
                }
                if idle {
                    return Ok(BurstEnd::Idle);
                }
            }
            Err(io::Error::other("PTY parser disconnected"))
        })
    }
}

enum BurstEnd {
    Eof,
    Idle,
    NoWorker,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Input, SerialLog, Size};
    use std::sync::{Arc, mpsc::Receiver};

    fn setup() -> (Arc<Screen>, Receiver<Vec<u8>>, async_channel::Receiver<()>) {
        let (sender, replies) = sync_channel(8);
        let input = Input {
            sender,
            pending: Arc::default(),
        };
        let (notify, wake) = async_channel::bounded(1);
        let screen = Screen::new(Size(80, 8), &input, notify);
        wake.try_recv().unwrap();
        (screen, replies, wake)
    }

    #[test]
    fn sparse_hidden_output_does_not_trigger_parallel_read_ahead() {
        let mut window = BurstWindow::default();
        let mut now = Instant::now();
        for _ in 0..256 {
            now += Duration::from_millis(1);
            assert!(!window.observe(true, now, BURST / 2));
        }
        assert!(!window.observe(false, now, BURST / 4));
        assert!(!window.observe(true, now, BURST / 4));
        assert!(window.observe(true, now + BURST_WINDOW, BURST / 2));
        assert!(!window.observe(true, now + BURST_WINDOW * 3, 1));
        assert!(window.observe(true, now + BURST_WINDOW * 4, BLOCK));
    }

    #[test]
    fn first_read_sends_dsr_and_wakes_before_trying_another_read() {
        struct Probe(Receiver<Vec<u8>>, async_channel::Receiver<()>, u8);
        impl Read for Probe {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                assert_eq!(buf.len(), BLOCK);
                self.2 += 1;
                match self.2 {
                    1 => Err(ErrorKind::Interrupted.into()),
                    2 => {
                        buf[..4].copy_from_slice(b"\x1b[6n");
                        Ok(4)
                    }
                    _ => {
                        assert_eq!(self.0.try_recv().unwrap(), b"\x1b[1;1R");
                        self.1.try_recv().unwrap();
                        Err(ErrorKind::BrokenPipe.into())
                    }
                }
            }
        }
        let (screen, replies, wake) = setup();
        screen.dirty.store(false, Ordering::Release);
        screen.read_pty(Probe(replies, wake, 0));
        assert_eq!(screen.errors.load(Ordering::Acquire), 0);
        assert!(screen.exited.load(Ordering::Acquire));
    }

    #[test]
    fn burst_drains_split_osc_utf8_and_replies_before_eof_or_failure() {
        struct Burst(&'static [u8], usize, bool);
        impl Read for Burst {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.1 > 0 {
                    self.1 -= 1;
                    // A whole burst forces the parallel path even in debug.
                    buf[..BURST].fill(0);
                    return Ok(BURST);
                }
                if let Some((&first, tail)) = self.0.split_first() {
                    self.0 = tail;
                    buf[0] = first;
                    return Ok(1);
                }
                if self.2 {
                    Err(io::Error::other("fail after last byte"))
                } else {
                    Ok(0)
                }
            }
        }
        let bytes = concat!(
            "\x1b]52;c;hidden\x07",
            "\x1b]777;ForgeTerm-Result;v1;127;5;6\x07",
            "\x1b]777;ForgeTerm-Result;v1;0;3;7\x07",
            "\x1b]2;ForgeTerm-Open;v1;F;12;5;/src/a.c\x1b\\",
            "\x1b[32m中🙂\x1b[0m END\x1b[6n"
        );
        for fail in [false, true] {
            let (screen, replies, wake) = setup();
            screen.shell.get_or_init(Default::default);
            let log = screen
                .ssh_log
                .get_or_init(|| SerialLog::ssh(Arc::downgrade(&screen)));
            let (tx, rx) = async_channel::bounded(8);
            screen.completions.set(tx).unwrap();
            screen.read_pty(Burst(bytes.as_bytes(), 5, fail));
            assert!(screen.exited.load(Ordering::Acquire));
            assert_eq!(
                screen.errors.load(Ordering::Acquire) & !crate::ERROR_NOTIFIED,
                if fail { READ_FAILED } else { 0 }
            );
            wake.try_recv().unwrap();
            assert_eq!(rx.try_recv().unwrap().code, 127);
            assert_eq!(rx.try_recv().unwrap().code, 0);
            assert!(rx.is_empty());
            let open = screen
                .shell
                .get()
                .unwrap()
                .lock()
                .unwrap()
                .open
                .take()
                .unwrap();
            assert_eq!(open.path, "/src/a.c");
            assert_eq!(replies.try_recv().unwrap(), b"\x1b[1;9R");
            assert!(replies.try_recv().is_err());
            let frame = Frame::capture(&screen.term.lock().unwrap(), true);
            assert_eq!(frame.selected_text((0, 0), (0, 8)), "中🙂 END");
            let records = log.since(0);
            assert!(records.ended);
            assert_eq!(&*records.lines.last().unwrap().text, "中🙂 END");
        }
    }
}
