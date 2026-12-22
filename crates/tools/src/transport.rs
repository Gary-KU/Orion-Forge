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

enum Backend {
    Child(Child),
    Streams {
        closer: Option<Box<dyn FnOnce() + Send>>,
    },
}

pub struct ToolProcess {
    backend: Backend,
    #[cfg(target_os = "linux")]
    private_group: bool,
    tx: Option<SyncSender<Vec<u8>>>,
    rx: Receiver<io::Result<Vec<u8>>>,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl ToolProcess {
    /// Spawn a trusted executable directly. The parent owns only its direct child.
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        Self::spawn_inner(command, false)
    }

    // A remote launcher may start a JVM or other children that inherit the
    // pipes. Own that tree before the first protocol message is sent.
    pub(crate) fn spawn_isolated(command: &mut Command) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            Self::spawn_inner(command, true)
        }
        #[cfg(not(target_os = "linux"))]
        Self::spawn_project(command)
    }

    fn spawn_inner(command: &mut Command, private_group: bool) -> io::Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if private_group {
                Stdio::null()
            } else {
                Stdio::inherit()
            })
            .spawn()?;
        let input = child.stdin.take().expect("piped stdin");
        let output = child.stdout.take().expect("piped stdout");
        Self::start_workers(Backend::Child(child), private_group, input, output)
    }

    /// Attach Content-Length framing directly to an in-process stream pair
    /// (such as a multiplexed SSH2 exec channel) without spawning a child process.
    pub fn from_streams(
        input: Box<dyn Write + Send>,
        output: Box<dyn Read + Send>,
        closer: Box<dyn FnOnce() + Send>,
    ) -> io::Result<Self> {
        Self::start_workers(
            Backend::Streams {
                closer: Some(closer),
            },
            false,
            input,
            output,
        )
    }

    fn start_workers<W: Write + Send + 'static, R: Read + Send + 'static>(
        backend: Backend,
        private_group: bool,
        mut input: W,
        output: R,
    ) -> io::Result<Self> {
        #[cfg(not(target_os = "linux"))]
        let _ = private_group;
        let mut output = BufReader::new(output);
        let (tx, outgoing) = mpsc::sync_channel::<Vec<u8>>(QUEUE_DEPTH);
        let (incoming, rx) = mpsc::sync_channel(QUEUE_DEPTH);
        let proc = Self {
            backend,
            #[cfg(target_os = "linux")]
            private_group,
            tx: Some(tx),
            rx,
            #[cfg(windows)]
            job: None,
        };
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

    /// Attach project language and debug adapters before sending their first
    /// initialize request. Their later child processes inherit the private job.
    /// An assignment error drops and reaps the direct child without sending any data.
    pub(crate) fn spawn_project(command: &mut Command) -> io::Result<Self> {
        let process = Self::spawn(command)?;
        #[cfg(windows)]
        {
            let mut process = process;
            if let Backend::Child(ref child) = process.backend {
                process.job = Some(project_job(child).map_err(|e| {
                    io::Error::other(format!("Windows Job Object 进程绑定失败 ({e})"))
                })?);
            }
            Ok(process)
        }
        #[cfg(not(windows))]
        Ok(process)
    }

    pub fn send(&self, payload: Vec<u8>) -> io::Result<()> {
        if !(1..=MAX_FRAME).contains(&payload.len()) {
            return Err(invalid("frame size out of range"));
        }
        let Some(tx) = &self.tx else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        tx.try_send(payload).map_err(|err| match err {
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
        let Backend::Child(ref mut child) = self.backend else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "stream transport has no OS child exit status",
            ));
        };
        let start = std::time::Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                #[cfg(target_os = "linux")]
                {
                    self.private_group = false;
                }
                return Ok(status);
            }
            let remaining = timeout
                .checked_sub(start.elapsed())
                .ok_or(io::ErrorKind::TimedOut)?;
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.tx.take();
        match &mut self.backend {
            Backend::Child(child) => {
                // Reap only after signalling. While the direct child is still owned
                // (including a zombie), its PID cannot be reused as another PGID.
                #[cfg(target_os = "linux")]
                if std::mem::take(&mut self.private_group)
                    && child.id() > 1
                    && let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32)
                {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                if child.try_wait()?.is_none() {
                    child.kill()?;
                    child.wait()?;
                }
            }
            Backend::Streams { closer } => {
                if let Some(close) = closer.take() {
                    close();
                }
            }
        }
        Ok(())
    }
}

impl Drop for ToolProcess {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(windows)]
fn project_job(child: &Child) -> io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    // SAFETY: null arguments request default security and an unnamed, non-inherited job.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateJobObjectW transferred this unique, non-null handle to us.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: both owners stay live; the pointer and length match the specified layout.
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        ) != 0
            && AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
    };
    if !ok {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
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
