//! Streaming plain-text projection, independent of the VT screen. Buffer no
//! control-string payload, even if the device never terminates an OSC/DCS.
use super::{Arc, SerialLine};

const MAX_LINE: usize = 4096;
const ESC: u8 = 0x1b;

#[derive(Default, Clone, Copy)]
enum State {
    #[default]
    Text,
    Escape,
    Intermediate,
    Csi,
    Payload(bool),
    PayloadEscape(bool),
}

#[derive(Default)]
pub(super) struct Decoder {
    state: State,
    bytes: Vec<u8>,
    clipped: bool,
    cr: bool,
    first: u64,
}

impl Decoder {
    /// Keep only control framing and CRLF state, never pending text, edits,
    /// truncation or the previous line's timestamp.
    pub(super) fn new_suffix(&self) -> Option<Self> {
        (!self.bytes.is_empty()).then_some(Self {
            state: self.state,
            cr: self.cr,
            ..Default::default()
        })
    }

    pub(super) fn feed(&mut self, byte: u8, now: u64) -> bool {
        use State::*;
        self.state = match (self.state, byte) {
            (_, 0x18 | 0x1a) => Text,
            (PayloadEscape(_), b'\\') | (Payload(true) | PayloadEscape(true), 7) => Text,
            (Payload(osc) | PayloadEscape(osc), ESC) => PayloadEscape(osc),
            (Payload(osc) | PayloadEscape(osc), _) => Payload(osc),
            (_, ESC) => Escape,
            (Escape, b']') => Payload(true),
            (Escape, b'P' | b'X' | b'^' | b'_') => Payload(false),
            (Escape, b'[') => Csi,
            (Escape | Intermediate, 0x20..=0x2f) => Intermediate,
            (Escape | Intermediate, _) | (Csi, 0x40..=0x7e) => Text,
            (Csi, _) => Csi,
            (Text, byte) => {
                if self.cr && byte == b'\n' {
                    self.cr = false;
                    return false;
                }
                self.cr = byte == b'\r';
                if self.bytes.is_empty() {
                    self.first = now;
                }
                match byte {
                    b'\n' | b'\r' => return true,
                    8 if !self.clipped => {
                        while let Some(b) = self.bytes.pop() {
                            if b & 0xc0 != 0x80 {
                                break;
                            }
                        }
                    }
                    b'\t' | 0x20..=0x7e | 0x80..=0xff => {
                        if self.bytes.len() < MAX_LINE {
                            self.bytes.push(byte);
                        } else {
                            self.clipped = true;
                        }
                    }
                    _ => (),
                }
                Text
            }
        };
        false
    }

    fn line(&self, number: u64) -> SerialLine {
        let mut text = String::from_utf8_lossy(&self.bytes).into_owned();
        text.retain(|c| c == '\t' || (!c.is_control() && !matches!(
            c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )));
        if self.clipped {
            text.push_str(" … [单行已截断]");
        }
        SerialLine {
            number,
            text: Arc::from(text),
            millis: self.first,
        }
    }

    pub(super) fn take(&mut self, number: u64) -> SerialLine {
        let line = self.line(number);
        self.bytes.clear();
        self.clipped = false;
        line
    }

    pub(super) fn pending(&self, number: u64) -> Option<SerialLine> {
        (!self.bytes.is_empty()).then(|| self.line(number))
    }
}
