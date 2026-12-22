//! Clipboard traffic is distinct from keys, terminal replies and macros.
use super::{MAX_INPUT, TermMode, Terminal};
const BEGIN: &[u8] = b"\x1b[200~";
const END: &[u8] = b"\x1b[201~";

pub fn forbidden_paste_char(c: char) -> bool {
    (c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
        || matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}

fn packet(text: &str, bracketed: bool) -> Result<Vec<u8>, &'static str> {
    if text.len() > MAX_INPUT {
        return Err("粘贴上限为 1 MiB");
    }
    if text.chars().any(forbidden_paste_char) {
        return Err("粘贴已取消，请移除不可见控制符后重试");
    }
    if !bracketed {
        return Ok(text.as_bytes().to_owned());
    }
    // One logical newline per CRLF/CR/LF. Never append a submit key.
    let mut bytes = Vec::with_capacity(BEGIN.len() + text.len() + END.len());
    bytes.extend_from_slice(BEGIN);
    let mut cr = false;
    for byte in text.bytes() {
        if byte != b'\n' || !cr {
            bytes.push(if byte == b'\r' { b'\n' } else { byte });
        }
        cr = byte == b'\r';
    }
    bytes.extend_from_slice(END);
    Ok(bytes)
}

impl Terminal {
    fn accepts_brackets(&self, mode: TermMode) -> bool {
        self.screen.serial.get().is_none()
            && self.screen.socket.is_none()
            && mode.contains(TermMode::BRACKETED_PASTE)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.accepts_brackets(*self.screen.term.lock().unwrap().mode())
    }

    /// Bind the operation to the mode shown in the preview. A mode change
    /// cannot turn a protected paste into a raw write. Submit one queue entry
    /// so input pressure cannot split or interleave the delimiters.
    pub fn paste(&mut self, text: &str, expected: bool) -> Result<(), &'static str> {
        self.paste_for(text, expected, None)
    }

    pub fn paste_for(
        &mut self,
        text: &str,
        expected: bool,
        generation: Option<u64>,
    ) -> Result<(), &'static str> {
        let packet = packet(text, expected)?;
        {
            let term = self.screen.term.lock().unwrap();
            if self.accepts_brackets(*term.mode()) != expected {
                return Err("终端粘贴模式已变化，未发送，请重新粘贴");
            }
            if self.exited()
                || !self
                    .screen
                    .queue_input_for(generation, || self.input.enqueue_packet(packet))
            {
                return Err("终端忙或已退出，未发送粘贴内容");
            }
        }
        self.follow_input();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{BEGIN, END, MAX_INPUT, Terminal, packet};

    #[test]
    fn paste_obeys_fragmented_decset_and_never_downgrades_a_preview() {
        use crate::{Arc, AtomicUsize, Input, Mutex, Processor, Screen, Size, sync_channel};
        let (sender, rx) = sync_channel(1);
        let input = Input {
            sender,
            pending: Arc::new(AtomicUsize::new(0)),
        };
        let size = Size(80, 12);
        let (tx, wakeups) = async_channel::bounded(1);
        let screen = Screen::new(size, &input, tx);
        let mut term = Terminal {
            screen,
            master: Arc::new(Mutex::new(None)),
            remote: Arc::new(Mutex::new(None)),
            killer: None,
            input,
            wakeups,
            size,
        };
        let mut parser: Processor = Processor::default();
        let feed = |parser: &mut Processor, term: &Terminal, bytes: &[u8]| {
            for b in bytes {
                parser.advance(&mut *term.screen.term.lock().unwrap(), &[*b]);
            }
        };
        assert!(!term.bracketed_paste());
        feed(&mut parser, &term, b"\x1b[?2004h");
        assert!(term.bracketed_paste());
        assert!(term.paste("stale", false).is_err());
        term.paste("a\r\nb", true).unwrap();
        assert!(term.paste("full", true).is_err());
        assert_eq!(rx.try_recv().unwrap(), b"\x1b[200~a\nb\x1b[201~");
        feed(&mut parser, &term, b"\x1b[?2004l");
        assert!(!term.bracketed_paste());
        assert!(term.paste("never\nexecute", true).is_err());
        assert!(rx.try_recv().is_err());
        term.paste("a\r\nb", false).unwrap();
        assert_eq!(rx.try_recv().unwrap(), b"a\r\nb");
    }

    #[test]
    fn paste_delimiters_are_isolated_and_line_endings_are_explicit() {
        for end in ["\r\n", "\r", "\n"] {
            let text = format!("echo RK-one{end}echo RK-two");
            assert_eq!(
                packet(&text, true).unwrap(),
                b"\x1b[200~echo RK-one\necho RK-two\x1b[201~"
            );
            assert_eq!(packet(&text, false).unwrap(), text.as_bytes());
        }
        assert_eq!(
            packet("中\r\n\r\n", true).unwrap(),
            "\x1b[200~中\n\n\x1b[201~".as_bytes()
        );
        for bad in ["a\x1b[201~\rb", "\u{9b}201~", "\u{202e}cmd", "ok\0"] {
            assert!(packet(bad, true).is_err());
            assert!(packet(bad, false).is_err());
        }
        assert_eq!(
            packet(&"a".repeat(MAX_INPUT), true).unwrap().len(),
            MAX_INPUT + BEGIN.len() + END.len()
        );
        assert!(packet(&"a".repeat(MAX_INPUT + 1), true).is_err());
    }

    #[test]
    #[ignore = "requires a trusted interactive Bash via FORGETERM_TEST_BASH"]
    fn bash_does_not_execute_paste_until_enter() {
        use std::{
            env, fs,
            thread::sleep,
            time::{Duration, Instant},
        };
        let bash = env::var("FORGETERM_TEST_BASH").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        fs::write(
            path.join("init.bash"),
            "unset HISTFILE PROMPT_COMMAND\nbind 'set enable-bracketed-paste on'\nPS1='ready$ '\n",
        )
        .unwrap();
        let args = ["--noprofile", "--rcfile", "./init.bash", "-i"].map(String::from);
        let mut term = Terminal::spawn(&bash, &args, path, 115, 20).unwrap();
        let wait = |term: &Terminal, ready: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !ready() {
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "mode={} screen={:?}",
                    term.bracketed_paste(),
                    term.snapshot()
                        .lines
                        .iter()
                        .flatten()
                        .map(|r| r.text.trim())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                );
                sleep(Duration::from_millis(10));
            }
        };
        wait(&term, &|| {
            term.bracketed_paste()
                && term
                    .snapshot()
                    .lines
                    .iter()
                    .flatten()
                    .any(|r| r.text.contains("ready$"))
        });
        let file = path.join("result.txt");
        term.paste(
            "echo RK-one > result.txt\r\necho RK-two >> result.txt",
            true,
        )
        .unwrap();
        wait(&term, &|| {
            term.snapshot()
                .lines
                .iter()
                .flatten()
                .any(|r| r.text.contains("RK-two"))
        });
        sleep(Duration::from_millis(300));
        assert!(!file.exists(), "first line executed before Enter");
        assert!(term.send(b"\r"));
        wait(&term, &|| {
            fs::read_to_string(&file).is_ok_and(|s| s.lines().eq(["RK-one", "RK-two"]))
        });
        eprintln!("readline: mode=2004 before_enter=0 after_enter=2");
        assert!(term.send(b"exit\r"));
        wait(&term, &|| term.exited());
    }
}
