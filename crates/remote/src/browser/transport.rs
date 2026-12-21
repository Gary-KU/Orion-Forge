//! Each process executes one batch exactly once. Retry is opt-in at the
//! read-only call sites. Never infer idempotence from arbitrary command text.
use super::{FAILED, MAX_OUTPUT};
use std::{
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub(super) const DIAGNOSTIC_LIMIT: u64 = 16 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Deadline,
    HandshakeTimeout,
    KeepaliveTimeout,
    Disconnected,
    HostKey,
    Authentication,
    NotFound,
    Other(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}
impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self::Other(message.into())
    }
}

impl Failure {
    pub(super) fn message(self) -> String {
        match self {
            Self::Deadline => "SFTP 操作超过时限，已停止本次命令",
            Self::HandshakeTimeout => "SSH 连接或握手超时",
            Self::KeepaliveTimeout => "SSH 保活超时，服务器未响应",
            Self::Disconnected => "SSH 连接中断",
            Self::HostKey => "SSH 主机指纹未通过校验，请核实服务器身份",
            Self::Authentication => "SFTP 认证或访问被拒绝，请检查密钥和文件权限",
            Self::NotFound => "远端文件或目录不存在",
            Self::Other(text) => return text,
        }
        .into()
    }

    // Diagnostics are untrusted and can include filenames, hostnames or
    // server-provided banners. Return only fixed categories. Unknown errors,
    // authentication and host key failures never trigger an automatic retry.
    pub(super) fn classify(bytes: &[u8]) -> Self {
        if bytes.len() as u64 > DIAGNOSTIC_LIMIT {
            return Self::from(FAILED);
        }
        let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
        if text.contains("host key verification failed")
            || text.contains("remote host identification has changed")
            || text.contains("host key is known")
            || text.contains("no matching host key")
        {
            Self::HostKey
        } else if text.contains("permission denied")
            || text.contains("authentication failed")
            || text.contains("too many authentication failures")
        {
            Self::Authentication
        } else if text.contains("no such file") || text.contains("not a directory") {
            Self::from(FAILED)
        } else if text.contains("timeout, server ") && text.contains(" not responding") {
            Self::KeepaliveTimeout
        } else if text.contains("connection timed out")
            || text.contains("operation timed out")
            || text.contains("connection timeout")
            || text.contains("timed out during banner exchange")
        {
            Self::HandshakeTimeout
        } else if text.contains("connection reset by ")
            || text.contains("broken pipe")
            || text.contains("connection to ") && text.contains(" lost")
        {
            Self::Disconnected
        } else {
            Self::from(FAILED)
        }
    }
}

pub(super) fn read_retry<T>(mut read: impl FnMut() -> Result<T, Failure>) -> Result<T, String> {
    match read() {
        Err(
            Failure::Deadline
            | Failure::HandshakeTimeout
            | Failure::KeepaliveTimeout
            | Failure::Disconnected,
        ) => {
            thread::sleep(Duration::from_millis(250));
            read().map_err(|e| format!("{}（只读请求已重试一次）", e.message()))
        }
        other => other.map_err(Failure::message),
    }
}

pub(super) fn run(cmd: Command, batch: String, timeout: Duration) -> Result<Vec<u8>, String> {
    execute(cmd, &batch, timeout, None).map_err(Failure::message)
}

pub(super) fn collect(
    mut stream: impl Read + Send + 'static,
    cap: u64,
) -> Result<mpsc::Receiver<io::Result<Vec<u8>>>, Failure> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("sftp-output".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let read = stream.by_ref().take(cap + 1).read_to_end(&mut bytes);
            if cap == DIAGNOSTIC_LIMIT && bytes.len() as u64 > cap {
                // A verbose server must not break a running upload by filling
                // the stderr pipe. Discard excess bytes without retaining them.
                let _ = io::copy(&mut stream, &mut io::sink());
            }
            let _ = tx.send(read.map(|_| bytes));
        })
        .map_err(|_| FAILED)?;
    Ok(rx)
}

pub(super) fn execute(
    mut cmd: Command,
    batch: &str,
    timeout: Duration,
    max_payload: Option<(&Path, u64)>,
) -> Result<Vec<u8>, Failure> {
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
        .map_err(|_| "无法启动 OpenSSH sftp")?;
    let result = (|| {
        let deadline = Instant::now() + timeout;
        let output = collect(child.stdout.take().unwrap(), MAX_OUTPUT)?;
        let diagnostics = collect(child.stderr.take().unwrap(), DIAGNOSTIC_LIMIT)?;
        // Bound command sizes in remote_path. Even the longest generated
        // batch is below the default pipe capacity.
        let sent = child.stdin.take().unwrap().write_all(batch.as_bytes());
        let bytes = loop {
            let mut remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Failure::Deadline);
            }
            if let Some((file, limit)) = max_payload {
                if file.symlink_metadata().is_ok_and(|m| m.len() > limit) {
                    return Err("SFTP 文件在传输中超出大小限制".into());
                }
                remaining = remaining.min(Duration::from_millis(20));
            }
            match output.recv_timeout(remaining) {
                Ok(out) => break out.map_err(|_| FAILED)?,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(FAILED.into()),
            }
        };
        if bytes.len() > MAX_OUTPUT as usize {
            return Err("SFTP 列表超出 2 MiB 限制".into());
        }
        let errors = diagnostics
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => Failure::Deadline,
                _ => FAILED.into(),
            })?
            .map_err(|_| FAILED)?;
        loop {
            if let Some(status) = child.try_wait().map_err(|_| FAILED)? {
                return if status.success() && sent.is_ok() {
                    Ok(bytes)
                } else {
                    Err(Failure::classify(&errors))
                };
            }
            if Instant::now() >= deadline {
                return Err(Failure::Deadline);
            }
            thread::sleep(Duration::from_millis(10));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_errors_only_retry_once() {
        let mut calls = 0;
        let error = read_retry::<()>(|| {
            calls += 1;
            Err(Failure::Deadline)
        })
        .unwrap_err();
        assert_eq!(calls, 2);
        assert!(error.contains("重试一次"));
        for text in [
            "Permission denied (publickey)",
            "Host key verification failed.",
            "unknown",
            "No such file",
        ] {
            let mut calls = 0;
            let result = read_retry::<()>(|| {
                calls += 1;
                Err(Failure::classify(text.as_bytes()))
            });
            assert!(result.is_err());
            assert_eq!(calls, 1);
        }
        let mut calls = 0;
        assert_eq!(
            read_retry(|| {
                calls += 1;
                if calls == 1 {
                    Err(Failure::Disconnected)
                } else {
                    Ok(12)
                }
            }),
            Ok(12)
        );
        assert_eq!(calls, 2);
    }

    #[test]
    fn sanitize_diagnostics_and_prioritize_fingerprint() {
        assert_eq!(
            Failure::classify(b"Timeout, server host not responding."),
            Failure::KeepaliveTimeout
        );
        assert_eq!(
            Failure::classify(b"Connection timed out during banner exchange"),
            Failure::HandshakeTimeout
        );
        assert_eq!(
            Failure::classify(b"Connection reset by peer"),
            Failure::Disconnected
        );
        assert_eq!(
            Failure::classify(b"broken pipe\nHost key verification failed."),
            Failure::HostKey
        );
        assert!(
            !Failure::classify(b"private-host: Permission denied (publickey).")
                .message()
                .contains("private-host")
        );
        assert_ne!(
            Failure::Deadline.message(),
            Failure::HandshakeTimeout.message()
        );
    }
}
