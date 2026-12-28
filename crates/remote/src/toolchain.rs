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
                && paths.windows(2).all(|w| w[0] > w[1])
        })
    }
    fn discover(root: &Path) -> Self {
        let regular = |path: PathBuf| {
            fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
                && path.canonicalize().is_ok_and(|p| p == path)
        };
        let scan = |tool, parent: &str, suffix: &str| {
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
                        Tool::Clangd => regular(path),
                        Tool::Java => {
                            regular(path.join("bin/java")) && regular(path.join("bin/javac"))
                        }
                        _ => false,
                    };
                    if found {
                        paths.push(relative);
                    }
                }
            }
            paths.sort_unstable_by(|a, b| b.cmp(a));
            paths.truncate(MAX_SUGGESTIONS);
            paths
        };
        Self {
            clangd: scan(Tool::Clangd, CLANG_DIR, "bin/clangd"),
            java: scan(Tool::Java, JDK_DIR, "linux-x86"),
            compile_commands: regular(root.join("compile_commands.json")),
            java_project: Some(
                ["pom.xml", "build.gradle", ".classpath"]
                    .iter()
                    .any(|name| regular(root.join(name))),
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
    // A project executable can only originate in an explicitly set path.
    // Managed tools live under $HOME/.local/share/forgeterm/tools and are
    // already receipt-verified, so never reject them even if root == $HOME.
    if source != Source::Managed
        && let Some(root) = root
        && (candidate.starts_with(root) || path.starts_with(root) || source == Source::Project)
        && !(source == Source::Project && allowed_project_tool(t, &path, root))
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
    } else if tool == Tool::Clangd
        && let Ok(s) = std::env::var("FORGETERM_CLANGD")
        && Paths::default().set(tool, &s).is_ok()
        && !s.is_empty()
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
        for tool in [Tool::Java, Tool::Clangd] {
            let (list, _) = candidates(tool, &root, &root, &Paths::default());
            assert!(list.iter().all(|(source, _)| *source != Source::Project));
        }
        after.java[0] = "prebuilts/jdk/jdk/../../outside/linux-x86".into();
        assert!(!after.valid());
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
