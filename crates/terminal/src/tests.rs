use super::*;
use alacritty_terminal::event::VoidListener;

#[test]
fn bounded_input_never_sends_partial_commands() {
    let (sender, rx) = sync_channel(1);
    let input = Input {
        sender,
        pending: Arc::new(AtomicUsize::new(0)),
    };
    assert!(!input.enqueue(&vec![1; MAX_INPUT + 1]));
    assert!(input.enqueue(b"first"));
    assert!(!input.enqueue(b"second"));
    assert_eq!(rx.try_recv().unwrap(), b"first");
    assert!(rx.try_recv().is_err());
    assert_eq!(input.pending.load(Ordering::Relaxed), 5);
}

#[test]
fn split_utf8_sgr_and_cursor() {
    let mut term = Term::new(Config::default(), &Size(20, 4), VoidListener);
    let mut parser: Processor = Processor::default();
    for b in "中a\u{301}\x1b[38;2;1;2;3;48;5;196mB\x1b[7mC".bytes() {
        parser.advance(&mut term, &[b]);
    }
    let frame = Frame::capture(&term, false);
    let line = &frame.lines[0];
    assert_eq!(line[0].text, "中a\u{301}");
    assert_eq!((line[0].fg, line[0].bg), (0xd7dfeb, 0x10151d));
    assert_eq!((line[1].fg, line[1].bg), (0x010203, 0xff0000));
    assert_eq!((line[2].fg, line[2].bg), (0xff0000, 0x010203));
    assert_eq!(frame.cursor, Some((5, 0)));
    parser.advance(&mut term, b"\x1b[?25l");
    assert_eq!(Frame::capture(&term, false).cursor, None);
}

#[test]
fn scrollback_and_alternate_screen() {
    let mut term = Term::new(Config::default(), &Size(12, 2), VoidListener);
    let mut parser: Processor = Processor::default();
    parser.advance(&mut term, b"one\r\ntwo\r\nthree");
    term.scroll_display(Scroll::Delta(1));
    let frame = Frame::capture(&term, false);
    assert_eq!(frame.lines[0][0].text.trim(), "one");
    assert!(frame.cursor.is_none());
    term.scroll_display(Scroll::Bottom);
    parser.advance(&mut term, b"\x1b[?1049h\x1b[Halt");
    assert!(
        Frame::capture(&term, false).lines[0][0]
            .text
            .starts_with("alt")
    );
    parser.advance(&mut term, b"\x1b[?1049l");
    assert!(
        Frame::capture(&term, false).lines[1][0]
            .text
            .starts_with("three")
    );
}

#[cfg(windows)]
#[test]
fn conpty_interactive_resize_input_and_exit() {
    use std::time::{Duration, Instant};
    let args = ["/d", "/q", "/k", "echo READY"].map(String::from);
    let mut terminal = Terminal::spawn("cmd.exe", &args, &std::env::temp_dir(), 80, 15).unwrap();
    let wakeups = terminal.wakeups();
    let wait_for = |terminal: &Terminal, needle: &str, exited: bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if wakeups.try_recv().is_ok() && terminal.changed() {
                let frame = terminal.snapshot();
                let seen = frame
                    .lines
                    .iter()
                    .flatten()
                    .any(|r| r.text.contains(needle));
                if seen && frame.exited == exited {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "waiting for {needle}, snapshot: {:?}",
                terminal.snapshot()
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    wait_for(&terminal, "READY", false);
    terminal.resize(91, 18);
    assert_eq!(terminal.snapshot().lines.len(), 18);
    assert!(terminal.send(b"set /a 123450+6\r"));
    wait_for(&terminal, "123456", false);
    assert!(terminal.send(b"exit\r"));
    wait_for(&terminal, "123456", true);
    assert!(!terminal.send(b"x"));
    assert_eq!(terminal.take_io_error(), None);
}

#[test]
fn damage_tracks_scroll_resize_cursor_and_ansi() {
    let mut term = Term::new(Config::default(), &Size(20, 5), VoidListener);
    let mut parser: Processor = Processor::default();
    let mut actual = Frame::default();
    let mut compare = |term: &mut Term<VoidListener>, exited| {
        let expected = Frame::capture(term, exited);
        actual.refresh(term, exited);
        assert_eq!(actual, expected);
    };
    compare(&mut term, false);
    for edit in [
        "a\r\nb\r\nc\r\nd\r\ne",
        "\x1b[2;2H中e\u{301}",
        "\x1b[?25l",
        "\x1b[4;5H\x1b[?25h",
        "\x1b[31;44mcolour\x1b[0m",
        "\x1b]4;1;rgb:11/33/55\x07",
        "\x1b[1;2H\x1b[K",
        "\x1b[?1049h\x1b[Halt buffer",
        "\x1b[?1049l",
        "\x1b[5;1H\nscroll\nagain",
    ] {
        parser.advance(&mut term, edit.as_bytes());
        compare(&mut term, false);
    }
    term.scroll_display(Scroll::Delta(1));
    compare(&mut term, false);
    parser.advance(&mut term, b"\x1b[1;1Hoffset");
    compare(&mut term, false);
    term.scroll_display(Scroll::Bottom);
    compare(&mut term, false);
    for size in [Size(8, 5), Size(16, 8), Size(10, 3)] {
        term.resize(size);
        compare(&mut term, false);
        parser.advance(&mut term, b"\r\nresized");
        compare(&mut term, false);
    }
    compare(&mut term, true);
}

#[cfg(windows)]
#[test]
fn dropping_a_live_terminal_closes_the_reader() {
    use std::time::{Duration, Instant};
    let terminal =
        Terminal::spawn("cmd.exe", &["/d".into()], &std::env::temp_dir(), 80, 20).unwrap();
    let wakeups = terminal.wakeups();
    let mut frame = Frame::default();
    terminal.update_frame(&mut frame);
    assert_eq!(frame.lines.len(), 20);
    drop(terminal);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !wakeups.is_closed() {
        assert!(
            Instant::now() < deadline,
            "reader still alive after terminal drop"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn errors_are_private_coalesced_and_wake_once() {
    let (sender, _rx) = sync_channel(1);
    let input = Input {
        sender,
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let size = Size(20, 4);
    let screen = Screen::new(size, &input, notify);
    let terminal = Terminal {
        screen,
        input,
        size,
        wakeups,
        killer: None,
        master: Arc::new(Mutex::new(None)),
    };
    assert!(terminal.is_dirty());
    assert_eq!(terminal.wakeups.try_recv(), Ok(()));
    terminal.screen.mark_changed();
    assert!(terminal.wakeups.is_empty());
    assert!(terminal.changed());
    assert!(!terminal.is_dirty());
    assert!(terminal.input.enqueue(b"private command"));
    terminal.screen.read(&b"\x1b[6n\x1b[6n"[..], true);
    assert_eq!(terminal.wakeups.try_recv(), Ok(()));
    assert!(terminal.changed());
    assert_eq!(
        terminal.take_io_error().as_deref(),
        Some("队列已满或关闭，终端控制响应未发送")
    );
    assert_eq!(terminal.take_io_error(), None);
}

#[test]
fn failed_io_is_reported_without_raw_error_text() {
    struct Fault;
    impl Read for Fault {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("sensitive detail"))
        }
    }
    let (sender, _rx) = sync_channel(1);
    let input = Input {
        sender,
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let (notify, wakeups) = async_channel::bounded(1);
    let size = Size(20, 4);
    let screen = Screen::new(size, &input, notify);
    let terminal = Terminal {
        screen,
        input,
        size,
        wakeups,
        killer: None,
        master: Arc::new(Mutex::new(None)),
    };
    assert!(terminal.changed());
    terminal.screen.write_failed();
    assert!(terminal.changed());
    terminal.screen.read(Fault, true);
    assert!(terminal.changed());
    let message = terminal.take_io_error().unwrap();
    assert!(message.contains("读取失败") && message.contains("写入失败"));
    assert!(!message.contains("sensitive"));
    assert_eq!(terminal.take_io_error(), None);
}
