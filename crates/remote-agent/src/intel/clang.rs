//! One deployment-approved clangd, one restricted compile command, one
//! snapshot. Never trust file paths or edits returned by the server.
#[allow(dead_code)]
pub(super) mod cache;
pub(super) mod database;

use super::{ClangdState, Failure, Feature, QueryError, Reply, Request, line};
use forge_tools::{
    lsp::{LspClient, Position},
    workspace,
};
use serde_json::Value;
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
    process::Command,
    time::Duration,
};
use url::Url;

pub(super) fn diagnostic(failure: Failure) -> QueryError {
    use ClangdState::*;
    let (state, message) = match failure {
        Failure::Invalid => return super::INVALID.into(),
        Failure::Unconfigured => (
            ServerMissing,
            "请在代理环境将 FORGETERM_CLANGD 指向工程外的可信 clangd 绝对路径",
        ),
        Failure::Root => (
            RootMissing,
            "请设置代理 FORGETERM_CLANGD_ROOT 为登录目录下的可信工程绝对路径，并确认当前文件属于该工程且无链接",
        ),
        Failure::Database => (
            DatabaseMissing,
            "远端项目根及当前文件所属子工程缺少有效的 compile_commands.json，请重新生成并检查大小和权限",
        ),
        Failure::NoEntry => (
            NoEntry,
            "compile_commands.json 中没有此文件的编译条目，请更新编译库",
        ),
        Failure::Unavailable => (
            Unavailable,
            "远端 clangd 无法启动、响应超时或返回格式错误，请检查版本与部署",
        ),
        Failure::NotFound => (Ready, "clangd 未找到当前文档内的定义"),
        Failure::OtherDocument => (Ready, "定义在其他文件，本次仅授权当前文档，未打开目标"),
    };
    QueryError {
        message: message.into(),
        clangd: Some(state),
    }
}

pub(super) fn prefix(line: &str, col: usize) -> &str {
    let end = line
        .char_indices()
        .nth(col)
        .map_or(line.len(), |(byte, _)| byte);
    line[..end]
        .rsplit(|c: char| !ident(c))
        .next()
        .unwrap_or_default()
}

fn ident(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn choices(response: &Value, head: &str) -> Result<Vec<String>, Failure> {
    if response.is_null() || head.len() > 128 {
        return Ok(Vec::new());
    }
    let items = response
        .as_array()
        .or_else(|| response["items"].as_array())
        .ok_or(Failure::Unavailable)?;
    let mut names = Vec::new();
    let prefix = head.to_ascii_lowercase();
    for item in items {
        // clangd labels can include a signature. Never run a completion
        // command or apply its edits, snippets or additional includes.
        let Some(label) = item["label"].as_str() else {
            continue;
        };
        let name = item["filterText"].as_str().unwrap_or_else(|| {
            let label = label.trim();
            label
                .split_once('(')
                .map_or(label, |(name, _)| name.trim_end())
        });
        if name.is_empty()
            || name.len() > 128
            || !name.chars().all(ident)
            || name.as_bytes()[0].is_ascii_digit()
            || !name.to_ascii_lowercase().starts_with(&prefix)
            || names.iter().any(|s: &String| s == name)
        {
            continue;
        }
        names.push(name.to_owned());
        if names.len() == 12 {
            break;
        }
    }
    Ok(names)
}

pub(super) fn target(response: &Value, file: &Path, req: &Request<'_>) -> Result<Reply, Failure> {
    let items = match response {
        Value::Null => return Err(Failure::NotFound),
        Value::Object(_) => std::slice::from_ref(response),
        Value::Array(items) => items.as_slice(),
        _ => return Err(Failure::Unavailable),
    };
    let mut failure = Failure::NotFound;
    for item in items {
        let (uri, range) = match (item.get("uri"), item.get("targetUri")) {
            (Some(uri), None) => (uri, &item["range"]),
            (None, Some(uri)) => (uri, &item["targetSelectionRange"]),
            _ => return Err(Failure::Unavailable),
        };
        let path = uri
            .as_str()
            .and_then(|s| Url::parse(s).ok())
            .filter(|u| {
                u.scheme() == "file"
                    && !u.has_host()
                    && u.query().is_none()
                    && u.fragment().is_none()
            })
            .and_then(|u| u.to_file_path().ok())
            .ok_or(Failure::Unavailable)?;
        // No filesystem operation on a server-supplied path.
        if path != file {
            failure = Failure::OtherDocument;
            continue;
        }
        let position = |key: &str| {
            let pos = &range[key];
            let row = usize::try_from(pos["line"].as_u64()?).ok()?;
            let col = usize::try_from(pos["character"].as_u64()?).ok()?;
            req.accepts(&Reply::Definition(row, col))
                .then_some((row, col))
        };
        let start = position("start").ok_or(Failure::Unavailable)?;
        if start > position("end").ok_or(Failure::Unavailable)? {
            return Err(Failure::Unavailable);
        }
        return Ok(Reply::Definition(start.0, start.1));
    }
    Err(failure)
}

pub(super) fn canonical(path: &Path) -> Option<PathBuf> {
    let resolved = fs::canonicalize(path).ok()?;
    #[cfg(windows)]
    if let Some(s) = resolved.to_str()?.strip_prefix(r"\\?\") {
        return Some(PathBuf::from(s));
    }
    Some(resolved)
}

pub(super) fn absolute(path: &Path) -> bool {
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
    {
        return false;
    }
    path.is_absolute()
        && !path.components().any(|c| c == Component::ParentDir)
        && path
            .to_str()
            .is_some_and(|s| !s.starts_with("//") && !s.chars().any(crate::forbidden))
}

fn resolve(relative: &str) -> Option<(PathBuf, PathBuf)> {
    let home = canonical(&env::current_dir().ok()?)?;
    let root = PathBuf::from(env::var_os("FORGETERM_CLANGD_ROOT")?);
    if !absolute(&root) || root == home || !root.starts_with(&home) || canonical(&root)? != root {
        return None;
    }
    let file = home.join(relative.strip_prefix("./")?);
    if !file.starts_with(&root) || canonical(&file)? != file {
        return None;
    }
    let m = file.symlink_metadata().ok()?;
    (m.is_file() && m.len() <= super::MAX_TEXT as u64).then_some((root, file))
}

fn launch(server: &Path, commands: &Path) -> Result<Command, Failure> {
    let mut command = Command::new(server);
    command
        .current_dir(server.parent().ok_or(Failure::Unconfigured)?)
        .env_clear()
        .args([
            "--enable-config=false",
            "--background-index=false",
            "--clang-tidy=false",
            "--header-insertion=never",
            "--pch-storage=memory",
            "--log=error",
            "-j=2",
        ])
        .arg(format!(
            "--compile-commands-dir={}",
            commands.to_str().ok_or(Failure::Unavailable)?
        ));
    for key in ["SystemRoot", "WINDIR", "TMPDIR", "TEMP", "TMP"] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    Ok(command)
}

pub(super) fn execute(req: &Request<'_>, relative: &str) -> Result<Reply, Failure> {
    // Reuse the explicit Clang registration. No PATH, repository command,
    // compilation driver, shell expansion or automatic editor discovery.
    let configured =
        workspace::server(Path::new("snapshot.c")).map_err(|_| Failure::Unconfigured)?;
    let server = canonical(&configured)
        .filter(|path| absolute(path))
        .ok_or(Failure::Unconfigured)?;
    let (root, file) = resolve(relative).ok_or(Failure::Root)?;
    if server.starts_with(&root) || configured.starts_with(&root) {
        return Err(Failure::Unconfigured);
    }
    let lang = match file.extension().and_then(|s| s.to_str()) {
        Some("c" | "h") => "c",
        _ => "cpp",
    };
    let commands = database::prepare(&root, &file, lang)?;
    let mut command = launch(&server, commands.path())?;
    let root_uri = Url::from_file_path(&root).map_err(|_| Failure::Root)?;
    let uri = Url::from_file_path(&file).map_err(|_| Failure::Root)?;
    let source = line(&req.text, req.row).ok_or(Failure::Invalid)?;
    let pos = Position {
        line: req.row as u32,
        character: source
            .chars()
            .take(req.col)
            .map(char::len_utf16)
            .sum::<usize>() as u32,
    };
    let mut client = LspClient::start(
        &mut command,
        Some(root_uri.as_str()),
        Duration::from_secs(7),
        |_, _| {},
    )
    .map_err(|_| Failure::Unavailable)?;
    client
        .did_open(uri.as_str(), lang, &req.text)
        .map_err(|_| Failure::Unavailable)?;
    let result = match req.feature {
        Feature::Definition => {
            let response = client
                .definition(uri.as_str(), pos)
                .map_err(|_| Failure::Unavailable)?;
            target(&response, &file, req)
        }
        Feature::Completion => {
            let response = client
                .completion(uri.as_str(), pos)
                .map_err(|_| Failure::Unavailable)?;
            choices(&response, prefix(source, req.col)).map(Reply::Completions)
        }
    };
    let _ = client.did_close(uri.as_str());
    let _ = client.shutdown();
    result
}
