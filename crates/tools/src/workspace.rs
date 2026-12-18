//! Worker-owned, opt-in stdio navigation for a trusted local project.
//! The caller handles project consent, links, target file access and stale UI revisions.

use crate::{
    lsp::{LspClient, Position},
    transport::ToolProcess,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env, io,
    path::{Component, Path, PathBuf},
    process::Command,
    time::Duration,
};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Definition,
    References,
}

/// Zero-based LSP coordinates. Convert UTF-16 to editor columns against the target snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    pub path: PathBuf,
    pub row: usize,
    pub utf16: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Service {
    Rust,
    Clang,
    TypeScript,
}

fn mapping(path: &Path) -> Option<(&'static str, Service)> {
    let ext = path.extension()?.to_str()?;
    Some(match ext.to_ascii_lowercase().as_str() {
        "rs" => ("rust", Service::Rust),
        "c" if ext == "c" => ("c", Service::Clang),
        "h" | "c" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => ("cpp", Service::Clang),
        "js" | "mjs" | "cjs" => ("javascript", Service::TypeScript),
        "jsx" => ("javascriptreact", Service::TypeScript),
        "ts" | "mts" | "cts" => ("typescript", Service::TypeScript),
        "tsx" => ("typescriptreact", Service::TypeScript),
        _ => return None,
    })
}

pub fn language(path: &Path) -> Option<&'static str> {
    Some(mapping(path)?.0)
}

fn ordinary(path: &Path) -> &Path {
    #[cfg(windows)]
    if let Some(raw) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        return Path::new(raw);
    }
    path
}

fn local(path: &Path) -> bool {
    let path = ordinary(path);
    if !path.is_absolute() || path.to_str().is_none_or(|s| s.starts_with("//")) {
        return false;
    }
    path.components().all(|part| match part {
        #[cfg(windows)]
        Component::Prefix(prefix) => matches!(prefix.kind(), std::path::Prefix::Disk(_)),
        Component::Normal(name) => name.to_str().is_some_and(|s| {
            !s.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                && !s.contains([':', '\\', '?', '*', '"', '<', '>', '|'])
                && !s.ends_with(['.', ' '])
        }),
        Component::RootDir => true,
        _ => false,
    })
}

fn script(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("mjs") || s.eq_ignore_ascii_case("js"))
}

fn installed(path: &Path, allow_script: bool) -> bool {
    if !local(path) || !path.is_file() {
        return false;
    }
    if script(path) {
        return allow_script;
    }
    #[cfg(windows)]
    return path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
}

fn configured(service: Service) -> Result<PathBuf, String> {
    let key = match service {
        Service::Rust => "FORGETERM_RUST_ANALYZER",
        Service::Clang => "FORGETERM_CLANGD",
        Service::TypeScript => "FORGETERM_TS_SERVER",
    };
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| installed(p, service == Service::TypeScript))
        .ok_or_else(|| format!("请设置 {key} 为本机可信语言服务的绝对路径"))
}

fn inside(root: &Path, tool: &Path) -> bool {
    #[cfg(windows)]
    {
        // Compare complete components, even for a differently cased spelling of
        // a local drive or a directory. A false positive here only denies launch.
        let mut parts = tool.components();
        root.components().all(|a| {
            parts.next().is_some_and(|b| {
                a.as_os_str().to_string_lossy().to_uppercase()
                    == b.as_os_str().to_string_lossy().to_uppercase()
            })
        })
    }
    #[cfg(not(windows))]
    tool.starts_with(root)
}

fn validate_tool(root: &Path, tool: &Path) -> Result<(), String> {
    let canonical = tool.canonicalize().map_err(failure)?;
    if !local(&canonical) || inside(root, ordinary(tool)) || inside(root, ordinary(&canonical)) {
        return Err("语言服务程序必须安装在当前本地项目目录之外".into());
    }
    Ok(())
}

/// Only explicit absolute paths are eligible. Never search PATH or a project directory.
pub fn server(path: &Path) -> Result<PathBuf, String> {
    configured(mapping(path).ok_or("此语言暂不支持项目导航")?.1)
}

fn node() -> Result<PathBuf, String> {
    env::var_os("FORGETERM_NODE")
        .map(PathBuf::from)
        .or_else(|| {
            #[cfg(windows)]
            return env::var_os("ProgramFiles")
                .map(|root| PathBuf::from(root).join("nodejs/node.exe"));
            #[cfg(not(windows))]
            None
        })
        .filter(|p| {
            p.file_name().is_some_and(|s| {
                s.eq_ignore_ascii_case(if cfg!(windows) { "node.exe" } else { "node" })
            }) && installed(p, false)
        })
        .ok_or_else(|| "请设置 FORGETERM_NODE 为本机可信 Node 可执行文件的绝对路径".into())
}

#[derive(PartialEq, Eq)]
struct RustTools {
    cargo: PathBuf,
    rustc: PathBuf,
}

impl RustTools {
    fn find(server: &Path) -> Result<Self, String> {
        let tool = |key: &str, name: &str| {
            let file = format!("{name}{}", env::consts::EXE_SUFFIX);
            let path = env::var_os(key)
                .map(PathBuf::from)
                .unwrap_or_else(|| server.with_file_name(&file));
            if installed(&path, false)
                && path
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&file))
            {
                Ok(path)
            } else {
                Err(format!("请设置 {key} 为可信 {file} 的绝对路径"))
            }
        };
        Ok(Self {
            cargo: tool("FORGETERM_CARGO", "cargo")?,
            rustc: tool("FORGETERM_RUSTC", "rustc")?,
        })
    }

    fn configure(&self, command: &mut Command) -> io::Result<()> {
        let bins = [self.cargo.parent(), self.rustc.parent()];
        let path = env::join_paths(bins.into_iter().flatten()).map_err(io::Error::other)?;
        command
            .env("CARGO", &self.cargo)
            .env("RUSTC", &self.rustc)
            .env("PATH", path);
        // rustup proxies need the user's existing toolchain and registry.
        for key in ["USERPROFILE", "HOME", "CARGO_HOME", "RUSTUP_HOME"] {
            if let Some(value) = env::var_os(key).filter(|v| local(Path::new(v))) {
                command.env(key, value);
            }
        }
        Ok(())
    }
}

#[derive(PartialEq, Eq)]
struct Launch {
    service: Service,
    root_uri: String,
    server: PathBuf,
    node: Option<PathBuf>,
    tsserver: Option<PathBuf>,
    rust: Option<RustTools>,
}

impl Launch {
    fn start(&self) -> io::Result<LspClient> {
        let mut command = Command::new(self.node.as_ref().unwrap_or(&self.server));
        if self.node.is_some() {
            command.arg(&self.server);
        }
        let mut settings = Value::Null;
        command
            .current_dir(self.server.parent().ok_or(io::ErrorKind::InvalidInput)?)
            .env_clear();
        match self.service {
            Service::TypeScript => {
                command.arg("--stdio");
                if let Some(path) = &self.tsserver {
                    // A syntax-only server may answer the first F12 with the import
                    // alias while its semantic peer is still loading the project.
                    settings = json!({"tsserver":{"path":path,"useSyntaxServer":"never"},"disableAutomaticTypingAcquisition":true});
                }
            }
            Service::Clang => {
                command.args([
                    "--enable-config=false",
                    "--background-index=false",
                    "--log=error",
                ]);
            }
            Service::Rust => {
                self.rust
                    .as_ref()
                    .ok_or(io::ErrorKind::InvalidInput)?
                    .configure(&mut command)?;
                settings = json!({
                    "cargo":{"buildScripts":{"enable":false}},
                    "procMacro":{"enable":false},
                    "checkOnSave":false,
                });
            }
        }
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        LspClient::initialize(
            ToolProcess::spawn_project(&mut command)?,
            Some(&self.root_uri),
            Duration::from_secs(8),
            |_, _| {},
            settings,
        )
    }
}

struct Active {
    launch: Launch,
    client: LspClient,
    document: Option<(String, String)>,
}

impl Active {
    fn sync(&mut self, uri: &str, language: &str, text: &str) -> io::Result<()> {
        if let Some((previous, snapshot)) = &mut self.document {
            if previous == uri {
                if snapshot != text {
                    self.client.did_change(uri, text)?;
                    text.clone_into(snapshot);
                }
                return Ok(());
            }
            self.client.did_close(previous)?;
        }
        self.client.did_open(uri, language, text)?;
        self.document = Some((uri.to_owned(), text.to_owned()));
        Ok(())
    }
}

/// Keep at most one process and one open document. A failed request discards
/// its transport so a late reply can never satisfy a subsequent request.
#[derive(Default)]
pub struct Session {
    active: Option<Active>,
}

fn failure(err: io::Error) -> String {
    format!("项目语言服务异常 ({})", err.kind())
}

impl Session {
    pub fn reset(&mut self) {
        if let Some(mut active) = self.active.take() {
            if let Some((uri, _)) = active.document {
                let _ = active.client.did_close(&uri);
            }
            let _ = active.client.shutdown();
        }
    }

    /// Run only after explicit project consent, on a worker thread.
    /// Input row and Unicode scalar column are zero-based.
    pub fn query(
        &mut self,
        root: &Path,
        path: &Path,
        text: &str,
        row: usize,
        col: usize,
        feature: Feature,
    ) -> Result<Vec<Location>, String> {
        let (language, service) = mapping(path).ok_or("此语言暂不支持项目导航")?;
        if text.len() > 1024 * 1024 {
            return Err("语言服务文档上限为 1 MiB".into());
        }
        let point = cursor(text, row, col).ok_or("光标超出文档范围")?;
        let root = ordinary(root);
        let path = ordinary(path);
        if !local(root) || !local(path) || !path.starts_with(root) || root == path {
            return Err("仅支持本地项目内的文件".into());
        }
        let uri = Url::from_file_path(path).map_err(|_| "无效文件路径")?;
        let server = configured(service)?;
        let tsserver = match (service, env::var_os("FORGETERM_TSSERVER_PATH")) {
            (Service::TypeScript, Some(value)) => {
                let path = PathBuf::from(value);
                if !path
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("tsserver.js"))
                    || !installed(&path, true)
                {
                    return Err("FORGETERM_TSSERVER_PATH 必须是可信 tsserver.js 的绝对路径".into());
                }
                // The JS adapter splits this path using the host's native separator.
                Some(ordinary(&path.canonicalize().map_err(failure)?).to_path_buf())
            }
            (Service::TypeScript, None) => {
                return Err("请指定可信 TypeScript SDK 的 FORGETERM_TSSERVER_PATH".into());
            }
            _ => None,
        };
        let launch = Launch {
            service,
            root_uri: Url::from_file_path(root)
                .map_err(|_| "无效项目路径")?
                .into(),
            node: script(&server).then(node).transpose()?,
            tsserver,
            rust: (service == Service::Rust)
                .then(|| RustTools::find(&server))
                .transpose()?,
            server,
        };
        let canonical_root = root.canonicalize().map_err(failure)?;
        let authorized = ordinary(&canonical_root);
        if !local(authorized) || !authorized.is_dir() {
            return Err("无法验证本地项目目录".into());
        }
        for tool in [
            Some(&launch.server),
            launch.node.as_ref(),
            launch.tsserver.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            validate_tool(authorized, tool)?;
        }
        if let Some(rust) = &launch.rust {
            validate_tool(authorized, &rust.cargo)?;
            validate_tool(authorized, &rust.rustc)?;
        }
        if self.active.as_ref().is_some_and(|a| a.launch != launch) {
            self.reset();
        }
        let mut active = match self.active.take() {
            Some(active) => active,
            None => Active {
                client: launch.start().map_err(failure)?,
                launch,
                document: None,
            },
        };
        active.sync(uri.as_str(), language, text).map_err(failure)?;
        let response = match feature {
            Feature::Definition => active.client.definition(uri.as_str(), point),
            Feature::References => active.client.references(uri.as_str(), point),
        }
        .map_err(failure)?;
        let targets = locations(root, &response)?;
        self.active = Some(active);
        Ok(targets)
    }
}

fn cursor(text: &str, row: usize, col: usize) -> Option<Position> {
    let line = text.split('\n').nth(row)?;
    let mut chars = line.strip_suffix('\r').unwrap_or(line).chars();
    let mut character = 0;
    for _ in 0..col {
        character += chars.next()?.len_utf16();
    }
    Some(Position {
        line: row.try_into().ok()?,
        character: character.try_into().ok()?,
    })
}

// URL parsers normalize localhost, backslashes and dot segments. Reject these
// before parsing so a non-local or ambiguous target cannot acquire a local path.
fn file_path(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file:///")?;
    // A naked Windows drive specifier would decode to a drive-relative path.
    if cfg!(windows) && !path.contains('/') {
        return None;
    }
    if path.contains(['?', '#', '\\', '|'])
        || path.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    for part in path.split('/') {
        if matches!(part, "" | "." | "..") {
            return None;
        }
        if part.contains('%') {
            let mut bytes = part.bytes();
            while let Some(ch) = bytes.next() {
                if ch == b'%' {
                    let a = char::from(bytes.next()?).to_digit(16)?;
                    let b = char::from(bytes.next()?).to_digit(16)?;
                    if matches!(a * 16 + b, 0..=31 | 47 | 92 | 127) {
                        return None;
                    }
                }
            }
            if matches!(
                part.to_ascii_lowercase().replace("%2e", ".").as_str(),
                "." | ".."
            ) {
                return None;
            }
        }
    }
    let url = Url::parse(uri).ok()?;
    if url.has_host() {
        return None;
    }
    let result = url.to_file_path().ok()?;
    local(&result).then_some(result)
}

fn position(value: &Value) -> Option<(usize, usize)> {
    let coordinate = |key: &str| {
        usize::try_from(value[key].as_u64()?)
            .ok()
            .filter(|n| *n <= i32::MAX as usize)
    };
    Some((coordinate("line")?, coordinate("character")?))
}

fn location(value: &Value) -> Option<Location> {
    let (uri, range) = match (value.get("uri"), value.get("targetUri")) {
        (Some(uri), None) => (uri, &value["range"]),
        (None, Some(uri)) => (uri, &value["targetSelectionRange"]),
        _ => return None,
    };
    let start = position(&range["start"])?;
    if start > position(&range["end"])? {
        return None;
    }
    Some(Location {
        path: file_path(uri.as_str()?)?,
        row: start.0,
        utf16: start.1,
    })
}

fn locations(root: &Path, response: &Value) -> Result<Vec<Location>, String> {
    let items = match response {
        Value::Null => return Ok(Vec::new()),
        Value::Object(_) => std::slice::from_ref(response),
        Value::Array(items) => items.as_slice(),
        _ => return Err("语言服务返回的目标格式无效".into()),
    };
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for target in items.iter().filter_map(location) {
        // Path components distinguish sibling prefixes and normalize Windows drive letters.
        // Never stat or canonicalize anything returned by a server here.
        if target.path != root && target.path.starts_with(root) && seen.insert(target.clone()) {
            if targets.len() == 100 {
                return Err("项目导航匹配超过 100 条，请缩小查询范围".into());
            }
            targets.push(target);
        }
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappings_and_unicode_cursor() {
        for (name, id) in [
            ("a.rs", "rust"),
            ("a.c", "c"),
            ("a.C", "cpp"),
            ("a.hxx", "cpp"),
            ("a.mts", "typescript"),
            ("a.tsx", "typescriptreact"),
            ("a.cjs", "javascript"),
            ("a.jsx", "javascriptreact"),
        ] {
            assert_eq!(language(Path::new(name)), Some(id));
        }
        assert_eq!(language(Path::new("no.css")), None);
        assert_eq!(
            cursor("a\r\n🙂中", 1, 2),
            Some(Position {
                line: 1,
                character: 3
            })
        );
        assert!(cursor("a\r\n", 0, 2).is_none());
        assert!(cursor("", 3, 0).is_none());
        assert!(cursor("🙂", 0, 2).is_none());
    }

    #[test]
    fn reject_ambiguous_or_nonlocal_file_uris_before_normalization() {
        for uri in [
            "file://localhost/C:/a",
            "file://host/C:/a",
            "file:////host/a",
            "file:///C:/a?x",
            "file:///C:/a#x",
            "file:///C:/x%23a#b",
            "file:///C:/x:y",
            "file:///C:/x%3ay",
            "file:///C:/a\\b",
            "file:///C:/a//b",
            "file:///C:/../b",
            "file:///C:/a/.%2E/b",
            "file:///C:/x/%2e%2e/b",
            "file:///C:/a%2fb",
            "file:///C:/a%5Cb",
            "file:///C:/a%00b",
            "file:///C:/a%E2%80%AEb",
            "file:///C:/a\nb",
            "file:///C:/a%FF",
            "file:///C:/a%",
            "file:///C:/b%xx",
            "https://host",
            "untitled:document",
        ] {
            assert!(file_path(uri).is_none(), "{uri:?}");
        }
    }

    #[test]
    fn only_distinct_in_project_ordered_locations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let file = root.join("中文 #%.rs");
        let uri = Url::from_file_path(&file).unwrap();
        let sibling = Url::from_file_path(root.with_file_name("src_other").join("a.rs")).unwrap();
        let point = json!({"line":9,"character":3});
        let range = json!({"start":point, "end":point});
        let entry = json!({"uri":uri.as_str(),"range":range});
        let result = json!([
            {"targetUri":uri.as_str(),"targetRange":range,"targetSelectionRange":range},
            entry, entry,
            {"uri":sibling.as_str(),"range":range},
            {"uri":uri.as_str(),"range":{"start":point,"end":{"line":8,"character":8}}},
            {"uri":uri.as_str(),"range":{"start":{"line":0,"character":-1},"end":point}},
            {"uri":uri.as_str(),"range":{"start":{"line":0,"character":2147483648u64},"end":point}},
            {"uri":uri.as_str(),"targetUri":uri.as_str(),"range":range},
            {"uri":uri.as_str(),"range":{"start":point}},
        ]);
        assert_eq!(
            locations(&root, &result).unwrap(),
            [Location {
                path: file,
                row: 9,
                utf16: 3
            }]
        );
        assert!(locations(&root, &Value::Null).unwrap().is_empty());
        assert!(locations(&root, &json!(123)).is_err());
    }

    #[test]
    fn never_silently_truncate_locations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let uri = Url::from_file_path(root.join("a.rs")).unwrap();
        let mut entries: Vec<_> = (0..101)
            .map(|row| {
                let p = json!({"line":row,"character":0});
                json!({"uri":uri.as_str(),"range":{"start":p,"end":p}})
            })
            .collect();
        assert!(
            locations(root, &Value::Array(entries.clone()))
                .unwrap_err()
                .contains("100")
        );
        entries.pop();
        assert_eq!(locations(root, &Value::Array(entries)).unwrap().len(), 100);
    }

    #[cfg(windows)]
    #[test]
    fn windows_drives_and_tool_paths() {
        let root = Path::new(r"C:\Root");
        assert!(file_path("file:///C:").is_none());
        assert!(file_path("file:///C%3A").is_none());
        assert!(
            file_path("file:///c%3A/Root/main.ts")
                .unwrap()
                .starts_with(root)
        );
        assert!(inside(root, Path::new(r"c:\rOoT\tool.exe")));
        assert!(!inside(root, Path::new(r"C:\RootExtra\tool.exe")));
        assert!(!local(Path::new(r"\\server\share\a.exe")));
        assert!(!local(Path::new(r"\\?\UNC\host\root\a.exe")));
        assert!(!installed(Path::new("node.exe"), false));
    }
}
