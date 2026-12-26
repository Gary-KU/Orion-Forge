//! A browser worker owns a small pool of sequential SFTP v3 subsystems.
//! Authentication and encryption stay in OpenSSH. Only idempotent requests
//! enter read_retry.
mod channel;
mod directory;
pub(super) mod download;
#[cfg(test)]
mod loopback;
mod packet;
mod project;
#[cfg(test)]
mod tests;

use super::{Entry, MAX_ENTRIES, MAX_OUTPUT, read_retry, transport::Failure};
use channel::Channel;
pub use directory::validate_directory;
use packet::{
    ATTRS, CLOSE, DATA, FSTAT, HANDLE, LSTAT, MKDIR, NAME, OPEN, OPENDIR, READ, READDIR, Reader,
    STATUS, put,
};
pub use project::{
    ProjectRoot, ProjectUpload, valid_project_binding, valid_project_directory,
    valid_project_target,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Failure>;
const TIMEOUT: Duration = Duration::from_secs(30);
const IDLE: Duration = Duration::from_secs(900);
const MAX_HOSTS: usize = 4;
const TEXT_LIMIT: usize = 1024 * 1024;
const BAD: &str = "SFTP 响应格式或请求编号无效";
const PATH_ERROR: &str = "请选择安全的相对路径，目录名称不可含分隔符、通配符或控制字符";

#[derive(Clone, Copy)]
enum Access {
    AllowConnect,
    ExistingOnly,
}

struct Live<T> {
    host: String,
    wire: T,
    expires: Instant,
}

/// Oldest to newest. The vector order also breaks ties on coarse clocks.
/// Each complete destination (including username and port) is a separate key.
struct Pool<T> {
    entries: Vec<Live<T>>,
    connections: u64,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            connections: 0,
        }
    }
}

impl<T> Pool<T> {
    fn expire(&mut self, now: Instant) -> Option<Duration> {
        self.entries.retain(|entry| entry.expires > now);
        self.entries.first().map(|entry| entry.expires - now)
    }

    // Check and take in one step. A passive request must never fall through
    // to a new login, even at the exact idle deadline.
    fn require_connection(&mut self, host: &str) -> Option<Live<T>> {
        self.expire(Instant::now());
        let index = self.entries.iter().position(|entry| entry.host == host)?;
        Some(self.entries.remove(index))
    }

    fn run<Spec, R>(
        &mut self,
        host: &str,
        access: Access,
        prepare: impl FnOnce() -> Result<Spec>,
        connect: impl FnOnce(Spec) -> Result<T>,
        op: impl FnOnce(&mut T) -> Result<R>,
    ) -> Result<R> {
        let (host, mut wire) = match self.require_connection(host) {
            Some(entry) => (entry.host, entry.wire),
            None if matches!(access, Access::ExistingOnly) => {
                return Err("SFTP 连接已断开，请手动刷新或重新打开远程项目".into());
            }
            None => {
                // Reject invalid destinations/options before evicting. Reap
                // the LRU child before spawning so even handshakes fit the cap.
                let spec = prepare()?;
                if self.entries.len() == MAX_HOSTS {
                    self.entries.remove(0);
                }
                let wire = connect(spec)?;
                self.connections = self.connections.saturating_add(1);
                (host.to_owned(), wire)
            }
        };
        // Any failure drops this channel and its pending responses.
        let result = op(&mut wire)?;
        self.entries.push(Live {
            host,
            wire,
            expires: Instant::now() + IDLE,
        });
        Ok(result)
    }
}

/// Blocking API. One caller owns its lifecycle, including idle expiration.
#[derive(Default)]
pub struct ReadSession {
    pool: Pool<Channel>,
    fixture: Option<(PathBuf, PathBuf)>,
    #[cfg(all(windows, debug_assertions))]
    probe: Option<Box<dyn Fn() -> Command + Send + Sync>>,
}

impl ReadSession {
    /// The GUI smoke driver supplies a fresh directory and an explicit,
    /// trusted local OpenSSH subsystem. Production never selects it from env.
    #[doc(hidden)]
    pub fn local_fixture(server: &Path, root: &Path) -> std::result::Result<Self, String> {
        let program = if cfg!(windows) {
            "sftp-server.exe"
        } else {
            "sftp-server"
        };
        if !server.is_absolute()
            || !server
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case(program))
            || !server.is_file()
            || !root.is_absolute()
            || !root.is_dir()
            || root.parent().is_none()
        {
            return Err("需要可信的本机 sftp-server 和独立测试目录".into());
        }
        Ok(Self {
            fixture: Some((server.to_owned(), root.to_owned())),
            ..Self::default()
        })
    }

    #[doc(hidden)]
    #[cfg(all(windows, debug_assertions))]
    pub fn probe_fixture(server: impl Fn() -> Command + Send + Sync + 'static) -> Self {
        Self {
            probe: Some(Box::new(server)),
            ..Self::default()
        }
    }

    pub fn reset(&mut self) {
        self.pool.entries.clear();
    }

    /// Reap idle subsystems and tell the owning worker when to wake next.
    /// An empty pool needs no timer. Requests also check expiry on checkout.
    pub fn idle_timeout(&mut self) -> Option<Duration> {
        self.pool.expire(Instant::now())
    }

    pub fn connections(&self) -> u64 {
        self.pool.connections
    }

    fn prepare(fixture: Option<&(PathBuf, PathBuf)>, destination: &str) -> Result<Command> {
        if let Some((server, root)) = fixture {
            if destination != "fixture" {
                return Err("测试子系统拒绝其他目标".into());
            }
            let mut cmd = Command::new(server);
            cmd.current_dir(root);
            return Ok(cmd);
        }
        subsystem(destination)
    }

    fn run<T>(&mut self, host: &str, op: impl FnOnce(&mut Channel) -> Result<T>) -> Result<T> {
        self.dispatch(host, Access::AllowConnect, op)
    }

    fn dispatch<T>(
        &mut self,
        host: &str,
        access: Access,
        op: impl FnOnce(&mut Channel) -> Result<T>,
    ) -> Result<T> {
        let deadline = Instant::now() + TIMEOUT;
        let is_fixture = self.fixture.is_some();
        #[cfg(all(windows, debug_assertions))]
        let is_fixture = is_fixture || self.probe.is_some();
        use crate::diagnostics::{Operation, Outcome, Timer};
        let timer = Timer::start(Operation::SftpRequest);
        let result = self.pool.run(
            host,
            access,
            || {
                #[cfg(all(windows, debug_assertions))]
                if let Some(probe) = &self.probe {
                    if host != "fixture" {
                        return Err("测试子系统拒绝其他目标".into());
                    }
                    return Ok(probe());
                }
                Self::prepare(self.fixture.as_ref(), host)
            },
            |cmd| {
                Timer::start(Operation::SftpConnect).result(if is_fixture {
                    Channel::connect(cmd, deadline)
                } else {
                    Channel::connect_destination(host, || Ok(cmd), deadline)
                })
            },
            |wire| {
                wire.deadline = deadline;
                op(wire)
            },
        );
        timer.finish(match &result {
            Ok(_) => Outcome::Ok,
            Err(Failure::Deadline | Failure::HandshakeTimeout | Failure::KeepaliveTimeout) => {
                Outcome::Timeout
            }
            Err(Failure::Disconnected) => Outcome::Disconnected,
            Err(Failure::Authentication) => Outcome::Denied,
            Err(Failure::HostKey) => Outcome::HostKey,
            Err(Failure::NotFound) => Outcome::NotFound,
            Err(Failure::Other(_)) => Outcome::Failed,
        });
        result
    }

    pub fn list(&mut self, host: &str, dir: &str) -> std::result::Result<Vec<Entry>, String> {
        validate(dir, true)?;
        read_retry(|| self.run(host, |wire| wire.list(dir)))
    }

    /// Only an established session may follow a directory notification.
    /// An expired or disconnected channel always requires new user action.
    pub fn list_connected(
        &mut self,
        host: &str,
        dir: &str,
    ) -> std::result::Result<Vec<Entry>, String> {
        validate(dir, true)?;
        self.dispatch(host, Access::ExistingOnly, |wire| wire.list(dir))
            .map_err(|e| e.message())
    }

    /// A terminal hint must never establish or retry an SSH connection.
    pub fn read_connected(
        &mut self,
        host: &str,
        path: &str,
    ) -> std::result::Result<String, String> {
        validate_hint_file(path)?;
        self.dispatch(host, Access::ExistingOnly, |wire| wire.read_literal(path))
            .map_err(|e| e.message())
    }

    pub fn read_text(&mut self, host: &str, path: &str) -> std::result::Result<String, String> {
        validate(path, false)?;
        read_retry(|| self.run(host, |wire| wire.read_text(path)))
    }

    /// One attempt. Even a lost reply may mean the directory was created.
    pub fn mkdir(&mut self, host: &str, path: &str) -> std::result::Result<(), String> {
        validate(path, false)?;
        self.run(host, |wire| {
            wire.check_directories(parent(path))?;
            let mut body = Vec::new();
            put(&mut body, path.as_bytes());
            body.extend_from_slice(&4u32.to_be_bytes()); // ATTR_PERMISSIONS
            body.extend_from_slice(&0o700u32.to_be_bytes());
            wire.request(MKDIR, body, STATUS)?.ok_or(BAD)?.end()
        })
        .map_err(|e| format!("{}。未重试创建目录，请刷新核对结果", e.message()))
    }
}

fn subsystem(destination: &str) -> Result<Command> {
    // Use the exact strict batch policy but ssh's host and port syntax.
    let mut spec = crate::connection(crate::Protocol::BatchSftp, destination)?;
    let ssh = crate::ssh(destination)?;
    #[cfg(windows)]
    if !Path::new(&ssh.program).is_absolute() {
        return Err("需要安装 Windows OpenSSH 客户端".into());
    }
    let mut cmd = Command::new(ssh.program);
    spec.args.pop();
    if let Some(port) = spec.args.iter_mut().find(|a| *a == "-P") {
        *port = "-p".into();
    }
    cmd.args(["-T", "-x", "-s", "-o", "RemoteCommand=none"])
        .args(spec.args)
        .arg(ssh.args.last().ok_or(BAD)?)
        .arg("sftp");
    Ok(cmd)
}

/// Only the final component of a read-only ft request can be a literal
/// POSIX colon name. Local downloads, uploads and directory scopes stay strict.
pub fn validate_hint_file(path: &str) -> std::result::Result<(), String> {
    if !path.contains(':') {
        return validate(path, false);
    }
    let (dir, leaf) = path.rsplit_once('/').ok_or(PATH_ERROR)?;
    if path.len() > 1024
        || leaf.len() > 255
        || dir.contains(':')
        || !leaf.contains(':')
        || leaf.starts_with(':')
        || leaf.ends_with(':')
        || leaf.contains("::")
        || !leaf.split(':').all(valid_component)
    {
        return Err(PATH_ERROR.to_string());
    }
    validate(&path.replace(':', "_"), false)
}

fn valid_component(s: &str) -> bool {
    let direction_control = |c| {
        matches!(
            c,
            '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
    };
    super::download_hint(s).is_some()
        && !s.starts_with('~')
        && !s.chars().any(direction_control)
        && super::validate_remote_path(s).is_ok()
}

fn validate(path: &str, root_ok: bool) -> std::result::Result<(), String> {
    if path == "." && root_ok {
        return Ok(());
    }
    let rest = path.strip_prefix("./").ok_or(PATH_ERROR)?;
    if path.len() > 1024
        || !rest
            .split('/')
            .enumerate()
            .all(|(i, name)| i < 48 && valid_component(name))
    {
        return Err(PATH_ERROR.into());
    }
    Ok(())
}

pub fn directory_path(dir: &str, name: &str) -> std::result::Result<String, String> {
    if name.len() > 255 || name.trim() != name || name.contains('/') || dir.len() > 1024 {
        return Err(PATH_ERROR.into());
    }
    let path = format!("{dir}/{name}");
    validate(&path, false)?;
    Ok(path)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or(".", |(p, _)| p)
}

fn sort_unique(files: &mut [Entry]) -> Result<()> {
    let mut seen = std::collections::HashSet::with_capacity(files.len());
    if !files.iter().all(|entry| seen.insert(entry.name.as_str())) {
        return Err("远端目录返回了重复的文件名，请刷新".into());
    }
    files.sort_unstable_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
    Ok(())
}

impl Channel {
    fn lstat(&mut self, path: &str) -> Result<packet::Attrs> {
        let mut body = Vec::new();
        put(&mut body, path.as_bytes());
        let mut response = self.request(LSTAT, body, ATTRS)?.ok_or(BAD)?;
        let attrs = response.attrs()?;
        response.end()?;
        Ok(attrs)
    }

    fn check_directories(&mut self, dir: &str) -> Result<()> {
        // Prefixes of ./a/b are ".", "./a" and "./a/b". The login
        // directory itself needs no network round trip.
        for end in dir
            .match_indices('/')
            .map(|(i, _)| i)
            .chain([dir.len()])
            .skip(1)
        {
            if !self.lstat(&dir[..end])?.directory() {
                return Err("只支持打开普通目录，不跟随软链接".into());
            }
        }
        Ok(())
    }

    fn handle(&mut self, kind: u8, path: &str) -> Result<Vec<u8>> {
        let mut body = Vec::new();
        put(&mut body, path.as_bytes());
        if kind == OPEN {
            body.extend_from_slice(&1u32.to_be_bytes()); // FXF_READ
            body.extend_from_slice(&0u32.to_be_bytes()); // no attributes
        }
        let mut reply = self.request(kind, body, HANDLE)?.ok_or(BAD)?;
        let handle = reply.string()?;
        if handle.len() > 256 {
            return Err(BAD.into());
        }
        reply.end()?;
        let mut opaque = Vec::new();
        put(&mut opaque, handle);
        Ok(opaque)
    }

    fn close_handle(&mut self, handle: Vec<u8>) -> Result<()> {
        self.request(CLOSE, handle, STATUS)?.ok_or(BAD)?.end()
    }

    fn list(&mut self, dir: &str) -> Result<Vec<Entry>> {
        self.list_literal(dir, None)
    }
    fn list_literal(&mut self, dir: &str, literal: Option<&str>) -> Result<Vec<Entry>> {
        self.check_directories(dir)?;
        let handle = self.handle(OPENDIR, dir)?;
        let mut files = Vec::new();
        let mut remaining = MAX_OUTPUT as usize;
        let mut slots = MAX_ENTRIES + 2; // include . and ..
        while let Some(mut reply) = self.request(READDIR, handle.clone(), NAME)? {
            remaining = remaining
                .checked_sub(reply.len())
                .ok_or("SFTP 列表超出 2 MiB 限制")?;
            let count = reply.u32()? as usize;
            if count == 0 {
                return Err(BAD.into());
            }
            slots = slots
                .checked_sub(count)
                .ok_or("目录超过 10000 项，请选择更小的目录")?;
            for _ in 0..count {
                let raw = reply.string()?;
                reply.string()?; // The free-form long name is not machine-readable.
                let attrs = reply.attrs()?;
                let Ok(name) = std::str::from_utf8(raw) else {
                    continue;
                };
                if (!attrs.directory() && !attrs.regular())
                    || name.len() > 1024
                    || (!valid_component(name) && literal != Some(name))
                {
                    continue;
                }
                if files.len() == MAX_ENTRIES {
                    return Err("目录超过 10000 项，请选择更小的目录".into());
                }
                files.push(Entry {
                    name: name.into(),
                    is_dir: attrs.directory(),
                    size: attrs.size.unwrap_or(0),
                });
            }
            reply.end()?;
        }
        self.close_handle(handle)?;
        sort_unique(&mut files)?;
        Ok(files)
    }

    fn read_literal(&mut self, path: &str) -> Result<String> {
        // A colon is legal on POSIX. Never treat a Windows alternate
        // stream as a directory entry, or carry this name to local I/O.
        if path.contains(':') {
            let leaf = path.rsplit('/').next().ok_or(PATH_ERROR)?;
            if !self
                .list_literal(parent(path), Some(leaf))?
                .iter()
                .any(|e| !e.is_dir && e.name == leaf)
            {
                return Err(PATH_ERROR.into());
            }
        }
        self.read_text(path)
    }

    fn read_text(&mut self, path: &str) -> Result<String> {
        self.check_directories(parent(path))?;
        let info = self.lstat(path)?;
        if !info.regular() {
            return Err("只支持读取普通文件，不跟随软链接".into());
        }
        let expected = info.size.ok_or("服务器未提供文件大小")?;
        if expected > TEXT_LIMIT as u64 {
            return Err("文本文件不能超过 1 MiB".into());
        }
        let handle = self.handle(OPEN, path)?;
        let mut state = self.request(FSTAT, handle.clone(), ATTRS)?.ok_or(BAD)?;
        let current = state.attrs()?;
        state.end()?;
        if !current.regular() || current.size != Some(expected) {
            return Err("远端文件已变化，请刷新".into());
        }
        let mut data = Vec::with_capacity(expected as usize);
        loop {
            let len = (expected as usize + 1 - data.len()).min(32768);
            let mut body = handle.clone();
            body.extend_from_slice(&(data.len() as u64).to_be_bytes());
            body.extend_from_slice(&(len as u32).to_be_bytes());
            let Some(mut response) = self.request(READ, body, DATA)? else {
                break;
            };
            let block = response.string()?;
            if block.is_empty() || block.len() > len {
                return Err(BAD.into());
            }
            response.end()?;
            if data.len() + block.len() > expected as usize {
                return Err("远端文件已变化，请刷新".into());
            }
            data.extend_from_slice(block);
        }
        self.close_handle(handle)?;
        if data.len() != expected as usize {
            return Err("远端文件已变化，请刷新".into());
        }
        if data.contains(&0) {
            return Err("文件中含有二进制内容".into());
        }
        String::from_utf8(data).map_err(|_| "只支持 UTF-8 文本".into())
    }
}
