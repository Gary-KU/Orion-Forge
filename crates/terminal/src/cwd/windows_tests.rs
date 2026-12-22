//! Compare every observable event and partial parser state against the
//! original scalar transitions, including boundaries inside terminators.
use super::Observer;

fn compare<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) {
    let mut fast = Observer::default();
    let mut scalar = Observer::default();
    for chunk in chunks {
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        assert_eq!(
            fast.advance_with_results(chunk, |c| actual.push(c)),
            scalar.scan::<false>(chunk, |c| expected.push(c))
        );
        assert_eq!(actual, expected);
        assert_eq!(fast.open.take(), scalar.open.take());
        assert_eq!(fast.control_prefix(), scalar.control_prefix());
        assert_eq!(fast.rejected, scalar.rejected);
        assert_eq!(fast.body, scalar.body);
    }
}

#[test]
fn ansi_skip_matches_scalar_at_every_split() {
    let stream = concat!(
        "中\x1b[32mgreen\x1b[0m\x18\x1a\x1b[38;2;1;2;3m",
        "\x1b]7;file://host/good\x07\x1b[3\x1b]7;file:///cancel\x18",
        "\x1b]52;c;ignored\x07\x1b]0;ForgeTerm-Cwd;file:///ok\x1b\\",
        "\x1b]777;ForgeTerm-Result;v1;2;2000;16\x07",
        "\x1b]2;ForgeTerm-Open;v2;F;12;5;1;/src;/src/main.c\x07",
        "\x1bP\x1b[0m\x1b]7;file:///opaque\x07\x1b\\",
        "\x1bXbad\x1b\x1a\x1b^bad\x18\x1b_bad\x1b\\",
        "\x1b]7;file:///reject\x1b[32m\x07\x1b\x1b]7;file:///ignored\x07",
        "\x1b]0;ForgeTerm-Cwd;v2;0;12;13;file:///end\x1b\\\x1b[0m\x1b"
    )
    .as_bytes();
    compare(stream.chunks(1));
    for cut in 0..=stream.len() {
        compare([&stream[..cut], &stream[cut..], b"]7;file:///next\x07"]);
    }
}

#[test]
fn all_escape_continuations_match_scalar_in_and_across_reads() {
    for byte in 0..=255 {
        let input = [0x1b, byte, 0x1b, b'[', 0x1b, b']', b'7', b';'];
        compare([&input[..], b"\x18\x1b[0m"]);
        compare([&input[..1], &input[1..], b"\x1a\x1b[0m"]);
    }
}

#[test]
fn ansi_burst_keeps_every_valid_completion_and_only_the_latest_directory() {
    let mut bytes = b"\x1b[32mabcdef\x1b[0m\n".repeat(4090);
    bytes.extend_from_slice(
        b"\x1b]777;ForgeTerm-Result;v1;1;123;10\x07\
          \x1b]7;file:///old\x07\x1b[2K\
          \x1b]777;ForgeTerm-Result;v1;256;2;11\x07\
          \x1b]0;ForgeTerm-Cwd;v2;0;1500;12;file:///new\x1b\\",
    );
    let mut observer = Observer::default();
    let mut events = Vec::new();
    let update = observer.advance_with_results(&bytes, |c| {
        events.push((c.code, c.elapsed_ms, c.started_us));
    });
    assert_eq!(events, [(1, 123, 10), (0, 1500, 12)]);
    assert_eq!(update, Some(Some("/new".into())));
    compare(bytes.chunks(65536));
}
