//! One blocking ConPTY reader owns the reusable bytes, observer and parser.
//! Never hold the grid lock across a pipe read, a log write or a UI wake.
use super::{Processor, READ_FAILED, Screen, cwd, serial_log};
use std::{
    io::{ErrorKind, Read},
    sync::atomic::Ordering,
    time::Instant,
};

const BLOCK: usize = 128 * 1024;

impl Screen {
    pub(super) fn read_pty(&self, mut source: impl Read + Send) {
        let mut buf = vec![0; BLOCK];
        let mut parser = Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new();
        let mut observer = cwd::Observer::default();
        let mut attached = false;
        let failed = loop {
            let count = match source.read(&mut buf) {
                Ok(0) => break false,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                // ConPTY closes its output pipe on a normal child exit.
                Err(e) if e.kind() == ErrorKind::BrokenPipe => break false,
                Err(_) => break true,
            };
            let received = self.timing.enabled().then(Instant::now);
            let bytes = &buf[..count];
            if let Some(log) = self.log() {
                let stamp = serial_log::now_millis();
                // A recording can start halfway through a control string.
                // Transfer its framing only, never its previous payload.
                if !attached {
                    let prefix = observer.control_prefix();
                    if !prefix.is_empty() {
                        log.receive(prefix);
                    }
                    attached = true;
                }
                log.receive_at(bytes, stamp);
            }
            let signal = self.observe(&mut observer, bytes);
            {
                let mut term = self.term.lock().unwrap();
                if let Some(at) = received {
                    self.timing.received(at);
                }
                parser.advance(&mut *term, bytes);
            }
            self.mark_output(signal);
        };
        parser.stop_sync(&mut *self.term.lock().unwrap());
        if failed && !self.exited.load(Ordering::Acquire) {
            self.errors.fetch_or(READ_FAILED, Ordering::Release);
        }
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Input, SerialLog, Size};
    use std::{
        io,
        sync::{
            Arc,
            mpsc::{Receiver, sync_channel},
        },
    };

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
    fn hidden_output_reuses_one_buffer_and_leaves_grid_unlocked_during_read() {
        struct Probe {
            screen: Arc<Screen>,
            address: Option<usize>,
            reads: usize,
        }
        impl Read for Probe {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                assert!(self.screen.term.try_lock().is_ok());
                assert_eq!(buf.len(), 128 * 1024);
                let address = buf.as_ptr() as usize;
                assert_eq!(*self.address.get_or_insert(address), address);
                self.reads += 1;
                match self.reads {
                    1 => {
                        buf.fill(0);
                        Ok(buf.len())
                    }
                    2..=257 => {
                        buf[0] = b'a';
                        Ok(1)
                    }
                    _ => Ok(0),
                }
            }
        }
        let (screen, _replies, wake) = setup();
        screen.read_pty(Probe {
            screen: screen.clone(),
            address: None,
            reads: 0,
        });
        assert!(screen.dirty.load(Ordering::Acquire));
        assert!(wake.is_empty());
        let frame = Frame::capture(&screen.term.lock().unwrap(), true);
        assert_eq!(frame.selected_text((0, 0), (3, 16)), "a".repeat(256));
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
                    // Alternate full reads with single-byte control fragments.
                    buf.fill(0);
                    return Ok(buf.len());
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
