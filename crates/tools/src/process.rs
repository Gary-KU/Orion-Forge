//! Single owner for a direct child. Pipe readers run separately so an
//! inherited stdout cannot make the caller's deadline unbounded.
use std::{
    io,
    process::{Child, ChildStderr, ChildStdin, ChildStdout, ExitStatus},
    time::{Duration, Instant},
};

pub struct ChildGuard {
    child: Child,
    status: Option<ExitStatus>,
    #[cfg(unix)]
    event: Option<unix::ExitEvent>,
}

impl ChildGuard {
    pub fn new(child: Child) -> Self {
        Self {
            child,
            status: None,
            #[cfg(unix)]
            event: None,
        }
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(crate) fn child(&self) -> &Child {
        &self.child
    }

    /// Wait only for the remaining budget after pipe I/O. A timeout leaves the
    /// child owned so the caller can retry or tear down a private process group.
    pub fn wait_until(&mut self, deadline: Instant) -> io::Result<ExitStatus> {
        self.wait_timeout(deadline.saturating_duration_since(Instant::now()))?
            .ok_or_else(|| io::ErrorKind::TimedOut.into())
    }

    pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.status {
            return Ok(Some(status));
        }
        // Match Child::wait: close any stdin still owned by this guard.
        drop(self.take_stdin());
        let start = Instant::now();
        #[cfg(windows)]
        let ready = {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::{
                Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
                System::Threading::{INFINITE, WaitForSingleObject},
            };
            loop {
                let left = timeout.saturating_sub(start.elapsed());
                let millis = left
                    .as_nanos()
                    .div_ceil(1_000_000)
                    .min((INFINITE - 1) as u128);
                // SAFETY: self exclusively owns the process handle throughout the wait.
                match unsafe { WaitForSingleObject(self.child.as_raw_handle(), millis as u32) } {
                    WAIT_OBJECT_0 => break true,
                    WAIT_TIMEOUT if start.elapsed() >= timeout => break false,
                    WAIT_TIMEOUT => continue,
                    _ => return Err(io::Error::last_os_error()),
                }
            }
        };
        #[cfg(unix)]
        let ready = {
            if self.event.is_none() {
                if let Some(status) = self.child.try_wait()? {
                    self.status = Some(status);
                    return Ok(self.status);
                }
                self.event = Some(unix::ExitEvent::new(self.child.id())?);
            }
            match self
                .event
                .as_ref()
                .expect("event initialized")
                .ready(start, timeout)
            {
                Ok(ready) => ready,
                Err(e) => {
                    self.event = None;
                    return Err(e);
                }
            }
        };
        if ready {
            #[cfg(unix)]
            {
                self.event = None;
            }
            self.status = Some(self.child.wait()?);
        }
        Ok(self.status)
    }

    pub fn terminate(&mut self) -> io::Result<()> {
        if self.status.is_none() {
            // Kill first: until wait() reaps the child its PID cannot be reused.
            // std::process::Child::kill also succeeds for an already exited child.
            if let Err(e) = self.child.kill() {
                self.status = self.child.try_wait()?;
                if self.status.is_none() {
                    return Err(e);
                }
                return Ok(());
            }
            #[cfg(unix)]
            if let Some(unix::ExitEvent::Waiter(receiver)) = self.event.take() {
                // Finish observing the same PID before releasing it to the OS.
                let _ = receiver.recv();
            }
            self.status = Some(self.child.wait()?);
        }
        Ok(())
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};

    pub(super) enum ExitEvent {
        #[cfg(target_os = "linux")]
        PidFd(std::os::fd::OwnedFd),
        Waiter(Receiver<io::Result<()>>),
    }

    impl ExitEvent {
        pub(super) fn new(pid: u32) -> io::Result<Self> {
            #[cfg(target_os = "linux")]
            {
                use rustix::process::{Pid, PidfdFlags, pidfd_open};
                if let Some(pid) = Pid::from_raw(pid as i32)
                    && let Ok(fd) = pidfd_open(pid, PidfdFlags::empty())
                {
                    return Ok(Self::PidFd(fd));
                }
            }
            Self::waiter(pid)
        }

        // macOS and older or restricted Linux kernels. No process-wide
        // SIGCHLD handler and no racing waitpid(-1) on unrelated children.
        pub(super) fn waiter(pid: u32) -> io::Result<Self> {
            let (tx, rx) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("child-exit".into())
                .spawn(move || {
                    let result = loop {
                        let mut info = std::mem::MaybeUninit::uninit();
                        // SAFETY: valid output buffer. WNOWAIT leaves the zombie
                        // owned by ChildGuard until it calls Child::wait.
                        let rc = unsafe {
                            libc::waitid(
                                libc::P_PID,
                                pid as libc::id_t,
                                info.as_mut_ptr(),
                                libc::WEXITED | libc::WNOWAIT,
                            )
                        };
                        if rc == 0 {
                            break Ok(());
                        }
                        let e = io::Error::last_os_error();
                        if e.kind() != io::ErrorKind::Interrupted {
                            break Err(e);
                        }
                    };
                    let _ = tx.send(result);
                })?;
            Ok(Self::Waiter(rx))
        }

        pub(super) fn ready(&self, start: Instant, timeout: Duration) -> io::Result<bool> {
            match self {
                #[cfg(target_os = "linux")]
                Self::PidFd(fd) => {
                    use rustix::event::{PollFd, PollFlags, Timespec, poll};
                    let mut fds = [PollFd::new(fd, PollFlags::IN)];
                    loop {
                        let left = timeout.saturating_sub(start.elapsed());
                        let ts =
                            Timespec::try_from(left).map_err(|_| io::ErrorKind::InvalidInput)?;
                        match poll(&mut fds, Some(&ts)) {
                            Ok(0) => return Ok(false),
                            Ok(_)
                                if fds[0].revents().intersects(PollFlags::IN | PollFlags::HUP) =>
                            {
                                return Ok(true);
                            }
                            Ok(_) => return Err(io::Error::other("unexpected pidfd event")),
                            Err(rustix::io::Errno::INTR) if !left.is_zero() => continue,
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
                Self::Waiter(rx) => {
                    match rx.recv_timeout(timeout.saturating_sub(start.elapsed())) {
                        Ok(result) => result.map(|()| true),
                        Err(RecvTimeoutError::Timeout) => Ok(false),
                        Err(RecvTimeoutError::Disconnected) => {
                            Err(io::ErrorKind::BrokenPipe.into())
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        process::{Command, Stdio},
    };

    #[test]
    fn fixture() {
        if std::env::var_os("FORGE_TEST_CHILD_GUARD").is_some() {
            // Parent owns the input writer. EOF ends the test process.
            let mut data = Vec::new();
            io::stdin().read_to_end(&mut data).unwrap();
            std::process::exit(23);
        }
    }

    fn blocked() -> (ChildGuard, ChildStdin) {
        let mut command = Command::new(std::env::current_exe().unwrap());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut guard = ChildGuard::new(
            command
                .args(["--exact", "process::tests::fixture"])
                .env("FORGE_TEST_CHILD_GUARD", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let writer = guard.take_stdin().unwrap();
        (guard, writer)
    }

    #[test]
    fn timeout_preserves_ownership_and_exit_code() {
        let (mut guard, writer) = blocked();
        assert!(
            guard
                .wait_timeout(Duration::from_millis(5))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            guard.wait_until(Instant::now()).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        drop(writer);
        let status = guard
            .wait_until(Instant::now() + Duration::from_secs(5))
            .unwrap();
        assert_eq!(status.code(), Some(23));
        assert_eq!(guard.wait_timeout(Duration::ZERO).unwrap(), Some(status));
        guard.terminate().unwrap();
    }

    #[test]
    fn early_drop_reaps_even_with_stdin_held() {
        let (mut guard, _writer) = blocked();
        let output = guard.take_stdout().unwrap();
        assert!(
            guard
                .wait_timeout(Duration::from_millis(5))
                .unwrap()
                .is_none()
        );
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(io::copy(
                &mut std::io::BufReader::new(output),
                &mut io::sink(),
            ));
        });
        drop(guard);
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    }

    #[test]
    fn explicit_termination_is_idempotent() {
        let (mut guard, _writer) = blocked();
        guard.terminate().unwrap();
        guard.terminate().unwrap();
        assert!(
            !guard
                .wait_timeout(Duration::ZERO)
                .unwrap()
                .unwrap()
                .success()
        );
    }

    #[cfg(unix)]
    #[test]
    fn waitid_fallback_does_not_steal_exit_status() {
        let (mut guard, writer) = blocked();
        guard.event = Some(unix::ExitEvent::waiter(guard.child.id()).unwrap());
        assert!(
            guard
                .wait_timeout(Duration::from_millis(5))
                .unwrap()
                .is_none()
        );
        drop(writer);
        assert_eq!(
            guard
                .wait_until(Instant::now() + Duration::from_secs(5))
                .unwrap()
                .code(),
            Some(23)
        );
    }
}
