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
    time::Duration,
};

#[cfg(target_os = "linux")]
mod linux;
mod project;
pub use project::{eligible_project, project_command, save_project};

const HELLO: &[u8; 4] = b"FTS1";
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
        let nonce = head[4..20].try_into().unwrap();
        let path_len = u16::from_be_bytes(head[20..22].try_into().unwrap()) as usize;
        let base_len = u32::from_be_bytes(head[22..26].try_into().unwrap()) as usize;
        let (path, rest) = payload.split_at_checked(path_len).ok_or(Failure::Invalid)?;
        let (base, text) = rest.split_at_checked(base_len).ok_or(Failure::Invalid)?;
        let utf8 = |b| std::str::from_utf8(b).map_err(|_| Failure::Invalid);
        Self::checked(nonce, utf8(path)?, utf8(base)?, utf8(text)?)
    }

    fn result(&self, reply: Option<&[u8]>) -> Result<String, String> {
        self.result_with_backup(reply, self.backup())
    }

    fn result_with_backup(&self, reply: Option<&[u8]>, backup: String) -> Result<String, String> {
        let outcome = reply
            .filter(|bytes| bytes.len() <= 1024)
            .and_then(|bytes| serde_json::from_slice::<Reply>(bytes).ok())
            .filter(|r| r.nonce == self.nonce)
            .map_or(Err(Failure::Uncertain), |r| r.status);
        match outcome {
            Ok(()) => Ok(backup),
            Err(Failure::Invalid) => Err(INVALID.into()),
            Err(Failure::Restricted) => {
                Err("已拒绝保存，请检查文件类型、属主、权限、链接、挂载点和扩展属性".into())
            }
            Err(Failure::Busy) => Err("远端目录或文件忙，未保存。请重新核对差异".into()),
            Err(Failure::Changed) => Err("远端原文或路径已变化，未保存。请重新核对差异".into()),
            Err(Failure::Unavailable) => {
                Err("无法安全写入或执行原子交换，请检查文件系统、空间和权限".into())
            }
            Err(Failure::Uncertain) => Err(format!(
                "保存结果待核对，请勿直接重试。请检查原路径和 {backup}"
            )),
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

fn dispatch(
    mut command: Command,
    cwd: &str,
    path: &str,
    expected: &str,
    replacement: &str,
    project_login: Option<&str>,
) -> Result<String, String> {
    if !valid_login(cwd) {
        return Err(ROOT_ERROR.into());
    }
    // Uniqueness only. O_EXCL, not randomness, protects existing names.
    let random = RandomState::new();
    let nonce = (u128::from(random.hash_one(0u8)) << 64) | u128::from(random.hash_one(1u8));
    let request =
        Save::checked(nonce.to_be_bytes(), path, expected, replacement).map_err(|_| INVALID)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let child = ToolProcess::spawn(&mut command).map_err(|_| CONNECTION)?;
    let start = std::time::Instant::now();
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
    child.send(request.encode()).map_err(|_| CONNECTION)?;
    let reply = child.recv(Duration::from_secs(45)).ok();
    if project_login.is_some() {
        let backup = request.backup();
        request.result_with_backup(reply.as_deref(), format!("{cwd}/{}", &backup[2..]))
    } else {
        request.result(reply.as_deref())
    }
}

/// Invoked only under --save-stdio. The working directory must be a trusted,
/// user-owned directory whose physical path the client can verify via SFTP.
#[cfg(target_os = "linux")]
pub fn serve() -> io::Result<()> {
    use forge_tools::transport::{read_frame, write_frame};
    use std::io::Read;

    let mut out = io::stdout().lock();
    let root = std::env::current_dir()?;
    let cwd = root
        .to_str()
        .filter(|s| valid_login(s))
        .ok_or_else(|| io::Error::other("invalid login directory"))?;
    write_frame(&mut out, &[HELLO.as_slice(), cwd.as_bytes()].concat())?;
    let max_bytes = (8192 + HEADER + 1024 + LIMIT * 2) as u64;
    let raw = read_frame(&mut io::stdin().lock().take(max_bytes))?;
    let request = Save::decode(&raw).map_err(|_| io::Error::other("invalid save frame"))?;
    let reply = Reply {
        nonce: request.nonce,
        status: if std::env::current_dir()
            .is_ok_and(|actual| actual.as_os_str() == root.as_os_str())
        {
            linux::replace(&request)
        } else {
            Err(Failure::Changed)
        },
    };
    write_frame(&mut out, &serde_json::to_vec(&reply)?)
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
