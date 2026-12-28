//! Remote Linux tool resolution. Account inventory is passive; only verified
//! projects can supply custom paths or request executable version checks.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Clangd,
    Ctags,
    Jdtls,
    Java,
}
impl Tool {
    pub const ALL: [Self; 4] = [Self::Clangd, Self::Ctags, Self::Jdtls, Self::Java];
    pub fn name(self) -> &'static str {
        match self {
            Self::Clangd => "clangd",
            Self::Ctags => "ctags",
            Self::Jdtls => "jdtls",
            Self::Java => "java",
        }
    }
    pub fn label(self) -> &'static str {
        if self == Self::Java {
            "JAVA_HOME"
        } else {
            self.name()
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paths {
    pub clangd: String,
    pub ctags: String,
    pub jdtls: String,
    pub java_home: String,
}

pub fn printable(s: &str) -> bool {
    !s.chars().any(|c|c.is_control() || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}'))
}
fn absolute(path: &str) -> bool {
    path.len() <= 1024
        && path.starts_with('/')
        && !path.contains('\\')
        && printable(path)
        && path[1..]
            .split('/')
            .all(|s| !matches!(s, "" | "." | "..") && s.trim() == s && s.len() <= 255)
        && !matches!(path.split('/').nth(1), Some("dev" | "proc" | "sys"))
}
impl Paths {
    pub fn entry(&self, t: Tool) -> &str {
        match t {
            Tool::Clangd => &self.clangd,
            Tool::Ctags => &self.ctags,
            Tool::Jdtls => &self.jdtls,
            Tool::Java => &self.java_home,
        }
    }
    pub fn set(&mut self, t: Tool, value: &str) -> Result<(), String> {
        if !value.is_empty() {
            let leaf = value.rsplit('/').next().unwrap_or_default();
            let versioned = leaf
                .strip_prefix(t.name())
                .and_then(|s| s.strip_prefix('-'))
                .is_some_and(|s| {
                    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                });
            if !absolute(value)
                || !(t == Tool::Java
                    || leaf == t.name()
                    || versioned
                    || t == Tool::Ctags && matches!(leaf, "universal-ctags" | "ctags-universal"))
            {
                return Err(format!(
                    "请填写可信的 Linux 绝对路径（{}），留空自动探测",
                    t.label()
                ));
            }
        }
        *match t {
            Tool::Clangd => &mut self.clangd,
            Tool::Ctags => &mut self.ctags,
            Tool::Jdtls => &mut self.jdtls,
            Tool::Java => &mut self.java_home,
        } = value.to_string();
        Ok(())
    }
    pub fn valid(&self) -> bool {
        Tool::ALL
            .iter()
            .all(|&t| Self::default().set(t, self.entry(t)).is_ok())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Custom,
    Project,
    Path,
    Managed,
}
impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Custom => "自定义",
            Self::Project => "工程",
            Self::Path => "系统",
            Self::Managed => "托管",
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Found {
    pub source: Source,
    pub path: String,
    pub version: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub found: Result<Found, String>,
    pub managed: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub arch: String,
    pub tools: [Status; 4],
    pub hints: Hints,
}
impl Report {
    pub fn get(&self, t: Tool) -> &Status {
        &self.tools[t as usize]
    }
    pub fn valid(&self) -> bool {
        matches!(self.arch.as_str(), "x86_64" | "aarch64")
            && self.hints.valid()
            && self.tools.iter().all(|s| {
                s.managed.len() <= 32
                    && s.managed.iter().all(|v| crate::bundle::version_ok(v))
                    && match &s.found {
                        Ok(f) => {
                            absolute(&f.path) && f.version.len() <= 256 && printable(&f.version)
                        }
                        Err(e) => e.len() <= 512 && printable(e),
                    }
            })
    }
}

pub fn classify(t: Tool, ok: bool, text: &str) -> Result<String, String> {
    if text.contains("GLIBC_") && text.contains("not found") {
        return Err("GLIBC 不兼容，请选择静态或较低 glibc 的工具包".into());
    }
    if text.contains("Exec format error") {
        return Err("Exec format error · Linux 架构不匹配".into());
    }
    if !ok {
        return Err(format!("{} 版本自检失败", t.label()));
    }
    let line = text
        .lines()
        .find(|l| match t {
            Tool::Clangd => l.contains("clangd version"),
            Tool::Ctags => l.trim_start().starts_with("Universal Ctags "),
            Tool::Java => l.contains("version \""),
            Tool::Jdtls => false,
        })
        .ok_or_else(|| {
            if t == Tool::Ctags {
                "需要 Universal Ctags，当前为其他版本".to_string()
            } else {
                format!("未识别 {} 版本", t.label())
            }
        })?;
    if !printable(line) {
        return Err("版本输出有不可见字符".into());
    }
    if t == Tool::Java
        && line
            .split_once("version \"")
            .and_then(|(_, tail)| tail.split(['.', '"']).next())
            .and_then(|v| v.parse::<u32>().ok())
            .is_none_or(|major| major < 21)
    {
        return Err("JDT LS 需要 JDK 21 或更高版本，请选择兼容的 JAVA_HOME".into());
    }
    Ok(line.chars().take(64).collect())
}

// Drain both pipes concurrently with fixed output and wall-time budgets.
// An inherited pipe in a failed launcher cannot hang the agent.
fn inspect(t: Tool, path: &Path) -> Result<String, String> {
    if t == Tool::Jdtls {
        return Ok("外置启动器".into());
    }
    let mut probe = Command::new(path);
    if t == Tool::Ctags {
        probe.arg("--options=NONE");
    }
    let mut child = forge_tools::process::ChildGuard::new(
        probe
            .arg(if t == Tool::Java {
                "-version"
            } else {
                "--version"
            })
            .current_dir("/")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.raw_os_error() == Some(8) {
                    "Exec format error · Linux 架构不匹配"
                } else {
                    "无法执行版本自检"
                }
            })?,
    );
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    let read = |pipe: Box<dyn Read + Send>| {
        let tx = tx.clone();
        std::thread::Builder::new()
            .spawn(move || {
                let mut data = Vec::new();
                let _ = pipe.take(8192).read_to_end(&mut data);
                let _ = tx.send(data);
            })
            .map_err(|_| "版本输出读取失败")
    };
    read(Box::new(child.take_stdout().ok_or("无法读取版本输出")?))?;
    read(Box::new(child.take_stderr().ok_or("无法读取版本输出")?))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = child.wait_until(deadline).map_err(|_| "版本自检超时")?;
    let mut text = String::new();
    for _ in 0..2 {
        let bytes = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| "版本输出超时")?;
        text.push_str(&String::from_utf8_lossy(&bytes));
        text.push('\n');
    }
    classify(t, status.success(), &text)
}

const CLANG_DIR: &str = "prebuilts/clang/host/linux-x86";
const JDK_DIR: &str = "prebuilts/jdk";
const MAX_SUGGESTIONS: usize = 4;
const MAX_AOSP_ANCESTORS: usize = 4;

fn is_regular_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && path.canonicalize().is_ok_and(|p| p == path)
}

/// Sort key for AOSP clang directory names (or full `CLANG_DIR/<ver>/bin/clangd`
/// relative paths). Numeric `clang-r<digits>` releases sort above non-numeric
/// names and compare numerically so e.g. `clang-r510928` > `clang-r498229b` >
/// `clang-r450784d` and `clang-r10` > `clang-r9`.
fn clang_dir_sort_key(relative: &str) -> (bool, u64, &str) {
    let dir = relative
        .strip_prefix(CLANG_DIR)
        .and_then(|s| s.strip_prefix('/'))
        .and_then(|s| s.strip_suffix("/bin/clangd"))
        .unwrap_or(relative);
    let rev = dir
        .strip_prefix("clang-r")
        .map(|tail| {
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            &tail[..digits]
        })
        .filter(|d| !d.is_empty())
        .and_then(|d| d.parse::<u64>().ok());
    match rev {
        Some(n) => (true, n, dir),
        None => (false, 0, dir),
    }
}

fn scan_tool_dir(root: &Path, tool: Tool, parent: &str, suffix: &str) -> Vec<String> {
    let dir = root.join(parent);
    let mut paths = Vec::new();
    if dir.canonicalize().is_ok_and(|p| p == dir)
        && let Ok(entries) = fs::read_dir(dir)
    {
        for entry in entries.take(128).flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let relative = format!("{parent}/{name}/{suffix}");
            if !standard_path(tool, &relative) {
                continue;
            }
            let path = root.join(&relative);
            let found = match tool {
                Tool::Clangd => is_regular_non_symlink(&path),
                Tool::Java => {
                    is_regular_non_symlink(&path.join("bin/java"))
                        && is_regular_non_symlink(&path.join("bin/javac"))
                }
                _ => false,
            };
            if found {
                paths.push(relative);
            }
        }
    }
    match tool {
        Tool::Clangd => {
            paths.sort_unstable_by(|a, b| clang_dir_sort_key(b).cmp(&clang_dir_sort_key(a)));
        }
        _ => paths.sort_unstable_by(|a, b| b.cmp(a)),
    }
    paths.truncate(MAX_SUGGESTIONS);
    paths
}

fn allowed_aosp_ancestor(dir: &Path) -> bool {
    use std::path::Component;
    if dir.parent().is_none() {
        return false;
    }
    let mut has_root = false;
    let mut first_normal = None;
    for component in dir.components() {
        match component {
            Component::RootDir => has_root = true,
            Component::Prefix(_) => {}
            Component::Normal(seg) => {
                first_normal = Some(seg);
                break;
            }
            Component::CurDir | Component::ParentDir => return false,
        }
    }
    has_root
        && !matches!(
            first_normal.and_then(|s| s.to_str()),
            Some("proc" | "dev" | "sys")
        )
}

/// Checks `root`, then up to `max_up` parent directories for standard AOSP
/// `prebuilts/clang/host/linux-x86/*/bin/clangd` binaries, returning the
/// enclosing AOSP root and sorted relative candidate paths. Never walks past
/// filesystem root `/` or into `/proc`, `/dev`, or `/sys`.
pub fn discover_aosp_clangd_in_ancestors(
    root: &Path,
    max_up: usize,
) -> Option<(PathBuf, Vec<String>)> {
    let mut cur = Some(root);
    for _ in 0..=max_up {
        let dir = cur?;
        if !allowed_aosp_ancestor(dir) {
            return None;
        }
        let found = scan_tool_dir(dir, Tool::Clangd, CLANG_DIR, "bin/clangd");
        if !found.is_empty() {
            return Some((dir.to_path_buf(), found));
        }
        cur = dir.parent();
    }
    None
}

fn allowed_aosp_ancestor_clangd(path: &Path, root: &Path, max_up: usize) -> bool {
    let mut cur = Some(root);
    for _ in 0..=max_up {
        let Some(dir) = cur else {
            break;
        };
        if !allowed_aosp_ancestor(dir) {
            break;
        }
        if allowed_project_tool(Tool::Clangd, path, dir) {
            return true;
        }
        cur = dir.parent();
    }
    false
}

/// Relative paths only. Discovery inspects metadata, never invokes a binary.
/// The client reconstructs paths using its own verified physical root.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hints {
    clangd: Vec<String>,
    java: Vec<String>,
    pub compile_commands: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_project: Option<bool>,
}
impl Hints {
    pub fn for_tool(&self, tool: Tool) -> &[String] {
        match tool {
            Tool::Clangd => &self.clangd,
            Tool::Java => &self.java,
            _ => &[],
        }
    }
    fn valid(&self) -> bool {
        [Tool::Clangd, Tool::Java].into_iter().all(|t| {
            let paths = self.for_tool(t);
            paths.len() <= MAX_SUGGESTIONS
                && paths.iter().all(|p| standard_path(t, p))
                && paths.windows(2).all(|w| match t {
                    Tool::Clangd => clang_dir_sort_key(&w[0]) > clang_dir_sort_key(&w[1]),
                    _ => w[0] > w[1],
                })
        })
    }
    fn discover(root: &Path) -> Self {
        Self {
            clangd: scan_tool_dir(root, Tool::Clangd, CLANG_DIR, "bin/clangd"),
            java: scan_tool_dir(root, Tool::Java, JDK_DIR, "linux-x86"),
            compile_commands: is_regular_non_symlink(&root.join("compile_commands.json")),
            java_project: Some(
                ["pom.xml", "build.gradle", ".classpath"]
                    .iter()
                    .any(|name| is_regular_non_symlink(&root.join(name))),
            ),
        }
    }
}

fn standard_path(tool: Tool, relative: &str) -> bool {
    let (prefix, suffix) = match tool {
        Tool::Clangd => (CLANG_DIR, "/bin/clangd"),
        Tool::Java => (JDK_DIR, "/linux-x86"),
        _ => return false,
    };
    let Some(version) = relative
        .strip_prefix(prefix)
        .and_then(|s| s.strip_prefix('/'))
        .and_then(|s| s.strip_suffix(suffix))
    else {
        return false;
    };
    !version.is_empty()
        && version.len() <= 96
        && version.as_bytes()[0].is_ascii_alphanumeric()
        && version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_'))
        && (tool != Tool::Java || version.starts_with("jdk"))
}

fn allowed_project_tool(tool: Tool, path: &Path, root: &Path) -> bool {
    let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
        return false;
    };
    match tool {
        Tool::Java => relative
            .strip_suffix("/bin/java")
            .or_else(|| relative.strip_suffix("/bin/javac"))
            .is_some_and(|p| standard_path(tool, p)),
        Tool::Clangd => standard_path(tool, relative),
        _ => false,
    }
}

fn trusted(candidate: &Path, root: Option<&Path>, source: Source, t: Tool) -> Option<PathBuf> {
    if root.is_none() && !matches!(source, Source::Path | Source::Managed) {
        return None;
    }
    let path = candidate.canonicalize().ok()?;
    let system = root.is_none() && source == Source::Path;
    if system && !path.starts_with("/usr") && !path.starts_with("/bin") {
        return None;
    }
    if !absolute(path.to_str()?) || !path.is_file() {
        return None;
    }
    if source != Source::Path && candidate != path {
        return None;
    }
    // A project executable can only originate in a verified standard AOSP path
    // under `root` (or, for clangd, an enclosing AOSP root up to
    // MAX_AOSP_ANCESTORS parents above `root`). Managed tools live under
    // $HOME/.local/share/forgeterm/tools and are already receipt-verified, so
    // never reject them even if root == $HOME.
    if source != Source::Managed
        && let Some(root) = root
        && (candidate.starts_with(root) || path.starts_with(root) || source == Source::Project)
        && !(source == Source::Project
            && (allowed_project_tool(t, &path, root)
                || (t == Tool::Clangd
                    && allowed_aosp_ancestor_clangd(&path, root, MAX_AOSP_ANCESTORS))))
    {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let uid = rustix::process::geteuid().as_raw();
        if uid == 0 {
            return None;
        }
        for (i, p) in path.ancestors().enumerate() {
            let m = fs::symlink_metadata(p).ok()?;
            let world_write =
                m.mode() & 0o002 != 0 && !(i > 0 && m.uid() == 0 && m.mode() & 0o1000 != 0);
            if m.file_type().is_symlink()
                || (m.uid() != 0 && (system || m.uid() != uid))
                || world_write
                || i == 0
                    && (m.mode() & 0o020 != 0 || m.mode() & 0o111 == 0 || m.mode() & 0o6000 != 0)
            {
                return None;
            }
        }
    }
    Some(path)
}

pub fn still_trusted(tool: Tool, root: &Path, found: &Found) -> bool {
    let path = Path::new(&found.path);
    trusted(path, Some(root), found.source, tool).as_deref() == Some(path)
}

fn candidates(
    tool: Tool,
    home: &Path,
    root: &Path,
    custom: &Paths,
) -> (Vec<(Source, PathBuf)>, Vec<String>) {
    let mut list = Vec::new();
    let value = custom.entry(tool);
    let env_clangd = tool == Tool::Clangd
        && std::env::var_os("FORGETERM_CLANGD").is_some_and(|v| !v.is_empty());
    if !value.is_empty() {
        let mut p = PathBuf::from(value);
        if tool == Tool::Java {
            p.push("bin/java");
        }
        let source = if p.starts_with(root) {
            Source::Project
        } else {
            Source::Custom
        };
        list.push((source, p));
    } else if env_clangd
        && let Ok(s) = std::env::var("FORGETERM_CLANGD")
        && Paths::default().set(tool, &s).is_ok()
    {
        list.push((Source::Custom, PathBuf::from(s)));
    }
    // The managed Eclipse kit and its companion JDK are an inseparable
    // release. Explicit paths win; otherwise keep them ahead of PATH so that
    // an unrelated Java installation cannot end up running the managed jars.
    let mut versions = vec![];
    if matches!(tool, Tool::Java | Tool::Jdtls) {
        for (v, p) in crate::bundle::managed(home, "jdtls").into_iter().take(32) {
            if tool == Tool::Jdtls {
                versions.push(v);
            }
            if tool == Tool::Jdtls || custom.jdtls.is_empty() {
                list.push((Source::Managed, p));
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        // Equivalent to command -v for an executable, without aliases,
        // shell functions, relative entries or an implicit current directory.
        for d in std::env::split_paths(&path)
            .take(64)
            .filter(|d| d.is_absolute())
        {
            list.push((Source::Path, d.join(tool.name())));
        }
    }
    let managed = if matches!(tool, Tool::Clangd | Tool::Ctags) {
        crate::bundle::managed(home, tool.name())
    } else {
        vec![]
    };
    for (v, p) in managed.into_iter().take(32) {
        versions.push(v);
        list.push((Source::Managed, p));
    }
    // Auto-discover AOSP prebuilt clangd in `root` or up to MAX_AOSP_ANCESTORS
    // enclosing directories when no explicit override is set, keeping it after
    // PATH and Managed so already-configured/deployed toolchains win.
    if tool == Tool::Clangd
        && value.is_empty()
        && !env_clangd
        && let Some((aosp_root, found)) = discover_aosp_clangd_in_ancestors(root, MAX_AOSP_ANCESTORS)
    {
        for rel in found {
            list.push((Source::Project, aosp_root.join(rel)));
        }
    }
    (list, versions)
}
fn choose(
    list: Vec<(Source, PathBuf)>,
    mut verify: impl FnMut(Source, &Path) -> Option<Result<Found, String>>,
) -> Result<Found, String> {
    let mut err = None;
    for (source, path) in list {
        match verify(source, &path) {
            None => {}
            Some(Ok(f)) => return Ok(f),
            Some(Err(e)) => {
                err.get_or_insert(e);
            }
        }
    }
    Err(err.unwrap_or_else(|| "未找到可信的可执行文件".to_string()))
}

// Check the resolved location, so an alias in PATH cannot bypass the
// managed receipt or claim a staged executable before it is published.
fn source_matches(source: Source, path: &Path, managed_dir: &Path) -> bool {
    path.starts_with(managed_dir) == (source == Source::Managed)
}

pub fn resolve(tool: Tool, home: &Path, root: &Path, custom: &Paths) -> Status {
    let (list, managed) = candidates(tool, home, root, custom);
    resolve_candidates(tool, home, Some(root), list, managed)
}

fn resolve_candidates(
    tool: Tool,
    home: &Path,
    root: Option<&Path>,
    list: Vec<(Source, PathBuf)>,
    managed: Vec<String>,
) -> Status {
    let managed_dir = home.join(crate::bundle::MANAGED);
    let mut checked = std::collections::HashSet::new();
    let found = choose(list, |source, candidate| {
        if checked.len() >= 3 && source != Source::Managed || checked.len() >= 4 {
            return None;
        }
        let path = trusted(candidate, root, source, tool)?;
        if !source_matches(source, &path, &managed_dir) || !checked.insert(path.clone()) {
            return None;
        }
        if tool == Tool::Java
            && trusted(&path.with_file_name("javac"), root, source, tool).is_none()
        {
            return Some(Err("找到 Java，缺少 JDK（javac）".into()));
        }
        if source == Source::Managed && matches!(tool, Tool::Java | Tool::Jdtls) {
            let launcher = match crate::bundle::java_launcher(&path) {
                Ok(Some(launcher)) => launcher,
                _ => return Some(Err("Java 工具包校验失败，请核对文件完整性及权限".into())),
            };
            if tool == Tool::Jdtls {
                return Some(Ok(Found {
                    source,
                    path: path.to_string_lossy().into_owned(),
                    version: format!("Eclipse JDT LS {}", launcher.version),
                }));
            }
        }
        let version = if root.is_some() {
            inspect(tool, &path)
        } else {
            Ok("仅检查路径，未执行版本自检".into())
        };
        Some(version.map(|version| Found {
            source,
            path: path.to_string_lossy().into_owned(),
            version,
        }))
    });
    Status { found, managed }
}

fn check_java_pair(tools: &mut [Status; 4]) {
    if let (Ok(server), Ok(java)) = (
        &tools[Tool::Jdtls as usize].found,
        &tools[Tool::Java as usize].found,
    ) && server.source == Source::Managed
        && server.path != java.path
    {
        tools[Tool::Jdtls as usize].found =
            Err("托管 JDT LS 请使用配套 JDK，请清空自定义 JAVA_HOME 后重试".into());
    }
}

/// Passive inventory for the install channel after it verifies the login.
/// Never consult PATH, FORGETERM_CLANGD, custom paths or a project root.
#[cfg(target_os = "linux")]
pub fn probe_account(home: &Path) -> Report {
    let mut tools = Tool::ALL.map(|tool| {
        let java = matches!(tool, Tool::Java | Tool::Jdtls);
        let name = if java { "jdtls" } else { tool.name() };
        let mut list = Vec::new();
        let mut managed = Vec::new();
        for (version, path) in crate::bundle::managed(home, name).into_iter().take(32) {
            if tool != Tool::Java {
                managed.push(version);
            }
            list.push((Source::Managed, path));
        }
        let count = list.len();
        for dir in ["/usr/local/bin", "/usr/bin", "/bin"] {
            list.push((Source::Path, Path::new(dir).join(tool.name())));
        }
        // As in project resolution, only the paired Java kit precedes system tools.
        if !java {
            list.rotate_left(count);
        }
        resolve_candidates(tool, home, None, list, managed)
    });
    check_java_pair(&mut tools);
    Report {
        arch: std::env::consts::ARCH.into(),
        tools,
        hints: Hints::default(),
    }
}

pub fn probe(home: &Path, root: &Path, paths: &Paths) -> Report {
    let mut tools = Tool::ALL.map(|t| resolve(t, home, root, paths));
    check_java_pair(&mut tools);
    Report {
        arch: std::env::consts::ARCH.to_string(),
        tools,
        hints: Hints::discover(root),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_files_cannot_be_probed_as_external_tools() {
        let dir = Path::new("/home/tester").join(crate::bundle::MANAGED);
        let java = dir.join("jdtls/1.45.0/jdk/bin/java");
        let staged = dir.join(".staging-id/tree/jdk/bin/java");
        let outside = dir.with_file_name("tools-other").join("bin/java");
        for source in [Source::Path, Source::Custom, Source::Project] {
            assert!(!source_matches(source, &java, &dir));
            assert!(!source_matches(source, &staged, &dir));
            assert!(source_matches(source, &outside, &dir));
        }
        assert!(source_matches(Source::Managed, &java, &dir));
        assert!(!source_matches(Source::Managed, &outside, &dir));
    }

    #[test]
    fn probe_reports_mismatched_managed_jdk_before_start() {
        let mut tools = Tool::ALL.map(|_| Status {
            found: Ok(Found {
                source: Source::Managed,
                path: "/kit/jdk/bin/java".into(),
                version: "21".into(),
            }),
            managed: vec![],
        });
        let server = Tool::Jdtls as usize;
        tools[server].managed.push("1.45.0".into());
        check_java_pair(&mut tools);
        assert!(tools[server].found.is_ok());
        let java = tools[Tool::Java as usize].found.as_mut().unwrap();
        java.source = Source::Custom;
        java.path = "/external/bin/java".into();
        let mut external = tools.clone();
        external[server].found.as_mut().unwrap().source = Source::Custom;
        check_java_pair(&mut external);
        assert!(external[server].found.is_ok());
        check_java_pair(&mut tools);
        assert!(
            tools[server]
                .found
                .as_ref()
                .unwrap_err()
                .contains("JAVA_HOME")
        );
        assert_eq!(tools[server].managed, ["1.45.0"]);
        assert!(tools[Tool::Java as usize].found.is_ok());
    }

    #[test]
    fn probe_hints_are_passive_bounded_and_do_not_grant_execution() {
        let tmp = std::env::temp_dir().join(format!(
            "ft-aosp-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&tmp).unwrap();
        let root = tmp.canonicalize().unwrap();
        let file = |relative: &str| {
            let p = root.join(relative);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"fixture").unwrap();
        };
        for n in 1..7 {
            file(&format!("{CLANG_DIR}/clang-r{n}/bin/clangd"));
        }
        file("prebuilts/jdk/jdk17/linux-x86/bin/java");
        let before = Hints::discover(&root);
        assert_eq!(before.clangd.len(), MAX_SUGGESTIONS);
        assert_eq!(before.clangd[0], format!("{CLANG_DIR}/clang-r6/bin/clangd"));
        assert!(before.java.is_empty());
        assert!(!before.compile_commands);
        assert_eq!(before.java_project, Some(false));
        for name in ["pom.xml", "build.gradle", ".classpath"] {
            file(name);
            assert_eq!(Hints::discover(&root).java_project, Some(true));
            fs::remove_file(root.join(name)).unwrap();
        }
        file("prebuilts/jdk/jdk17/linux-x86/bin/javac");
        file("compile_commands.json");
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("compile_commands.json"), root.join("pom.xml"))
            .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            root.join("prebuilts/jdk/jdk17"),
            root.join("prebuilts/jdk/jdk19"),
        )
        .unwrap();
        let mut after = Hints::discover(&root);
        assert!(after.valid() && after.compile_commands);
        assert_eq!(after.java_project, Some(false));
        assert_eq!(after.java, ["prebuilts/jdk/jdk17/linux-x86"]);
        let (java_list, _) = candidates(Tool::Java, &root, &root, &Paths::default());
        assert!(java_list.iter().all(|(source, _)| *source != Source::Project));
        let (clangd_list, _) = candidates(Tool::Clangd, &root, &root, &Paths::default());
        let project_clangd: Vec<_> = clangd_list
            .iter()
            .filter(|(source, _)| *source == Source::Project)
            .collect();
        assert_eq!(project_clangd.len(), MAX_SUGGESTIONS);
        assert!(
            clangd_list
                .iter()
                .position(|(source, _)| *source == Source::Project)
                .unwrap()
                >= clangd_list
                    .iter()
                    .filter(|(source, _)| matches!(source, Source::Path | Source::Managed))
                    .count()
        );
        after.java[0] = "prebuilts/jdk/jdk/../../outside/linux-x86".into();
        assert!(!after.valid());
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn clang_dir_sort_key_orders_numeric_releases_before_non_numeric() {
        let mut names = vec![
            format!("{CLANG_DIR}/clang-stable/bin/clangd"),
            format!("{CLANG_DIR}/clang-r450784d/bin/clangd"),
            format!("{CLANG_DIR}/clang-r9/bin/clangd"),
            format!("{CLANG_DIR}/clang-r498229b/bin/clangd"),
            format!("{CLANG_DIR}/clang-r416183b/bin/clangd"),
            format!("{CLANG_DIR}/clang-r416183b1/bin/clangd"),
            format!("{CLANG_DIR}/clang-r10/bin/clangd"),
            format!("{CLANG_DIR}/clang-r510928/bin/clangd"),
        ];
        names.sort_unstable_by(|a, b| clang_dir_sort_key(b).cmp(&clang_dir_sort_key(a)));
        assert_eq!(
            names,
            vec![
                format!("{CLANG_DIR}/clang-r510928/bin/clangd"),
                format!("{CLANG_DIR}/clang-r498229b/bin/clangd"),
                format!("{CLANG_DIR}/clang-r450784d/bin/clangd"),
                format!("{CLANG_DIR}/clang-r416183b1/bin/clangd"),
                format!("{CLANG_DIR}/clang-r416183b/bin/clangd"),
                format!("{CLANG_DIR}/clang-r10/bin/clangd"),
                format!("{CLANG_DIR}/clang-r9/bin/clangd"),
                format!("{CLANG_DIR}/clang-stable/bin/clangd"),
            ]
        );
        let valid_hints = Hints {
            clangd: vec![
                format!("{CLANG_DIR}/clang-r10/bin/clangd"),
                format!("{CLANG_DIR}/clang-r9/bin/clangd"),
                format!("{CLANG_DIR}/clang-stable/bin/clangd"),
            ],
            java: vec![],
            compile_commands: false,
            java_project: None,
        };
        assert!(valid_hints.valid());
        let bad_order = Hints {
            clangd: vec![
                format!("{CLANG_DIR}/clang-r9/bin/clangd"),
                format!("{CLANG_DIR}/clang-r10/bin/clangd"),
            ],
            ..valid_hints
        };
        assert!(!bad_order.valid());
    }

    #[test]
    fn discover_aosp_clangd_in_ancestors_finds_enclosing_root_and_rejects_bad_paths() {
        let tmp = std::env::temp_dir().join(format!(
            "ft-aosp-anc-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let base = tmp.canonicalize().unwrap();
        let alps = base.join("alps");
        let sub = alps.join("vendor/mediatek/power");
        fs::create_dir_all(&sub).unwrap();
        let newer = format!("{CLANG_DIR}/clang-r487747c/bin/clangd");
        let older = format!("{CLANG_DIR}/clang-r450784d/bin/clangd");
        for rel in [&older, &newer] {
            let p = alps.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"fixture").unwrap();
        }
        // Non-standard entry under prebuilts/ must be ignored.
        let bad = alps.join("prebuilts/clang/host/linux-x86/foo/clangd");
        fs::create_dir_all(bad.parent().unwrap()).unwrap();
        fs::write(bad, b"fixture").unwrap();

        let (matched_root, found) = discover_aosp_clangd_in_ancestors(&sub, 4).unwrap();
        assert_eq!(matched_root, alps);
        assert_eq!(found, vec![newer.clone(), older.clone()]);
        assert!(discover_aosp_clangd_in_ancestors(&sub, 2).is_none());

        // Forbidden ancestors must never be scanned.
        for forbidden in ["/", "/proc", "/proc/self", "/dev", "/sys"] {
            assert!(!allowed_aosp_ancestor(Path::new(forbidden)));
            assert!(discover_aosp_clangd_in_ancestors(Path::new(forbidden), 4).is_none());
        }

        // Ancestor trust check accepts only standard prebuilts/clang/host/linux-x86/<ver>/bin/clangd.
        let sub_posix = Path::new("/ws/alps/vendor/mediatek/power");
        assert!(allowed_aosp_ancestor_clangd(
            Path::new("/ws/alps/prebuilts/clang/host/linux-x86/clang-r487747c/bin/clangd"),
            sub_posix,
            4
        ));
        assert!(!allowed_aosp_ancestor_clangd(
            Path::new("/ws/alps/prebuilts/clang/host/linux-x86/clang-r487747c/bin/clangd"),
            sub_posix,
            2
        ));
        for rejected in [
            "/ws/alps/prebuilts/clang/host/linux-x86/../evil/bin/clangd",
            "/ws/alps/prebuilts/clang/host/linux-x86/foo/clangd",
            "/ws/alps/vendor/mediatek/power/clangd",
            "/ws/other/prebuilts/clang/host/linux-x86/clang-r487747c/bin/clangd",
            "/prebuilts/clang/host/linux-x86/clang-r487747c/bin/clangd",
        ] {
            assert!(
                !allowed_aosp_ancestor_clangd(Path::new(rejected), sub_posix, 4),
                "unexpectedly accepted {rejected}"
            );
        }

        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn legacy_and_account_hints_leave_java_metadata_unknown() {
        let legacy = r#"{"clangd":[],"java":[],"compile_commands":false}"#;
        let hints: Hints = serde_json::from_str(legacy).unwrap();
        assert_eq!(hints, Hints::default());
        assert_eq!(serde_json::to_string(&hints).unwrap(), legacy);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn account_inventory_does_not_discover_projects_or_create_tool_directories() {
        let home = tempfile::tempdir().unwrap();
        for name in ["compile_commands.json", "pom.xml"] {
            fs::write(home.path().join(name), b"fixture").unwrap();
        }
        let report = probe_account(home.path());
        if matches!(std::env::consts::ARCH, "x86_64" | "aarch64") {
            assert!(report.valid());
        }
        assert_eq!(report.hints, Hints::default());
        assert!(!home.path().join(".local").exists());
        for status in &report.tools {
            assert!(status.managed.is_empty());
            if let Ok(found) = &status.found {
                assert_eq!(found.source, Source::Path);
                assert!(found.version.contains("未执行"));
            }
        }
        for source in [Source::Project, Source::Custom] {
            assert!(trusted(Path::new("/usr/bin/true"), None, source, Tool::Ctags).is_none());
        }
    }

    #[test]
    fn only_explicit_standard_project_paths_are_candidates() {
        let root = Path::new("/p");
        let mut paths = Paths::default();
        for (tool, value) in [
            (
                Tool::Clangd,
                "/p/prebuilts/clang/host/linux-x86/clang-r42/bin/clangd",
            ),
            (Tool::Java, "/p/prebuilts/jdk/jdk17/linux-x86"),
        ] {
            paths.set(tool, value).unwrap();
            let (list, _) = candidates(tool, Path::new("/home/fixture"), root, &paths);
            assert_eq!(list[0].0, Source::Project);
            let executable = if tool == Tool::Java {
                format!("{value}/bin/java")
            } else {
                value.into()
            };
            assert!(allowed_project_tool(tool, Path::new(&executable), root));
            assert!(!allowed_project_tool(
                Tool::Ctags,
                Path::new(&executable),
                root
            ));
        }
        for invalid in ["../clang", "foo/bar", "./a", "a\\b", "foo\n", "foo\u{202e}"] {
            assert!(!standard_path(
                Tool::Clangd,
                &format!("{CLANG_DIR}/{invalid}/bin/clangd")
            ));
        }
    }
    #[test]
    fn resolution_is_ordered_and_falls_through_invalid_tools() {
        let list = vec![
            (Source::Custom, "/custom".into()),
            (Source::Project, "/aosp".into()),
            (Source::Path, "/system".into()),
            (Source::Managed, "/ours".into()),
        ];
        for i in 0..4 {
            let chosen = choose(list.clone(), |source, path| {
                Some(if path == list[i].1 {
                    Ok(Found {
                        source,
                        path: "/tool".into(),
                        version: "ok".into(),
                    })
                } else {
                    Err("not usable".into())
                })
            })
            .unwrap();
            assert_eq!(chosen.source, list[i].0);
        }
        assert!(allowed_project_tool(
            Tool::Clangd,
            Path::new("/p/prebuilts/clang/host/linux-x86/clang-r42/bin/clangd"),
            Path::new("/p")
        ));
        assert!(!allowed_project_tool(
            Tool::Clangd,
            Path::new("/p/malicious/bin/clangd"),
            Path::new("/p")
        ));
    }
    #[test]
    fn reject_unsafe_path_and_non_universal_tool() {
        assert!(classify(Tool::Java, true, "openjdk version \"17.0.1\"").is_err());
        assert!(classify(Tool::Java, true, "openjdk version \"21.0.1\"").is_ok());
        let mut p = Paths::default();
        for invalid in [
            "",
            "../bin/ctags",
            "/opt/../ctags",
            "/opt/bin/sh",
            "/opt/bin/ctags\n",
            "/proc/self/ctags",
        ] {
            if !invalid.is_empty() {
                assert!(p.set(Tool::Ctags, invalid).is_err());
            }
        }
        p.set(Tool::Ctags, "/opt/Universal Ctags/bin/ctags")
            .unwrap();
        assert!(classify(Tool::Ctags, true, "Exuberant Ctags").is_err());
        assert!(classify(Tool::Ctags, true, "Universal Ctags 6.1.0").is_ok());
        assert!(
            classify(Tool::Clangd, false, "GLIBC_2.38 not found")
                .unwrap_err()
                .contains("GLIBC")
        );
        assert!(
            classify(Tool::Clangd, false, "Exec format error")
                .unwrap_err()
                .contains("架构")
        );
    }
}
