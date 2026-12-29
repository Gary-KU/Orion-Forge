use super::*;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

/// Pick the tightest useful module/subsystem folder below `root` so huge
/// AOSP/Soong compilation databases stay small and fast while preserving
/// cross-file `.c`/`.cpp` definitions inside the active module.
pub(in crate::intel) fn module_scope(root: &Path, active_file: &Path) -> Option<PathBuf> {
    let parent = active_file.parent()?;
    let rel = parent.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel.components().collect();
    if parts.is_empty() {
        return None;
    }
    let mut cur = parent;
    let mut depth = parts.len();
    while cur != root && cur.starts_with(root) {
        if cur.join("Android.bp").is_file() || cur.join("Android.mk").is_file() {
            return Some(cur.to_path_buf());
        }
        if depth <= 2 {
            break;
        }
        let Some(next) = cur.parent() else {
            break;
        };
        cur = next;
        depth -= 1;
    }
    let keep = parts.len().min(3);
    let mut scope = root.to_path_buf();
    for c in &parts[..keep] {
        scope.push(c.as_os_str());
    }
    Some(scope)
}

/// Enable module-scoped streaming pruning automatically for huge databases
/// (such as full AOSP Soong `compile_commands.json` files > 64 MiB).
pub(in crate::intel) fn auto_scope(
    db_path: &Path,
    root: &Path,
    active_file: &Path,
) -> Option<PathBuf> {
    let len = db_path.metadata().ok()?.len();
    (len > SCOPED_DB_THRESHOLD)
        .then(|| module_scope(root, active_file))
        .flatten()
}

/// Stream the project's `compile_commands.json` through the strict argument
/// allowlist into a private temporary database so `clangd --background-index`
/// can resolve cross-file `.c`/`.cpp` definitions and references without ever
/// seeing untrusted driver/plugin/response flags. When `scope` is provided,
/// only translation units inside that module/subsystem directory are kept.
#[cfg(test)]
pub(in crate::intel) fn write_sanitized_db(
    db_path: &Path,
    root: &Path,
    active_file: &Path,
    active_args: &[String],
    output_path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize, Failure> {
    let scope = auto_scope(db_path, root, active_file);
    write_sanitized_db_scoped(
        db_path,
        root,
        active_file,
        active_args,
        scope.as_deref(),
        output_path,
        cancelled,
    )
}

pub(in crate::intel) fn write_sanitized_db_scoped(
    db_path: &Path,
    root: &Path,
    active_file: &Path,
    active_args: &[String],
    scope: Option<&Path>,
    output_path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize, Failure> {
    let mut output =
        BufWriter::new(File::create_new(output_path).map_err(|_| Failure::Unavailable)?);
    output.write_all(b"[").map_err(|_| Failure::Unavailable)?;
    let mut write_record =
        |first: &mut bool, file: &Path, args: &[String]| -> Result<(), Failure> {
            if !*first {
                output.write_all(b",").map_err(|_| Failure::Unavailable)?;
            }
            *first = false;
            let record = serde_json::json!({"directory": root, "file": file, "arguments": args});
            serde_json::to_writer(&mut output, &record).map_err(|_| Failure::Unavailable)
        };
    let mut first = true;
    write_record(&mut first, active_file, active_args)?;
    let mut count = 1usize;
    let max_entries = if scope.is_some() {
        MAX_SCOPED_ENTRIES
    } else {
        MAX_INDEX_ENTRIES
    };
    let budget = if scope.is_some() {
        SCOPED_BUILD_BUDGET
    } else {
        INDEX_BUILD_BUDGET
    };

    let mut seen = HashSet::new();
    seen.insert(active_file.to_path_buf());
    let mut dir_cache = HashMap::new();
    let mut inc_cache = HashMap::new();
    let started = Instant::now();

    if let Ok(input) = File::open(db_path) {
        let mut reader = input.take(MAX_DB);
        let mut buf = Vec::with_capacity(2 * MAX_ENTRY);
        let mut cursor = 0usize;
        let mut at_start = true;
        let mut eof = false;
        loop {
            if count >= max_entries || started.elapsed() >= budget {
                break;
            }
            if cancelled() {
                return Err(Failure::Unavailable);
            }
            if !eof && buf.len() - cursor < MAX_ENTRY {
                buf.drain(..cursor);
                cursor = 0;
                let space = 2 * MAX_ENTRY - buf.len();
                let Ok(read_n) = reader.by_ref().take(space as u64).read_to_end(&mut buf) else {
                    break;
                };
                eof = read_n < space;
            }
            let bytes = buf[cursor..].trim_ascii_start();
            if !at_start && bytes.starts_with(b"]") {
                break;
            }
            let Some(bytes) = bytes.strip_prefix(if at_start { b"[" } else { b"," }) else {
                break;
            };
            let bytes = bytes.trim_ascii_start();
            if at_start && bytes.starts_with(b"]") {
                break;
            }
            at_start = false;
            if !bytes.starts_with(b"{") {
                break;
            }
            let mut iter = serde_json::Deserializer::from_slice(bytes).into_iter::<Entry>();
            let Some(Ok(entry)) = iter.next() else {
                break;
            };
            let len = iter.byte_offset();
            if len > MAX_ENTRY {
                break;
            }
            cursor = buf.len() - bytes.len() + len;
            if !absolute(&entry.directory) {
                continue;
            }
            let raw = if absolute(&entry.file) {
                entry.file.clone()
            } else {
                entry.directory.join(&entry.file)
            };
            let source = normalize_lexical(&raw);
            if !absolute(&source)
                || !source.starts_with(root)
                || !no_parent_dir(&source)
                || !is_source_unit(&source)
                || scope.is_some_and(|dir| !source.starts_with(dir))
                || seen.contains(&source)
            {
                continue;
            }
            let lang = match source.extension().and_then(|s| s.to_str()) {
                Some("c") => "c",
                _ => "cpp",
            };
            let Ok(rebuilt) =
                flags_cached(entry, root, &source, lang, &mut dir_cache, &mut inc_cache)
            else {
                continue;
            };
            seen.insert(source.clone());
            write_record(&mut first, &source, &rebuilt)?;
            count += 1;
        }
    }
    output.write_all(b"]").map_err(|_| Failure::Unavailable)?;
    output.flush().map_err(|_| Failure::Unavailable)?;
    Ok(count)
}
