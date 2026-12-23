//! Server replies can only name a visible regular project file. No shell
//! command, edit, absolute navigation target or opaque URI crosses the RPC.
use super::super::{MAX_TEXT, line};
use super::{CANCELLED, INVALID, RenamePlan, Symbol, clang};
use serde_json::Value;
use std::path::{Path, PathBuf};
use url::Url;

pub(super) fn checked(root: &Path, relative: &str) -> Option<PathBuf> {
    if !crate::visible_path(relative)
        || relative.contains(['\\', ':'])
        || relative.chars().any(crate::forbidden)
        || !relative
            .split('/')
            .all(|part| part.trim() == part && forge_project::public_name(part))
    {
        return None;
    }
    let mut file = root.to_owned();
    for part in relative.split('/') {
        file.push(part);
        if file.symlink_metadata().ok()?.is_symlink() {
            return None;
        }
    }
    let meta = file.symlink_metadata().ok()?;
    (meta.is_file() && meta.len() <= MAX_TEXT as u64 && clang::canonical(&file)? == file)
        .then_some(file)
}

pub(super) fn identifier(line: &str, col: usize) -> String {
    let ident = |c: char| c == '_' || c == '$' || c.is_alphanumeric();
    let (before, after) = line.split_at(
        line.char_indices()
            .nth(col)
            .map_or(line.len(), |(index, _)| index),
    );
    let head = before.rsplit(|c| !ident(c)).next().unwrap_or_default();
    let tail = after.split(|c| !ident(c)).next().unwrap_or_default();
    if !(1..=256).contains(&(head.len() + tail.len())) {
        return "definition".into();
    }
    format!("{head}{tail}")
}

fn relative_uri(uri: &str, root: &Path) -> Option<String> {
    // URL parsers normalize dot segments before to_file_path. Reject those
    // spellings and escaped separators before any normalization or lookup.
    if uri.len() > 8192
        || !uri.starts_with("file:///")
        || uri.starts_with("file:////")
        || uri.contains('\\')
        || uri.chars().any(crate::forbidden)
    {
        return None;
    }
    let lower = uri.to_ascii_lowercase();
    if lower.contains("%2f")
        || lower.contains("%5c")
        || lower
            .split('/')
            .any(|s| matches!(s, "." | ".." | "%2e" | ".%2e" | "%2e." | "%2e%2e"))
    {
        return None;
    }
    let url = Url::parse(uri).ok()?;
    if url.has_host() || url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    let path = url.to_file_path().ok()?;
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    #[cfg(windows)]
    let relative = &relative.replace('\\', "/");
    checked(root, relative)?;
    Some(relative.to_owned())
}

fn location(item: &Value, root: &Path, source: &str, text: &str) -> Option<(String, u32)> {
    let (uri, range) = match (item.get("uri"), item.get("targetUri")) {
        (Some(uri), None) => (uri, &item["range"]),
        (None, Some(uri)) => (uri, &item["targetSelectionRange"]),
        _ => return None,
    };
    let position = |key: &str| {
        let row = range[key]["line"].as_u64()?;
        let col = range[key]["character"].as_u64()?;
        (row < MAX_TEXT as u64 && col <= MAX_TEXT as u64).then_some((row as usize, col as usize))
    };
    let start = position("start")?;
    let end = position("end")?;
    if start > end {
        return None;
    }
    let path = relative_uri(uri.as_str()?, root)?;
    if path == source {
        for (row, col) in [start, end] {
            let line = line(text, row)?;
            let mut i = 0;
            for c in line.chars() {
                if i >= col {
                    break;
                }
                i += c.len_utf16();
            }
            if i != col {
                return None;
            }
        }
    }
    Some((path, start.0 as u32 + 1))
}

/// Read at most four *additional* small project files, on explicit peek/find.
/// No URI, raw markup or unvalidated control characters go to the UI.
pub(super) fn snippets(
    hits: &mut [Symbol],
    root: &Path,
    source: &str,
    text: &str,
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    let mut budget = 4;
    let mut last: Option<(String, String)> = None;
    for hit in hits.iter_mut().take(20) {
        if stop() {
            return Err(CANCELLED.into());
        }
        let snapshot = if hit.path == source {
            text
        } else {
            if last.as_ref().is_none_or(|(p, _)| p != &hit.path) {
                if budget == 0 {
                    continue;
                }
                budget -= 1;
                let Some(file) = checked(root, &hit.path) else {
                    continue;
                };
                let mut options = std::fs::File::options();
                options.read(true);
                #[cfg(target_os = "linux")]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                }
                use std::io::Read;
                let Ok(fd) = options.open(&file) else {
                    continue;
                };
                if !fd.metadata().is_ok_and(|m| m.is_file()) {
                    continue;
                }
                let mut data = String::new();
                if fd
                    .take(MAX_TEXT as u64 + 1)
                    .read_to_string(&mut data)
                    .is_err()
                    || data.len() > MAX_TEXT
                    || forge_project::binary_or_private(data.as_bytes())
                {
                    continue;
                }
                last = Some((hit.path.clone(), data));
            }
            let Some((_, s)) = &last else { continue };
            s.as_str()
        };
        if let Some(code) = line(snapshot, hit.line as usize - 1) {
            let snippet = code
                .trim()
                .chars()
                .take(126)
                .collect::<String>()
                .replace('\t', " ");
            if forge_remote::toolchain::printable(&snippet) {
                hit.signature = snippet;
            }
        }
    }
    Ok(())
}

/// Accept only plain TextEdits on this exact URI. No cross-file prefix
/// matching, operations, snippets, annotations, arbitrary text or silent subsets.
pub(super) fn rename(
    reply: &Value,
    uri: &str,
    text: &str,
    old: &str,
    new: &str,
) -> Result<RenamePlan, String> {
    const REFUSED: &str = "仅支持单文件符号重命名，跨文件或其他类型修改未应用";
    let one = |item: &Value| item.as_object().is_some_and(|o| o.len() == 1);
    if !one(reply) {
        return Err(REFUSED.into());
    }
    let edits = if one(&reply["changes"]) {
        &reply["changes"][uri]
    } else if let Some([item]) = reply["documentChanges"].as_array().map(Vec::as_slice) {
        let id = &item["textDocument"];
        if item.get("kind").is_some()
            || id["uri"] != uri
            || !(id["version"].is_null() || id["version"] == 1)
        {
            return Err(REFUSED.into());
        }
        &item["edits"]
    } else {
        return Err(REFUSED.into());
    };
    let edits = edits
        .as_array()
        .filter(|items| (1..=512).contains(&items.len()))
        .ok_or(REFUSED)?;
    let mut positions = Vec::with_capacity(edits.len());
    let position = |p: &Value| -> Result<(usize, usize), String> {
        let row = p["line"].as_u64().ok_or(REFUSED)?;
        let col = p["character"].as_u64().ok_or(REFUSED)?;
        if row > MAX_TEXT as u64 || col > MAX_TEXT as u64 {
            return Err(REFUSED.into());
        }
        Ok((row as usize, col as usize))
    };
    for edit in edits {
        if edit.as_object().is_none_or(|m| m.len() != 2) {
            return Err(REFUSED.into());
        }
        let start = position(&edit["range"]["start"])?;
        let end = position(&edit["range"]["end"])?;
        if start >= end {
            return Err(REFUSED.into());
        }
        positions.push((start, end, edit["newText"].as_str().ok_or(REFUSED)?));
    }
    positions.sort_unstable_by_key(|p| p.0);
    let mut offsets = Vec::with_capacity(positions.len());
    let mut cursor = (0, 0);
    let mut bytes = 0;
    let mut chars = text.chars();
    let mut seek = |target: (usize, usize)| -> Result<usize, String> {
        while cursor < target {
            let c = chars.next().ok_or(REFUSED)?;
            bytes += c.len_utf8();
            if c == '\n' {
                cursor = (cursor.0 + 1, 0)
            } else {
                cursor.1 += c.len_utf16()
            }
        }
        if cursor != target
            || (bytes > 0
                && text.as_bytes()[bytes - 1] == b'\r'
                && text.as_bytes().get(bytes) == Some(&b'\n'))
        {
            return Err(REFUSED.into());
        }
        Ok(bytes)
    };
    // JDT LS coalesces multiple identifier edits into one multi-line range.
    // Every intervening token (including whitespace) must remain byte-identical.
    fn token(s: &str) -> &str {
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        let len = if s.starts_with(word) {
            s.find(|c| !word(c)).unwrap_or(s.len())
        } else {
            s.chars().next().map_or(0, char::len_utf8)
        };
        &s[..len]
    }
    for (start, end, mut after) in positions {
        let begin = seek(start)?;
        let finish = seek(end)?;
        let mut before = &text[begin..finish];
        let count = offsets.len();
        while !before.is_empty() && !after.is_empty() {
            let a = token(before);
            let b = token(after);
            if a != b {
                if a != old || b != new || offsets.len() >= 512 {
                    return Err(REFUSED.into());
                }
                offsets.push(finish - before.len());
            }
            before = &before[a.len()..];
            after = &after[b.len()..];
        }
        if !before.is_empty() || !after.is_empty() || offsets.len() == count {
            return Err(REFUSED.into());
        }
    }
    Ok(RenamePlan {
        old: old.to_owned(),
        new: new.to_owned(),
        offsets,
    })
}

pub(super) fn locations(
    response: &Value,
    root: &Path,
    source: &str,
    text: &str,
    name: &str,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Symbol>, String> {
    let items = match response {
        Value::Null => return Ok(Vec::new()),
        Value::Object(_) => std::slice::from_ref(response),
        Value::Array(items) => items.as_slice(),
        _ => return Err(INVALID.into()),
    };
    let mut result = Vec::<Symbol>::new();
    for item in items.iter().take(100) {
        if stop() {
            return Err(CANCELLED.into());
        }
        if let Some((path, line)) = location(item, root, source, text)
            && !result.iter().any(|s| s.path == path && s.line == line)
        {
            result.push(Symbol {
                path,
                line,
                name: name.to_owned(),
                signature: String::new(),
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn jdtls_coalesced_edits_preserve_every_intervening_byte() {
        let uri = "file:///home/tester/project/Hello.java";
        let text = "class Hello {\n    static int value() { return 23; }\n    static int read() { return value(); }\n}\n";
        let reply = |body: &str| json!({"changes":{(uri):[{"range":{"start":{"line":1,"character":15},"end":{"line":2,"character":36}},"newText":body}]}});
        let body = "compute() { return 23; }\n    static int read() { return compute";
        let plan = rename(&reply(body), uri, text, "value", "compute").unwrap();
        assert_eq!(
            plan.offsets,
            vec![text.find("value").unwrap(), text.rfind("value").unwrap()]
        );
        assert!(plan.valid_for(text, 2, 32));
        for bad in [
            body.replace("23", "24"),
            body.replace("read", "write"),
            body.replace("    ", " "),
            body.replace("compute", "computeSuffix"),
        ] {
            assert!(rename(&reply(&bad), uri, text, "value", "compute").is_err());
        }
    }

    #[test]
    fn rename_never_accepts_cross_document_or_partial_changes() {
        let text = "int pin;\r\n🙂 pin(pin2);";
        let uri = "file:///project/test.c";
        let edit = |row: u32, col: u32| json!({"newText":"port","range":{"start":{"line":row,"character":col},"end":{"line":row,"character":col+3}}});
        let valid = |reply: Value| {
            rename(&reply, uri, text, "pin", "port").is_ok_and(|p| p.valid_for(text, 1, 2))
        };
        let edits = json!([edit(1, 3), edit(0, 4)]);
        assert!(valid(json!({"changes":{(uri):edits}})));
        assert!(valid(
            json!({"documentChanges":[{"textDocument":{"uri":uri,"version":1},"edits":edits}]})
        ));
        for bad in [
            json!({"changes":{(uri):edits,"file:///other.c":[]}}),
            json!({"changes":{(uri):edits},"command":"untrusted"}),
            json!({"changes":{(uri):[edit(1,3),edit(1,7)]}}),
            json!({"changes":{(uri):[edit(1,1)]}}),
            json!({"changes":{(uri):[edit(1,3),edit(1,3)]}}),
            json!({"documentChanges":[{"textDocument":{"uri":uri,"version":2},"edits":edits}]}),
            json!({"documentChanges":[{"kind":"create","textDocument":{"uri":uri,"version":1},"edits":edits}]}),
        ] {
            assert!(!valid(bad));
        }
    }

    #[test]
    fn only_visible_in_project_files_with_valid_ranges() {
        let tmp = tempfile::tempdir().unwrap();
        let base = clang::canonical(tmp.path()).unwrap();
        let root = base.join("project");
        fs::create_dir(&root).unwrap();
        for file in ["a file.c", "test.h", ".env", "credentials.json", "../out.c"] {
            fs::write(root.join(file), "🙂ab").unwrap();
        }
        let prefix = Url::from_directory_path(&root).unwrap();
        for bad in [
            ".env",
            "credentials.json",
            "../out.c",
            "%2e%2e/out.c",
            "%2E/test.h",
            "x/../test.h",
            "%2ftest.h",
            "test.h?",
            "test.h#fragment",
            "test.h%00",
        ] {
            assert!(
                relative_uri(&format!("{prefix}{bad}"), &root).is_none(),
                "{bad}"
            );
        }
        assert!(relative_uri("file://host/share/out.c", &root).is_none());
        assert!(relative_uri("https://example.test/file.c", &root).is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("test.h"), root.join("linked.h")).unwrap();
            assert!(checked(&root, "linked.h").is_none());
        }
        let hit = |file: &str, col: u64| {
            json!({"uri":format!("{prefix}{file}"),
            "range":{"start":{"line":0,"character":col},"end":{"line":0,"character":3}}})
        };
        let data = json!([
            hit("a%20file.c", 1),
            hit("test.h", 4),
            hit("test.h", 2),
            hit("test.h", 2)
        ]);
        let mut hits = locations(&data, &root, "a file.c", "🙂ab", "ab", &|| false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "test.h");
        assert_eq!(hits[0].line, 1);
        snippets(&mut hits, &root, "a file.c", "🙂ab", &|| false).unwrap();
        assert_eq!(hits[0].signature, "🙂ab");
        snippets(&mut hits, &root, "test.h", "unsaved\tab", &|| false).unwrap();
        assert_eq!(hits[0].signature, "unsaved ab");
        assert!(locations(&data, &root, "a file.c", "🙂ab", "ab", &|| true).is_err());
        assert_eq!(identifier("🙂 board$1();", 5), "board$1");
    }
}
