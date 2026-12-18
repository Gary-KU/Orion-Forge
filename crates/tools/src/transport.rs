//! Bounded, bidirectional Content-Length framing over an owned tool process.

use std::{
    io::{self, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::Duration,
};

pub const MAX_FRAME: usize = 4 * 1024 * 1024;
const HEADER_LIMIT: usize = 8192;
const QUEUE_DEPTH: usize = 8;

fn invalid(text: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

pub fn read_frame(reader: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut header = Vec::new();
    let mut byte = [0];
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() == HEADER_LIMIT {
            return Err(invalid("header exceeds 8 KiB"));
        }
        reader.read_exact(&mut byte)?;
        header.push(byte[0]);
    }
    let mut size = None;
    for line in std::str::from_utf8(&header[..header.len() - 4])
        .map_err(|_| invalid("invalid header encoding"))?
        .split("\r\n")
    {
        let (key, value) = line
            .split_once(':')
            .ok_or_else(|| invalid("invalid header"))?;
        if key.eq_ignore_ascii_case("Content-Length") {
            let value = value.trim();
            if size.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid("ambiguous Content-Length"));
            }
            size = Some(
                value
                    .parse::<usize>()
                    .map_err(|_| invalid("invalid Content-Length"))?,
            );
        }
    }
    let count = size.ok_or_else(|| invalid("missing Content-Length"))?;
    if !(1..=MAX_FRAME).contains(&count) {
        return Err(invalid("frame size out of range"));
    }
    let mut body = vec![0; count];
    reader.read_exact(&mut body)?;
    Ok(body)
}

pub fn write_frame(writer: &mut impl Write, body: &[u8]) -> io::Result<()> {
    if !(1..=MAX_FRAME).contains(&body.len()) {
        return Err(invalid("frame size out of range"));
    }
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(body)?;
    writer.flush()
}

pub struct ToolProcess {
    child: Child,
    tx: SyncSender<Vec<u8>>,
    rx: Receiver<io::Result<Vec<u8>>>,
}

impl ToolProcess {
    /// Spawn a trusted executable directly. The parent owns only its direct child.
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut input = child.stdin.take().expect("piped stdin");
        let mut output = BufReader::new(child.stdout.take().expect("piped stdout"));
        let (tx, outgoing) = mpsc::sync_channel::<Vec<u8>>(QUEUE_DEPTH);
        let (incoming, rx) = mpsc::sync_channel(QUEUE_DEPTH);
        let proc = Self { child, tx, rx };
        let failures = incoming.clone();
        thread::Builder::new()
            .name("tool-write".into())
            .spawn(move || {
                for payload in outgoing {
                    if let Err(error) = write_frame(&mut input, &payload) {
                        let _ = failures.send(Err(error));
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("tool-read".into())
            .spawn(move || {
                loop {
                    let frame = read_frame(&mut output);
                    let done = frame.is_err();
                    if incoming.send(frame).is_err() || done {
                        break;
                    }
                }
            })?;
        Ok(proc)
    }

    pub fn send(&self, payload: Vec<u8>) -> io::Result<()> {
        if !(1..=MAX_FRAME).contains(&payload.len()) {
            return Err(invalid("frame size out of range"));
        }
        self.tx.try_send(payload).map_err(|err| match err {
            mpsc::TrySendError::Full(_) => io::ErrorKind::WouldBlock.into(),
            mpsc::TrySendError::Disconnected(_) => io::ErrorKind::BrokenPipe.into(),
        })
    }

    pub fn recv(&self, timeout: Duration) -> io::Result<Vec<u8>> {
        self.rx.recv_timeout(timeout).map_err(|err| match err {
            mpsc::RecvTimeoutError::Timeout => io::Error::from(io::ErrorKind::TimedOut),
            mpsc::RecvTimeoutError::Disconnected => io::Error::from(io::ErrorKind::BrokenPipe),
        })?
    }

    /// Give an enqueued exit notification time to reach the child before reaping.
    pub fn wait_for_exit(&mut self, timeout: Duration) -> io::Result<std::process::ExitStatus> {
        let start = std::time::Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            let remaining = timeout
                .checked_sub(start.elapsed())
                .ok_or(io::ErrorKind::TimedOut)?;
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }

    pub fn close(&mut self) -> io::Result<()> {
        if self.child.try_wait()?.is_none() {
            self.child.kill()?;
            self.child.wait()?;
        }
        Ok(())
    }
}

impl Drop for ToolProcess {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concatenated_frames_count_bytes() {
        let mut frames = Vec::new();
        write_frame(&mut frames, "断点".as_bytes()).unwrap();
        write_frame(&mut frames, b"{}").unwrap();
        let mut reader = &frames[..];
        assert_eq!(read_frame(&mut reader).unwrap(), "断点".as_bytes());
        assert_eq!(read_frame(&mut reader).unwrap(), b"{}");
    }

    #[test]
    fn rejects_ambiguous_or_excessive_frames() {
        for header in [
            "Content-Length: 1\r\ncontent-length: 1",
            "Content-Length: +1",
            "Content-Length: 4194305",
            "Some-Header: true",
            "Content-Length: 0",
        ] {
            let frame = format!("{header}\r\n\r\nx");
            assert_eq!(
                read_frame(&mut frame.as_bytes()).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        assert!(read_frame(&mut vec![0; HEADER_LIMIT + 1].as_slice()).is_err());
        assert!(read_frame(&mut &b"Content-Length: 2\r\n\r\nx"[..]).is_err());
        assert!(write_frame(&mut Vec::new(), &vec![0; MAX_FRAME + 1]).is_err());
    }
}
