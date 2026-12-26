//! Drain bounded stdout and then reap, sharing the caller's cancellation
//! budget across both phases. Early return drops the process guard.
use forge_tools::process::ChildGuard;
use std::{
    process::{Child, ChildStdout, ExitStatus},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

// Cancellation is provided by a borrowed callback, not a waitable handle.
// Both waits wake immediately on completion, even for very short commands.
const CHECK_INTERVAL: Duration = Duration::from_millis(20);

pub(crate) fn run<T: Send + 'static>(
    child: Child,
    failed: &'static str,
    deadline: Instant,
    check: impl Fn() -> Result<(), String>,
    read: impl FnOnce(ChildStdout) -> Result<T, String> + Send + 'static,
) -> Result<(T, ExitStatus), String> {
    let mut child = ChildGuard::new(child);
    let pipe = child.take_stdout().ok_or(failed)?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("agent-stdout".into())
        .spawn(move || {
            let _ = tx.send(read(pipe));
        })
        .map_err(|_| failed)?;
    let budget = || {
        check()?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(failed.to_owned());
        }
        Ok(left.min(CHECK_INTERVAL))
    };
    let data = loop {
        match rx.recv_timeout(budget()?) {
            Ok(result) => break result?,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(failed.into()),
        }
    };
    loop {
        if let Some(status) = child.wait_timeout(budget()?).map_err(|_| failed)? {
            return Ok((data, status));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        io,
        process::{Command, Stdio},
    };

    #[test]
    fn blocked_fixture() {
        if std::env::var_os("FORGE_TEST_BLOCKED_OUTPUT").is_some() {
            io::copy(&mut io::stdin(), &mut io::sink()).unwrap();
        }
    }

    #[test]
    fn cancellation_and_deadline_interrupt_both_phases() {
        for (wait_for_output, expired) in [(true, false), (false, false), (true, true)] {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let mut child = cmd
                .args(["--exact", "capture::tests::blocked_fixture"])
                .env("FORGE_TEST_BLOCKED_OUTPUT", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            // Hold the writer outside the guard so only cancellation can end
            // the process, even if the reader returns before stdout EOF.
            let _writer = child.stdin.take().unwrap();
            let (tx, rx) = mpsc::sync_channel(1);
            let checks = Cell::new(0);
            let result = run(
                child,
                "unexpected failure",
                Instant::now()
                    + if expired {
                        Duration::ZERO
                    } else {
                        Duration::from_secs(5)
                    },
                || {
                    checks.set(checks.get() + 1);
                    if checks.get() > 2 {
                        Err("cancelled".to_owned())
                    } else {
                        Ok(())
                    }
                },
                move |mut pipe| {
                    if wait_for_output {
                        let _ = io::copy(&mut pipe, &mut io::sink());
                    }
                    let _ = tx.send(());
                    // Keep stdout open until the process exits, otherwise
                    // the libtest fixture may exit early on a broken pipe.
                    Ok(pipe)
                },
            );
            assert_eq!(
                result.unwrap_err(),
                if expired {
                    "unexpected failure"
                } else {
                    "cancelled"
                }
            );
            assert_eq!(checks.get(), if expired { 1 } else { 3 });
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }
}
