//! Worker-thread language features for CSS-family buffers. Never run commands returned by a server.
use crate::lsp::{LspClient, Position};
use serde_json::Value;
use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const SERVER_RELATIVE: &str =
    "resources/app/extensions/css-language-features/server/dist/node/cssServerMain.js";

fn identifier(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

fn before_column(line: &str, col: usize) -> Option<&str> {
    let mut chars = line.chars();
    for _ in 0..col {
        chars.next()?;
    }
    Some(&line[..line.len() - chars.as_str().len()])
}

/// Number of Unicode scalars immediately before the caret to replace on acceptance.
/// Use only if the original document revision and caret still match.
pub fn prefix_len(text_line: &str, col: usize) -> usize {
    before_column(text_line, col)
        .map(|s| s.chars().rev().take_while(|&c| identifier(c)).count())
        .unwrap_or(0)
}

fn at_cursor(text: &str, row: usize, col: usize) -> Result<(Position, &str), String> {
    let line = text.split('\n').nth(row).ok_or("行号超出文档范围")?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let head = before_column(line, col).ok_or("列号超出行范围")?;
    let start = head
        .rfind(|c: char| !identifier(c))
        .map_or(0, |i| i + head[i..].chars().next().unwrap().len_utf8());
    Ok((
        Position {
            line: row as u32,
            character: head.encode_utf16().count() as u32,
        },
        &head[start..],
    ))
}

fn choices(response: &Value, prefix: &str) -> Vec<String> {
    let Some(items) = response.as_array().or_else(|| response["items"].as_array()) else {
        return Vec::new();
    };
    let prefix = prefix.to_ascii_lowercase();
    // Use only the display identifier, never insert snippets, apply edits or execute commands.
    let mut names: Vec<_> = items
        .iter()
        .filter_map(|item| item["label"].as_str())
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 128
                && name.chars().all(identifier)
                && name.to_ascii_lowercase().starts_with(&prefix)
        })
        .collect();
    names.sort_unstable_by_key(|name| (name.len(), *name));
    names.dedup();
    names.into_iter().take(12).map(str::to_owned).collect()
}

fn local_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        {
            return false;
        }
    }
    path.is_absolute()
        && !path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
}

fn installed(path: &Path) -> bool {
    local_path(path) && path.is_file()
}

#[cfg(windows)]
fn registered_vscode() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let system = PathBuf::from(env::var_os("SystemRoot")?).join("System32");
    let reg = system.join("reg.exe");
    if !installed(&reg) {
        return None;
    }
    // Query a fixed registry value, never run the registered command or its arguments.
    let result = Command::new(reg)
        .current_dir(system)
        .args([
            "query",
            r"HKCR\Applications\Code.exe\shell\open\command",
            "/ve",
        ])
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&result.stdout);
    let path = PathBuf::from(
        text.split_once("REG_SZ")?
            .1
            .trim()
            .strip_prefix('"')?
            .split_once('"')?
            .0,
    );
    if !path.file_name()?.eq_ignore_ascii_case("Code.exe") || !installed(&path) {
        return None;
    }
    Some(path.parent()?.to_path_buf())
}

fn locate_server() -> Result<PathBuf, String> {
    if let Some(setting) = env::var_os("FORGETERM_CSS_SERVER") {
        let path = PathBuf::from(setting);
        if installed(&path) {
            return Ok(path);
        }
        return Err("FORGETERM_CSS_SERVER 必须是本机已安装的可信服务程序绝对路径".into());
    }
    #[cfg(windows)]
    if let Some(server) = registered_vscode()
        .map(|base| base.join(SERVER_RELATIVE))
        .filter(|p| installed(p))
    {
        return Ok(server);
    }
    [
        ("ProgramFiles", "Microsoft VS Code"),
        ("LOCALAPPDATA", "Programs/Microsoft VS Code"),
    ]
    .into_iter()
    .filter_map(|(key, subdir)| {
        env::var_os(key).map(|base| PathBuf::from(base).join(subdir).join(SERVER_RELATIVE))
    })
    .find(|path| installed(path))
    .ok_or_else(|| "未找到 CSS 语言服务，请设置 FORGETERM_CSS_SERVER 绝对路径".into())
}

fn server_command() -> Result<Command, String> {
    let server = locate_server()?;
    let extension = server
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let mut cmd = if extension.eq_ignore_ascii_case("js") {
        #[cfg(windows)]
        let node = env::var_os("FORGETERM_NODE")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("ProgramFiles").map(|root| PathBuf::from(root).join("nodejs/node.exe"))
            })
            .filter(|p| {
                p.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("node.exe"))
                    && installed(p)
            })
            .ok_or("请通过 FORGETERM_NODE 指定可信 node.exe 的绝对路径")?;
        // A remote account may opt into a trusted installation. Never search
        // PATH or resolve a runtime relative to a checkout on the server.
        #[cfg(not(windows))]
        let node = {
            let path = env::var_os("FORGETERM_NODE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/usr/bin/node"));
            if path.file_name() != Some(std::ffi::OsStr::new("node")) || !installed(&path) {
                return Err("请通过 FORGETERM_NODE 指定可信 node 的绝对路径".into());
            }
            path
        };
        let mut command = Command::new(node);
        command.arg(&server);
        command
    } else if extension.eq_ignore_ascii_case("exe") {
        Command::new(&server)
    } else {
        return Err("CSS 语言服务仅接受 .js 或 .exe 文件".into());
    };
    cmd.arg("--stdio")
        .current_dir(server.parent().ok_or("无效的服务目录")?)
        .env_clear();
    // Do not let inherited NODE_OPTIONS or NODE_PATH load code from the user's project.
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    Ok(cmd)
}

/// A worker-owned process, initialized on the first valid request.
/// Only the connection survives a query. Open snapshots never overlap.
#[derive(Default)]
pub struct CssSession {
    client: Option<LspClient>,
    sequence: u64,
}

fn server_error(err: io::Error) -> String {
    format!("CSS 语言服务异常 {err}")
}

impl CssSession {
    fn query(
        &mut self,
        language: &str,
        text: &str,
        point: Position,
        request: fn(&mut LspClient, &str, Position) -> io::Result<Value>,
    ) -> Result<(String, Value), String> {
        // Returning early drops the entire transport, including any delayed reply.
        // The next request initializes a fresh process; never replay user input.
        let mut client = match self.client.take() {
            Some(client) => client,
            None => LspClient::start(
                &mut server_command()?,
                None,
                Duration::from_secs(4),
                |_, _| {},
            )
            .map_err(server_error)?,
        };
        self.sequence = self.sequence.wrapping_add(1);
        let uri = format!("untitled:forgeterm-{}.{language}", self.sequence);
        client
            .did_open(&uri, language, text)
            .map_err(server_error)?;
        let response = request(&mut client, &uri, point).map_err(server_error)?;
        client.did_close(&uri).map_err(server_error)?;
        self.client = Some(client);
        Ok((uri, response))
    }

    fn shutdown(&mut self) -> Result<(), String> {
        if let Some(client) = self.client.take() {
            client.shutdown().map_err(server_error)?;
        }
        Ok(())
    }

    /// Release an idle worker's child. A failed shutdown still reaps the child.
    pub fn reset(&mut self) {
        let _ = self.shutdown();
    }

    /// Complete one snapshot. Input columns count Unicode scalars.
    pub fn complete(
        &mut self,
        path: &Path,
        text: &str,
        row: usize,
        col: usize,
    ) -> Result<Vec<String>, String> {
        let language = language_id(path, text)?;
        let (point, prefix) = at_cursor(text, row, col)?;
        let (_, result) = self.query(&language, text, point, LspClient::completion)?;
        Ok(choices(&result, prefix))
    }

    /// Resolve only this snapshot's opaque URI and validate its UTF-16 coordinates.
    pub fn definition(
        &mut self,
        path: &Path,
        text: &str,
        row: usize,
        col: usize,
    ) -> Result<(PathBuf, usize, usize), String> {
        let language = language_id(path, text)?;
        let (point, _) = at_cursor(text, row, col)?;
        let (uri, result) = self.query(&language, text, point, LspClient::definition)?;
        let (line, character) = definition_target(&result, &uri, text)?;
        Ok((path.to_path_buf(), line, character))
    }
}

fn language_id(path: &Path, text: &str) -> Result<String, String> {
    let language = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(language.as_str(), "css" | "scss" | "less") {
        return Err("语言服务目前支持 CSS、SCSS 和 Less".into());
    }
    if text.len() > 1024 * 1024 {
        return Err("语言服务文档上限为 1 MiB".into());
    }
    Ok(language)
}

/// Complete a single document snapshot. The caller must run this off the GUI thread.
pub fn complete(path: &Path, text: &str, row: usize, col: usize) -> Result<Vec<String>, String> {
    let mut session = CssSession::default();
    let names = session.complete(path, text, row, col)?;
    session.shutdown()?;
    Ok(names)
}

// Never clamp a malformed position into the document or split a UTF-16 surrogate pair.
fn checked_point(text: &str, value: &Value) -> Option<(usize, usize)> {
    let row = usize::try_from(value["line"].as_u64()?).ok()?;
    let column = usize::try_from(value["character"].as_u64()?).ok()?;
    let line = text.split('\n').nth(row)?;
    let mut remaining = column;
    for ch in line.strip_suffix('\r').unwrap_or(line).chars() {
        if remaining == 0 {
            break;
        }
        remaining = remaining.checked_sub(ch.len_utf16())?;
    }
    (remaining == 0).then_some((row, column))
}

type Coord = (usize, usize);

fn checked_range(text: &str, range: &Value) -> Option<(Coord, Coord)> {
    let start = checked_point(text, &range["start"])?;
    let end = checked_point(text, &range["end"])?;
    (start <= end).then_some((start, end))
}

fn definition_target(result: &Value, uri: &str, text: &str) -> Result<Coord, String> {
    let entries = match result {
        Value::Null => &[][..],
        Value::Array(items) => items.as_slice(),
        Value::Object(_) => std::slice::from_ref(result),
        _ => return Err("语言服务器返回了无效的定义结果".into()),
    };
    if entries.is_empty() {
        return Err("未找到定义".into());
    }
    // Treat the generated URI as an opaque capability. Never percent-decode a server
    // path, resolve a relative URI, or access a filesystem target chosen by the server.
    for item in entries {
        let invalid = "语言服务器返回的定义范围无效";
        match (item.get("uri"), item.get("targetUri")) {
            (Some(target), None) if target == uri => {
                let (start, _) = checked_range(text, &item["range"]).ok_or(invalid)?;
                return Ok(start);
            }
            (None, Some(target)) if target == uri => {
                let (outer, end) = checked_range(text, &item["targetRange"]).ok_or(invalid)?;
                let (start, last) =
                    checked_range(text, &item["targetSelectionRange"]).ok_or(invalid)?;
                if start < outer || last > end {
                    return Err(invalid.into());
                }
                return Ok(start);
            }
            _ => {}
        }
    }
    Err("仅支持在当前文档内跳转到定义".into())
}

/// Resolve a symbol on a worker thread. Input columns count Unicode scalars, as in
/// complete(). Return the original path, zero-based row and UTF-16 column.
/// Apply only when the active document and its revision still match the request.
pub fn definition(
    path: &Path,
    text: &str,
    row: usize,
    col: usize,
) -> Result<(PathBuf, usize, usize), String> {
    let mut session = CssSession::default();
    let target = session.definition(path, text, row, col)?;
    session.shutdown()?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn scalar_prefix_matches_utf16_caret() {
        let line = "🙂 中--col";
        let (point, prefix) = at_cursor("header\r\n🙂 中--col", 1, 8).unwrap();
        assert_eq!(
            point,
            Position {
                line: 1,
                character: 9
            }
        );
        assert_eq!(prefix, "中--col");
        assert_eq!(prefix_len(line, 8), 6);
        assert_eq!(prefix_len("a {", 3), 0);
        assert!(at_cursor("a", 0, 2).is_err());
        assert!(at_cursor("a", 1, 0).is_err());
    }
    #[test]
    fn labels_only_no_edits_or_commands() {
        let response = json!({"items":[{"label":"color","command":{"command":"ignore"},
            "textEdit":{"newText":"bad"}},{"label":"color"},{"label":"counter-increment"},
            {"label":"color\nother"},{"label":"co$1"},{"label":"background"}]});
        assert_eq!(choices(&response, "CO"), ["color", "counter-increment"]);
        let many = Value::Array((0..50).map(|n| json!({"label":format!("x{n}")})).collect());
        assert_eq!(choices(&many, "x").len(), 12);
        assert!(choices(&Value::Null, "").is_empty());
    }
    #[test]
    fn ignores_relative_tools_and_unsupported_files() {
        assert!(!local_path(Path::new("node.exe")));
        assert!(!local_path(Path::new("../workspace/evil.exe")));
        assert!(complete(Path::new("test.cmd"), "", 0, 0).is_err());
        assert!(complete(Path::new("test.css"), &"x".repeat(1024 * 1024 + 1), 0, 0).is_err());
    }
    #[test]
    #[ignore = "requires installed CSS server and Node.js"]
    fn installed_css_server() {
        let names = complete(Path::new("sample.css"), "/*🙂*/ .a { col", 0, 14).unwrap();
        assert!(names.iter().any(|item| item == "color"), "{names:?}");
        assert!(names.len() <= 12);
        println!("{names:?}");
    }

    #[test]
    fn definition_formats_and_utf16_boundaries() {
        let uri = "untitled:forgeterm.css";
        let text = "🙂abc\r\nvalue";
        let range = json!({"start":{"line":0,"character":2},"end":{"line":0,"character":5}});
        let location = json!({"uri":uri,"range":range});
        assert_eq!(definition_target(&location, uri, text).unwrap(), (0, 2));
        let locations = json!([{"uri":"file:///outside.css","range":range}, location]);
        assert_eq!(definition_target(&locations, uri, text).unwrap(), (0, 2));
        let mut link = json!({"targetUri":uri,"targetSelectionRange":range,
            "targetRange":{"start":{"line":0,"character":0},"end":{"line":1,"character":5}}});
        assert_eq!(
            definition_target(&json!([link]), uri, text).unwrap(),
            (0, 2)
        );
        link["targetRange"]["start"]["character"] = json!(3);
        assert!(definition_target(&link, uri, text).is_err());
        // Invalid UTF-16, reversed range, negative, out of bounds and fractional offsets.
        for col in [json!(1), json!(6), json!(-1), json!(null), json!(2.5)] {
            let mut bad = location.clone();
            bad["range"]["start"]["character"] = col;
            assert!(definition_target(&bad, uri, text).is_err());
        }
        let mut reversed = location.clone();
        reversed["range"]["end"]["character"] = json!(0);
        assert!(definition_target(&reversed, uri, text).is_err());
        let mut wrong_line = location;
        wrong_line["range"]["end"]["line"] = json!(99999999);
        assert!(definition_target(&wrong_line, uri, text).is_err());
    }

    #[test]
    fn rejects_foreign_uris_null_and_ambiguous_targets() {
        let uri = "untitled:forgeterm.css";
        let range = json!({"start":{"line":0,"character":0},"end":{"line":0,"character":1}});
        for target in [
            "file:///C:/other.css",
            "file://host/file",
            "https://example.org",
            "untitled:forgeterm.css#fragment",
            "untitled:forgeterm.css%00",
            "untitled:%66orgeterm.css",
            "../target.css",
            "command:run",
        ] {
            let location = json!({"uri":target,"range":range});
            assert!(definition_target(&location, uri, "abc").is_err());
        }
        for invalid in [
            Value::Null,
            json!([]),
            json!({"targetUri":uri}),
            json!(42),
            json!({"uri":uri,"targetUri":uri,"range":range}),
        ] {
            assert!(definition_target(&invalid, uri, "abc").is_err());
        }
        assert!(definition(Path::new("a.rs"), "abc", 0, 0).is_err());
        assert!(definition(Path::new("a.css"), "abc", 0, 4).is_err());
    }

    #[test]
    #[ignore = "requires installed CSS server and Node.js"]
    fn installed_css_definition() {
        let path = Path::new("sample.css");
        let text = ":root { --accent: red; }\n.card { color: var(--accent); }";
        let target = definition(path, text, 1, 22).unwrap();
        assert_eq!(target, (path.to_owned(), 0, 8));
        println!("CSS definition {target:?}");
        let unicode = "/*🙂*/ :root { --accent: red; }\r\n/*🙂*/ .card { color: var(--accent); }";
        assert_eq!(
            definition(path, unicode, 1, 28).unwrap(),
            (path.to_owned(), 0, 15)
        );
    }

    #[test]
    #[ignore = "requires installed CSS server and Node.js; records paired worker timings"]
    fn installed_css_session_timings() {
        use std::time::Instant;
        let path = Path::new("sample.css");
        let text = "/*🙂*/ .a { col";
        let mut session = CssSession::default();
        let mut cold = [0u128; 9];
        let mut warm = [0u128; 9];
        for pair in cold.iter_mut().zip(&mut warm) {
            for sample in [pair.0, pair.1] {
                let start = Instant::now();
                let names = session.complete(path, text, 0, 14).unwrap();
                *sample = start.elapsed().as_micros();
                assert!(names.iter().any(|s| s == "color"), "{names:?}");
            }
            let other = Path::new("accent.css");
            let definition =
                "/*🙂*/ :root { --accent: red; }\r\n/*🙂*/ .card { color: var(--accent); }";
            assert_eq!(
                session.definition(other, definition, 1, 28).unwrap(),
                (other.to_owned(), 0, 15)
            );
            session.shutdown().unwrap();
        }
        println!("CSS completion us cold={cold:?} warm={warm:?}");
        cold.sort_unstable();
        warm.sort_unstable();
        println!(
            "CSS completion us n=9 cold_p50={} warm_p50={}",
            cold[4], warm[4]
        );
    }
}
