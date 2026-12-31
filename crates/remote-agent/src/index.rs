//! Framed per-workspace SSH RPC, intentionally separate from save and install.
//! The client and server each pin the first project and never accept a host
//! or an executable command in a result. One outstanding operation per pipe.
pub(crate) use crate::tags::Symbol;
use crate::{
    intel::pool::Pool,
    tags::{self, Mode},
};
pub use forge_remote::index_error::{ErrorCode, IndexError};
use forge_remote::{
    browser::{ProjectRoot, valid_project_binding, valid_project_target},
    toolchain::{self, Paths, Report, Tool, printable},
};
use forge_tools::transport::{ToolProcess, read_frame, write_frame};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const VERSION: u8 = 2;
const INVALID: &str = "索引请求或响应无效，请检查代理版本、项目路径和输入";
const OFFLINE: &str = "索引代理不可用，请核对 SSH 公钥、主机密钥与 ~/.local/bin/forge-remote-agent（需 --index-stdio）";
#[cfg(test)]
const DATABASE: &str = "缺少 compile_commands.json：请放在项目根或当前文件所属子工程根目录（如 kernel-5.10）；内核运行 scripts/clang-tools/gen_compile_commands.py，AOSP 构建设置 SOONG_GEN_COMPDB=1";
const JAVA_PROJECT: &str =
    "缺少 pom.xml、build.gradle 或 .classpath，纯 Android.bp 模块请使用 ctags";
const MAX_TEXT: usize = 1024 * 1024;
mod navigation;
pub use navigation::{Navigation, RenamePlan};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    Clangd,
    Jdtls,
    Ctags,
}
impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clangd => "clangd",
            Self::Jdtls => "jdtls",
            Self::Ctags => "ctags",
        }
    }
}
pub fn preferred(file: &str) -> Provider {
    match file
        .rsplit_once('.')
        .map(|(_, s)| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("c" | "h" | "cc" | "cpp" | "hpp" | "cxx" | "hh" | "hxx") => Provider::Clangd,
        Some("java" | "kt" | "kts") => Provider::Jdtls,
        _ => Provider::Ctags,
    }
}
/// Some users have a custom Java server with Kotlin support for F12. The
/// bundled Eclipse JDT LS supplies advanced semantic edits for Java only.
pub fn supports_navigation(file: &str) -> bool {
    match preferred(file) {
        Provider::Clangd => true,
        Provider::Jdtls => file
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("java")),
        Provider::Ctags => false,
    }
}

fn semantic_tools(
    target: Provider,
    _db: bool,
    metadata: bool,
    mut resolve: impl FnMut(Tool) -> Result<PathBuf, String>,
) -> Result<(PathBuf, Option<PathBuf>), IndexError> {
    match target {
        Provider::Clangd => Ok((resolve(Tool::Clangd)?, None)),
        Provider::Jdtls if !metadata => Err(JAVA_PROJECT.into()),
        Provider::Jdtls => {
            let java = resolve(Tool::Java)?;
            let home = java
                .parent()
                .and_then(Path::parent)
                .ok_or("JDK 路径无效")?
                .to_owned();
            Ok((resolve(Tool::Jdtls)?, Some(home)))
        }
        Provider::Ctags => Err(INVALID.into()),
    }
}
pub(crate) fn relative(s: &str) -> bool {
    !s.starts_with('/')
        && s.len() <= 1024
        && printable(s)
        && !s.contains('\\')
        && s.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.contains(':')
                && forge_project::public_name(part)
                && part.trim() == part
        })
}
pub fn valid_module(s: &str) -> bool {
    relative(s)
        && s.split('/').all(|seg| {
            !matches!(
                seg,
                "out"
                    | "out_sys"
                    | "out_vnd"
                    | "out_hal"
                    | "out_krn"
                    | "build"
                    | "prebuilts"
                    | "node_modules"
            )
        })
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub text: String,
    pub row: usize,
    pub col: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Git(crate::git::Query),
    GitAt {
        target: crate::git::Target,
        query: crate::git::Query,
    },
    GitInspect {
        cwd: String,
    },
    GitWithLink {
        target: crate::git::Target,
        query: crate::git::Query,
        link: crate::git::External,
    },
    Probe,
    // Legacy clients reject new fields in Hints. Only a paired desktop
    // requests the richer project report.
    ProbeProject,
    // Only relative to an independently verified SFTP project. Empty is
    // that exact project, never the login directory or its parent.
    TextSearch {
        dir: String,
        query: String,
    },
    Build(String),
    Outline(String),
    Fuzzy(String),
    Navigate {
        file: String,
        doc: Document,
        operation: Navigation,
    },
    Definition {
        file: String,
        symbol: String,
        doc: Option<Document>,
    },
}
impl Action {
    fn git_only(&self) -> bool {
        matches!(
            self,
            Self::Git(_) | Self::GitAt { .. } | Self::GitInspect { .. } | Self::GitWithLink { .. }
        )
    }
    fn accepts_paths(&self, paths: &Paths) -> bool {
        if self.git_only() || matches!(self, Self::TextSearch { .. }) {
            *paths == Paths::default()
        } else {
            paths.valid()
        }
    }
    fn valid_in(&self, scope: &Scope) -> bool {
        self.valid()
            && self.accepts_paths(&scope.paths)
            && match self {
                Self::GitWithLink { link, .. } => link.bound_to(&scope.root, &scope.login),
                _ => true,
            }
    }
    fn valid(&self) -> bool {
        match self {
            Self::Git(query) => query.valid(),
            Self::GitAt { target, query } => target.valid() && query.valid(),
            Self::GitInspect { cwd } => inspection(cwd).valid(),
            Self::GitWithLink {
                target,
                query,
                link,
            } => link.valid_for(target) && query.valid(),
            Self::Probe | Self::ProbeProject => true,
            Self::TextSearch { dir, query } => {
                (dir.is_empty() || (relative(dir) && crate::visible_path(dir)))
                    && !query.trim().is_empty()
                    && query.len() <= 256
                    && !query.chars().any(crate::forbidden)
            }
            Self::Build(m) => valid_module(m),
            Self::Outline(file) => relative(file),
            Self::Fuzzy(q) => !q.trim().is_empty() && q.len() <= 256 && printable(q),
            Self::Navigate {
                file,
                doc,
                operation,
            } => {
                relative(file)
                    && supports_navigation(file)
                    && doc.text.len() <= MAX_TEXT
                    && !forge_project::binary_or_private(doc.text.as_bytes())
                    && doc.row <= MAX_TEXT
                    && doc.col <= MAX_TEXT
                    && operation.valid()
            }
            Self::Definition { file, symbol, doc } => {
                relative(file)
                    && !symbol.trim().is_empty()
                    && symbol.len() <= 256
                    && printable(symbol)
                    && doc.as_ref().is_none_or(|d| {
                        preferred(file) != Provider::Ctags
                            && d.text.len() <= MAX_TEXT
                            && !forge_project::binary_or_private(d.text.as_bytes())
                            && d.row <= MAX_TEXT
                            && d.col <= MAX_TEXT
                    })
            }
        }
    }
    fn seconds(&self) -> u64 {
        match self {
            Self::Build(_) => 150,
            Self::TextSearch { .. } => 30,
            Self::Probe | Self::ProbeProject | Self::Definition { .. } | Self::Navigate { .. } => {
                45
            }
            _ => 18,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Matches {
    pub source: Provider,
    pub note: String,
    /// Why a definition lookup fell back from a language server to Ctags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<ErrorCode>,
    pub items: Vec<Symbol>,
}
#[derive(Debug, Serialize, Deserialize)]
pub enum ResultSet {
    Git(crate::git::Reply),
    GitAt {
        repo: String,
        reply: crate::git::Reply,
    },
    GitLink(crate::git::External),
    Probe(Box<Report>),
    TextSearch(crate::Report),
    Built(String),
    Matches(Matches),
    Rename(RenamePlan),
}
fn inspection(cwd: &str) -> crate::git::Target {
    crate::git::Target {
        cwd: cwd.into(),
        ..Default::default()
    }
}
fn short(s: &str) -> bool {
    printable(s) && s.len() <= 1024
}
fn clamp_message(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(1024));
    for ch in s.chars() {
        let mapped = match ch {
            '\n' | '\r' | '\t' => ' ',
            c if c.is_control() => continue,
            c => c,
        };
        if out.len() + mapped.len_utf8() > 1024 {
            break;
        }
        out.push(mapped);
    }
    let trimmed = out.trim();
    if printable(trimmed) {
        return trimmed.to_owned();
    }
    let mut safe = String::with_capacity(trimmed.len());
    let mut buf = [0u8; 4];
    for ch in trimmed.chars() {
        let encoded = ch.encode_utf8(&mut buf);
        if printable(encoded) {
            if safe.len() + encoded.len() > 1024 {
                break;
            }
            safe.push(ch);
        }
    }
    safe
}
/// Validate even recorded responses against the precise operation and snapshot.
pub fn valid_reply(action: &Action, result: &ResultSet) -> bool {
    match (action, result) {
        (Action::Git(query), ResultSet::Git(reply)) => reply.valid_for(query),
        (Action::GitAt { target, query }, ResultSet::GitAt { repo, reply }) => {
            target.accepts(repo) && reply.valid_for(query)
        }
        (Action::GitInspect { cwd }, ResultSet::GitLink(link)) => link.valid_for(&inspection(cwd)),
        (
            Action::GitWithLink {
                target,
                query,
                link,
            },
            ResultSet::GitAt { repo, reply },
        ) => repo == &link.repo && link.valid_for(target) && reply.valid_for(query),
        (Action::Probe, ResultSet::Probe(report)) => report.valid(),
        (Action::ProbeProject, ResultSet::Probe(report)) => {
            report.valid() && report.hints.java_project.is_some()
        }
        (Action::TextSearch { dir, .. }, ResultSet::TextSearch(report)) => {
            action.valid() && crate::valid_hits(dir, report)
        }
        (Action::Build(_), ResultSet::Built(s)) => short(s),
        (
            Action::Navigate {
                operation: Navigation::Rename(new),
                doc,
                ..
            },
            ResultSet::Rename(plan),
        ) => plan.new == *new && plan.valid(doc),
        (
            Action::Outline(_)
            | Action::Definition { .. }
            | Action::Fuzzy(_)
            | Action::Navigate { .. },
            ResultSet::Matches(m),
        ) => {
            let allowed = match action {
                Action::Navigate {
                    operation: Navigation::Rename(_),
                    ..
                } => return false,
                Action::Navigate { file, .. } if m.source == preferred(file) => m.source,
                Action::Navigate { .. } => return false,
                Action::Definition { file, .. } => preferred(file),
                _ => Provider::Ctags,
            };
            (m.source == allowed || m.source == Provider::Ctags)
                && short(&m.note)
                && m.items.len() <= 100
                && m.items.iter().all(|s| {
                    relative(&s.path)
                        && s.name.len() <= 256
                        && printable(&s.name)
                        && s.signature.len() <= 512
                        && printable(&s.signature)
                        && (1..=1_048_576).contains(&s.line)
                        && match action {
                            Action::Outline(f) => s.path == *f,
                            Action::Definition { symbol, .. } if m.source == Provider::Ctags => {
                                s.name == *symbol
                            }
                            _ => true,
                        }
                })
        }
        _ => false,
    }
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    login: String,
    root: String,
    paths: Paths,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    id: u64,
    scope: Scope,
    action: Action,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PipeKind {
    Git,
    Index,
    Search,
}
impl Request {
    fn bind(&self, binding: &mut Option<(Scope, PipeKind)>) -> bool {
        // Neither a Git nor a one-shot text pipe can launch language tools.
        let kind = match self.action {
            Action::TextSearch { .. } => PipeKind::Search,
            _ if self.action.git_only() => PipeKind::Git,
            _ => PipeKind::Index,
        };
        let (scope, bound) = binding.get_or_insert_with(|| (self.scope.clone(), kind));
        scope == &self.scope && *bound == kind
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    version: u8,
    id: u64,
    result: Result<ResultSet, String>,
    // Older v2 agents have only a string. Never infer a write action from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<ErrorCode>,
}

impl Response {
    fn from_result(id: u64, result: Result<ResultSet, IndexError>) -> Self {
        Self {
            version: VERSION,
            id,
            code: result
                .as_ref()
                .err()
                .map(|e| e.code)
                .filter(|code| *code != ErrorCode::Other),
            result: result.map_err(|e| clamp_message(&e.message)),
        }
    }
    fn into_result(self) -> Result<ResultSet, IndexError> {
        self.result
            .map_err(|message| IndexError::new(self.code.unwrap_or_default(), message))
    }
}

// Retire connections before the server's 100-second idle close. Otherwise
// the first request after a pause looks like an agent or permission error.
const SERVER_IDLE: Duration = Duration::from_secs(100);
const CLIENT_IDLE: Duration = Duration::from_secs(90);

struct Wire {
    #[cfg(not(test))]
    inner: ToolProcess,
    #[cfg(test)]
    inner: TestWire,
}

#[cfg(test)]
enum TestWire {
    Process(ToolProcess),
    Pipe(
        mpsc::SyncSender<Vec<u8>>,
        mpsc::Receiver<io::Result<Vec<u8>>>,
    ),
}

impl Wire {
    fn from_process(proc: ToolProcess) -> Self {
        Self {
            #[cfg(not(test))]
            inner: proc,
            #[cfg(test)]
            inner: TestWire::Process(proc),
        }
    }
    fn send(&self, bytes: Vec<u8>) -> io::Result<()> {
        #[cfg(not(test))]
        {
            self.inner.send(bytes)
        }
        #[cfg(test)]
        match &self.inner {
            TestWire::Process(p) => p.send(bytes),
            TestWire::Pipe(tx, _) => tx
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
            TestWire::Process(p) => p.recv(timeout),
            TestWire::Pipe(_, rx) => match rx.recv_timeout(timeout) {
                Ok(res) => res,
                Err(mpsc::RecvTimeoutError::Timeout) => Err(io::ErrorKind::TimedOut.into()),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    Err(io::ErrorKind::UnexpectedEof.into())
                }
            },
        }
    }
}

struct Link {
    process: Wire,
    host: String,
    scope: Scope,
    last: Instant,
}
/// Separate read-only Git and semantic/index pipes so Git Graph or CWD follow
/// never evicts a warm `clangd` / `jdtls` language pool on the remote host.
#[derive(Default)]
pub struct Client {
    index_link: Option<Link>,
    git_link: Option<Link>,
    id: u64,
}
impl Client {
    pub fn reset(&mut self) {
        self.index_link = None;
        self.git_link = None;
    }
    pub fn request(
        &mut self,
        project: &ProjectRoot,
        paths: &Paths,
        action: Action,
        cancel: impl Fn() -> bool,
    ) -> Result<ResultSet, String> {
        self.request_detailed(project, paths, action, cancel)
            .map_err(|e| e.message)
    }
    pub fn request_detailed(
        &mut self,
        project: &ProjectRoot,
        paths: &Paths,
        action: Action,
        cancel: impl Fn() -> bool,
    ) -> Result<ResultSet, IndexError> {
        let spec =
            forge_remote::agent_command(project.host(), forge_remote::AgentOperation::Index)?;
        let scope = Scope {
            login: project.login().into(),
            root: project.physical().into(),
            paths: paths.clone(),
        };
        self.request_scoped(project.host(), scope, action, cancel, || {
            if let Some(Ok(proc)) = forge_remote::native_ssh::open_exec_tool(
                project.host(),
                spec.args.last().ok_or(INVALID)?,
                Duration::from_secs(8),
            ) {
                return Ok(Wire::from_process(proc));
            }
            let mut command = Command::new(&spec.program);
            command.args(&spec.args);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            ToolProcess::spawn(&mut command)
                .map(Wire::from_process)
                .map_err(|_| IndexError::new(ErrorCode::AgentUnavailable, OFFLINE))
        })
    }

    fn request_scoped(
        &mut self,
        host: &str,
        scope: Scope,
        mut action: Action,
        cancel: impl Fn() -> bool,
        spawn: impl FnOnce() -> Result<Wire, IndexError>,
    ) -> Result<ResultSet, IndexError> {
        if let Action::GitWithLink { link, .. } = &mut action
            && !link.take_host(host)
        {
            return Err(INVALID.into());
        }
        if !action.valid_in(&scope) {
            return Err(INVALID.into());
        }
        if cancel() {
            return Err("已取消".into());
        }
        let mut one_shot = None;
        let slot = if matches!(action, Action::TextSearch { .. }) {
            &mut one_shot
        } else if action.git_only() {
            &mut self.git_link
        } else {
            &mut self.index_link
        };
        if slot
            .as_ref()
            .is_some_and(|l| l.host != host || l.scope != scope || l.last.elapsed() >= CLIENT_IDLE)
        {
            *slot = None;
        }
        let deadline = Instant::now() + Duration::from_secs(action.seconds());
        self.id = self.id.wrapping_add(1);
        let req = Request {
            version: VERSION,
            id: self.id,
            scope: scope.clone(),
            action,
        };
        let bytes = serde_json::to_vec(&req).map_err(|_| INVALID)?;
        if bytes.len() > forge_tools::transport::MAX_FRAME {
            return Err("当前快照超出传输上限，未发送".into());
        }
        let mut link = match slot.take() {
            Some(l) => l,
            None => Link {
                process: spawn()?,
                host: host.to_owned(),
                scope,
                last: Instant::now(),
            },
        };
        link.process
            .send(bytes)
            .map_err(|_| IndexError::new(ErrorCode::AgentUnavailable, OFFLINE))?;
        let raw = loop {
            if cancel() {
                return Err("已取消".into());
            }
            if Instant::now() >= deadline {
                return Err("索引代理响应超时，请缩小模块范围或检查工具".into());
            }
            match link.process.recv(Duration::from_millis(50)) {
                Ok(raw) => break raw,
                Err(e) if e.kind() == io::ErrorKind::TimedOut => {}
                Err(_) => return Err(IndexError::new(ErrorCode::AgentUnavailable, OFFLINE)),
            }
        };
        if raw.len() > 1024 * 1024 {
            return Err(INVALID.into());
        }
        let mut reply: Response = serde_json::from_slice(&raw).map_err(|_| INVALID)?;
        if let Ok(ResultSet::GitLink(candidate)) = &mut reply.result {
            if !candidate.bound_to(&req.scope.root, &req.scope.login) {
                return Err(INVALID.into());
            }
            candidate.pin_host(host);
        }
        if reply.version != VERSION
            || reply.id != self.id
            || match &reply.result {
                Ok(set) => !valid_reply(&req.action, set),
                Err(e) => !short(e),
            }
        {
            return Err(INVALID.into());
        }
        link.last = Instant::now();
        *slot = Some(link);
        reply.into_result()
    }
}

fn ordinary(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && path.canonicalize().is_ok_and(|p| p == path)
}
fn authorize(s: &Scope) -> Result<(), String> {
    if !cfg!(target_os = "linux") || !matches!(std::env::consts::ARCH, "x86_64" | "aarch64") {
        return Err("索引代理仅支持 Linux x86_64 / aarch64".into());
    }
    #[cfg(target_os = "linux")]
    if rustix::process::geteuid().is_root()
        || rustix::process::geteuid() != rustix::process::getuid()
    {
        return Err("请使用非 root 账号".into());
    }
    let root = Path::new(&s.root);
    let home = Path::new(&s.login);
    if !s.paths.valid()
        || !valid_project_binding(&s.root, &s.login)
        || s.login == "/"
        || std::env::var_os("HOME").map(PathBuf::from).as_deref() != Some(home)
        || std::env::current_dir().ok().as_deref() != Some(home)
        || !root.is_dir()
        || root.canonicalize().ok().as_deref() != Some(root)
    {
        return Err("SSH 登录目录、工具路径或项目物理路径无效，请重新确认项目".into());
    }
    Ok(())
}
#[derive(Default)]
struct Server {
    pool: Pool,
    // Cache only the active workspace's resolutions. Probing refreshes
    // them. Missing tools never cause unrelated tools to be run.
    resolved: std::collections::BTreeMap<&'static str, toolchain::Found>,
}
impl Server {
    fn tool(&mut self, s: &Scope, t: Tool) -> Result<PathBuf, String> {
        if let Some(found) = self.resolved.get(t.name())
            && toolchain::still_trusted(t, Path::new(&s.root), found)
        {
            return Ok(PathBuf::from(&found.path));
        }
        let found = toolchain::resolve(t, Path::new(&s.login), Path::new(&s.root), &s.paths)
            .found
            .map_err(|e| format!("{} · {e}", t.label()))?;
        let p = PathBuf::from(&found.path);
        self.resolved.insert(t.name(), found);
        Ok(p)
    }
    fn semantic(
        &mut self,
        s: &Scope,
        file: &str,
        doc: Option<&Document>,
        operation: Option<&Navigation>,
        cancel: &impl Fn() -> bool,
    ) -> Result<ResultSet, IndexError> {
        let root = Path::new(&s.root);
        let source = preferred(file);
        let metadata = ["pom.xml", "build.gradle", ".classpath"]
            .iter()
            .any(|f| ordinary(&root.join(f)));
        let doc = doc.ok_or("当前文档超过 1 MiB 或未提供全文")?;
        let target = root.join(file);
        if !ordinary(&target) || !valid_project_target(&target.to_string_lossy()) {
            return Err("文档不在可信工程内".into());
        }
        let db = crate::intel::pool::has_database(root, file);
        let (server, java) = semantic_tools(source, db, metadata, |tool| self.tool(s, tool))?;
        let outcome = self.pool.navigate(
            root,
            file,
            &server,
            java.as_deref(),
            &doc.text,
            doc.row,
            doc.col,
            operation,
            cancel,
        )?;
        let (hits, synthetic) = match outcome {
            crate::intel::pool::Outcome::Hits(hits, synthetic) => (hits, synthetic),
            crate::intel::pool::Outcome::Rename(plan) => return Ok(ResultSet::Rename(plan)),
        };
        if hits.is_empty() {
            if source == Provider::Clangd && (synthetic || !db) {
                if db && synthetic {
                    return Err(IndexError::new(
                        ErrorCode::CompileEntryMissing,
                        format!(
                            "{} 未找到项目内的{}（compile_commands.json 存在但缺少当前文件编译项，已尝试推断参数）",
                            source.label(),
                            operation.map_or("定义", Navigation::label)
                        ),
                    ));
                }
                return Err(IndexError::new(
                    ErrorCode::DatabaseMissing,
                    format!(
                        "{}（已尝试无编译库推断，跨模块符号仍需完整编译库）",
                        crate::intel::pool::diagnose_database(root, file)
                    ),
                ));
            }
            return Err(format!(
                "{} 未找到项目内的{}",
                source.label(),
                operation.map_or("定义", Navigation::label)
            )
            .into());
        }
        if synthetic {
            return Ok(ResultSet::Matches(Matches {
                source: Provider::Clangd,
                fallback: None,
                note: if db {
                    "自动推断编译参数（compile_commands.json 缺少当前文件编译项）".into()
                } else {
                    "自动推断编译参数（未找到 compile_commands.json）".into()
                },
                items: hits,
            }));
        }
        Ok(ResultSet::Matches(Matches {
            source,
            fallback: None,
            note: operation.map_or_else(String::new, |op| op.label().to_owned()),
            items: hits,
        }))
    }
    fn run(&mut self, req: &Request, cancel: impl Fn() -> bool) -> Result<ResultSet, IndexError> {
        let s = &req.scope;
        let root = Path::new(&s.root);
        if req.version != VERSION || !req.action.valid_in(s) {
            return Err(INVALID.into());
        }
        authorize(s)?;
        let mut fallback = None;
        let mut java_fast_path_ran = false;
        let (mode, q) = match &req.action {
            Action::GitAt { target, query } => {
                return crate::git::scoped(root, target, query, cancel)
                    .map(|(repo, reply)| ResultSet::GitAt { repo, reply })
                    .map_err(Into::into);
            }
            Action::GitInspect { cwd } => {
                if cancel() {
                    return Err("Git 查询已取消".into());
                }
                return crate::git::inspect(root, &s.login, &inspection(cwd))
                    .map(ResultSet::GitLink)
                    .map_err(Into::into);
            }
            Action::GitWithLink {
                target,
                query,
                link,
            } => {
                return crate::git::run(root, target, query, Some(link), cancel)
                    .map(|(repo, reply)| ResultSet::GitAt { repo, reply })
                    .map_err(Into::into);
            }
            Action::Git(query) => {
                return crate::git::local(root, query, cancel)
                    .map(ResultSet::Git)
                    .map_err(Into::into);
            }
            Action::Probe | Action::ProbeProject => {
                // Refresh discovered tool locations without tearing down a warm
                // clangd/jdtls session whose binary and compile database match.
                self.resolved.clear();
                let mut report = toolchain::probe(Path::new(&s.login), root, &s.paths);
                for tool in Tool::ALL {
                    if let Ok(found) = &report.get(tool).found {
                        self.resolved.insert(tool.name(), found.clone());
                    }
                }
                if matches!(req.action, Action::Probe) {
                    report.hints.java_project = None;
                }
                return Ok(ResultSet::Probe(Box::new(report)));
            }
            Action::TextSearch { dir, query } => {
                return crate::scan::project(root, dir, query, cancel)
                    .map(ResultSet::TextSearch)
                    .map_err(|failure| match failure {
                        crate::Failure::Cancelled => "搜索已取消".into(),
                        _ => "项目目录不可访问、超限或已变化，请选择更小的普通目录".into(),
                    });
            }
            Action::Build(module) => {
                let path = self.tool(s, Tool::Ctags)?;
                return tags::build(root, module, &path, cancel)
                    .map(ResultSet::Built)
                    .map_err(Into::into);
            }
            Action::Navigate {
                file,
                doc,
                operation,
            } => {
                return self.semantic(s, file, Some(doc), Some(operation), &cancel);
            }
            Action::Definition { file, symbol, doc } => {
                let provider = preferred(file);
                if provider == Provider::Clangd
                    && !crate::intel::pool::has_database(root, file)
                    && let Some(doc) = doc.as_ref()
                {
                    if let Ok(items) = tags::query(root, Mode::Definition, symbol, &cancel)
                        && !items.is_empty()
                    {
                        return Ok(ResultSet::Matches(Matches {
                            source: Provider::Ctags,
                            fallback: Some(ErrorCode::DatabaseMissing),
                            note: "未找到 compile_commands.json，已优先使用 ctags 索引".into(),
                            items,
                        }));
                    }
                    if !cancel() {
                        let items = crate::intel::fallback::find_definition(
                            root,
                            &root.join(file),
                            &doc.text,
                            symbol,
                            &cancel,
                        );
                        if !items.is_empty() {
                            return Ok(ResultSet::Matches(Matches {
                                source: Provider::Clangd,
                                fallback: None,
                                note: "已按头文件与模块源码快速定位（免 compile_commands.json）"
                                    .into(),
                                items,
                            }));
                        }
                    }
                }
                if provider != Provider::Ctags {
                    if provider == Provider::Clangd
                        && let Some(doc) = doc.as_ref()
                        && let Some(jni) = crate::intel::java::dispatch::try_fast_navigate(
                            root, file, &doc.text, doc.row, doc.col, symbol, &cancel,
                        )
                    {
                        return Ok(ResultSet::Matches(jni));
                    }
                    match self.semantic(s, file, doc.as_ref(), None, &cancel) {
                        Ok(result) => return Ok(result),
                        Err(e) => {
                            if provider == Provider::Jdtls
                                && let Some(doc) = doc.as_ref()
                            {
                                java_fast_path_ran = true;
                                if let Some(fast) = crate::intel::java::dispatch::try_fast_navigate(
                                    root, file, &doc.text, doc.row, doc.col, symbol, &cancel,
                                ) {
                                    return Ok(ResultSet::Matches(fast));
                                }
                            }
                            fallback = Some(e);
                        }
                    }
                }
                (Mode::Definition, symbol)
            }
            Action::Outline(path) => (Mode::Outline, path),
            Action::Fuzzy(q) => (Mode::Fuzzy, q),
        };
        if cancel() {
            return Err("查询已取消".into());
        }
        match tags::query(root, mode, q, &cancel) {
            Ok(items) if !items.is_empty() => Ok(ResultSet::Matches(Matches {
                source: Provider::Ctags,
                fallback: fallback.as_ref().map(|e| e.code),
                note: fallback.map(|e| e.message).unwrap_or_default(),
                items,
            })),
            ctags_result => {
                if let Action::Definition {
                    file,
                    symbol,
                    doc: Some(doc),
                } = &req.action
                    && preferred(file) == Provider::Clangd
                    && !cancel()
                {
                    let items = crate::intel::fallback::find_definition(
                        root,
                        &root.join(file),
                        &doc.text,
                        symbol,
                        &cancel,
                    );
                    if !items.is_empty() {
                        return Ok(ResultSet::Matches(Matches {
                            source: Provider::Clangd,
                            fallback: None,
                            note: "已按头文件与模块源码定位（免 compile_commands.json）".into(),
                            items,
                        }));
                    }
                }
                let items = ctags_result.map_err(|e| match &fallback {
                    Some(reason) => {
                        let code = if e.contains("没有 ctags 索引") {
                            reason.code
                        } else {
                            ErrorCode::Other
                        };
                        IndexError::new(code, clamp_message(&format!("{reason} · {e}")))
                    }
                    None => IndexError::new(ErrorCode::Other, clamp_message(&e)),
                })?;
                if java_fast_path_ran && items.is_empty() {
                    let note = fallback.map_or_else(
                        || "Java/Kotlin 快速定位未找到匹配定义，且无可用的 ctags 索引符号".into(),
                        |reason| {
                            format!(
                                "{}；Java/Kotlin 快速定位与 ctags 均未找到匹配定义",
                                reason.message
                            )
                        },
                    );
                    return Ok(ResultSet::Matches(Matches {
                        source: Provider::Jdtls,
                        fallback: None,
                        note: clamp_message(&note),
                        items,
                    }));
                }
                Ok(ResultSet::Matches(Matches {
                    source: Provider::Ctags,
                    fallback: fallback.as_ref().map(|e| e.code),
                    note: fallback.map(|e| clamp_message(&e.message)).unwrap_or_default(),
                    items,
                }))
            }
        }
    }
}

pub fn serve() -> io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let done = Arc::new(AtomicBool::new(false));
    let closed = done.clone();
    std::thread::Builder::new()
        .name("index-input".into())
        .spawn(move || {
            let mut input = io::stdin().lock();
            while let Ok(raw) = read_frame(&mut input) {
                if tx.try_send(raw).is_err() {
                    break;
                }
            }
            closed.store(true, Ordering::Release);
        })?;
    let mut binding = None;
    let mut server = Server::default();
    let mut last = Instant::now();
    loop {
        let bytes = match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(b) => b,
            Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() < SERVER_IDLE => {
                server.pool.reap_idle();
                continue;
            }
            Err(_) => break,
        };
        let req: Request = serde_json::from_slice(&bytes).map_err(|_| io::Error::other(INVALID))?;
        if !req.bind(&mut binding) {
            return Err(io::Error::other(INVALID));
        }
        server.pool.reap_idle();
        let result = server.run(&req, || done.load(Ordering::Acquire));
        let response = Response::from_result(req.id, result);
        write_frame(&mut io::stdout().lock(), &serde_json::to_vec(&response)?)?;
        if matches!(req.action, Action::TextSearch { .. }) {
            break;
        }
        last = Instant::now();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
