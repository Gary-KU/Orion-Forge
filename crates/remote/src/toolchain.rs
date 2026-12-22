//! Remote Linux tool resolution. Only a verified project and explicitly
//! configured paths feed this registry. No shell, interpolation or PATH edits.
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
}
impl Report {
    pub fn get(&self, t: Tool) -> &Status {
        &self.tools[t as usize]
    }
    pub fn valid(&self) -> bool {
        matches!(self.arch.as_str(), "x86_64" | "aarch64")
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
    let mut child = probe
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
        })?;
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    let read = |pipe: Box<dyn Read + Send>| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut data = Vec::new();
            let _ = pipe.take(8192).read_to_end(&mut data);
            let _ = tx.send(data);
        });
    };
    read(Box::new(child.stdout.take().unwrap()));
    read(Box::new(child.stderr.take().unwrap()));
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("版本自检超时".into());
            }
        }
    };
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

fn allowed_project_tool(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root.join("prebuilts/clang/host/linux-x86"))
        .is_ok_and(|p| {
            let mut parts = p.iter();
            parts
                .next()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with("clang-"))
                && parts.as_path() == Path::new("bin/clangd")
        })
}

fn trusted(candidate: &Path, root: &Path, source: Source, t: Tool) -> Option<PathBuf> {
    let path = candidate.canonicalize().ok()?;
    if !absolute(path.to_str()?) || !path.is_file() {
        return None;
    }
    if source != Source::Path && candidate != path {
        return None;
    }
    if path.starts_with(root)
        && !(t == Tool::Clangd && allowed_project_tool(&path, root) && source != Source::Path)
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
            if m.file_type().is_symlink()
                || (m.uid() != 0 && m.uid() != uid)
                || m.mode() & 0o022 != 0
                || i == 0 && (m.mode() & 0o111 == 0 || m.mode() & 0o6000 != 0)
            {
                return None;
            }
        }
    }
    Some(path)
}

pub fn still_trusted(tool: Tool, root: &Path, found: &Found) -> bool {
    let path = Path::new(&found.path);
    trusted(path, root, found.source, tool).as_deref() == Some(path)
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
        list.push((Source::Custom, p));
    } else if tool == Tool::Clangd
        && let Ok(s) = std::env::var("FORGETERM_CLANGD")
        && Paths::default().set(tool, &s).is_ok()
        && !s.is_empty()
    {
        list.push((Source::Custom, PathBuf::from(s)));
    }
    if tool == Tool::Clangd {
        let dir = root.join("prebuilts/clang/host/linux-x86");
        if dir.canonicalize().is_ok_and(|p| p == dir)
            && let Ok(entries) = fs::read_dir(dir)
        {
            let mut paths: Vec<_> = entries
                .take(128)
                .flatten()
                .filter_map(|entry| {
                    let p = entry.path().join("bin/clangd");
                    allowed_project_tool(&p, root).then_some(p)
                })
                .collect();
            paths.sort();
            list.extend(paths.into_iter().rev().map(|p| (Source::Project, p)));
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
    let mut versions = vec![];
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

pub fn resolve(tool: Tool, home: &Path, root: &Path, custom: &Paths) -> Status {
    let (list, managed) = candidates(tool, home, root, custom);
    let mut checked = std::collections::HashSet::new();
    let found = choose(list, |source, candidate| {
        if checked.len() >= 3 && source != Source::Managed || checked.len() >= 4 {
            return None;
        }
        let path = trusted(candidate, root, source, tool)?;
        if !checked.insert(path.clone()) {
            return None;
        }
        if tool == Tool::Java && !path.with_file_name("javac").is_file() {
            return Some(Err("找到 Java，缺少 JDK（javac）".into()));
        }
        Some(inspect(tool, &path).map(|version| Found {
            source,
            path: path.to_string_lossy().into_owned(),
            version,
        }))
    });
    Status { found, managed }
}
pub fn probe(home: &Path, root: &Path, paths: &Paths) -> Report {
    Report {
        arch: std::env::consts::ARCH.to_string(),
        tools: Tool::ALL.map(|t| resolve(t, home, root, paths)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            Path::new("/p/prebuilts/clang/host/linux-x86/clang-r42/bin/clangd"),
            Path::new("/p")
        ));
        assert!(!allowed_project_tool(
            Path::new("/p/malicious/bin/clangd"),
            Path::new("/p")
        ));
    }
    #[test]
    fn reject_unsafe_path_and_non_universal_tool() {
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
