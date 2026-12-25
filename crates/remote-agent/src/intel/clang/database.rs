//! Read a bounded window of compile_commands.json at a time. Never hand
//! clangd the original database. Rebuild one argument vector from data.
use super::{Failure, absolute, canonical};
use serde::Deserialize;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_DB: u64 = 256 * 1024 * 1024;
const MAX_ENTRY: usize = 256 * 1024;
const DATABASE: &str = "compile_commands.json";

#[derive(Deserialize)]
struct Entry {
    directory: PathBuf,
    file: PathBuf,
    arguments: Option<Vec<String>>,
    command: Option<String>,
}

impl Entry {
    fn rank(&self, root: &Path, source: &Path, lang: &str) -> u8 {
        if !self.directory.starts_with(root) || !absolute(&self.directory) {
            return 0;
        }
        let path = self.directory.join(&self.file);
        if !path.starts_with(root) || !absolute(&path) {
            return 0;
        }
        if path == source {
            return 4;
        }
        // Kernel headers usually have no entry. Borrow flags from a nearby
        // translation unit of the same language, never another project's.
        if !source.extension().is_some_and(|s| {
            ["h", "hh", "hpp", "hxx"]
                .iter()
                .any(|ext| s.eq_ignore_ascii_case(ext))
        }) {
            return 0;
        }
        match (lang, path.extension().and_then(|s| s.to_str())) {
            ("c", Some("c")) | ("cpp", Some("cpp" | "cc" | "C" | "cxx")) => (),
            _ => return 0,
        }
        if path.file_stem() == source.file_stem() {
            3
        } else if path.parent() == source.parent() {
            2
        } else {
            1
        }
    }
}

// A JSON stream decoder handles quoting, escaping and nested values. Only
// the outer array separators are handled here. Keep one best row and a
// two-row byte window even for multi-million-line kernel databases.
#[cfg(test)]
fn select(reader: impl Read, root: &Path, source: &Path, lang: &str) -> Result<Entry, Failure> {
    select_while(reader, root, source, lang, &|| false)
}
fn select_while(
    mut reader: impl Read,
    root: &Path,
    source: &Path,
    lang: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Entry, Failure> {
    let mut buf = Vec::with_capacity(2 * MAX_ENTRY);
    let mut cursor = 0;
    let mut first = true;
    let mut best = None;
    let mut rank = 0;
    let mut eof = false;
    loop {
        if !eof && buf.len() - cursor < MAX_ENTRY {
            if cancelled() {
                return Err(Failure::Unavailable);
            }
            buf.drain(..cursor);
            cursor = 0;
            let space = 2 * MAX_ENTRY - buf.len();
            eof = reader
                .by_ref()
                .take(space as u64)
                .read_to_end(&mut buf)
                .map_err(|_| Failure::Database)?
                < space;
        }
        let bytes = buf[cursor..].trim_ascii_start();
        if !first && bytes.starts_with(b"]") {
            if !eof || !bytes[1..].trim_ascii().is_empty() {
                return Err(Failure::Database);
            }
            break;
        }
        let bytes = bytes
            .strip_prefix(if first { b"[" } else { b"," })
            .ok_or(Failure::Database)?
            .trim_ascii_start();
        if first && bytes.starts_with(b"]") && eof && bytes[1..].trim_ascii().is_empty() {
            return Err(Failure::NoEntry);
        }
        first = false;
        if !bytes.starts_with(b"{") {
            return Err(Failure::Database);
        }
        let mut iter = serde_json::Deserializer::from_slice(bytes).into_iter::<Entry>();
        let entry = iter.next().and_then(Result::ok).ok_or(Failure::Database)?;
        let len = iter.byte_offset();
        if len > MAX_ENTRY {
            return Err(Failure::Database);
        }
        cursor = buf.len() - bytes.len() + len;
        let score = entry.rank(root, source, lang);
        if score > rank {
            best = Some(entry);
            rank = score;
        }
    }
    best.ok_or(Failure::NoEntry)
}

fn include(root: &Path, dir: &Path, value: &str, file: bool) -> Option<String> {
    if value.is_empty() || value.starts_with(['-', '@']) {
        return None;
    }
    let path = dir.join(value);
    if !absolute(&path) || !path.starts_with(root) {
        return None;
    }
    let resolved = canonical(&path)?;
    if resolved.starts_with(root)
        && (if file {
            resolved.is_file()
        } else {
            resolved.is_dir()
        })
    {
        Some(resolved.to_str()?.to_owned())
    } else {
        None
    }
}

fn flags(entry: Entry, root: &Path, file: &Path, lang: &str) -> Result<Vec<String>, Failure> {
    let args = match (entry.arguments, entry.command) {
        (Some(args), None) => args,
        (None, Some(command)) => shlex::split(&command).ok_or(Failure::Database)?,
        _ => return Err(Failure::Database),
    };
    if args.len() < 2
        || args.len() > 4096
        || !entry.directory.is_dir()
        || canonical(&entry.directory).as_ref() != Some(&entry.directory)
    {
        return Err(Failure::Database);
    }
    let mut result = vec!["clang".to_owned(), "-fsyntax-only".to_owned()];
    let mut args = args.iter().skip(1);
    let safe = |s: &str| !s.is_empty() && s.len() <= 4096 && !s.chars().any(crate::forbidden);
    while let Some(arg) = args.next() {
        if !safe(arg) {
            continue;
        }
        if let Some(flag) = [
            "-I", "-iquote", "-isystem", "-include", "-imacros", "-D", "-U",
        ]
        .into_iter()
        .find(|flag| arg.starts_with(*flag))
        {
            let value = if arg == flag {
                let Some(next) = args.next() else { break };
                next.as_str()
            } else {
                &arg[flag.len()..]
            };
            if !safe(value) {
                continue;
            }
            if matches!(flag, "-D" | "-U") {
                let name = value.split('=').next().unwrap_or_default();
                if !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    result.push(format!("{flag}{value}"));
                }
            } else if let Some(path) = include(
                root,
                &entry.directory,
                value,
                matches!(flag, "-include" | "-imacros"),
            ) {
                result.push(flag.into());
                result.push(path);
            }
        } else if let Some(value) = arg
            .strip_prefix("-std=")
            .or_else(|| arg.strip_prefix("--target="))
            && !value.is_empty()
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
        {
            result.push(arg.clone());
        }
    }
    result.extend([
        "-x".into(),
        if lang == "c" { "c" } else { "c++" }.into(),
        file.to_str().ok_or(Failure::Root)?.into(),
    ]);
    Ok(result)
}

/// Locate a project-owned database at the file's own directory or nearest
/// ancestor inside the verified project. Large umbrella projects commonly
/// authorize `.../operation/alps` while the kernel database lives in
/// `kernel-5.10/compile_commands.json`.
pub(in crate::intel) fn path(root: &Path, file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    if !file.starts_with(root) || !dir.starts_with(root) {
        return None;
    }
    loop {
        let path = dir.join(DATABASE);
        if let Ok(meta) = path.symlink_metadata()
            && meta.is_file()
            && meta.len() <= MAX_DB
            && canonical(&path).as_ref() == Some(&path)
        {
            return Some(path);
        }
        if dir == root {
            return None;
        }
        dir = dir.parent()?;
    }
}

pub(in crate::intel) fn arguments(
    root: &Path,
    file: &Path,
    lang: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<String>, Failure> {
    let path = path(root, file).ok_or(Failure::Database)?;
    let input = File::open(&path).map_err(|_| Failure::Database)?;
    let entry = select_while(input.take(MAX_DB), root, file, lang, cancelled)?;
    flags(entry, root, file, lang)
}

pub(super) fn prepare(root: &Path, file: &Path, lang: &str) -> Result<tempfile::TempDir, Failure> {
    let args = arguments(root, file, lang, &|| false)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("forge-clangd-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir().map_err(|_| Failure::Unavailable)?;
    let record = serde_json::json!([{"directory":root, "file":file, "arguments":args}]);
    let output = File::create_new(dir.path().join(DATABASE)).map_err(|_| Failure::Unavailable)?;
    serde_json::to_writer(output, &record).map_err(|_| Failure::Unavailable)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bounded_window_selects_header_peer_and_rejects_bad_rows() {
        let root = std::env::current_dir().unwrap();
        let file = root.join("drivers/display.hpp");
        let row =
            |name: &str| json!({"file":name, "directory":root, "arguments":["tool", "-DFOO=1"]});
        let mut records = vec![row("other.cc"); 10000];
        records.push(row("drivers/display.cpp"));
        let data = serde_json::to_vec(&records).unwrap();
        assert!(data.len() > 2 * MAX_ENTRY);
        let hit = select(data.as_slice(), &root, &file, "cpp").unwrap();
        assert_eq!(hit.file, Path::new("drivers/display.cpp"));
        for bad in ["[]", "{}", "[{}]", "[1]", "[", "[] trailing"] {
            assert!(select(bad.as_bytes(), &root, &file, "cpp").is_err());
        }
        let huge = json!([{"directory":root,"file":file,"command":"x".repeat(MAX_ENTRY)}]);
        assert!(matches!(
            select(huge.to_string().as_bytes(), &root, &file, "cpp"),
            Err(Failure::Database)
        ));
    }

    #[test]
    fn finds_a_subproject_database_below_the_authorized_project_root() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let kernel = root.join("kernel-5.10");
        let source_dir = kernel.join("drivers/misc");
        let include = kernel.join("include");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&include).unwrap();
        let source = source_dir.join("pch.c");
        fs::write(&source, "int x;").unwrap();
        let db = kernel.join(DATABASE);
        let row = json!([{
            "directory": kernel,
            "file": "drivers/misc/pch.c",
            "arguments": ["cc", "-Iinclude", "-DOK=1", "-c", "drivers/misc/pch.c"]
        }]);
        fs::write(&db, serde_json::to_vec(&row).unwrap()).unwrap();
        assert_eq!(path(&root, &source).as_deref(), Some(db.as_path()));
        let args = arguments(&root, &source, "c", &|| false).unwrap();
        assert!(
            args.windows(2)
                .any(|pair| { pair[0] == "-I" && pair[1] == include.display().to_string() })
        );
        assert!(args.contains(&"-DOK=1".to_owned()));
        assert!(args.contains(&source.display().to_string()));
        assert_eq!(path(&root, &root.join("other/plain.c")), None);
        assert_eq!(
            path(&root, &root.join("kernel-5.10/drivers/misc/pch.c")),
            Some(db)
        );
    }

    #[test]
    fn rebuilds_argv_without_original_driver_plugins_response_files_or_external_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let file = root.join("board.c");
        let args = [
            "untrusted",
            "-I.",
            "-isystem",
            "../external",
            "-D",
            "__KERNEL__",
            "--target=aarch64-linux-gnu",
            "-Xclang",
            "-load",
            "plugin.so",
            "@response",
            "-fplugin=evil.so",
            "-B",
            "untrusted",
            "-c",
            "board.c",
            "-o",
            "board.o",
        ];
        let entry = Entry {
            directory: root.clone(),
            file: file.clone(),
            arguments: Some(args.map(String::from).to_vec()),
            command: None,
        };
        let rebuilt = flags(entry, &root, &file, "c").unwrap();
        assert_eq!(
            rebuilt,
            [
                "clang",
                "-fsyntax-only",
                "-I",
                root.to_str().unwrap(),
                "-D__KERNEL__",
                "--target=aarch64-linux-gnu",
                "-x",
                "c",
                file.to_str().unwrap()
            ]
        );
    }
}
