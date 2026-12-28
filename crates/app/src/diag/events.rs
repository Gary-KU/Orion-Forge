//! Bounded, redacted diagnostic event ring buffer.
use crate::Workspace;
use serde::Serialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const MAX_EVENTS: usize = 200;
const MAX_MESSAGE_CHARS: usize = 512;

const EQ_SECRET_PATTERNS: &[&[u8]] = &[b"password=", b"passwd=", b"token=", b"secret="];
const AUTH_PATTERN: &[u8] = b"authorization:";
const BEARER_PATTERN: &[u8] = b"bearer ";

#[derive(Clone, Debug, Serialize)]
pub(crate) struct EventEntry {
    pub at_ms: u64,
    pub category: String,
    pub message: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn strip_controls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out
}

fn starts_with_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

fn is_value_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b' ' | b'&' | b';' | b',' | b'"' | b'\'' | b')' | b']' | b'}'
    )
}

fn consume_value(bytes: &[u8], start: usize) -> usize {
    if start >= bytes.len() {
        return start;
    }
    let first = bytes[start];
    if first == b'"' || first == b'\'' {
        let mut idx = start + 1;
        while idx < bytes.len() {
            if bytes[idx] == first {
                return idx + 1;
            }
            idx += 1;
        }
        return bytes.len();
    }
    let mut idx = start;
    while idx < bytes.len() && !is_value_delimiter(bytes[idx]) {
        idx += 1;
    }
    idx
}

fn consume_authorization_value(bytes: &[u8], start: usize) -> usize {
    let mut idx = start;
    while idx < bytes.len() && bytes[idx] == b' ' {
        idx += 1;
    }
    let first_end = consume_value(bytes, idx);
    if first_end == idx {
        return first_end;
    }
    let mut next = first_end;
    while next < bytes.len() && bytes[next] == b' ' {
        next += 1;
    }
    if next > first_end && next < bytes.len() && !is_value_delimiter(bytes[next]) {
        let second_end = consume_value(bytes, next);
        let second = &bytes[next..second_end];
        if !second.contains(&b'=') && !second.contains(&b':') {
            return second_end;
        }
    }
    first_end
}

pub(crate) fn redact(input: &str) -> String {
    let clean = strip_controls(input);
    let bytes = clean.as_bytes();
    let mut out = String::with_capacity(clean.len());
    let mut idx = 0;

    while idx < bytes.len() {
        let rest = &bytes[idx..];

        if let Some(pat) = EQ_SECRET_PATTERNS
            .iter()
            .copied()
            .find(|p| starts_with_ignore_ascii_case(rest, p))
        {
            out.push_str(&clean[idx..idx + pat.len()]);
            let val_start = idx + pat.len();
            let val_end = consume_value(bytes, val_start);
            if val_end > val_start {
                out.push_str("***");
            }
            idx = val_end;
            continue;
        }

        if starts_with_ignore_ascii_case(rest, AUTH_PATTERN) {
            out.push_str(&clean[idx..idx + AUTH_PATTERN.len()]);
            let mut val_start = idx + AUTH_PATTERN.len();
            while val_start < bytes.len() && bytes[val_start] == b' ' {
                out.push(' ');
                val_start += 1;
            }
            let val_end = consume_authorization_value(bytes, val_start);
            if val_end > val_start {
                out.push_str("***");
            }
            idx = val_end;
            continue;
        }

        if starts_with_ignore_ascii_case(rest, BEARER_PATTERN) {
            out.push_str(&clean[idx..idx + BEARER_PATTERN.len()]);
            let val_start = idx + BEARER_PATTERN.len();
            let val_end = consume_value(bytes, val_start);
            if val_end > val_start {
                out.push_str("***");
            }
            idx = val_end;
            continue;
        }

        if let Some(ch) = clean[idx..].chars().next() {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }

    if let Some((cut, _)) = out.char_indices().nth(MAX_MESSAGE_CHARS) {
        out.truncate(cut);
    }
    out
}

fn push_event(events: &mut VecDeque<EventEntry>, category: &str, message: &str) {
    events.push_back(EventEntry {
        at_ms: now_ms(),
        category: redact(category),
        message: redact(message),
    });
    while events.len() > MAX_EVENTS {
        events.pop_front();
    }
}

impl Workspace {
    pub(crate) fn record_diag_event(&mut self, category: &str, message: impl AsRef<str>) {
        push_event(&mut self.diag.events, category, message.as_ref());
    }

    pub(crate) fn diag_events_snapshot(&self) -> Value {
        let items: Vec<&EventEntry> = self.diag.events.iter().rev().collect();
        serde_json::json!({
            "count": items.len(),
            "items": items,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_strips_controls_and_preserves_single_spaces() {
        let out = redact("hello\x00world\x1b[31m\nnext\r\n\tline");
        assert_eq!(out, "helloworld[31m next line");
    }

    #[test]
    fn redact_masks_secret_patterns() {
        let input = "password=s3cr3t passwd=\"my pass\" api_token=tok123&ok=1 SECRET=xyz,foo=bar";
        let out = redact(input);
        assert!(!out.contains("s3cr3t"));
        assert!(!out.contains("my pass"));
        assert!(!out.contains("tok123"));
        assert!(!out.contains("xyz"));
        assert_eq!(
            out,
            "password=*** passwd=*** api_token=***&ok=1 SECRET=***,foo=bar"
        );

        let auth = redact("Authorization: Bearer eyJhbGciOiJIUzI1NiJ9 next=1");
        assert!(!auth.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert_eq!(auth, "Authorization: *** next=1");

        let basic = redact("authorization: Basic dXNlcjpwYXNz");
        assert!(!basic.contains("dXNlcjpwYXNz"));
        assert_eq!(basic, "authorization: ***");

        let bearer = redact("Header Bearer abc.def.ghi done");
        assert!(!bearer.contains("abc.def.ghi"));
        assert_eq!(bearer, "Header Bearer *** done");
    }

    #[test]
    fn redact_truncates_on_utf8_char_boundary() {
        let input = "你".repeat(600);
        let out = redact(&input);
        assert_eq!(out.chars().count(), MAX_MESSAGE_CHARS);
    }

    #[test]
    fn ring_buffer_caps_at_max_events_and_keeps_newest() {
        let mut events = VecDeque::new();
        for i in 0..(MAX_EVENTS + 25) {
            push_event(&mut events, "diag", &format!("event-{i}"));
        }
        assert_eq!(events.len(), MAX_EVENTS);
        assert_eq!(events.front().map(|e| e.message.as_str()), Some("event-25"));
        assert_eq!(events.back().map(|e| e.message.as_str()), Some("event-224"));
    }
}
