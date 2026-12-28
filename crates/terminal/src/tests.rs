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
    assert_eq!((line[0].fg, line[0].bg), (0xe6e3dc, 0x131314));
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
fn conpty_copies_one_142_character_logical_line_at_115_columns() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let line = format!("RK3566-{}END", "0123456789-ABCDEFGHIJ-".repeat(6));
    assert_eq!(line.len(), 142);
    let args = [
        "/d".into(),
        "/q".into(),
        "/k".into(),
        format!("echo {line}"),
    ];
    let mut terminal = Terminal::spawn("cmd.exe", &args, dir.path(), 115, 12).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let frame = terminal.snapshot();
        if let Some(row) = frame
            .lines
            .iter()
            .position(|runs| runs.iter().any(|r| r.text.starts_with("RK3566-")))
            && frame
                .lines
                .get(row + 1)
                .is_some_and(|runs| runs.iter().any(|r| r.text.contains("END")))
        {
            let copied = frame.selected_text((row, 0), (row + 1, 27));
            eprintln!(
                "conpty cols=115 wrap={} copied={} lines={}",
                frame.wrap_columns[row],
                copied.len(),
                copied.lines().count()
            );
            assert_eq!(copied, line);
            break;
        }
        assert!(Instant::now() < deadline, "missing test line");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(terminal.send(b"exit\r"));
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

#[cfg(windows)]
#[test]
fn conpty_passes_cwd_hints() {
    use std::time::{Duration, Instant};
    // cmd's $E emits ESC; the child receives no shell integration files.
    let args = [
        "/d",
        "/q",
        "/k",
        r"prompt $E]7;file://localhost/home/forge$E\$G",
    ]
    .map(String::from);
    let mut term =
        Terminal::spawn_with_directory_tracking("cmd.exe", &args, &std::env::temp_dir(), 80, 15)
            .unwrap();
    let wait_for = |path: &str| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while term.working_directory().as_deref() != Some(path) {
            assert!(
                Instant::now() < deadline,
                "missing ConPTY directory report for {path}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    wait_for("/home/forge");
    assert!(term.send(b"exit\r"));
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

fn memory_terminal() -> (Terminal, std::sync::mpsc::Receiver<Vec<u8>>) {
    let (sender, rx) = sync_channel(1);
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
        remote: Arc::new(Mutex::new(None)),
    };
    (terminal, rx)
}

#[test]
fn failed_worker_does_not_poison_frame_input_or_teardown() {
    let (mut term, rx) = memory_terminal();
    let screen = term.screen.clone();
    let remote = term.remote.clone();
    let worker = thread::spawn(move || {
        let _control = remote.lock();
        let mut grid = screen.term.lock();
        grid.input('A');
        panic!("simulated reader failure after a complete character");
    });
    assert!(worker.join().is_err());
    assert_eq!(term.snapshot().lines[0][0].text.trim_end(), "A");
    assert!(term.send(b"b"));
    assert_eq!(rx.try_recv().unwrap(), b"b");
    drop(term);
}

#[test]
fn silent_open_is_opt_in_coalesced_and_wakes_even_with_a_dirty_frame() {
    let stream = concat!(
        "\x1b]7;file://localhost/home/test\x07",
        "\x1b]777;ForgeTerm-Open;v1;D;0;0;/old\x07",
        "\x1b]2;ForgeTerm-Open;v1;F;120;5;/home/test/a.c\x1b\\",
        "\x1b]7;file://localhost/home/test\x07",
    );
    for track in [false, true] {
        let (terminal, rx) = memory_terminal();
        if track {
            terminal.enable_directory_tracking();
        }
        let before = terminal.snapshot();
        assert_eq!(terminal.wakeups.try_recv(), Ok(()));
        assert!(terminal.is_dirty());
        terminal.screen.read(stream.as_bytes(), true);
        assert_eq!(terminal.snapshot().lines, before.lines);
        assert!(rx.try_recv().is_err());
        if track {
            assert_eq!(terminal.wakeups.try_recv(), Ok(()));
            assert_eq!(terminal.working_directory().as_deref(), Some("/home/test"));
            assert_eq!(
                terminal.take_open_target(),
                Some(OpenTarget {
                    path: "/home/test/a.c".into(),
                    line: Some(120),
                    col: Some(5),
                    kind: OpenKind::File,
                })
            );
        } else {
            assert_eq!(terminal.working_directory(), None);
        }
        assert!(terminal.wakeups.is_empty());
        assert_eq!(terminal.take_open_target(), None);
    }
}

#[cfg(windows)]
#[test]
fn conpty_relays_marked_open_title() {
    use std::time::{Duration, Instant};
    let args = [
        "/d",
        "/q",
        "/k",
        "title ForgeTerm-Open;v1;F;12;3;/src/main.c",
    ]
    .map(String::from);
    let mut term =
        Terminal::spawn_with_directory_tracking("cmd.exe", &args, &std::env::temp_dir(), 80, 15)
            .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let target = loop {
        if let Some(target) = term.take_open_target() {
            break target;
        }
        assert!(Instant::now() < deadline, "missing ConPTY open title");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(target.path, "/src/main.c");
    assert_eq!((target.line, target.col), (Some(12), Some(3)));
    assert_eq!(term.working_directory(), None);
    assert!(term.send(b"exit\r"));
}

#[test]
fn errors_are_private_coalesced_and_wake_once() {
    let (terminal, _rx) = memory_terminal();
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
    let (terminal, _rx) = memory_terminal();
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

#[test]
fn themed_ansi_does_not_recolor_truecolor_or_osc_overrides() {
    let mut term = Term::new(Config::default(), &Size(30, 3), VoidListener);
    let mut parser: Processor = Processor::default();
    parser.advance(
        &mut term,
        b"\x1b[31mA\x1b[38;2;244;112;124mB\x1b[38;5;1mC\x1b[0mD",
    );
    let mut p = Palette {
        foreground: 0xe6e3dc,
        background: 0x131314,
        ..Default::default()
    };
    p.ansi[1] = 0xc8645b;
    let mut f = Frame::default();
    f.refresh_with(&mut term, false, &p);
    assert_eq!(
        f.lines[0].iter().map(|r| r.fg).collect::<Vec<_>>(),
        [0xc8645b, 0xf4707c, 0xc8645b, 0xe6e3dc]
    );
    assert!(f.lines[0].iter().all(|r| r.bg == p.background));
    parser.advance(&mut term, b"\x1b]4;1;rgb:12/34/56\x07\x1b[31mE");
    f.refresh_with(&mut term, false, &p);
    assert_eq!(
        f.lines[0]
            .iter()
            .find(|r| r.text.starts_with('E'))
            .unwrap()
            .fg,
        0x123456
    );
}

#[test]
fn live_history_resizes_the_primary_buffer_even_from_an_alternate_screen() {
    let (terminal, _rx) = memory_terminal();
    let mut parser: Processor = Processor::default();
    let mut feed = |bytes: &[u8]| parser.advance(&mut *terminal.screen.term.lock(), bytes);
    let history = || terminal.screen.term.lock().history_size();
    assert_eq!(terminal_config(usize::MAX).scrolling_history, MAX_HISTORY);
    assert_eq!(terminal_config(50_000).osc52, Osc52::Disabled);
    terminal.set_history(5);
    feed(b"0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9");
    assert_eq!(history(), 5);
    feed(b"\x1b[?1049halt");
    assert_eq!(history(), 0);
    let alt = terminal.snapshot();
    terminal.changed();
    terminal.set_history(2);
    assert!(terminal.changed());
    assert_eq!(terminal.snapshot(), alt);
    feed(b"\x1b[?1049l");
    assert_eq!(history(), 2);
    terminal.set_history(10);
    assert_eq!(history(), 2);
    feed(b"\r\n10\r\n11");
    assert_eq!(history(), 4);
}

#[test]
fn repeated_edge_scroll_never_changes_the_frame_or_schedules_a_wake() {
    let (mut term, rx) = memory_terminal();
    let mut parser: Processor = Processor::default();
    parser.advance(
        &mut *term.screen.term.lock(),
        b"0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9",
    );
    term.changed();
    for (delta, up, down) in [(-9, true, false), (9, false, true), (-9, true, false)] {
        term.scroll(delta);
        term.changed();
        while term.wakeups.try_recv().is_ok() {}
        let frame = term.snapshot();
        for _ in 0..40 {
            for lines in [0, delta] {
                let edge = term.scroll_with_edges(lines);
                assert_eq!((edge.moved, edge.can_up, edge.can_down), (false, up, down));
                let (top, end) = term.scroll_position();
                assert_eq!((top > 0, top < end), (up, down));
                assert!(!term.changed());
            }
        }
        assert_eq!(term.snapshot(), frame);
        assert!(term.wakeups.try_recv().is_err());
    }
    parser.advance(&mut *term.screen.term.lock(), b"\x1b[?1049h");
    for delta in [0, 100, -100] {
        assert_eq!(term.scroll_with_edges(delta), ScrollState::default());
    }
    assert!(rx.try_recv().is_err());
}

#[test]
fn terminal_line_numbers_follow_scrollback_and_hide_in_alt_screen() {
    let (mut terminal, _rx) = memory_terminal();
    let mut parser: Processor = Processor::default();
    parser.advance(&mut *terminal.screen.term.lock(), &b"line\r\n".repeat(12));
    terminal.changed();
    let (top, rows) = terminal.line_number_range();
    assert!(top >= 1 && rows == 4);
    assert!(terminal.line_number_digits() >= 3);
    terminal.scroll(3);
    let (scrolled, _) = terminal.line_number_range();
    assert!(scrolled < top);
    parser.advance(&mut *terminal.screen.term.lock(), b"\x1b[?1049h");
    let (_, rows) = terminal.line_number_range();
    assert_eq!(rows, 4);
}

#[test]
fn clear_view_retains_scrollback_and_never_writes_to_a_child() {
    let (mut terminal, rx) = memory_terminal();
    let mut parser: Processor = Processor::default();
    parser.advance(&mut *terminal.screen.term.lock(), b"first\r\nsecond");
    terminal.changed();
    assert!(terminal.clear_view());
    assert!(terminal.changed());
    let cleared = terminal.snapshot();
    assert_eq!(cleared.cursor, Some((0, 0)));
    assert!(
        cleared
            .lines
            .iter()
            .flatten()
            .all(|run| run.text.trim().is_empty())
    );
    assert!(terminal.scroll_with_edges(0).can_up);
    // The in-memory terminal has no PTY: clearing moves both occupied
    // lines into scrollback, rather than retaining a live prompt line.
    assert_eq!(terminal.scroll_position(), (2, 2));
    assert!(!terminal.scroll_with_edges(-3).moved);
    assert!(terminal.scroll_with_edges(3).moved);
    assert_eq!(terminal.scroll_position(), (0, 2));
    assert!(terminal.snapshot().lines[0][0].text.starts_with("first"));
    parser.advance(&mut *terminal.screen.term.lock(), b"\x1b[?1049halt");
    let alt = terminal.snapshot();
    assert!(!terminal.clear_view());
    assert_eq!(terminal.snapshot(), alt);
    assert!(rx.try_recv().is_err());
}

#[test]
fn recent_diagnostics_join_wraps_and_retain_scrolled_errors() {
    let mut term = Term::new(Config::default(), &Size(16, 3), VoidListener);
    let mut parser: Processor = Processor::default();
    parser.advance(
        &mut term,
        b"drivers/gpu/a.c:123:4: error: broken\r\n2\r\n3\r\n4\r\n\x1b[8msecret\x1b[0m",
    );
    let rows = super::render::recent_rows(&term);
    assert!(
        rows.iter()
            .any(|r| r == "drivers/gpu/a.c:123:4: error: broken"),
        "{rows:?}"
    );
    assert!(!rows.join("").contains("secret"));
}

#[test]
fn pty_clear_tracks_absolute_echo_damage_and_scrollback_with_full_history() {
    let (mut terminal, rx) = memory_terminal();
    terminal.set_history(2);
    let mut parser: Processor = Processor::default();
    let mut frame = Frame::default();
    let mut feed = |terminal: &Terminal, bytes: &[u8], frame: &mut Frame| {
        parser.advance(&mut *terminal.screen.term.lock(), bytes);
        terminal.update_frame(frame);
        assert_eq!(*frame, terminal.snapshot());
    };
    feed(&terminal, b"a\r\nb\r\nc\r\nd\r\ne\r\n$ ", &mut frame);
    assert!(terminal.clear_display(true));
    for (bytes, x) in [(b"\x1b[4;3Hh", 3), (b"\x1b[4;4Hu", 4)] {
        feed(&terminal, bytes, &mut frame);
        assert_eq!(frame.cursor, Some((x, 0)));
        assert!(frame.lines[1..].iter().all(Vec::is_empty));
    }
    assert!(frame.lines[0][0].text.starts_with("$ hu"));
    assert_eq!(terminal.screen.term.lock().grid().cursor.point.line.0, 3);
    assert!(terminal.clear_display(true));
    terminal.scroll(1);
    feed(&terminal, b"", &mut frame);
    assert_eq!(frame.cursor, Some((4, 1)));
    assert!(frame.lines[0][0].text.starts_with('e'));
    terminal.scroll(4);
    assert!(terminal.snapshot().lines[0][0].text.starts_with('a'));
    terminal.scroll(-5);
    feed(&terminal, b"\r\nout\r\n$ ", &mut frame);
    assert_eq!(frame.cursor, Some((2, 2)));
    assert!(frame.lines[0][0].text.starts_with("$ hu"));
    feed(&terminal, b"\r\nlast", &mut frame);
    assert_eq!(frame.cursor, Some((4, 3)));
    feed(&terminal, b"\r\nnormal", &mut frame);
    assert!(frame.lines[0][0].text.starts_with("out"));
    assert!(rx.try_recv().is_err());
}

#[test]
fn pty_clear_preserves_wrapped_input_then_yields_to_fullscreen_and_home() {
    let (mut terminal, rx) = memory_terminal();
    let mut parser: Processor = Processor::default();
    let screen = terminal.screen.clone();
    let mut feed = |bytes: &[u8]| {
        parser.advance(&mut *screen.term.lock(), bytes);
    };
    feed(b"prev\r\n$ 01234567890123456789");
    assert!(terminal.clear_display(true));
    assert_eq!(terminal.snapshot().cursor, Some((2, 1)));
    assert!(terminal.snapshot().lines[0][0].text.starts_with("$ 0123"));
    terminal.scroll(1);
    assert_eq!(terminal.snapshot().cursor, Some((2, 2)));
    assert!(terminal.send(b"x"));
    assert_eq!(rx.try_recv().unwrap(), b"x");
    assert_eq!(terminal.snapshot().cursor, Some((2, 1)));
    feed(b"\x1b[Htop");
    assert_eq!(terminal.snapshot().cursor, Some((3, 0)));
    feed(b"\x1b[3;1H$ ");
    assert!(terminal.clear_display(true));
    feed(b"\x1b[?1049h\x1b[Halt");
    assert!(!terminal.clear_display(true));
    assert!(terminal.snapshot().lines[0][0].text.starts_with("alt"));
    feed(b"\x1b[?1049l");
    assert_eq!(terminal.snapshot().cursor, Some((2, 2)));
}

#[cfg(windows)]
#[test]
fn stalled_presentation_coalesces_text_but_controls_and_io_still_wake() {
    let (terminal, _rx) = memory_terminal();
    terminal.enable_directory_tracking();
    let events = terminal.subscribe_results().unwrap();
    let signal = terminal.wakeups();
    assert_eq!(signal.try_recv(), Ok(()));
    // Leave the initial frame dirty, as if there had been no GPUI render.
    let screen = &terminal.screen;
    let mut osc = cwd::Observer::default();
    for _ in 0..64 {
        screen.mark_output(screen.observe(&mut osc, b"log line\r\n"));
    }
    assert!(signal.is_empty());
    let result =
        b"\x1b]777;ForgeTerm-Result;v1;127;90;5\x07\x1b]777;ForgeTerm-Result;v1;0;92;6\x07";
    screen.mark_output(screen.observe(&mut osc, result));
    assert_eq!(signal.try_recv(), Ok(()));
    assert_eq!(events.try_recv().unwrap().code, 127);
    assert_eq!(events.try_recv().unwrap().code, 0);
    let open = b"\x1b]777;ForgeTerm-Open;v1;F;9;3;/src/test.c\x07";
    screen.mark_output(screen.observe(&mut osc, open));
    assert_eq!(signal.try_recv(), Ok(()));
    assert_eq!(terminal.take_open_target().unwrap().path, "/src/test.c");
    assert!(terminal.take_open_target().is_none());
    screen.write_failed();
    assert_eq!(signal.try_recv(), Ok(()));
    // The wake task may have observed a hidden tab. Keep the error until
    // reselect without waking the UI again for every subsequent read.
    for _ in 0..64 {
        screen.write_failed();
        screen.mark_changed();
    }
    assert!(signal.is_empty());
    assert!(terminal.take_io_error().unwrap().contains("写入失败"));
    screen.write_failed();
    assert_eq!(signal.try_recv(), Ok(()));
    assert!(terminal.take_io_error().unwrap().contains("写入失败"));
    assert!(terminal.changed());
    assert!(!terminal.changed());
    screen.mark_changed();
    assert_eq!(signal.try_recv(), Ok(()));
}

#[cfg(windows)]
#[test]
fn frame_keeps_warm_storage_and_refreshes_only_changed_row_hashes() {
    let mut term = Term::new(Config::default(), &Size(20, 4), VoidListener);
    let mut parser: Processor = Processor::default();
    let mut frame = Frame::default();
    parser.advance(&mut term, b"warm row\r\nkeep");
    frame.refresh(&mut term, false);
    let rows = frame.lines.as_ptr();
    let runs = frame.lines[0].as_ptr();
    let text = frame.lines[0][0].text.as_ptr();
    let first = frame.line_hashes.clone();
    for ch in b"123456789" {
        parser.advance(&mut term, b"\x1b[H");
        parser.advance(&mut term, &[*ch]);
        frame.refresh(&mut term, false);
        assert_eq!(frame.lines.as_ptr(), rows);
        assert_eq!(frame.lines[0].as_ptr(), runs);
        assert_eq!(frame.lines[0][0].text.as_ptr(), text);
        assert_ne!(frame.line_hashes[0], first[0]);
        assert_eq!(frame.line_hashes[1..], first[1..]);
        assert_eq!(
            frame.line_hashes[0],
            line_fingerprint(&frame.lines[0], None)
        );
        assert_ne!(
            frame.line_hashes[0],
            line_fingerprint(&frame.lines[0], Some(100))
        );
    }
}

#[test]
fn install_control_replays_resize_that_happened_before_ssh_connected() {
    struct Spy(Arc<Mutex<Vec<(u16, u16)>>>);
    impl crate::RemoteControl for Spy {
        fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
            self.0.lock().push((cols, rows));
            Ok(())
        }
        fn close(&self) {}
    }

    let (mut term, output, _input) =
        Terminal::open_remote((80, 24), Terminal::DEFAULT_TERM, true).unwrap();
    // Simulate first GPUI render resizing the viewport before SSH handshake finishes.
    term.resize(138, 42);
    assert_eq!(output.current_grid(), (138, 42));

    let resizes = Arc::new(Mutex::new(Vec::new()));
    output.install_control(Box::new(Spy(resizes.clone())));
    assert_eq!(*resizes.lock(), vec![(138, 42)]);
}
