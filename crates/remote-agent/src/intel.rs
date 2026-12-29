//! One explicitly authorized document per fixed SSH exec channel. CSS v1
//! stays anonymous. Clang v2 additionally names a visible login-relative
//! document. The deployment owns the server and project root.
mod clang;
pub(crate) mod fallback;
#[allow(dead_code)]
pub(crate) mod impl_fallback;
#[allow(dead_code)]
pub(crate) mod java;
pub mod pool;
use forge_tools::{
    desktop,
    transport::{ToolProcess, read_frame, write_frame},
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    io,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

const VERSION: u16 = 1;
const CLANG_VERSION: u16 = 2;
const MAX_TEXT: usize = 1024 * 1024;
const MAX_REQUEST: usize = 2 * MAX_TEXT + 4096;
const INVALID: &str = "远程语言请求或结果无效，请检查代理版本";
const CONNECTION: &str = "无法连接远程语言代理，请检查公钥、主机密钥和代理版本";
const CANCELLED: &str = "已取消远程语言请求";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Feature {
    Definition,
    Completion,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    /// Zero-based line and UTF-16 column, validated against the submitted snapshot.
    Definition(usize, usize),
    /// Plain display identifiers, never snippets or server-supplied edits.
    Completions(Vec<String>),
}

/// Last authorized probe only. Never launch a server for a status label.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum ClangdState {
    #[default]
    Unknown,
    Ready,
    ServerMissing,
    RootMissing,
    DatabaseMissing,
    NoEntry,
    Unavailable,
}

impl ClangdState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "clangd 未检查",
            Self::Ready => "clangd 就绪",
            Self::ServerMissing => "clangd 未配置",
            Self::RootMissing => "clangd 工程未授权",
            Self::DatabaseMissing => "clangd 编译库不可用",
            Self::NoEntry => "clangd 无编译条目",
            Self::Unavailable => "clangd 不可用",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct QueryError {
    pub message: String,
    pub clangd: Option<ClangdState>,
}

impl From<&str> for QueryError {
    fn from(message: &str) -> Self {
        Self {
            message: message.into(),
            clangd: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Language {
    Css,
    Scss,
    Less,
    Clang,
}

impl Language {
    fn for_path(path: &str) -> Option<Self> {
        if !crate::visible_path(path.strip_prefix("./")?) {
            return None;
        }
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "css" => Some(Self::Css),
            "scss" => Some(Self::Scss),
            "less" => Some(Self::Less),
            "c" | "h" | "cc" | "cpp" | "hpp"
                if path.split('/').skip(1).all(forge_project::public_name)
                    && !path.chars().any(crate::forbidden) =>
            {
                Some(Self::Clang)
            }
            _ => None,
        }
    }

    fn version(self) -> u16 {
        if self == Self::Clang {
            CLANG_VERSION
        } else {
            VERSION
        }
    }

    fn document(self) -> &'static Path {
        // Only the suffix is used to choose the language for an untitled URI.
        Path::new(match self {
            Self::Css => "snapshot.css",
            Self::Scss => "snapshot.scss",
            Self::Less => "snapshot.less",
            Self::Clang => unreachable!("clangd needs a validated file path"),
        })
    }
}

/// Accept the same visible, login-relative SFTP paths as remote search.
pub fn supported(path: &str) -> bool {
    Language::for_path(path).is_some()
}

pub fn is_clang(path: &str) -> bool {
    Language::for_path(path) == Some(Language::Clang)
}

/// The desktop uses this exact span when accepting a plain identifier.
pub fn prefix_len(path: &str, line: &str, col: usize) -> usize {
    if is_clang(path) {
        clang::prefix(line, col).chars().count()
    } else {
        desktop::prefix_len(line, col)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<'a> {
    version: u16,
    language: Language,
    #[serde(default, borrow, skip_serializing_if = "Option::is_none")]
    path: Option<Cow<'a, str>>,
    feature: Feature,
    row: usize,
    col: usize,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    version: u16,
    result: Result<Reply, Failure>,
}

#[derive(Debug, Serialize, Deserialize)]
enum Failure {
    Invalid,
    Unconfigured,
    NotFound,
    Unavailable,
    Root,
    Database,
    NoEntry,
    OtherDocument,
}

fn line(text: &str, row: usize) -> Option<&str> {
    let value = text.split('\n').nth(row)?;
    Some(value.strip_suffix('\r').unwrap_or(value))
}

fn valid_snapshot(text: &str, row: usize, col: usize) -> bool {
    let bytes = text.as_bytes();
    bytes.len() <= MAX_TEXT
        && bytes.iter().enumerate().all(|(i, &b)| match b {
            // Remote LSP positions are meaningful only for LF/CRLF documents.
            b'\r' => bytes.get(i + 1) == Some(&b'\n'),
            b'\n' | b'\t' => true,
            _ => b >= 32,
        })
        && line(text, row).is_some_and(|s| col <= s.chars().count())
}

impl Request<'_> {
    fn valid(&self) -> bool {
        let bytes = self.text.as_bytes();
        self.version == self.language.version()
            && match self.language {
                Language::Clang => {
                    self.path.as_deref().is_some_and(is_clang)
                        && !forge_project::binary_or_private(bytes)
                }
                _ => self.path.is_none(),
            }
            && valid_snapshot(&self.text, self.row, self.col)
    }

    fn execute(self) -> Result<Reply, Failure> {
        if !self.valid() {
            return Err(Failure::Invalid);
        }
        if let Some(path) = self.path.as_deref() {
            return clang::execute(&self, path);
        }
        // Agent sessions never use the desktop's automatic editor discovery.
        // The server administrator must opt in via a trusted absolute JS entry.
        let server = std::env::var_os("FORGETERM_CSS_SERVER").ok_or(Failure::Unconfigured)?;
        let server = Path::new(&server);
        if !server.is_absolute()
            || server.extension() != Some(std::ffi::OsStr::new("js"))
            || !server.is_file()
        {
            return Err(Failure::Unconfigured);
        }
        let path = self.language.document();
        match self.feature {
            Feature::Definition => desktop::definition(path, &self.text, self.row, self.col)
                .map(|(_, row, col)| Reply::Definition(row, col))
                .map_err(|err| match err.as_str() {
                    "未找到定义" | "仅支持在当前文档内跳转到定义" => {
                        Failure::NotFound
                    }
                    _ => Failure::Unavailable,
                }),
            Feature::Completion => desktop::complete(path, &self.text, self.row, self.col)
                .map(Reply::Completions)
                .map_err(|_| Failure::Unavailable),
        }
    }

    fn accepts(&self, reply: &Reply) -> bool {
        match (self.feature, reply) {
            (Feature::Definition, Reply::Definition(row, col)) => {
                let Some(target) = line(&self.text, *row) else {
                    return false;
                };
                let mut remaining = *col;
                for ch in target.chars() {
                    if remaining == 0 {
                        break;
                    }
                    let Some(next) = remaining.checked_sub(ch.len_utf16()) else {
                        return false;
                    };
                    remaining = next;
                }
                remaining == 0
            }
            (Feature::Completion, Reply::Completions(items)) => {
                let Some(source) = line(&self.text, self.row) else {
                    return false;
                };
                let count = prefix_len(self.path.as_deref().unwrap_or_default(), source, self.col);
                if count > 128 {
                    return items.is_empty();
                }
                let prefix = source
                    .chars()
                    .skip(self.col - count)
                    .take(count)
                    .collect::<String>()
                    .to_ascii_lowercase();
                items.len() <= 12
                    && items.iter().enumerate().all(|(index, name)| {
                        !name.is_empty()
                            && name.len() <= 128
                            && name.chars().all(|c| {
                                c.is_alphanumeric()
                                    || c == '_'
                                    || (c == '-' && self.language != Language::Clang)
                            })
                            && name.to_ascii_lowercase().starts_with(&prefix)
                            && !items[..index].contains(name)
                    })
            }
            _ => false,
        }
    }

    fn decode(&self, raw: &[u8]) -> Result<Reply, QueryError> {
        if raw.len() > 4096 {
            return Err(INVALID.into());
        }
        let response: Response = serde_json::from_slice(raw).map_err(|_| INVALID)?;
        if response.version != self.version {
            return Err(INVALID.into());
        }
        let reply = response.result.map_err(|err| {
            if self.language == Language::Clang {
                return clang::diagnostic(err);
            }
            QueryError::from(match err {
                Failure::Unconfigured => "请在远端为代理配置可信 CSS 服务入口 FORGETERM_CSS_SERVER",
                Failure::NotFound => "远端语言服务未找到当前文档内的定义",
                Failure::Unavailable => "远端 CSS 服务不可用，请检查 Node.js 和语言服务配置",
                _ => INVALID,
            })
        })?;
        self.accepts(&reply)
            .then_some(reply)
            .ok_or_else(|| INVALID.into())
    }
}

/// Run on the desktop worker after the user confirms sending this snapshot.
/// Input rows and Unicode scalar columns are zero-based. Never retry a request.
pub fn query(
    command: Command,
    path: &str,
    text: &str,
    row: usize,
    col: usize,
    feature: Feature,
    cancelled: impl Fn() -> bool,
) -> Result<Reply, String> {
    query_checked(command, path, text, row, col, feature, cancelled).map_err(|e| e.message)
}

pub fn query_checked(
    mut command: Command,
    path: &str,
    text: &str,
    row: usize,
    col: usize,
    feature: Feature,
    cancelled: impl Fn() -> bool,
) -> Result<Reply, QueryError> {
    let language =
        Language::for_path(path).ok_or("请选择非隐藏的远程 CSS、SCSS、Less 或 C/C++ 文档")?;
    let request = Request {
        version: language.version(),
        language,
        path: (language == Language::Clang).then_some(Cow::Borrowed(path)),
        feature,
        row,
        col,
        text: Cow::Borrowed(text),
    };
    if cancelled() {
        return Err(CANCELLED.into());
    }
    if !request.valid() {
        return Err("请检查光标位置和文档内容，远程语言服务仅支持 1 MiB 以内的文本".into());
    }
    let raw = serde_json::to_vec(&request).map_err(|_| INVALID)?;
    let deadline = Instant::now() + Duration::from_secs(30);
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
    if cancelled() {
        return Err(CANCELLED.into());
    }
    child.send(raw).map_err(|_| CONNECTION)?;
    loop {
        if cancelled() {
            return Err(CANCELLED.into());
        }
        if Instant::now() >= deadline {
            return Err("远程语言服务超时".into());
        }
        match child.recv(Duration::from_millis(40)) {
            Ok(raw) if !cancelled() => return request.decode(&raw),
            Ok(_) => return Err(CANCELLED.into()),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => (),
            Err(_) => return Err(CONNECTION.into()),
        }
    }
}

fn respond(raw: &[u8]) -> Response {
    let request = (raw.len() <= MAX_REQUEST)
        .then(|| serde_json::from_slice::<Request<'_>>(raw).ok())
        .flatten();
    Response {
        version: request.as_ref().map_or(VERSION, |r| r.language.version()),
        result: request.ok_or(Failure::Invalid).and_then(Request::execute),
    }
}

/// Handle exactly one request. No project paths or raw tool errors are exposed.
pub fn serve() -> io::Result<()> {
    let raw = read_frame(&mut io::stdin().lock())?;
    let response = serde_json::to_vec(&respond(&raw))?;
    write_frame(&mut io::stdout().lock(), &response)
}

#[cfg(test)]
mod tests;
