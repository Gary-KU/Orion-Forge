//! Single-query, read-only workspace RPC. No shell command or absolute path in the payload.
use forge_tools::transport::ToolProcess;
use serde::{Deserialize, Serialize};
use std::{
    io,
    process::Command,
    time::{Duration, Instant},
};

mod capture;
pub mod git;
pub mod index;
pub mod install;
pub mod intel;
pub mod save;
mod scan;
pub mod tags;

const VERSION: u16 = 1;
const LIMIT: usize = 100;
const MAX_FRAME: usize = 256 * 1024;
const INVALID: &str = "远程搜索协议或返回路径无效，请检查代理版本";
const CONNECTION: &str =
    "无法连接远程搜索代理，请检查主机密钥、公钥和 ~/.local/bin/forge-remote-agent";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u16,
    root: String,
    query: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Hit {
    /// Relative to the selected project directory, using SFTP separators.
    pub path: String,
    /// One based.
    pub line: u32,
    pub preview: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub hits: Vec<Hit>,
    pub partial: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    version: u16,
    result: Result<Report, Failure>,
}

#[derive(Serialize, Deserialize)]
enum Failure {
    Version,
    Invalid,
    Unavailable,
    Cancelled,
}

fn forbidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn visible_path(path: &str) -> bool {
    if path.len() > 1024 {
        return false;
    }
    let mut parent = ".".to_owned();
    for part in path.split('/') {
        if part.is_empty() || part.starts_with('.') {
            return false;
        }
        let Ok(next) = forge_remote::browser::directory_path(&parent, part) else {
            return false;
        };
        parent = next;
    }
    true
}

fn valid(root: &str, query: &str) -> bool {
    root.strip_prefix("./").is_some_and(visible_path)
        && !query.trim().is_empty()
        && query.len() <= 256
        && !query.chars().any(forbidden)
}

/// The command is constructed by the desktop using a fixed SSH command or
/// a local fixture. Timeout and cancellation both drop the owned process.
pub fn search(
    mut command: Command,
    root: &str,
    query: &str,
    cancelled: impl Fn() -> bool,
) -> Result<Report, String> {
    if !valid(root, query) {
        return Err("请先进入非隐藏项目子目录，并输入 1 至 256 字节的搜索词".into());
    }
    if cancelled() {
        return Err("已取消搜索".into());
    }
    let request = Request {
        version: VERSION,
        root: root.into(),
        query: query.into(),
    };
    let body = serde_json::to_vec(&request).map_err(|_| INVALID)?;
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
    child.send(body).map_err(|_| CONNECTION)?;
    loop {
        if cancelled() {
            return Err("已取消搜索".into());
        }
        if Instant::now() >= deadline {
            return Err("远程搜索超时，请缩小目录范围".into());
        }
        match child.recv(Duration::from_millis(40)) {
            Ok(raw) => return decode(root, &raw),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => (),
            Err(_) => return Err(CONNECTION.into()),
        }
    }
}

fn decode(root: &str, raw: &[u8]) -> Result<Report, String> {
    if raw.len() > MAX_FRAME {
        return Err(INVALID.into());
    }
    let reply: Response = serde_json::from_slice(raw).map_err(|_| INVALID)?;
    if reply.version != VERSION {
        return Err(INVALID.into());
    }
    let result = reply.result.map_err(|f| match f {
        Failure::Version | Failure::Invalid => INVALID,
        Failure::Unavailable => "远端项目目录不可访问、超限或不符合路径限制",
        Failure::Cancelled => "远程代理已停止搜索",
    })?;
    if !valid_hits(&root[2..], &result) {
        return Err(INVALID.into());
    }
    Ok(result)
}

fn valid_hits(dir: &str, report: &Report) -> bool {
    report.hits.len() <= LIMIT
        && report.hits.iter().all(|hit| {
            (1..=1_048_576).contains(&hit.line)
                && hit.preview.chars().count() <= 160
                && !hit.preview.chars().any(forbidden)
                && if dir.is_empty() {
                    visible_path(&hit.path)
                } else {
                    visible_path(&format!("{dir}/{}", hit.path))
                }
        })
}

/// A mounted path must come from the live SFTP grant. Use a dedicated pipe
/// so a scan never occupies the interactive Git or language-service client.
pub fn search_project(
    project: &forge_remote::browser::ProjectRoot,
    folder: &str,
    query: &str,
    cancelled: impl Fn() -> bool,
) -> Result<Report, String> {
    if !project.contains(folder) {
        return Err(INVALID.into());
    }
    let dir = if folder == project.path() {
        ""
    } else {
        folder
            .strip_prefix(project.path())
            .and_then(|s| s.strip_prefix('/'))
            .ok_or(INVALID)?
    };
    let action = index::Action::TextSearch {
        dir: dir.into(),
        query: query.into(),
    };
    match index::Client::default().request_detailed(project, &Default::default(), action, cancelled)
    {
        Ok(index::ResultSet::TextSearch(report))
            if report
                .hits
                .iter()
                .all(|hit| project.contains(&format!("{folder}/{}", hit.path))) =>
        {
            Ok(report)
        }
        Err(e) if e.code == index::ErrorCode::AgentUnavailable => {
            Err("挂载目录搜索需要新版代理，请按 Ctrl+Shift+I 检查配套代理和连接".into())
        }
        Err(e) => Err(e.message),
        _ => Err(INVALID.into()),
    }
}

/// Handle exactly one versioned search. The response carries no raw OS errors.
pub fn respond(root: &std::path::Path, raw: &[u8], interrupted: impl Fn() -> bool) -> Vec<u8> {
    let result = match serde_json::from_slice::<Request>(raw) {
        Ok(r) if r.version != VERSION => Err(Failure::Version),
        Ok(r) if valid(&r.root, &r.query) => scan::run(root, &r, interrupted),
        _ => Err(Failure::Invalid),
    };
    serde_json::to_vec(&Response {
        version: VERSION,
        result,
    })
    .expect("serializable search response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_ssh_and_fixed_command() {
        let spec = forge_remote::search_agent("user@[::1]:2222").unwrap();
        assert!(
            spec.args.ends_with(
                &[
                    "-p",
                    "2222",
                    "--",
                    "user@::1",
                    "./.local/bin/forge-remote-agent --stdio"
                ]
                .map(str::to_owned)
            )
        );
        for flag in [
            "-T",
            "-x",
            "StrictHostKeyChecking=yes",
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
            "BatchMode=yes",
        ] {
            assert!(spec.args.iter().any(|s| s == flag));
        }
        for bad in [
            "host;whoami",
            "-oProxyCommand=x",
            "x@h $(echo test)",
            "../remote",
        ] {
            assert!(forge_remote::search_agent(bad).is_err());
        }
    }

    #[test]
    fn validate_both_ends_before_accepting_untrusted_data() {
        for dir in [
            ".",
            "./.ssh",
            "./project/../other",
            "./a//b",
            "./path\\file",
            "/abs",
            "./a/\u{202e}b",
        ] {
            assert!(!valid(dir, "hello"));
        }
        assert!(!valid("./project", "   "));
        assert!(!valid("./project", &"a".repeat(257)));
        assert!(valid("./project", "hello; $HOME 你好"));
        for (version, path, line, preview) in [
            (1, "../bad", 1, ""),
            (1, ".env", 1, ""),
            (1, "file", 0, ""),
            (2, "ok", 1, ""),
            (1, "f", 1, "\u{202e}"),
        ] {
            let response = Response {
                version,
                result: Ok(Report {
                    partial: false,
                    hits: vec![Hit {
                        path: path.into(),
                        line,
                        preview: preview.into(),
                    }],
                }),
            };
            assert!(decode("./project", &serde_json::to_vec(&response).unwrap()).is_err());
        }
        for raw in [
            br#"{}"#.as_slice(),
            br#"{"version":2,"root":"./p","query":"q"}"#,
            br#"{"version":1,"root":"./p","query":"q","command":"bad"}"#,
        ] {
            let response = respond(std::path::Path::new("."), raw, || false);
            assert!(decode("./p", &response).is_err());
        }
    }
}
