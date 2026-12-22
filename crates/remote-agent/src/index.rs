//! Framed per-workspace SSH RPC, intentionally separate from save and install.
//! The client and server each pin the first project and never accept a host
//! or an executable command in a result. One outstanding operation per pipe.
use crate::{
    intel::pool::Pool,
    tags::{self, Mode, Symbol},
};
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
const DATABASE: &str = "缺少 compile_commands.json · Kernel 运行 scripts/clang-tools/gen_compile_commands.py，AOSP 构建设置 SOONG_GEN_COMPDB=1";
const JAVA_PROJECT: &str =
    "缺少 pom.xml、build.gradle 或 .classpath，纯 Android.bp 模块请使用 ctags";
const MAX_TEXT: usize = 1024 * 1024;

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
fn semantic_tools(
    target: Provider,
    db: bool,
    metadata: bool,
    mut resolve: impl FnMut(Tool) -> Result<PathBuf, String>,
) -> Result<(PathBuf, Option<PathBuf>), String> {
    match target {
        Provider::Clangd if !db => Err(DATABASE.into()),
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
        && s.split('/')
            .all(|seg| !matches!(seg, "out" | "build" | "prebuilts" | "node_modules"))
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
    Probe,
    Build(String),
    Outline(String),
    Fuzzy(String),
    Definition {
        file: String,
        symbol: String,
        doc: Option<Document>,
    },
}
impl Action {
    fn git_only(&self) -> bool {
        matches!(self, Self::Git(_) | Self::GitAt { .. })
    }
    fn accepts_paths(&self, paths: &Paths) -> bool {
        if self.git_only() {
            *paths == Paths::default()
        } else {
            paths.valid()
        }
    }
    fn valid(&self) -> bool {
        match self {
            Self::Git(query) => query.valid(),
            Self::GitAt { target, query } => target.valid() && query.valid(),
            Self::Probe => true,
            Self::Build(m) => valid_module(m),
            Self::Outline(file) => relative(file),
            Self::Fuzzy(q) => !q.trim().is_empty() && q.len() <= 256 && printable(q),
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
            Self::Probe | Self::Definition { .. } => 45,
            _ => 18,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Matches {
    pub source: Provider,
    pub note: String,
    pub items: Vec<Symbol>,
}
#[derive(Debug, Serialize, Deserialize)]
pub enum ResultSet {
    Git(crate::git::Reply),
    GitAt {
        repo: String,
        reply: crate::git::Reply,
    },
    Probe(Box<Report>),
    Built(String),
    Matches(Matches),
}
fn short(s: &str) -> bool {
    printable(s) && s.len() <= 1024
}
fn valid_reply(action: &Action, result: &ResultSet) -> bool {
    match (action, result) {
        (Action::Git(query), ResultSet::Git(reply)) => reply.valid_for(query),
        (Action::GitAt { target, query }, ResultSet::GitAt { repo, reply }) => {
            target.accepts(repo) && reply.valid_for(query)
        }
        (Action::Probe, ResultSet::Probe(report)) => report.valid(),
        (Action::Build(_), ResultSet::Built(s)) => short(s),
        (
            Action::Outline(_) | Action::Definition { .. } | Action::Fuzzy(_),
            ResultSet::Matches(m),
        ) => {
            let allowed = match action {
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
impl Request {
    fn bind(&self, binding: &mut Option<(Scope, bool)>) -> bool {
        // A Git-only pipe cannot be repurposed to launch language tools.
        let git_only = self.action.git_only();
        let (scope, git) = binding.get_or_insert_with(|| (self.scope.clone(), git_only));
        scope == &self.scope && *git == git_only
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    version: u8,
    id: u64,
    result: Result<ResultSet, String>,
}

struct Link {
    process: ToolProcess,
    project: ProjectRoot,
    paths: Paths,
    git_only: bool,
    last: Instant,
}
#[derive(Default)]
pub struct Client {
    link: Option<Link>,
    id: u64,
}
impl Client {
    pub fn reset(&mut self) {
        self.link = None;
    }
    pub fn request(
        &mut self,
        project: &ProjectRoot,
        paths: &Paths,
        action: Action,
        cancel: impl Fn() -> bool,
    ) -> Result<ResultSet, String> {
        let spec =
            forge_remote::agent_command(project.host(), forge_remote::AgentOperation::Index)?;
        let mut command = Command::new(spec.program);
        command.args(spec.args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        if !action.valid() || !action.accepts_paths(paths) {
            return Err(INVALID.into());
        }
        if cancel() {
            return Err("已取消".into());
        }
        let git_only = action.git_only();
        if self.link.as_ref().is_some_and(|l| {
            &l.project != project
                || &l.paths != paths
                || l.git_only != git_only
                || l.last.elapsed() >= Duration::from_secs(85)
        }) {
            self.reset();
        }
        let deadline = Instant::now() + Duration::from_secs(action.seconds());
        self.id = self.id.wrapping_add(1);
        let req = Request {
            version: VERSION,
            id: self.id,
            scope: Scope {
                login: project.login().into(),
                root: project.physical().into(),
                paths: paths.clone(),
            },
            action,
        };
        let bytes = serde_json::to_vec(&req).map_err(|_| INVALID)?;
        if bytes.len() > forge_tools::transport::MAX_FRAME {
            return Err("当前快照超出传输上限，未发送".into());
        }
        let mut link = match self.link.take() {
            Some(l) => l,
            None => Link {
                process: ToolProcess::spawn(&mut command).map_err(|_| OFFLINE)?,
                project: project.clone(),
                paths: paths.clone(),
                git_only,
                last: Instant::now(),
            },
        };
        link.process.send(bytes).map_err(|_| OFFLINE)?;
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
                Err(_) => return Err(OFFLINE.into()),
            }
        };
        if raw.len() > 1024 * 1024 {
            return Err(INVALID.into());
        }
        let reply: Response = serde_json::from_slice(&raw).map_err(|_| INVALID)?;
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
        self.link = Some(link);
        reply.result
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
        cancel: &impl Fn() -> bool,
    ) -> Result<Matches, String> {
        let root = Path::new(&s.root);
        let source = preferred(file);
        let db = ordinary(&root.join("compile_commands.json"));
        let metadata = ["pom.xml", "build.gradle", ".classpath"]
            .iter()
            .any(|f| ordinary(&root.join(f)));
        let doc = doc.ok_or("当前文档超过 1 MiB 或未提供全文")?;
        let target = root.join(file);
        if !ordinary(&target) || !valid_project_target(&target.to_string_lossy()) {
            return Err("文档不在可信工程内".into());
        }
        let (server, java) = semantic_tools(source, db, metadata, |tool| self.tool(s, tool))?;
        let hits = self.pool.definition(
            root,
            file,
            &server,
            java.as_deref(),
            &doc.text,
            doc.row,
            doc.col,
            cancel,
        )?;
        if hits.is_empty() {
            return Err(format!("{} 没有返回定义", source.label()));
        }
        Ok(Matches {
            source,
            note: String::new(),
            items: hits,
        })
    }
    fn run(&mut self, req: &Request, cancel: impl Fn() -> bool) -> Result<ResultSet, String> {
        let s = &req.scope;
        let root = Path::new(&s.root);
        if req.version != VERSION || !req.action.valid() || !req.action.accepts_paths(&s.paths) {
            return Err(INVALID.into());
        }
        authorize(s)?;
        let mut note = String::new();
        let (mode, q) = match &req.action {
            Action::GitAt { target, query } => {
                return crate::git::scoped(root, target, query, cancel)
                    .map(|(repo, reply)| ResultSet::GitAt { repo, reply });
            }
            Action::Git(query) => {
                return crate::git::local(root, query, cancel).map(ResultSet::Git);
            }
            Action::Probe => {
                *self = Self::default();
                return Ok(ResultSet::Probe(Box::new(toolchain::probe(
                    Path::new(&s.login),
                    root,
                    &s.paths,
                ))));
            }
            Action::Build(module) => {
                let path = self.tool(s, Tool::Ctags)?;
                return tags::build(root, module, &path, cancel).map(ResultSet::Built);
            }
            Action::Definition { file, symbol, doc } => {
                if preferred(file) != Provider::Ctags {
                    match self.semantic(s, file, doc.as_ref(), &cancel) {
                        Ok(matches) => return Ok(ResultSet::Matches(matches)),
                        Err(e) => note = e,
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
        let items = tags::query(root, mode, q, cancel).map_err(|e| {
            if note.is_empty() {
                e
            } else {
                format!("{note} · {e}")
            }
        })?;
        Ok(ResultSet::Matches(Matches {
            source: Provider::Ctags,
            note,
            items,
        }))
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
            Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() < Duration::from_secs(100) => {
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
        let response = Response {
            version: VERSION,
            id: req.id,
            result,
        };
        write_frame(&mut io::stdout().lock(), &serde_json::to_vec(&response)?)?;
        last = Instant::now();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
