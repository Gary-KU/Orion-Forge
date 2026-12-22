//! Passive OSC hints for opted-in shells. The VTE 0.15 ANSI handler does not
//! expose these reports. Observe control strings, leaving the VT stream unchanged.
use super::open::{self, OpenTarget};
use std::net::Ipv6Addr;

const ESC: u8 = 0x1b;
const BEL: u8 = 7;
const MAX_URI: usize = 3340;
pub(super) const MAX_TITLE: usize = 960;
const TITLE: &[u8] = b"ForgeTerm-Cwd;";

#[derive(Default, Clone, Copy, PartialEq)]
enum State {
    #[default]
    Ground,
    Escape,
    Osc,
    OscEscape,
    Opaque,
    OpaqueEscape,
}

/// Display-only information from an integrated Bash prompt. Never a command
/// or an authorization record. No command line or terminal text is retained.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandResult {
    pub code: u8,
    pub elapsed_ms: u32,
    pub started_us: u64,
}

fn result(payload: &[u8]) -> Option<CommandResult> {
    fn decimal<T: std::str::FromStr>(s: &[u8]) -> Option<T> {
        if s.is_empty() || (s.len() > 1 && s[0] == b'0') || !s.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(s).ok()?.parse().ok()
    }
    let mut fields = payload.split(|b| *b == b';');
    let code = decimal(fields.next()?)?;
    let elapsed_ms = decimal(fields.next()?)?;
    let started_us = decimal(fields.next()?)?;
    (fields.next().is_none()
        && elapsed_ms <= 2_592_000_000
        && (1..1_000_000_000_000_000_000).contains(&started_us))
    .then_some(CommandResult {
        code,
        elapsed_ms,
        started_us,
    })
}

fn bundled(payload: &[u8]) -> Option<(CommandResult, String)> {
    if payload.len() + TITLE.len() > MAX_TITLE {
        return None;
    }
    let data = payload.strip_prefix(b"v2;")?;
    let split = data
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b';')
        .nth(2)?
        .0;
    Some((
        result(&data[..split])?,
        parse_uri(&data[split + 1..], true)?,
    ))
}

#[derive(Default)]
pub(super) struct Observer {
    #[cfg(any(not(windows), test))]
    pub(super) completion: Option<CommandResult>,
    state: State,
    body: Vec<u8>,
    rejected: bool,
    pub(super) open: Option<OpenTarget>,
}

impl Observer {
    /// When a user opens the log panel in the middle of a PTY control
    /// string, transfer only its framing state. No earlier payload is copied.
    pub(super) fn control_prefix(&self) -> &'static [u8] {
        match self.state {
            State::Ground => b"",
            State::Escape => b"\x1b",
            State::Osc => b"\x1b]",
            State::OscEscape => b"\x1b]\x1b",
            State::Opaque => b"\x1bP",
            State::OpaqueEscape => b"\x1bP\x1b",
        }
    }

    #[cfg(any(not(windows), test))]
    pub(super) fn advance(&mut self, bytes: &[u8]) -> Option<Option<String>> {
        let mut last = self.completion;
        let update = self.scan::<{ cfg!(windows) }>(bytes, |c| last = Some(c));
        self.completion = last;
        update
    }

    // One ConPTY read can carry several independent command completions.
    // Deliver each one in order, but coalesce directory updates as before.
    #[cfg(windows)]
    pub(super) fn advance_with_results(
        &mut self,
        bytes: &[u8],
        completed: impl FnMut(CommandResult),
    ) -> Option<Option<String>> {
        self.scan::<true>(bytes, completed)
    }

    // None means no new report. Some(None) revokes the previous hint, including
    // as soon as a new report starts, even if it is malformed or never ends.
    fn scan<const FAST: bool>(
        &mut self,
        mut bytes: &[u8],
        mut completed: impl FnMut(CommandResult),
    ) -> Option<Option<String>> {
        use State::*;
        if !FAST && self.state == Ground && !bytes.contains(&ESC) {
            return None;
        }
        let mut update = None;
        while let Some((&byte, rest)) = bytes.split_first() {
            #[cfg(windows)]
            if FAST && self.state == Ground {
                // Only ESC leaves Ground. CAN/SUB are no-ops here, but must
                // still cancel a partial control string in the scalar path.
                let Some(i) = memchr::memchr(ESC, bytes) else {
                    break;
                };
                bytes = &bytes[i + 1..];
                if let Some(tail) = bytes.strip_prefix(b"[") {
                    // CSI has no payload for this observer. Resume searching
                    // immediately, even if the CSI was malformed or incomplete.
                    bytes = tail;
                } else {
                    // Also preserves a final ESC for the next read.
                    self.state = Escape;
                }
                continue;
            }
            bytes = rest;
            self.state = match (self.state, byte) {
                (_, 0x18 | 0x1a) => Ground, // CAN/SUB
                (Ground, ESC) => Escape,
                (Escape, b']') => {
                    self.body.clear();
                    self.rejected = false;
                    Osc
                }
                (Escape, b'P' | b'X' | b'^' | b'_') => Opaque, // DCS, SOS, PM, APC
                (Opaque | OpaqueEscape, ESC) => OpaqueEscape,
                (OpaqueEscape, b'\\') => Ground,
                (Opaque | OpaqueEscape, _) => Opaque,
                (Osc, BEL) | (OscEscape, b'\\') => {
                    if !self.rejected {
                        if let Some((uri, title)) = report(&self.body) {
                            if title && uri.starts_with(b"v2;") {
                                update = Some(bundled(uri).map(|(c, path)| {
                                    completed(c);
                                    path
                                }));
                            } else {
                                update = Some(parse_uri(uri, title));
                            }
                        } else if let Some(data) =
                            self.body.strip_prefix(b"777;ForgeTerm-Result;v1;")
                        {
                            if let Some(c) = result(data) {
                                completed(c);
                            }
                        } else if let Some((target, cwd)) = open::parse(&self.body) {
                            if let Some(path) = cwd {
                                update = Some(Some(path));
                            }
                            self.open = Some(target);
                        }
                    }
                    Ground
                }
                (Osc, ESC) => OscEscape,
                // No nested control strings. Discard through BEL/ST on bad escapes.
                (OscEscape, _) => {
                    self.rejected = true;
                    match byte {
                        BEL => Ground,
                        ESC => OscEscape,
                        _ => Osc,
                    }
                }
                (Osc, b) => {
                    if !self.rejected {
                        if b.is_ascii_control() || self.body.len() >= MAX_URI + TITLE.len() + 2 {
                            self.rejected = true;
                        } else {
                            self.body.push(b);
                            let n = self.body.len();
                            if (n == 2 || n == TITLE.len() + 2)
                                && report(&self.body).is_some_and(|(uri, _)| uri.is_empty())
                            {
                                update = Some(None);
                            }
                        }
                    }
                    Osc
                }
                _ => Ground,
            };
        }
        update
    }
}

fn report(body: &[u8]) -> Option<(&[u8], bool)> {
    match body {
        [b'7', b';', uri @ ..] => Some((uri, false)),
        // Some ConPTY builds rewrite OSC 2 as OSC 0. Recognize only the
        // explicit shell integration marker, never unmarked window titles.
        [b'0' | b'2', b';', title @ ..] => Some((title.strip_prefix(TITLE)?, true)),
        _ => None,
    }
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_uri(uri: &[u8], title: bool) -> Option<String> {
    if uri.len() > MAX_URI || (title && TITLE.len() + uri.len() > MAX_TITLE) {
        return None;
    }
    let uri = uri.strip_prefix(b"file://")?;
    let slash = uri.iter().position(|b| *b == b'/')?;
    let (authority, path) = uri.split_at(slash);
    // Authority is checked for an unambiguous frame and then discarded.
    // The original SSH destination is the application's sole routing source.
    if authority.len() > 255
        || !(authority
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(b))
            || matches!(authority, [b'[', ip @ .., b']'] if std::str::from_utf8(ip).ok()?.parse::<Ipv6Addr>().is_ok()))
    {
        return None;
    }
    let mut path = decode_path(path, !title)?;
    if path.len() > 1 && path.ends_with('/') {
        path.pop();
    }
    Some(path)
}

// Open requests and title-mode cwd reports use only URI-unreserved ASCII,
// literal '/' and percent-encoded UTF-8 bytes. Decode exactly once.
pub(super) fn decode_path(path: &[u8], allow_uri_punctuation: bool) -> Option<String> {
    if !path.starts_with(b"/") {
        return None;
    }
    let mut raw = Vec::with_capacity(path.len().min(1024));
    let mut iter = path.iter().copied();
    while let Some(byte) = iter.next() {
        if raw.len() == 1024 {
            return None;
        }
        let value = if byte == b'%' {
            let decoded = hex(iter.next()?)? * 16 + hex(iter.next()?)?;
            if decoded == b'/' {
                return None;
            }
            decoded
        } else if byte.is_ascii_alphanumeric()
            || b"-._~/".contains(&byte)
            || (allow_uri_punctuation && b"!$&'()*+,;=:@".contains(&byte))
        {
            byte
        } else {
            return None;
        };
        raw.push(value);
    }
    let path = String::from_utf8(raw).ok()?;
    if path.contains("//")
        || path
            .split('/')
            .any(|s| matches!(s, "." | "..") || s.len() > 255)
        || path.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\\' | '\u{fffd}' | '\u{061c}' | '\u{200b}'..='\u{200f}'
                        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                )
        })
    {
        return None;
    }
    Some(path)
}

#[cfg(all(windows, test))]
mod windows_tests;

#[cfg(test)]
mod tests {
    use super::Observer;

    #[test]
    fn reports_span_every_chunk_boundary_and_decode_utf8_once() {
        for marker in ["7;", "0;ForgeTerm-Cwd;", "2;ForgeTerm-Cwd;"] {
            for end in ["\x07", "\x1b\\"] {
                let seq = format!("\x1b]{marker}file://remote/home/me/%E6%96%87%20%252F/{end}");
                let bytes = seq.as_bytes();
                for i in 0..=bytes.len() {
                    let mut observer = Observer::default();
                    let first = observer.advance(&bytes[..i]);
                    let second = observer.advance(&bytes[i..]);
                    assert_eq!(
                        second.or(first).unwrap().as_deref(),
                        Some("/home/me/文 %2F")
                    );
                }
            }
        }
        let mut observer = Observer::default();
        let path = observer.advance(b"\x1b]7;file:///a\x07\x1b]7;file://[::1]/\x07");
        assert_eq!(path.unwrap().as_deref(), Some("/"));
    }

    #[test]
    fn completion_survives_fragmentation_and_rejects_injected_fields() {
        let bytes = b"\x1b]0;ForgeTerm-Cwd;v2;127;12345;1680000000000001;file://localhost/mnt/src%20a\x1b\\";
        for i in 0..=bytes.len() {
            let mut o = Observer::default();
            let first = o.advance(&bytes[..i]);
            let last = o.advance(&bytes[i..]);
            assert_eq!(last.or(first), Some(Some("/mnt/src a".to_owned())));
            assert_eq!(
                o.completion.take(),
                Some(super::CommandResult {
                    code: 127,
                    elapsed_ms: 12345,
                    started_us: 1680000000000001
                })
            );
        }
        for fields in [
            "0;-1;123",
            "0;23;0",
            "256;23;7",
            "1;2592000001;7",
            "0;10;2;extra",
            "00;10;7",
            "1;1;1234567890123456789",
            "+0;1;9",
        ] {
            let mut o = Observer::default();
            o.advance(format!("\x1b]777;ForgeTerm-Result;v1;{fields}\x07").as_bytes());
            assert!(o.completion.is_none());
        }
        let mut o = Observer::default();
        assert_eq!(
            o.advance(b"\x1b]2;ForgeTerm-Cwd;v2;0;15000;1;file://localhost/../secrets\x07"),
            Some(None)
        );
        assert!(o.completion.is_none());
        assert_eq!(o.advance(b"\x1b]777;ForgeTerm-Result;v1;0;0;5\x07"), None);
        assert_eq!(o.completion.take().unwrap().code, 0);
    }

    #[test]
    fn ignore_prompt_text_titles_and_nested_sequences() {
        let mut o = Observer::default();
        for bytes in [
            b"user@remote:~/kernel$ cd ..\r\nfile:///tmp".as_slice(),
            b"\x1b]2;file://localhost/tmp\x07",
            b"\x1b]0;prefix ForgeTerm-Cwd;file:///bad\x07",
            b"\x1b]8;;file://host/tmp\x1b\\",
            b"\x1b]2;window \x1b]7;file:///hidden\x07",
            b"\x1bPtmux;\x1b\x1b]7;file:///hidden\x07\x1b\\",
            b"\x1b_x\x1b]7;file:///hidden\x1b\\\x1b\\",
        ] {
            assert_eq!(o.advance(bytes), None);
        }
    }

    #[test]
    fn reject_invalid_or_oversize_cwd_without_leaving_an_old_hint() {
        let mut o = Observer::default();
        for bad in [
            "http://host/usr",
            "file://host",
            "file://host:22/home",
            "file://user@host/tmp",
            "file://host//tmp",
            "file:///one/../two",
            "file:///./two",
            "file:///%2e%2e",
            "file:///%2Fetc",
            "file:///%5c",
            "file:///%",
            "file:///%a",
            "file:///%xx",
            "file:///%ff",
            "file:///%00",
            "file:///a%0ab",
            "file:///%E2%80%AE",
            "file:///a#frag",
            "file:///a?query",
            "file:///one two",
            "file:///a\x1b]7;file:///b",
        ] {
            assert_eq!(
                o.advance(b"\x1b]7;file:///good\x07").unwrap().as_deref(),
                Some("/good")
            );
            assert_eq!(
                o.advance(format!("\x1b]7;{bad}\x07").as_bytes()),
                Some(None),
                "{bad:?}"
            );
        }
        assert_eq!(o.advance(b"\x1b]7;file:///partial"), Some(None));
        assert_eq!(o.advance(&[b'x'; 16_384]), None);
        assert!(o.body.len() <= super::MAX_URI + super::TITLE.len() + 2);
        assert_eq!(o.advance(b"\x07"), None);
        assert_eq!(o.advance(b"\x1b]7;file:///cancelled\x18"), Some(None));
        assert_eq!(o.advance(b"\x1b]7;file:///a\x1bX\x07"), Some(None));
        assert_eq!(
            o.advance(b"\x1b]7;file:///normal\x1b\\")
                .unwrap()
                .as_deref(),
            Some("/normal")
        );
    }
}
