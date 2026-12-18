//! One bounded exchange at a time. Blocking pipe I/O runs away from the
//! owner so both writes and reads share an absolute operation deadline.
use super::super::transport::{DIAGNOSTIC_LIMIT, collect};
use super::{BAD, Failure, Reader, Result, packet};
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const MAX_PACKET: usize = 256 * 1024;

pub(super) struct Channel {
    child: Child,
    tx: SyncSender<Vec<u8>>,
    rx: Receiver<io::Result<Vec<u8>>>,
    errors: Receiver<io::Result<Vec<u8>>>,
    serial: u32,
    packet: Vec<u8>,
    pub deadline: Instant,
}

impl Drop for Channel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn response(input: &mut impl Read, mut data: Vec<u8>) -> io::Result<Vec<u8>> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let n = u32::from_be_bytes(size) as usize;
    if !(5..=MAX_PACKET).contains(&n) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    data.resize(n, 0);
    input.read_exact(&mut data)?;
    Ok(data)
}

impl Channel {
    #[cfg(test)]
    pub(super) fn interrupt_fixture(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    pub fn connect(mut cmd: Command, deadline: Instant) -> Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "无法启动 SSH 文件子系统")?;
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let errors = match collect(child.stderr.take().unwrap(), DIAGNOSTIC_LIMIT) {
            Ok(rx) => rx,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let (tx, commands) = mpsc::sync_channel::<Vec<u8>>(1);
        let (replies, rx) = mpsc::sync_channel(1);
        let mut this = Self {
            child,
            tx,
            rx,
            errors,
            serial: 0,
            packet: Vec::new(),
            deadline,
        };
        thread::Builder::new()
            .name("sftp-subsystem".into())
            .spawn(move || {
                for request in commands {
                    let result = input
                        .write_all(&request)
                        .and_then(|_| response(&mut output, request));
                    let failed = result.is_err();
                    if replies.send(result).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(|_| "无法启动 SFTP 通信线程")?;
        this.exchange(packet::INIT, 3, &[])?;
        packet::negotiate(&this.packet)?;
        Ok(this)
    }

    fn failure(&self) -> Failure {
        let wait = self
            .deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(500));
        if let Ok(Ok(bytes)) = self.errors.recv_timeout(wait) {
            let cause = Failure::classify(&bytes);
            if self.serial == 0 || !matches!(cause, Failure::Other(_)) {
                return cause;
            }
        }
        // A failed initial authentication must never be retried on an
        // ambiguous EOF. A broken established transport is safe to reopen.
        if self.serial == 0 {
            super::super::FAILED.into()
        } else {
            Failure::Disconnected
        }
    }

    fn exchange(&mut self, kind: u8, id: u32, body: &[u8]) -> Result<()> {
        if Instant::now() >= self.deadline {
            return Err(Failure::Deadline);
        }
        // Exactly one request is outstanding. Reuse the same bounded buffer
        // for its reply and for the next request, including large READs.
        let mut request = std::mem::take(&mut self.packet);
        request.clear();
        request.extend_from_slice(&((body.len() + 5) as u32).to_be_bytes());
        request.push(kind);
        request.extend_from_slice(&id.to_be_bytes());
        request.extend_from_slice(body);
        self.tx.try_send(request).map_err(|_| self.failure())?;
        let timeout = self.deadline.saturating_duration_since(Instant::now());
        self.packet = match self.rx.recv_timeout(timeout) {
            Ok(Ok(data)) => data,
            Ok(Err(e)) if e.kind() == io::ErrorKind::InvalidData => return Err(BAD.into()),
            Err(mpsc::RecvTimeoutError::Timeout) => return Err(Failure::Deadline),
            _ => return Err(self.failure()),
        };
        Ok(())
    }

    pub fn request(&mut self, kind: u8, body: Vec<u8>, expect: u8) -> Result<Option<Reader<'_>>> {
        self.serial = self.serial.wrapping_add(1);
        self.exchange(kind, self.serial, &body)?;
        packet::decode(&self.packet, self.serial, expect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_short_and_oversized_frames_before_allocating() {
        for len in [0u32, 4, MAX_PACKET as u32 + 1, u32::MAX] {
            assert_eq!(
                response(&mut &len.to_be_bytes()[..], Vec::new())
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        }
        assert_eq!(
            response(&mut &[0, 0, 0, 6, 1, 2][..], Vec::new())
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
