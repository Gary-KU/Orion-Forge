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

enum Backend {
    Child(Child),
    Mux(Option<Box<dyn FnOnce() + Send>>),
}

pub(super) struct Channel {
    backend: Backend,
    tx: SyncSender<(Vec<u8>, usize)>,
    rx: Receiver<io::Result<Vec<u8>>>,
    errors: Receiver<io::Result<Vec<u8>>>,
    serial: u32,
    packet: Vec<u8>,
    pub deadline: Instant,
    pub hardlink: bool,
}

impl Drop for Channel {
    fn drop(&mut self) {
        match &mut self.backend {
            Backend::Child(child) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Backend::Mux(closer) => {
                if let Some(close) = closer.take() {
                    close();
                }
            }
        }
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
        match &mut self.backend {
            Backend::Child(child) => {
                child.kill().unwrap();
                child.wait().unwrap();
            }
            Backend::Mux(closer) => {
                if let Some(close) = closer.take() {
                    close();
                }
            }
        }
    }

    pub fn connect_destination(
        destination: &str,
        fallback: impl FnOnce() -> Result<Command>,
        deadline: Instant,
    ) -> Result<Self> {
        let mux_budget = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(8));
        if !mux_budget.is_zero()
            && let Some(Ok(streams)) = crate::native_ssh::open_sftp_streams(destination, mux_budget)
            && let Ok(ch) = Self::connect_streams(streams, deadline)
        {
            return Ok(ch);
        }
        Self::connect(fallback()?, deadline)
    }

    pub fn connect_streams(
        streams: crate::native_ssh::MuxStreams,
        deadline: Instant,
    ) -> Result<Self> {
        Self::start_worker(
            Backend::Mux(Some(streams.closer)),
            streams.input,
            streams.output,
            streams.errors,
            deadline,
        )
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
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let errors = match collect(child.stderr.take().unwrap(), DIAGNOSTIC_LIMIT) {
            Ok(rx) => rx,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        Self::start_worker(Backend::Child(child), input, output, errors, deadline)
    }

    fn start_worker<W: Write + Send + 'static, R: Read + Send + 'static>(
        backend: Backend,
        mut input: W,
        mut output: R,
        errors: Receiver<io::Result<Vec<u8>>>,
        deadline: Instant,
    ) -> Result<Self> {
        let (tx, commands) = mpsc::sync_channel::<(Vec<u8>, usize)>(1);
        let (replies, rx) = mpsc::sync_channel(1);
        let mut this = Self {
            backend,
            tx,
            rx,
            errors,
            serial: 0,
            packet: Vec::new(),
            deadline,
            hardlink: false,
        };
        thread::Builder::new()
            .name("sftp-subsystem".into())
            .spawn(move || {
                for (mut request, count) in commands {
                    if let Err(e) = input.write_all(&request).and_then(|_| input.flush()) {
                        let _ = replies.send(Err(e));
                        return;
                    }
                    for _ in 0..count {
                        let result = response(&mut output, std::mem::take(&mut request));
                        let failed = result.is_err();
                        if replies.send(result).is_err() || failed {
                            return;
                        }
                    }
                }
            })
            .map_err(|_| "无法启动 SFTP 通信线程")?;
        this.exchange(packet::INIT, 3, &[])?;
        this.hardlink = packet::negotiate(&this.packet)?;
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
        self.tx.try_send((request, 1)).map_err(|_| self.failure())?;
        self.receive()
    }

    fn receive(&mut self) -> Result<()> {
        if Instant::now() >= self.deadline {
            return Err(Failure::Deadline);
        }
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

    /// All requests together fit a small stdin pipe even for 256-byte handles.
    /// Match by request ID: a server can legally send replies out of order.
    pub fn read_window(&mut self, handle: &[u8], start: u64, out: &mut [u8]) -> Result<()> {
        let n = out.len().div_ceil(BLOCK);
        if !(1..=WINDOW).contains(&n) || handle.len() > 260 {
            return Err(BAD.into());
        }
        let mut request = std::mem::take(&mut self.packet);
        request.clear();
        let first = self.serial.wrapping_add(1);
        for (i, block) in out.chunks(BLOCK).enumerate() {
            self.serial = self.serial.wrapping_add(1);
            request.extend_from_slice(&((17 + handle.len()) as u32).to_be_bytes());
            request.push(packet::READ);
            request.extend_from_slice(&self.serial.to_be_bytes());
            request.extend_from_slice(handle);
            request.extend_from_slice(&(start + (i * BLOCK) as u64).to_be_bytes());
            request.extend_from_slice(&(block.len() as u32).to_be_bytes());
        }
        if Instant::now() >= self.deadline {
            return Err(Failure::Deadline);
        }
        self.tx.try_send((request, n)).map_err(|_| self.failure())?;
        let mut lengths = [0; WINDOW];
        for _ in 0..n {
            self.receive()?;
            accept_reply(&self.packet, first, &mut lengths[..n], out)?;
        }
        // Short DATA replies are legal. Fill gaps only after draining the window.
        for (i, block) in out.chunks_mut(BLOCK).enumerate() {
            let mut used = lengths[i];
            while used < block.len() {
                let mut data = handle.to_vec();
                data.extend_from_slice(&(start + (i * BLOCK + used) as u64).to_be_bytes());
                data.extend_from_slice(&((block.len() - used) as u32).to_be_bytes());
                let body = self.request(packet::READ, data, packet::DATA)?;
                used += copy_block(body, &mut block[used..])?;
            }
        }
        Ok(())
    }
}

const WINDOW: usize = 12;
const BLOCK: usize = 32 * 1024;
pub(super) const WINDOW_BYTES: usize = WINDOW * BLOCK;

fn accept_reply(packet: &[u8], first: u32, lengths: &mut [usize], out: &mut [u8]) -> Result<()> {
    let id = u32::from_be_bytes(packet.get(1..5).ok_or(BAD)?.try_into().unwrap());
    let i = id.wrapping_sub(first) as usize;
    if i >= lengths.len() || lengths[i] != 0 {
        return Err(BAD.into());
    }
    let body = packet::decode(packet, id, packet::DATA)?;
    let slot = out.get_mut(i * BLOCK..).ok_or(BAD)?;
    let len = slot.len().min(BLOCK);
    lengths[i] = copy_block(body, &mut slot[..len])?;
    Ok(())
}

fn copy_block(body: Option<Reader<'_>>, out: &mut [u8]) -> Result<usize> {
    let mut body = body.ok_or("远端文件提前结束")?;
    let data = body.string()?;
    body.end()?;
    if data.is_empty() || data.len() > out.len() {
        return Err(BAD.into());
    }
    out[..data.len()].copy_from_slice(data);
    Ok(data.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_accepts_reordering_but_rejects_duplicates_and_overruns() {
        let mut bytes = vec![0; BLOCK + 1];
        let mut used = [0; 2];
        let mut reply = |id: u32, payload: &[u8]| {
            let mut data = vec![packet::DATA];
            data.extend_from_slice(&id.to_be_bytes());
            packet::put(&mut data, payload);
            accept_reply(&data, u32::MAX, &mut used, &mut bytes)
        };
        assert!(reply(1, b"x").is_err());
        assert!(reply(0, b"xx").is_err());
        assert!(reply(0, b"").is_err());
        reply(0, b"b").unwrap();
        assert!(reply(0, b"z").is_err());
        reply(u32::MAX, b"abc").unwrap();
        assert_eq!(used, [3, 1]);
        assert_eq!(&bytes[..3], b"abc");
        assert_eq!(bytes[BLOCK], b'b');
    }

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
