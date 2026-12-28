//! Manual offline bootstrap for an already verified native SSH session. Call from
//! a blocking worker. A positive probe holds one idle exec channel until dropped
//! or consumed; clones share that single attempt, never a new mux lookup.
//!
//! Requires POSIX /bin/sh, GNU coreutils under /usr/bin, a printable ASCII HOME
//! equal to the physical working directory, and an ordinary Linux filesystem
//! with hard links. As with SSH itself, trust the login shell,
//! root and the account owner (no hostile same-UID concurrent path replacement).
//! After interruption probe again; never automatically remove a stale staging
//! directory. Test with `/bin/sh bootstrap/linux.sh <SHA256> probe` as a
//! non-root user in a disposable HOME. It emits a probe frame; EOF cancels.
//! All messages use Content-Length. To proceed send `install SIZE SHA256\n`,
//! wait for `ready`, then send raw 1 MiB frames (short last frame permitted).
//! Each reply is `ack TOTAL_BYTES` except the final `done` after publication.
//! Build-addressed sidecars never replace the user's ~/.local/bin agent.

use crate::native_ssh;
use forge_tools::transport::ToolProcess;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fmt,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

const SCRIPT: &str = include_str!("bootstrap/linux.sh");
const CHUNK: usize = 1024 * 1024;
static BINARY: OnceLock<&'static [u8]> = OnceLock::new();
static DIGEST: OnceLock<String> = OnceLock::new();
static PAIRED: OnceLock<Mutex<HashSet<(String, &'static str)>>> = OnceLock::new();

fn mark_paired(host: &str, hash: &'static str) {
    if let Ok(mut set) = PAIRED.get_or_init(Default::default).lock() {
        set.insert((host.to_owned(), hash));
    }
}

/// Idempotent automatic deployment/upgrade of the embedded Linux x86_64 agent
/// into `~/.local/share/forgeterm/agents/<sha256>`.
/// Returns `Ok(true)` when newly deployed (callers should reset warm pools),
/// `Ok(false)` when already present, or `Err(reason)` when unavailable.
pub fn ensure_installed(host: &str) -> Result<bool, String> {
    let hash = digest().ok_or("此版本未内置 Linux 代理")?;
    if PAIRED
        .get_or_init(Default::default)
        .lock()
        .is_ok_and(|set| set.contains(&(host.to_owned(), hash)))
    {
        return Ok(false);
    }
    let check = probe(host)?;
    if check.installed.as_deref() == Some(hash) {
        mark_paired(host, hash);
        return Ok(false);
    }
    if check.can_install() {
        check.install()?;
        mark_paired(host, hash);
        return Ok(true);
    }
    Err("远端主机暂不支持自动部署配套代理".into())
}

/// Only the application entry point registers a build-time asset. No
/// destination, account, mutable package or server reply enters an argv.
pub fn register(embedded: &'static [u8]) {
    if !embedded.is_empty() {
        let _ = BINARY.set(embedded);
    }
}

pub fn digest() -> Option<&'static str> {
    let bytes = *BINARY.get()?;
    Some(DIGEST.get_or_init(|| format!("{:x}", Sha256::digest(bytes))))
}

fn command(hash: &str, operation: &str) -> String {
    debug_assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
    debug_assert!(matches!(
        operation,
        "probe"
            | "--index-stdio"
            | "--install-stdio"
            | "--stdio"
            | "--intel-stdio"
            | "--save-stdio"
    ));
    format!("/bin/sh -c '{SCRIPT}' ft {hash} {operation}")
}

pub(crate) fn launch(operation: crate::AgentOperation) -> Option<String> {
    let operation = match operation {
        crate::AgentOperation::Index => "--index-stdio",
        crate::AgentOperation::Install => "--install-stdio",
        crate::AgentOperation::Search => "--stdio",
        crate::AgentOperation::Language => "--intel-stdio",
        crate::AgentOperation::Save => "--save-stdio",
    };
    Some(command(digest()?, operation))
}
const INVALID: &str = "远端代理部署响应无效";
const RETRY: &str = "部署通道已关闭或超时，请重新探测远端状态";

const OFFER_TIMEOUT: Duration = Duration::from_secs(120);
struct Pending {
    expires: Instant,
    view: String,
    tool: Mutex<Option<ToolProcess>>,
}

impl fmt::Debug for Pending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pending")
    }
}

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for Pending {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Check {
    pub home: String,
    pub arch: String,
    pub installed: Option<String>,
    host: String,
    uid: u32,
    pending: Option<Arc<Pending>>,
}

/// Read metadata and hash only. Never starts the installed agent or falls back
/// to another SSH connection. The caller must confirm before calling install.
pub fn probe(host: &str) -> Result<Check, String> {
    let hash = digest().ok_or("此版本未内置 Linux 代理")?;
    let tool = native_ssh::open_exec_tool(host, &command(hash, "probe"), Duration::from_secs(8))
        .ok_or("没有可复用的原生 SSH 会话，请先连接已验证的目标")??;
    let check = inspect(host, tool)?;
    if check.installed.as_deref().is_some_and(|v| v != hash) {
        return Err(INVALID.into());
    }
    if let Some(pending) = &check.pending {
        let weak = Arc::downgrade(pending);
        native_ssh::on_timeout(OFFER_TIMEOUT, move || {
            if let Some(pending) = weak.upgrade()
                && let Ok(mut slot) = pending.tool.lock()
            {
                slot.take();
            }
        });
    }
    Ok(check)
}

fn inspect(host: &str, tool: ToolProcess) -> Result<Check, String> {
    let view = receive(&tool)?;
    let info = parse(&view)?;
    Ok(Check {
        home: info.home.into(),
        arch: info.arch.into(),
        installed: info.installed.map(str::to_owned),
        host: host.into(),
        uid: info.uid,
        pending: info.eligible().then(|| {
            Arc::new(Pending {
                expires: Instant::now() + OFFER_TIMEOUT,
                view,
                tool: Mutex::new(Some(tool)),
            })
        }),
    })
}

struct View<'a> {
    arch: &'a str,
    uid: u32,
    installed: Option<&'a str>,
    blocked: bool,
    home: &'a str,
}

impl View<'_> {
    fn eligible(&self) -> bool {
        self.arch == "x86_64" && !self.blocked && self.installed.is_none()
    }
}

fn parse(view: &str) -> Result<View<'_>, String> {
    let mut fields = view.splitn(5, ' ');
    let arch = fields.next().ok_or(INVALID)?;
    let uid = fields.next().ok_or(INVALID)?;
    if !uid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(INVALID.into());
    }
    let uid = uid.parse::<u32>().map_err(|_| INVALID)?;
    let old = fields.next().ok_or(INVALID)?;
    let blocked = match fields.next() {
        Some("0") => false,
        Some("1") => true,
        _ => return Err(INVALID.into()),
    };
    let home = fields.next().ok_or(INVALID)?;
    if !matches!(arch, "x86_64" | "aarch64")
        || uid == 0
        || (old != "-" && (old.len() != 64 || !old.bytes().all(|b| b.is_ascii_hexdigit())))
        || !home.starts_with('/')
        || home == "/"
        || home.len() > 1024
        || home[1..]
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.trim() != part)
        || !home.bytes().all(|b| (32..=126).contains(&b))
    {
        return Err(INVALID.into());
    }
    Ok(View {
        arch,
        uid,
        installed: (old != "-").then_some(old),
        blocked,
        home,
    })
}

impl Check {
    fn pending(&self) -> Option<&Pending> {
        let pending = self.pending.as_deref()?;
        let info = parse(&pending.view).ok()?;
        (Instant::now() < pending.expires
            && self.home == info.home
            && self.arch == info.arch
            && self.uid == info.uid
            && self.installed.as_deref() == info.installed)
            .then_some(pending)
    }

    pub fn can_install(&self) -> bool {
        self.pending()
            .is_some_and(|p| p.tool.lock().is_ok_and(|tool| tool.is_some()))
    }

    pub fn for_host(&self, host: &str) -> bool {
        self.host == host
    }

    /// Deploy the embedded Linux x86_64 agent into the build-addressed sidecar.
    pub fn install(&self) -> Result<(), String> {
        let embedded = BINARY.get().ok_or(INVALID)?;
        self.transfer(embedded)?;
        if let Some(hash) = digest() {
            mark_paired(&self.host, hash);
        }
        Ok(())
    }

    fn transfer(&self, embedded: &[u8]) -> Result<(), String> {
        let pending = self.pending().ok_or("目标不允许部署或探测信息已更改")?;
        if !(64..=32 * CHUNK).contains(&embedded.len())
            || &embedded[..7] != b"\x7fELF\x02\x01\x01"
            || !matches!(&embedded[16..18], [2 | 3, 0])
            || &embedded[18..20] != b"\x3e\0"
        {
            return Err("内置 Linux x86_64 代理包无效".into());
        }
        let tool = pending
            .tool
            .lock()
            .map_err(|_| RETRY)?
            .take()
            .ok_or(RETRY)?;
        let hash = Sha256::digest(embedded);
        let request = format!("install {} {hash:x}\n", embedded.len());
        exchange(&tool, request.into_bytes(), "ready")?;
        let mut sent = 0;
        for chunk in embedded.chunks(CHUNK) {
            sent += chunk.len();
            let ack = if sent == embedded.len() {
                "done".into()
            } else {
                format!("ack {sent}")
            };
            exchange(&tool, chunk.to_vec(), &ack)?;
        }
        Ok(())
    }
}

fn exchange(tool: &ToolProcess, payload: Vec<u8>, expected: &str) -> Result<(), String> {
    tool.send(payload).map_err(|_| RETRY)?;
    if receive(tool)? != expected {
        return Err(INVALID.into());
    }
    Ok(())
}

fn receive(tool: &ToolProcess) -> Result<String, String> {
    let frame = tool.recv(Duration::from_secs(60)).map_err(|_| RETRY)?;
    let text = String::from_utf8(frame).map_err(|_| INVALID)?;
    let message = match text.as_str() {
        "error platform" => "仅支持 Linux x86_64 或 aarch64 探测",
        "error account" => "代理部署禁止使用 root 或身份不一致的账号",
        "error home" => "SSH 工作目录必须与安全的 HOME 一致",
        "error unsafe" => "代理路径、所有者或权限不安全，无法部署",
        "error changed" => "探测后目标已变化，请重新确认",
        "error transfer" => "代理传输、校验或发布失败，请重新探测",
        "error protocol" => INVALID,
        _ => return Ok(text),
    };
    Err(message.into())
}

#[cfg(test)]
mod tests;
