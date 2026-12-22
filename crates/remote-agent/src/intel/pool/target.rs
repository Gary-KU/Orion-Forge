//! Server replies can only name a visible regular project file. No shell
//! command, edit, absolute navigation target or opaque URI crosses the RPC.
use super::super::{MAX_TEXT, line};
use super::{CANCELLED, INVALID, Symbol, clang};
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
        let hits = locations(&data, &root, "a file.c", "🙂ab", "ab", &|| false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "test.h");
        assert_eq!(hits[0].line, 1);
        assert!(locations(&data, &root, "a file.c", "🙂ab", "ab", &|| true).is_err());
        assert_eq!(identifier("🙂 board$1();", 5), "board$1");
    }
}
