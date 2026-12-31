use super::*;

struct SpyClose(Arc<AtomicUsize>);
impl RemoteControl for SpyClose {
    fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
        Ok(())
    }
    fn close(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn snapshot_text(term: &Terminal) -> String {
    term.snapshot()
        .lines
        .iter()
        .flatten()
        .map(|run| run.text.as_str())
        .collect()
}

#[test]
fn disconnect_marks_remote_exited_preserves_scrollback_and_is_idempotent() {
    let (term, mut output, input) =
        Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
    output.feed_local(b"line-1\r\nline-2\r\nline-3");
    let closed = Arc::new(AtomicUsize::new(0));
    output.install_control(Box::new(SpyClose(closed.clone())));

    assert!(term.can_disconnect());
    assert!(!term.exited());
    assert_eq!(term.disconnect(), Ok(()));
    assert!(term.exited());
    assert!(!term.can_disconnect());
    assert_eq!(closed.load(Ordering::SeqCst), 1);
    assert_eq!(input.rx.try_recv().unwrap(), Vec::<u8>::new());

    let text = snapshot_text(&term);
    assert!(text.contains("line-1"), "{text}");
    assert!(text.contains("line-2"), "{text}");
    assert!(text.contains("line-3"), "{text}");

    // Second call is an idempotent no-op.
    assert_eq!(term.disconnect(), Ok(()));
    assert_eq!(closed.load(Ordering::SeqCst), 1);
    assert!(snapshot_text(&term).contains("line-3"));
}

#[test]
fn scrollback_text_spans_history_and_survives_scrolling() {
    let (mut term, mut output, _input) =
        Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
    let mut feed = String::new();
    for i in 0..30 {
        feed.push_str(&format!("row-{i:02}\r\n"));
    }
    output.feed_local(feed.as_bytes());
    let bottom_top = term.viewport_top_row();
    // Anchor on the viewport's first row, scroll up ten rows into history.
    let anchor = (bottom_top, 0);
    term.scroll_with_edges(10);
    let top = term.viewport_top_row();
    assert_eq!(top + 10, bottom_top);
    let text = term.scrollback_text((top, 0), (anchor.0, 6));
    let lines: Vec<&str> = text.split("\r\n").collect();
    assert_eq!(lines.len(), 11, "{text}");
    assert!(lines[0].starts_with("row-"), "{text}");
    assert!(lines[10].starts_with("row-"), "{text}");
    // Reversed endpoints produce the same text.
    assert_eq!(term.scrollback_text((anchor.0, 6), (top, 0)), text);
    assert!(term.scrollback_text((top, 3), (top, 3)).is_empty());
}

#[test]
fn scroll_to_raw_line_centers_match_and_reveals_after_clear_view() {
    let (mut term, mut output, _input) =
        Terminal::open_remote((40, 20), Terminal::DEFAULT_TERM, false).unwrap();
    let mut feed = String::new();
    for i in 0..80 {
        if i == 15 {
            feed.push_str("NEEDLE_OLD_15\r\n");
        } else if i == 72 {
            feed.push_str("NEEDLE_RECENT_72\r\n");
        } else {
            feed.push_str(&format!("filler-{i:02}\r\n"));
        }
    }
    output.feed_local(feed.as_bytes());
    // Clear view (`Ctrl+L`) leaves an anchor hiding earlier visible lines.
    assert!(term.clear_view());

    let hits = term.search_scrollback("NEEDLE_", true, 100);
    assert_eq!(hits.len(), 2);

    // Jump to older history hit: should land well below row 2 (centered around screen/3 = 6).
    let old_hit = hits[1];
    assert!(term.scroll_to_raw_line(old_hit.raw));
    let old_row = term
        .raw_to_viewport_row(old_hit.raw)
        .expect("old hit should be visible after jump");
    assert!((4..=10).contains(&old_row), "expected centered row, got {old_row}");
    let frame = term.snapshot();
    let line: String = frame.lines[old_row].iter().map(|r| r.text.as_str()).collect();
    assert!(line.contains("NEEDLE_OLD_15"), "row {old_row}: {line}");

    // Jump back to recent hit that lived inside the cleared screen area.
    let recent_hit = hits[0];
    assert!(term.scroll_to_raw_line(recent_hit.raw));
    let recent_row = term
        .raw_to_viewport_row(recent_hit.raw)
        .expect("recent hit should be visible after reveal");
    let frame2 = term.snapshot();
    let line2: String = frame2.lines[recent_row]
        .iter()
        .map(|r| r.text.as_str())
        .collect();
    assert!(line2.contains("NEEDLE_RECENT_72"), "row {recent_row}: {line2}");
}

#[test]
fn disconnect_before_install_control_closes_late_control() {
    let (term, output, _input) =
        Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
    let closed = Arc::new(AtomicUsize::new(0));
    assert_eq!(term.disconnect(), Ok(()));
    output.install_control(Box::new(SpyClose(closed.clone())));
    assert_eq!(closed.load(Ordering::SeqCst), 1);
    assert!(term.remote.lock().is_none());
}

#[test]
fn disconnect_serial_keeps_session_alive_and_is_idempotent() {
    let (term, mut output, _input) =
        Terminal::open_remote((40, 6), Terminal::DEFAULT_TERM, false).unwrap();
    term.screen
        .serial
        .get_or_init(|| serial::Link::new(&term.screen, "COM1".into()));
    output.feed_local(b"boot ok");

    assert!(term.can_disconnect());
    assert_eq!(term.serial_state(), Some(SerialState::Connected));
    assert_eq!(term.disconnect(), Ok(()));
    assert_eq!(term.serial_state(), Some(SerialState::Disconnected));
    assert!(!term.exited());
    assert!(!term.can_disconnect());
    assert!(snapshot_text(&term).contains("boot ok"));

    let generation = term.serial_generation();
    assert_eq!(term.disconnect(), Ok(()));
    assert_eq!(term.serial_generation(), generation);
    assert_eq!(term.serial_state(), Some(SerialState::Disconnected));
}
