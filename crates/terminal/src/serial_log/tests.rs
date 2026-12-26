use super::*;
use std::thread;

fn log() -> SerialLog {
    SerialLog::new(Weak::new())
}

#[test]
fn worker_unwind_keeps_completed_log_lines_readable() {
    let log = log();
    log.receive(b"before\n");
    let reader = log.clone();
    let worker = thread::spawn(move || {
        let _history = reader.0.history.lock();
        panic!("simulated reader failure");
    });
    assert!(worker.join().is_err());
    log.receive(b"after\n");
    let page = log.since(0);
    assert_eq!(&*page.lines[0].text, "before");
    assert_eq!(&*page.lines[1].text, "after");
}

#[test]
fn serial_tap_leaves_terminal_ansi_colours_and_cells_untouched() {
    let (sender, _rx) = mpsc::sync_channel(1);
    let input = crate::Input {
        sender,
        pending: Arc::default(),
    };
    let (notify, _changes) = async_channel::bounded(1);
    let screen = Screen::new(crate::Size(20, 3), &input, notify);
    assert!(screen.serial.get().is_none());
    let tap = &screen
        .serial
        .get_or_init(|| crate::serial::Link::new(&screen, "COM1".into()))
        .log;
    screen.read(&b"\x1b[31mERROR\x1b[0m\r\nready"[..], false);
    let frame = crate::Frame::capture(&screen.term.lock(), true);
    assert_eq!(frame.lines[0][0].fg, 0xc8645b);
    assert_eq!(frame.lines[0][0].text, "ERROR");
    let page = tap.since(0);
    assert_eq!(&*page.lines[0].text, "ERROR");
    assert_eq!(&*page.lines[1].text, "ready");
    assert!(page.ended);
}

#[test]
fn fragmented_controls_unicode_and_crlf_do_not_leak_payloads() {
    let log = log();
    for b in "A\x1b[31m错误🙂\u{301}\x1b[0m\r\n\x1b]52;c;SECRET\x07B\x1bPSECRET\x1b\\\n\x1b]0;TITLE\x1b\\C\u{202e}".bytes() {
        log.receive(&[b]);
    }
    let page = log.since(0);
    assert_eq!(page.latest, 2);
    assert_eq!(&*page.lines[0].text, "A错误🙂\u{301}");
    assert_eq!(&*page.lines[1].text, "B");
    assert_eq!(&*page.pending.unwrap().text, "C");
    log.receive(b"D\n");
    let delta = log.since(2);
    assert_eq!(delta.lines.len(), 1);
    assert_eq!(&*delta.lines[0].text, "CD");
    assert!(delta.pending.is_none());
}

#[test]
fn logical_history_is_bounded_and_partial_lines_remain_visible() {
    let log = log();
    log.receive(&vec![b'\n'; MAX_ROWS + 3]);
    assert_eq!(log.since(0).first, 4);
    for _ in 0..550 {
        log.receive(&[b'A'; 4097]);
        log.receive(b"\n");
    }
    let page = log.since(0);
    assert!(page.lines.iter().map(|l| l.text.len()).sum::<usize>() <= MAX_BYTES);
    assert!(page.lines.last().unwrap().text.ends_with("[单行已截断]"));
    log.receive(b"abc\x08d\x1b]0;");
    log.receive(&[b'x'; 16384]);
    log.finish();
    let page = log.since(page.latest);
    assert!(page.ended && page.pending.is_none());
    assert_eq!(&*page.lines[0].text, "abd");
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn timestamp_is_the_first_byte_in_utc_even_across_midnight() {
    let mut decoder = decode::Decoder::default();
    assert!(!decoder.feed(b'A', 86_399_999));
    assert!(decoder.feed(b'\n', 86_400_001));
    let before = decoder.take(1);
    assert_eq!(before.timestamp(), "23:59:59.999Z");
    assert!(!decoder.feed(b'B', 86_400_007));
    assert!(decoder.feed(b'\n', 86_400_008));
    let after = decoder.take(2);
    assert_eq!(after.timestamp(), "00:00:00.007Z");
    for timestamps in [true, false] {
        let saved = Capture::default();
        let (tx, rx) = mpsc::sync_channel(1);
        drop(tx);
        write_log(
            saved.clone(),
            VecDeque::from([before.clone(), after.clone()]),
            rx,
            timestamps,
            "",
        )
        .unwrap();
        let expected = if timestamps {
            "23:59:59.999Z A\n00:00:00.007Z B\n"
        } else {
            "A\nB\n"
        };
        assert_eq!(&*saved.0.lock(), expected.as_bytes());
    }
}

#[test]
fn pty_can_start_after_login_and_finish_once_without_becoming_a_serial_port() {
    use crate::{Input, Size, Terminal};
    struct Stream<'a>(&'a Terminal, u8, Capture);
    impl io::Read for Stream<'_> {
        fn read(&mut self, mut buf: &mut [u8]) -> io::Result<usize> {
            self.1 += 1;
            match self.1 {
                1 => buf.write(b"prior private output\r\n\x1b]52;c;hidden"),
                2 => {
                    assert!(self.0.session_log().is_none());
                    self.0
                        .enable_session_log()
                        .export(self.2.clone(), true, false, String::new())
                        .unwrap();
                    buf.write(b"-tail\x07\x1b[31mError\x1b[0m \x1b]52;c;hidden")
                }
                3 => buf.write(b"\x07done\r\npartial"),
                _ => Ok(0),
            }
        }
    }
    let (sender, _reader) = mpsc::sync_channel(1);
    let input = Input {
        sender,
        pending: Arc::default(),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let size = Size(80, 4);
    let screen = Screen::new(size, &input, notify);
    screen.shell.get_or_init(Mutex::default);
    let terminal = Terminal {
        screen: screen.clone(),
        master: Arc::default(),
        remote: Arc::default(),
        killer: None,
        input,
        wakeups,
        size,
    };
    let output = Capture::default();
    screen.read(Stream(&terminal, 0, output.clone()), true);
    let log = terminal.enable_session_log();
    settle(&log);
    assert!(terminal.serial_log().is_none());
    assert!(log.since(0).ended);
    assert_eq!(&*output.0.lock(), b"Error done\npartial\n");
    assert!(
        terminal
            .recent_rows()
            .iter()
            .any(|r| r.contains("prior private output"))
    );
}

fn settle(log: &SerialLog) {
    let start = Instant::now();
    while log.since(u64::MAX).busy {
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn ssh_restart_ignores_gap_and_partial_history_but_export_keeps_it() {
    let log = SerialLog::ssh(Weak::new());
    log.receive(b"before\nprompt> ");
    let first = Capture::default();
    log.export(first.clone(), true, false, String::new())
        .unwrap();
    log.receive(b"first\n");
    log.stop();
    settle(&log);
    assert_eq!(&*first.0.lock(), b"first\n");
    log.receive(b"stopped secret\nstopped partial\x1b]52;c;hidden");
    let second = Capture::default();
    log.export(second.clone(), true, false, String::new())
        .unwrap();
    log.receive(b"-tail\x07\x1b[32ms");
    log.receive(b"econd\x1b[0m\r\nend");
    log.stop();
    settle(&log);
    assert_eq!(&*second.0.lock(), b"second\nend\n");
    let none = Capture::default();
    log.export(none.clone(), true, false, String::new())
        .unwrap();
    log.stop();
    settle(&log);
    assert!(none.0.lock().is_empty());
    let snapshot = Capture::default();
    log.export(snapshot.clone(), false, false, String::new())
        .unwrap();
    settle(&log);
    assert_eq!(
        &*snapshot.0.lock(),
        b"before\nprompt> first\nstopped secret\nstopped partialsecond\nend\n"
    );
}

#[test]
fn ssh_restart_can_stop_or_disconnect_before_the_next_newline() {
    for disconnect in [false, true] {
        let log = SerialLog::ssh(Weak::new());
        log.receive(b"hidden");
        let live = Capture::default();
        log.export(live.clone(), true, false, String::new())
            .unwrap();
        log.receive(b"\x08xx\x08");
        if disconnect {
            log.finish();
        } else {
            log.stop();
        }
        settle(&log);
        assert_eq!(&*live.0.lock(), b"x\n");
    }
}

#[test]
fn snapshot_and_live_stream_have_no_gap_or_duplicate_partial_row() {
    let log = log();
    let live = Capture::default();
    log.receive(b"ERROR old\r\nnormal\r\nER");
    log.export(live.clone(), true, false, "error".into())
        .unwrap();
    assert!(log.recording());
    assert!(log.export(io::sink(), true, false, String::new()).is_err());
    log.receive(b"ROR new\r\neRrOr end");
    log.stop();
    log.receive(b" ignored");
    settle(&log);
    assert_eq!(
        live.0.lock().as_slice(),
        b"ERROR old\nERROR new\neRrOr end\n"
    );
    log.finish();
    assert!(log.export(io::sink(), true, true, String::new()).is_err());
    let snapshot = Capture::default();
    log.export(snapshot.clone(), false, true, "normal".into())
        .unwrap();
    settle(&log);
    assert!(snapshot.0.lock().ends_with(b"Z normal\n"));
    assert!(!log.recording());
}

#[test]
fn writer_backpressure_stops_capture_without_blocking_traffic() {
    let log = log();
    let (tx, _rx) = mpsc::sync_channel(1);
    log.0.history.lock().writer = Some(Writer {
        tx: Some(tx),
        overflow: false,
        first_live: None,
    });
    log.receive(b"first\nsecond\nthird\n");
    assert!(!log.recording());
    assert_eq!(log.take_error(), Some(SLOW));
    assert!(log.0.history.lock().writer.as_ref().unwrap().overflow);
    assert_eq!(log.since(0).latest, 3);
}

#[test]
fn a_failed_writer_is_reported_without_losing_the_receive_history() {
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::WriteZero.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let log = log();
    log.receive(b"ready\n");
    log.export(Broken, false, false, String::new()).unwrap();
    settle(&log);
    assert_eq!(log.take_error(), Some(FAILED));
    assert_eq!(log.take_error(), None);
    assert_eq!(log.since(0).lines.len(), 1);
}

#[test]
fn local_gutter_and_log_share_receipt_instant_and_keep_utc_export() {
    for millis in [1_798_252_269_993u64, 1_798_252_269_999, 1_798_252_270_001] {
        let line = super::SerialLine {
            number: 1,
            text: "test".into(),
            millis,
        };
        let stamp = super::local_serial_timestamp(millis);
        assert_eq!(stamp, format!("[{}]", line.local_timestamp()));
        assert_eq!(stamp.len(), 14);
        assert_eq!(&stamp[10..13], format!("{:03}", millis % 1000));
        assert!(line.timestamp().ends_with('Z'));
        eprintln!("{millis} {stamp}");
    }
}
