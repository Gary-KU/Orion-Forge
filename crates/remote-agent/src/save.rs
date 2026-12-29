//! A distinct SSH exec mode for a single explicitly confirmed replacement.
//! No path, file content or executable name is interpolated into a command.
//! The agent greets the client with FTS1 followed by its exact UTF-8 cwd in
//! one frame. No edit is sent until this matches the confirmed physical cwd.
//! External projects also require a separate login verification before FTS1.
//! The request is one Content-Length frame: version, nonce, path length (BE16),
//! base length (BE32), path, base, new text. Raw UTF-8 avoids JSON expansion
//! beyond the transport limit for two 1 MiB documents full of control bytes.
use forge_tools::transport::ToolProcess;
use serde::{Deserialize, Serialize};
use std::{
    hash::{BuildHasher, RandomState},
    io,
    process::Command,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
mod linux;
mod project;
pub use project::{eligible_project, project_command, save_project};

const HELLO: &[u8; 4] = b"FTS1";
const PING: &[u8; 5] = b"FTS2?";
const PONG: &[u8; 5] = b"FTS2!";
const SAVE_IDLE: Duration = Duration::from_secs(600);
const MAX_SAVE_LINKS: usize = 4;
const LIMIT: usize = 1024 * 1024;
const HEADER: usize = 4 + 16 + 2 + 4;
const CONNECTION: &str =
    "未连接到 Linux 保存代理，请核对主机密钥、公钥及代理版本。可改用发布新修订";
const ROOT_ERROR: &str = "SSH 保存代理与 SFTP 登录目录不一致或无效，未发送文件内容";
const INVALID: &str = "仅可保存非隐藏项目子目录中的普通 UTF-8 文件，最多 1 MiB，不支持敏感文件";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
enum Failure {
    Invalid,
    Restricted,
    Busy,
    Changed,
    Unavailable,
    Uncertain,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    nonce: [u8; 16],
    status: Result<(), Failure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

fn sanitize_detail(raw: Option<&str>) -> Option<String> {
    let clean: String = raw?
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .take(180)
        .collect();
    let trimmed = clean.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

struct Save<'a> {
    nonce: [u8; 16],
    path: &'a str,
    base: &'a str,
    text: &'a str,
}

impl<'a> Save<'a> {
    fn checked(
        nonce: [u8; 16],
        path: &'a str,
        base: &'a str,
        text: &'a str,
    ) -> Result<Self, Failure> {
        let request = Self {
            nonce,
            path,
            base,
            text,
        };
        let relative = path.strip_prefix("./").ok_or(Failure::Invalid)?;
        if !relative.contains('/')
            || !super::visible_path(relative)
            || !relative.split('/').all(forge_project::public_name)
            || request.backup().len() > 1024
            || [base, text]
                .iter()
                .any(|s| s.len() > LIMIT || forge_project::binary_or_private(s.as_bytes()))
            || base == text
        {
            return Err(Failure::Invalid);
        }
        Ok(request)
    }

    fn backup(&self) -> String {
        let dir = self.path.rsplit_once('/').expect("checked parent").0;
        format!("{dir}/.ft-backup-{:032x}", u128::from_be_bytes(self.nonce))
    }

    fn encode(&self) -> Vec<u8> {
        let mut buf =
            Vec::with_capacity(HEADER + self.path.len() + self.base.len() + self.text.len());
        buf.extend_from_slice(HELLO);
        buf.extend_from_slice(&self.nonce);
        buf.extend_from_slice(&(self.path.len() as u16).to_be_bytes());
        buf.extend_from_slice(&(self.base.len() as u32).to_be_bytes());
        for field in [self.path, self.base, self.text] {
            buf.extend_from_slice(field.as_bytes());
        }
        buf
    }

    #[cfg(any(target_os = "linux", test))]
    fn decode(buf: &'a [u8]) -> Result<Self, Failure> {
        let (head, payload) = buf.split_at_checked(HEADER).ok_or(Failure::Invalid)?;
        if &head[..4] != HELLO {
            return Err(Failure::Invalid);
        }
        let nonce = head[4..20].try_into().map_err(|_| Failure::Invalid)?;
        let path_len =
            u16::from_be_bytes(head[20..22].try_into().map_err(|_| Failure::Invalid)?) as usize;
        let base_len =
            u32::from_be_bytes(head[22..26].try_into().map_err(|_| Failure::Invalid)?) as usize;
        let (path, rest) = payload.split_at_checked(path_len).ok_or(Failure::Invalid)?;
        let (base, text) = rest.split_at_checked(base_len).ok_or(Failure::Invalid)?;
        let utf8 = |b| std::str::from_utf8(b).map_err(|_| Failure::Invalid);
        Self::checked(nonce, utf8(path)?, utf8(base)?, utf8(text)?)
    }

    fn result(&self, reply: Option<&[u8]>) -> Result<String, String> {
        self.result_with_backup(reply, self.backup())
    }

    fn result_with_backup(&self, reply: Option<&[u8]>, backup: String) -> Result<String, String> {
        let parsed = reply
            .filter(|bytes| bytes.len() <= 2048)
            .and_then(|bytes| serde_json::from_slice::<Reply>(bytes).ok())
            .filter(|r| r.nonce == self.nonce);
        let detail = parsed
            .as_ref()
            .and_then(|r| sanitize_detail(r.detail.as_deref()));
        let outcome = parsed.map_or(Err(Failure::Uncertain), |r| r.status);
        let with_detail = |base: &str| match &detail {
            Some(d) => format!("{base} [{d}]"),
            None => base.to_owned(),
        };
        match outcome {
            Ok(()) => Ok(backup),
            Err(Failure::Invalid) => Err(with_detail(INVALID)),
            Err(Failure::Restricted) => {
                if detail.is_some() {
                    Err(with_detail(
                        "已拒绝保存，请检查文件类型、写入权限或路径是否越界（目标不可为符号链接/setuid/特殊文件）",
                    ))
                } else {
                    Err("已拒绝保存，远端可能仍在使用旧版 ~/.local/bin/forge-remote-agent，请重试或按 Ctrl+Shift+I 更新代理".into())
                }
            }
            Err(Failure::Busy) => Err(with_detail("远端目录或文件忙，未保存。请重新核对差异")),
            Err(Failure::Changed) => {
                Err(with_detail("远端原文或路径已变化，未保存。请重新核对差异"))
            }
            Err(Failure::Unavailable) => Err(with_detail(
                "无法安全写入或执行原子交换，请检查文件系统、空间和权限",
            )),
            Err(Failure::Uncertain) => Err(with_detail(&format!(
                "保存结果待核对，请勿直接重试。请检查原路径和 {backup}"
            ))),
        }
    }
}

fn valid_login(login: &str) -> bool {
    login.len() <= 4096
        && !login.chars().any(super::forbidden)
        && !login.contains(['\\', '\u{fffd}'])
        && (login == "/"
            || login.strip_prefix('/').is_some_and(|rest| {
                rest.split('/')
                    .all(|part| !matches!(part, "" | "." | "..") && part.len() <= 255)
            }))
}

fn matches_login(login: &str, greeting: &[u8]) -> bool {
    valid_login(login) && greeting.strip_prefix(HELLO) == Some(login.as_bytes())
}

/// Local preflight only. The Linux agent still validates paths and contents.
pub fn eligible(path: &str, base: &str, text: &str) -> bool {
    Save::checked([0; 16], path, base, text).is_ok()
}

/// Blocking one-shot operation. A missing acknowledgement after dispatch
/// never authorizes a retry. The caller can locate both names even then.
pub fn save(
    command: Command,
    login: &str,
    path: &str,
    expected: &str,
    replacement: &str,
) -> Result<String, String> {
    dispatch(command, login, path, expected, replacement, None)
}

struct SaveWire {
    #[cfg(not(test))]
    inner: ToolProcess,
    #[cfg(test)]
    inner: SaveWireKind,
}

#[cfg(test)]
enum SaveWireKind {
    Process(ToolProcess),
    Pipe(
        std::sync::mpsc::SyncSender<Vec<u8>>,
        std::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
    ),
}

impl SaveWire {
    fn from_process(proc: ToolProcess) -> Self {
        Self {
            #[cfg(not(test))]
            inner: proc,
            #[cfg(test)]
            inner: SaveWireKind::Process(proc),
        }
    }
    fn send(&self, bytes: Vec<u8>) -> io::Result<()> {
        #[cfg(not(test))]
        {
            self.inner.send(bytes)
        }
        #[cfg(test)]
        match &self.inner {
            SaveWireKind::Process(p) => p.send(bytes),
            SaveWireKind::Pipe(tx, _) => tx
                .send(bytes)
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "closed")),
        }
    }
    fn recv(&self, timeout: Duration) -> io::Result<Vec<u8>> {
        #[cfg(not(test))]
        {
            self.inner.recv(timeout)
        }
        #[cfg(test)]
        match &self.inner {
            SaveWireKind::Process(p) => p.recv(timeout),
            SaveWireKind::Pipe(_, rx) => match rx.recv_timeout(timeout) {
                Ok(res) => res,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    Err(io::ErrorKind::TimedOut.into())
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    Err(io::ErrorKind::UnexpectedEof.into())
                }
            },
        }
    }
}

struct LiveSave {
    host: String,
    cwd: String,
    project_login: Option<String>,
    process: SaveWire,
    expires: Instant,
}

/// Bounded LRU pool of verified `--save-stdio` channels. Before reusing a warm
/// channel, a lightweight `FTS2? -> FTS2!` probe confirms both liveness and
/// multi-frame support before any document bytes leave the client. Older
/// one-shot agents cleanly close after their first reply and fall back to a
/// fresh spawn with zero risk of duplicate or uncertain writes.
#[derive(Default)]
pub struct SavePool {
    entries: Vec<LiveSave>,
    spawns: u64,
}

impl SavePool {
    pub fn reset(&mut self) {
        self.entries.clear();
    }

    pub fn spawns(&self) -> u64 {
        self.spawns
    }

    pub fn save(
        &mut self,
        host: &str,
        spawn_cmd: impl FnOnce() -> Result<Command, String>,
        login: &str,
        path: &str,
        expected: &str,
        replacement: &str,
    ) -> Result<String, String> {
        self.dispatch_pooled(
            host,
            || connect_verified(spawn_cmd()?, login, None),
            login,
            path,
            expected,
            replacement,
            None,
        )
    }

    pub fn save_project(
        &mut self,
        host: &str,
        spawn_cmd: impl FnOnce() -> Result<Command, String>,
        roots: (&str, &str),
        absolute_file: &str,
        expected: &str,
        replacement: &str,
    ) -> Result<String, String> {
        let (login, root) = roots;
        if !valid_login(login) || !forge_remote::browser::valid_project_binding(root, login) {
            return Err(ROOT_ERROR.into());
        }
        let (cwd, path) = project::address(root, absolute_file).ok_or(INVALID)?;
        self.dispatch_pooled(
            host,
            || connect_verified(spawn_cmd()?, cwd, Some(login)),
            cwd,
            &path,
            expected,
            replacement,
            Some(login),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_pooled(
        &mut self,
        host: &str,
        connect: impl FnOnce() -> Result<SaveWire, String>,
        cwd: &str,
        path: &str,
        expected: &str,
        replacement: &str,
        project_login: Option<&str>,
    ) -> Result<String, String> {
        if !valid_login(cwd) {
            return Err(ROOT_ERROR.into());
        }
        let nonce = next_nonce();
        let request = Save::checked(nonce, path, expected, replacement).map_err(|_| INVALID)?;
        let now = Instant::now();
        self.entries.retain(|entry| entry.expires > now);

        let reused = self
            .entries
            .iter()
            .position(|e| {
                e.host == host && e.cwd == cwd && e.project_login.as_deref() == project_login
            })
            .map(|idx| self.entries.remove(idx))
            .and_then(|entry| {
                let alive = entry.process.send(PING.to_vec()).is_ok()
                    && entry
                        .process
                        .recv(Duration::from_secs(2))
                        .is_ok_and(|raw| raw.as_slice() == PONG);
                alive.then_some(entry.process)
            });

        let child = match reused {
            Some(child) => child,
            None => {
                if self.entries.len() == MAX_SAVE_LINKS {
                    self.entries.remove(0);
                }
                let child = connect()?;
                self.spawns = self.spawns.saturating_add(1);
                child
            }
        };

        if child.send(request.encode()).is_err() {
            return Err(CONNECTION.into());
        }
        let reply = child.recv(Duration::from_secs(45)).ok();
        let valid_reply = reply
            .as_deref()
            .filter(|bytes| bytes.len() <= 2048)
            .and_then(|bytes| serde_json::from_slice::<Reply>(bytes).ok())
            .is_some_and(|r| r.nonce == request.nonce);
        if valid_reply {
            self.entries.push(LiveSave {
                host: host.to_owned(),
                cwd: cwd.to_owned(),
                project_login: project_login.map(str::to_owned),
                process: child,
                expires: Instant::now() + SAVE_IDLE,
            });
        }
        finish_save(&request, cwd, project_login, reply.as_deref())
    }
}

fn next_nonce() -> [u8; 16] {
    // Uniqueness only. O_EXCL, not randomness, protects existing names.
    let random = RandomState::new();
    let nonce = (u128::from(random.hash_one(0u8)) << 64) | u128::from(random.hash_one(1u8));
    nonce.to_be_bytes()
}

fn connect_verified(
    mut command: Command,
    cwd: &str,
    project_login: Option<&str>,
) -> Result<SaveWire, String> {
    let child =
        match forge_remote::native_ssh::try_mux_ssh_command(&command, Duration::from_secs(8)) {
            Some(Ok(proc)) => proc,
            _ => {
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    command.creation_flags(0x08000000);
                }
                ToolProcess::spawn(&mut command).map_err(|_| CONNECTION)?
            }
        };
    let start = Instant::now();
    let timeout = Duration::from_secs(20);
    if let Some(login) = project_login {
        project::enter(&child, login, cwd, timeout)?;
    }
    // Older search-only agents must fail before receiving either document.
    let greeting = child
        .recv(timeout.saturating_sub(start.elapsed()))
        .map_err(|_| CONNECTION)?;
    if !matches_login(cwd, &greeting) {
        if project_login.is_some() {
            return Err("保存代理与 SFTP 项目物理目录不一致，未发送文件内容".into());
        }
        return Err(ROOT_ERROR.into());
    }
    Ok(SaveWire::from_process(child))
}

fn finish_save(
    request: &Save<'_>,
    cwd: &str,
    project_login: Option<&str>,
    reply: Option<&[u8]>,
) -> Result<String, String> {
    if project_login.is_some() {
        let backup = request.backup();
        request.result_with_backup(reply, format!("{cwd}/{}", &backup[2..]))
    } else {
        request.result(reply)
    }
}

fn dispatch(
    command: Command,
    cwd: &str,
    path: &str,
    expected: &str,
    replacement: &str,
    project_login: Option<&str>,
) -> Result<String, String> {
    if !valid_login(cwd) {
        return Err(ROOT_ERROR.into());
    }
    let request = Save::checked(next_nonce(), path, expected, replacement).map_err(|_| INVALID)?;
    let child = connect_verified(command, cwd, project_login)?;
    child.send(request.encode()).map_err(|_| CONNECTION)?;
    let reply = child.recv(Duration::from_secs(45)).ok();
    finish_save(&request, cwd, project_login, reply.as_deref())
}

/// Invoked only under --save-stdio. The working directory must be a trusted,
/// user-owned directory whose physical path the client can verify via SFTP.
/// Keeps serving framed replacements on the same verified pipe until stdin EOF.
#[cfg(target_os = "linux")]
pub fn serve() -> io::Result<()> {
    use forge_tools::transport::{read_frame, write_frame};
    use std::io::{BufRead, Read};

    let mut out = io::stdout().lock();
    let mut input = io::stdin().lock();
    let root = std::env::current_dir()?;
    let cwd = root
        .to_str()
        .filter(|s| valid_login(s))
        .ok_or_else(|| io::Error::other("invalid login directory"))?;
    write_frame(&mut out, &[HELLO.as_slice(), cwd.as_bytes()].concat())?;
    let max_bytes = (8192 + HEADER + 1024 + LIMIT * 2) as u64;
    while !input.fill_buf()?.is_empty() {
        let raw = read_frame(&mut input.by_ref().take(max_bytes))?;
        if raw.as_slice() == PING {
            write_frame(&mut out, PONG)?;
            continue;
        }
        let request = Save::decode(&raw).map_err(|_| io::Error::other("invalid save frame"))?;
        let emit_detail = std::env::var_os("FORGETERM_SAVE_DETAIL").is_some();
        let (status, detail) =
            if std::env::current_dir().is_ok_and(|actual| actual.as_os_str() == root.as_os_str()) {
                match linux::replace(&request) {
                    Ok(()) => (Ok(()), None),
                    Err(err) => (
                        Err(err.kind),
                        emit_detail
                            .then(|| err.detail)
                            .and_then(|d| sanitize_detail(Some(&d))),
                    ),
                }
            } else {
                (
                    Err(Failure::Changed),
                    emit_detail.then(|| "cwd changed".to_owned()),
                )
            };
        let reply = Reply {
            nonce: request.nonce,
            status,
            detail,
        };
        write_frame(&mut out, &serde_json::to_vec(&reply)?)?;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn serve() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Linux save agent required",
    ))
}

#[cfg(test)]
mod tests;
