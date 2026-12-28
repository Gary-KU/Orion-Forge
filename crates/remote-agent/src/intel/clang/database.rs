//! Read a bounded window of compile_commands.json at a time. Never hand
//! clangd the original database. Rebuild one argument vector from data.
use super::{Failure, absolute, canonical};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_DB: u64 = 2 * 1024 * 1024 * 1024;
const SCOPED_DB_THRESHOLD: u64 = 64 * 1024 * 1024;
const MAX_ENTRY: usize = 256 * 1024;
const MAX_INDEX_ENTRIES: usize = 60_000;
const MAX_SCOPED_ENTRIES: usize = 2_500;
const INDEX_BUILD_BUDGET: Duration = Duration::from_secs(8);
const SCOPED_BUILD_BUDGET: Duration = Duration::from_secs(12);
const DATABASE: &str = "compile_commands.json";
const SOONG_DATABASES: &[&str] = &[
    "out/soong/development/ide/compdb/compile_commands.json",
    "out_sys/soong/development/ide/compdb/compile_commands.json",
    "out_vnd/soong/development/ide/compdb/compile_commands.json",
    "out_hal/soong/development/ide/compdb/compile_commands.json",
    "out_krn/soong/development/ide/compdb/compile_commands.json",
];
const MAX_BUILD_FILE_BYTES: u64 = 128 * 1024;
const SYNTH_MAX_FILES: usize = 256;
const SYNTH_MAX_DIRS: usize = 128;
const SYNTH_MAX_DEPTH: usize = 5;
const SYNTH_BUDGET: Duration = Duration::from_millis(400);
const AOSP_COMMON_INCLUDES: &[&str] = &[
    "system/core/include",
    "system/core/libutils/include",
    "system/core/libcutils/include",
    "system/core/libsystem/include",
    "system/logging/liblog/include",
    "system/logging/liblog/include_vndk",
    "system/libbase/include",
    "system/libhidl/base/include",
    "system/libhidl/transport/include",
    "system/libhwbinder/include",
    "system/libfmq/include",
    "system/libfmq/base",
    "system/media/audio/include",
    "frameworks/native/include",
    "frameworks/native/libs/binder/include",
    "frameworks/native/libs/binder/ndk/include_cpp",
    "frameworks/native/libs/binder/ndk/include_ndk",
    "frameworks/native/libs/binder/ndk/include_platform",
    "frameworks/native/libs/utils/include",
    "frameworks/base/include",
    "hardware/libhardware/include",
    "hardware/libhardware/modules/include",
    "hardware/libhardware_legacy/include",
    "hardware/interfaces",
    "bionic/libc/include",
    "bionic/libc/kernel/uapi",
    "bionic/libc/kernel/android/uapi",
    "external/libcxx/include",
];
const INCLUDE_SCAN_MAX_BYTES: u64 = 64 * 1024;
const INCLUDE_SCAN_MAX_HEADERS: usize = 64;
const INCLUDE_SCAN_BUDGET: Duration = Duration::from_millis(80);
const INCLUDE_SCAN_MAX_DIRS: usize = 160;
const INCLUDE_SCAN_MAX_ENTRIES_PER_DIR: usize = 128;
const MAX_DIAG_BYTES: usize = 600;
const SCAN_MAX_DIRS: usize = 400;
const SCAN_MAX_DEPTH: usize = 8;
const SCAN_BUDGET: Duration = Duration::from_millis(200);

#[derive(Deserialize)]
struct Entry {
    directory: PathBuf,
    file: PathBuf,
    arguments: Option<Vec<String>>,
    command: Option<String>,
}

impl Entry {
    fn rank(&self, root: &Path, source: &Path, lang: &str) -> u8 {
        if !absolute(&self.directory) {
            return 0;
        }
        let raw = if absolute(&self.file) {
            self.file.clone()
        } else {
            self.directory.join(&self.file)
        };
        let path = normalize_lexical(&raw);
        if !path.starts_with(root) || !absolute(&path) {
            return 0;
        }
        if path == source {
            return 4;
        }
        // Kernel headers AND uncompiled driver `.c` files (e.g. configs not
        // built in the current defconfig) can borrow flags from a nearby
        // translation unit of the same language inside the same project root.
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

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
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

fn include_cached(
    root: &Path,
    dir: &Path,
    value: &str,
    file: bool,
    cache: &mut HashMap<PathBuf, Option<PathBuf>>,
) -> Option<String> {
    if value.is_empty() || value.starts_with(['-', '@']) {
        return None;
    }
    let path = normalize_lexical(&dir.join(value));
    if !absolute(&path) || !path.starts_with(root) {
        return None;
    }
    let resolved = if let Some(hit) = cache.get(&path) {
        hit.as_ref()?
    } else {
        let found = canonical(&path)
            .filter(|r| r.starts_with(root) && if file { r.is_file() } else { r.is_dir() });
        cache.insert(path.clone(), found);
        cache.get(&path).and_then(Option::as_ref)?
    };
    Some(resolved.to_str()?.to_owned())
}

fn is_source_unit(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("c" | "cc" | "cpp" | "cxx" | "C")
    )
}

fn no_parent_dir(path: &Path) -> bool {
    path.components()
        .all(|c| !matches!(c, Component::ParentDir))
}

fn is_safe_arg(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4096 && !s.chars().any(crate::forbidden)
}

fn validate_define_or_undef(flag: &str, value: &str) -> Option<String> {
    if !is_safe_arg(value) {
        return None;
    }
    let name = value.split('=').next().unwrap_or_default();
    if !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        Some(format!("{flag}{value}"))
    } else {
        None
    }
}

fn validate_target_value(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
}

fn validate_std_or_target(arg: &str, allow_target: bool) -> Option<String> {
    if !is_safe_arg(arg) {
        return None;
    }
    let value = arg.strip_prefix("-std=").or_else(|| {
        allow_target
            .then(|| arg.strip_prefix("--target="))
            .flatten()
    })?;
    validate_target_value(value).then(|| arg.to_owned())
}

fn std_matches_lang(std_flag: &str, lang: &str) -> bool {
    let val = std_flag.strip_prefix("-std=").unwrap_or("");
    let is_cpp_std = val.contains("++");
    if lang == "c" { !is_cpp_std } else { is_cpp_std }
}

fn flags_cached(
    entry: Entry,
    root: &Path,
    file: &Path,
    lang: &str,
    dir_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    inc_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
) -> Result<Vec<String>, Failure> {
    let args = match (entry.arguments, entry.command) {
        (Some(args), None) => args,
        (None, Some(command)) => shlex::split(&command).ok_or(Failure::Database)?,
        _ => return Err(Failure::Database),
    };
    if args.len() < 2 || args.len() > 4096 || !absolute(&entry.directory) {
        return Err(Failure::Database);
    }
    let dir_ok = if let Some(cached) = dir_cache.get(&entry.directory) {
        cached.as_deref() == Some(entry.directory.as_path())
    } else {
        let resolved = entry
            .directory
            .is_dir()
            .then(|| canonical(&entry.directory))
            .flatten();
        let ok = resolved.as_deref() == Some(entry.directory.as_path());
        dir_cache.insert(entry.directory.clone(), resolved);
        ok
    };
    if !dir_ok {
        return Err(Failure::Database);
    }
    let mut result = vec!["clang".to_owned(), "-fsyntax-only".to_owned()];
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        if !is_safe_arg(arg) {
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
            if !is_safe_arg(value) {
                continue;
            }
            if matches!(flag, "-D" | "-U") {
                if let Some(validated) = validate_define_or_undef(flag, value) {
                    result.push(validated);
                }
            } else if let Some(path) = include_cached(
                root,
                &entry.directory,
                value,
                matches!(flag, "-include" | "-imacros"),
                inc_cache,
            ) {
                result.push(flag.into());
                result.push(path);
            }
        } else if arg == "-target" {
            let Some(next) = args.next() else { break };
            if is_safe_arg(next) && validate_target_value(next) {
                result.push(format!("--target={next}"));
            }
        } else if let Some(validated) = validate_std_or_target(arg, true) {
            result.push(validated);
        }
    }
    result.extend([
        "-x".into(),
        if lang == "c" { "c" } else { "c++" }.into(),
        file.to_str().ok_or(Failure::Root)?.into(),
    ]);
    Ok(result)
}

fn flags(entry: Entry, root: &Path, file: &Path, lang: &str) -> Result<Vec<String>, Failure> {
    let mut dir_cache = HashMap::new();
    let mut inc_cache = HashMap::new();
    flags_cached(entry, root, file, lang, &mut dir_cache, &mut inc_cache)
}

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

fn is_aosp_root(dir: &Path) -> bool {
    if dir.join("system/core/include").is_dir()
        || dir.join("system/libhidl/transport/include").is_dir()
        || dir.join("frameworks/native/include").is_dir()
    {
        return true;
    }
    let envsetup = dir.join("build/envsetup.sh");
    let has_envsetup = envsetup.is_file()
        || envsetup
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink());
    has_envsetup
        && (dir.join("vendor").is_dir()
            || dir.join("frameworks").is_dir()
            || dir.join("system").is_dir())
}

/// Detect the outermost AOSP source root between `root` and `file.parent()`
/// (inclusive of `root`). All checked paths stay strictly within the authorized
/// `root`; falls back to `root.to_path_buf()` when no AOSP markers are found.
pub(in crate::intel) fn detect_aosp_base(root: &Path, file: &Path) -> PathBuf {
    if !file.starts_with(root) {
        return root.to_path_buf();
    }
    let root_canon = canonical(root);
    let within_root = |dir: &Path| match (&root_canon, canonical(dir)) {
        (Some(rc), Some(cc)) => cc.starts_with(rc),
        _ => dir.starts_with(root),
    };
    let mut candidate = root.to_path_buf();
    if within_root(&candidate) && is_aosp_root(&candidate) {
        return candidate;
    }
    let Some(parent) = file.parent().filter(|p| p.starts_with(root)) else {
        return root.to_path_buf();
    };
    let Ok(rel) = parent.strip_prefix(root) else {
        return root.to_path_buf();
    };
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                candidate.push(seg);
                if within_root(&candidate) && is_aosp_root(&candidate) {
                    return candidate;
                }
            }
            Component::CurDir => {}
            _ => break,
        }
    }
    root.to_path_buf()
}

/// Locate a project-owned database at the file's own directory or nearest
/// ancestor inside the verified project. Large umbrella projects commonly
/// authorize `.../operation` while the AOSP tree lives in `.../operation/alps`
/// or the kernel database lives in `kernel-5.10/compile_commands.json`.
pub(in crate::intel) fn path(root: &Path, file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    if !file.starts_with(root) || !dir.starts_with(root) {
        return None;
    }
    let valid = |candidate: &Path| {
        candidate
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_DB)
            && canonical(candidate).as_deref() == Some(candidate)
    };
    let aosp_base = detect_aosp_base(root, file);
    loop {
        if valid(&dir.join(DATABASE)) {
            return Some(dir.join(DATABASE));
        }
        for rel in SOONG_DATABASES {
            let candidate = dir.join(rel);
            if valid(&candidate) {
                return Some(candidate);
            }
        }
        if dir == root {
            break;
        }
        dir = dir.parent()?;
    }
    if aosp_base != root && aosp_base.starts_with(root) {
        for rel in SOONG_DATABASES {
            let candidate = aosp_base.join(rel);
            if valid(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn clamp_diagnostic(raw: String) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.len() <= MAX_DIAG_BYTES {
        return clean;
    }
    let mut end = MAX_DIAG_BYTES.saturating_sub(3);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &clean[..end])
}

fn rel_label(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let text = rel.to_string_lossy().replace('\\', "/");
    if text.is_empty() {
        ".".to_owned()
    } else {
        text
    }
}

fn is_empty_json_array(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut buf = Vec::with_capacity(32);
    if Read::by_ref(&mut file)
        .take(32)
        .read_to_end(&mut buf)
        .is_err()
    {
        return false;
    }
    let trimmed = buf.trim_ascii();
    trimmed.is_empty() || trimmed == b"[]"
}

fn kernel_obj_root(root: &Path, dir: &Path) -> PathBuf {
    let mut cur = dir;
    while cur.starts_with(root) {
        let name = cur.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name == "KERNEL_OBJ"
            || cur.join(".config").is_file()
            || cur.join("modules.order").is_file()
            || cur.join("include").join("generated").is_dir()
        {
            return cur.to_path_buf();
        }
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    dir.to_path_buf()
}

enum OutHint {
    Db(PathBuf),
    ObjDir(PathBuf),
}

fn find_out_of_tree_hint(root: &Path, file: &Path) -> Option<OutHint> {
    let stem_cmd = file
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{s}.o.cmd"));
    let started = Instant::now();
    let mut queue = VecDeque::new();
    let mut cur = file.parent()?;
    while cur.starts_with(root) {
        for sub in ["out", "out_krn", "out_vnd", "out_hal", "out_sys", "build"] {
            let candidate = cur.join(sub);
            if candidate
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
                && canonical(&candidate).as_deref() == Some(candidate.as_path())
            {
                queue.push_back((candidate, 0usize));
            }
        }
        if cur == root {
            break;
        }
        cur = cur.parent()?;
    }

    let mut visited = 0usize;
    let mut fallback_obj = None;
    let mut found_db = None;
    while let Some((dir, depth)) = queue.pop_front() {
        if visited >= SCAN_MAX_DIRS || started.elapsed() >= SCAN_BUDGET {
            break;
        }
        visited += 1;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            let entry_path = entry.path();
            let Ok(meta) = entry_path.symlink_metadata() else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_file() {
                if name_str == DATABASE && meta.len() > 16 && meta.len() <= MAX_DB {
                    if found_db.is_none() {
                        found_db = Some(entry_path);
                    }
                    continue;
                }
                if stem_cmd.as_deref() == Some(name_str) {
                    return Some(OutHint::ObjDir(kernel_obj_root(root, &dir)));
                }
                if fallback_obj.is_none()
                    && name_str.ends_with(".o.cmd")
                    && dir.components().any(|c| c.as_os_str() == "KERNEL_OBJ")
                {
                    fallback_obj = Some(kernel_obj_root(root, &dir));
                }
            } else if ft.is_dir() && depth < SCAN_MAX_DEPTH {
                if matches!(name_str, ".git" | "host" | "soong" | "dexpreopt" | "dist") {
                    continue;
                }
                if name_str == "KERNEL_OBJ" {
                    queue.push_front((entry_path, depth + 1));
                } else {
                    queue.push_back((entry_path, depth + 1));
                }
            }
        }
    }
    fallback_obj
        .map(OutHint::ObjDir)
        .or_else(|| found_db.map(OutHint::Db))
}

/// Produce a single-line, bounded, actionable Chinese diagnostic explaining
/// why `compile_commands.json` could not be used for `file`.
pub(in crate::intel) fn diagnose(root: &Path, file: &Path) -> String {
    let message = (|| {
        let mut dir = match file.parent() {
            Some(d) if file.starts_with(root) && d.starts_with(root) => d,
            _ => {
                return "缺少 compile_commands.json：当前文件不在已授权项目根内".to_owned();
            }
        };
        let mut empty_note = None;
        loop {
            let candidate = dir.join(DATABASE);
            if let Ok(meta) = candidate.symlink_metadata() {
                let rel = rel_label(root, &candidate);
                if meta.file_type().is_symlink() {
                    return format!(
                        "{rel} 是符号链接，安全策略不允许跟随；请改为复制真实文件（cp -L 源路径 {rel}）"
                    );
                }
                if !meta.is_file() {
                    return format!("{rel} 不是普通文件，请重新生成 compile_commands.json");
                }
                if meta.len() > MAX_DB {
                    let mb = meta.len() / (1024 * 1024);
                    return format!(
                        "{rel} 体积 {mb} MiB 超过 2 GiB 上限，请在子工程目录单独生成或裁剪 compile_commands.json"
                    );
                }
                if canonical(&candidate).as_ref() != Some(&candidate) {
                    return format!("{rel} 的上级路径包含符号链接，安全策略要求使用物理真实路径");
                }
                if meta.len() <= 16 && is_empty_json_array(&candidate) {
                    empty_note = Some((rel, meta.len()));
                    break;
                }
                return format!(
                    "{rel} 无法解析或不包含当前文件编译条目，请重新生成 compile_commands.json"
                );
            }
            if dir == root {
                break;
            }
            let Some(parent) = dir.parent() else {
                break;
            };
            dir = parent;
        }

        let hint = find_out_of_tree_hint(root, file).map(|found| match found {
            OutHint::ObjDir(obj) => {
                let rel = rel_label(root, &obj);
                format!(
                    "检测到编译产物 {rel}，请运行：python3 scripts/clang-tools/gen_compile_commands.py -d {rel} -o compile_commands.json"
                )
            }
            OutHint::Db(db) => {
                let rel = rel_label(root, &db);
                format!("检测到已有编译库 {rel}，请复制到对应内核或项目根目录（cp -L）")
            }
        });

        match (empty_note, hint) {
            (Some((rel, len)), Some(h)) => format!("{rel} 为空（[]，{len} 字节）：{h}"),
            (Some((rel, len)), None) => format!(
                "{rel} 为空（[]，{len} 字节）：常见于 out-of-tree 编译，请带 -d <KERNEL_OBJ目录> 重新运行 scripts/clang-tools/gen_compile_commands.py"
            ),
            (None, Some(h)) => format!("缺少 compile_commands.json：{h}"),
            (None, None) => "缺少 compile_commands.json：请放在项目根或子工程根目录（如 kernel-5.10）；内核若为 out-of-tree 编译请加 -d <KERNEL_OBJ目录>，AOSP 设置 SOONG_GEN_COMPDB=1".to_owned(),
        }
    })();
    clamp_diagnostic(message)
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

#[derive(Debug)]
enum BpToken {
    Ident(String),
    Str(String),
    Colon,
    LBracket,
    RBracket,
    Plus,
    Other,
}

fn lex_android_bp(src: &str) -> Vec<BpToken> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'"' {
            i += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let Some(ch) = src[i + 1..].chars().next() else {
                        break;
                    };
                    match ch {
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        _ => {
                            s.push('\\');
                            s.push(ch);
                        }
                    }
                    i += 1 + ch.len_utf8();
                } else {
                    let Some(ch) = src[i..].chars().next() else {
                        break;
                    };
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            tokens.push(BpToken::Str(s));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(BpToken::Ident(src[start..i].to_owned()));
            continue;
        }
        match b {
            b':' => tokens.push(BpToken::Colon),
            b'[' => tokens.push(BpToken::LBracket),
            b']' => tokens.push(BpToken::RBracket),
            b'+' => tokens.push(BpToken::Plus),
            _ => tokens.push(BpToken::Other),
        }
        let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    tokens
}

fn parse_android_bp(
    src: &str,
    lang: &str,
    local_includes: &mut Vec<String>,
    root_includes: &mut Vec<String>,
    raw_flags: &mut Vec<String>,
) {
    let tokens = lex_android_bp(src);
    let mut i = 0;
    while i < tokens.len() {
        let BpToken::Ident(key) = &tokens[i] else {
            i += 1;
            continue;
        };
        if !matches!(tokens.get(i + 1), Some(BpToken::Colon)) {
            i += 1;
            continue;
        }
        let target: Option<&mut Vec<String>> = match key.as_str() {
            "local_include_dirs" | "export_include_dirs" => Some(local_includes),
            "include_dirs" => Some(root_includes),
            "cflags" => Some(raw_flags),
            "cppflags" if lang != "c" => Some(raw_flags),
            "conlyflags" if lang == "c" => Some(raw_flags),
            _ => None,
        };
        let Some(target) = target else {
            i += 2;
            continue;
        };
        i += 2;
        while matches!(tokens.get(i), Some(BpToken::LBracket)) {
            i += 1;
            let mut depth = 1usize;
            while i < tokens.len() && depth > 0 {
                match &tokens[i] {
                    BpToken::LBracket => depth += 1,
                    BpToken::RBracket => depth -= 1,
                    BpToken::Str(s) if depth == 1 => target.push(s.clone()),
                    _ => {}
                }
                i += 1;
            }
            if matches!(tokens.get(i), Some(BpToken::Plus)) {
                i += 1;
            } else {
                break;
            }
        }
    }
}

fn strip_mk_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_mk_assignment(line: &str) -> Option<(&str, &str)> {
    let eq = line.find('=')?;
    let lhs_end = if eq > 0 && matches!(line.as_bytes()[eq - 1], b':' | b'+' | b'?') {
        eq - 1
    } else {
        eq
    };
    Some((&line[..lhs_end], &line[eq + 1..]))
}

fn parse_android_mk(
    src: &str,
    mk_dir: &Path,
    root: &Path,
    lang: &str,
    local_includes: &mut Vec<String>,
    root_includes: &mut Vec<String>,
    raw_flags: &mut Vec<String>,
) {
    let Some(mk_dir_str) = mk_dir.to_str() else {
        return;
    };
    let Some(root_str) = root.to_str() else {
        return;
    };
    let mut logical_lines = Vec::new();
    let mut current = String::new();
    for raw_line in src.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(stripped) = line.strip_suffix('\\') {
            current.push_str(stripped);
            current.push(' ');
        } else {
            current.push_str(line);
            logical_lines.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        logical_lines.push(current);
    }

    for line in logical_lines {
        let trimmed = strip_mk_comment(&line).trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((lhs, rhs)) = split_mk_assignment(trimmed) else {
            continue;
        };
        let key = lhs.trim();
        let val = rhs.trim();
        if val.is_empty() {
            continue;
        }
        match key {
            "LOCAL_C_INCLUDES" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                for tok in tokens {
                    if let Some(rel) = tok
                        .strip_prefix("$(TOP)/")
                        .or_else(|| tok.strip_prefix("${TOP}/"))
                    {
                        if !rel.contains("$(") && !rel.contains("${") {
                            root_includes.push(rel.to_owned());
                        }
                        continue;
                    }
                    if tok == "$(TOP)" || tok == "${TOP}" {
                        root_includes.push(".".to_owned());
                        continue;
                    }
                    let expanded = tok
                        .replace("$(LOCAL_PATH)", mk_dir_str)
                        .replace("${LOCAL_PATH}", mk_dir_str)
                        .replace("$(TOP)", root_str)
                        .replace("${TOP}", root_str);
                    if expanded.contains("$(") || expanded.contains("${") {
                        continue;
                    }
                    if tok.contains("LOCAL_PATH") {
                        local_includes.push(expanded);
                    } else if tok.contains("TOP") {
                        root_includes.push(expanded);
                    } else {
                        root_includes.push(expanded.clone());
                        local_includes.push(expanded);
                    }
                }
            }
            "LOCAL_CFLAGS" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            "LOCAL_CPPFLAGS" if lang != "c" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            "LOCAL_CONLYFLAGS" if lang == "c" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            _ => {}
        }
    }
}

fn read_build_file(root: &Path, path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let canon = canonical(path)?;
    if canon != path || !canon.starts_with(root) {
        return None;
    }
    let file = File::open(&canon).ok()?;
    let cap = meta.len().min(MAX_BUILD_FILE_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    file.take(MAX_BUILD_FILE_BYTES).read_to_end(&mut buf).ok()?;
    if forge_project::binary_or_private(&buf) {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_angle_include(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start();
    let rest = rest.strip_prefix("include")?.trim_start();
    let rest = rest.strip_prefix('<')?;
    let end = rest.find('>')?;
    let header = rest[..end].trim();
    if header.is_empty()
        || header.len() > 256
        || header.starts_with('/')
        || header.contains('\\')
        || header.contains("..")
        || header
            .chars()
            .any(|c| c.is_control() || crate::forbidden(c))
    {
        return None;
    }
    Some(header)
}

fn is_likely_stdlib_header(header: &str) -> bool {
    if !header.contains('/') && !header.contains('.') {
        return true;
    }
    if let Some((prefix, _)) = header.split_once('/')
        && matches!(
            prefix,
            "sys" | "arpa" | "netinet" | "asm" | "linux" | "bits"
        )
    {
        return true;
    }
    matches!(
        header,
        "assert.h"
            | "ctype.h"
            | "dlfcn.h"
            | "errno.h"
            | "fcntl.h"
            | "float.h"
            | "inttypes.h"
            | "limits.h"
            | "math.h"
            | "poll.h"
            | "pthread.h"
            | "signal.h"
            | "stdarg.h"
            | "stdbool.h"
            | "stddef.h"
            | "stdint.h"
            | "stdio.h"
            | "stdlib.h"
            | "string.h"
            | "strings.h"
            | "time.h"
            | "unistd.h"
    )
}

fn extract_angle_includes(file: &Path) -> Vec<String> {
    let Ok(meta) = file.symlink_metadata() else {
        return Vec::new();
    };
    if !meta.is_file() {
        return Vec::new();
    }
    let Ok(f) = File::open(file) else {
        return Vec::new();
    };
    let cap = meta.len().min(INCLUDE_SCAN_MAX_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    if f.take(INCLUDE_SCAN_MAX_BYTES)
        .read_to_end(&mut buf)
        .is_err()
    {
        return Vec::new();
    }
    if forge_project::binary_or_private(&buf) {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut headers = Vec::new();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let Some(header) = parse_angle_include(line) else {
            continue;
        };
        if is_likely_stdlib_header(header) {
            continue;
        }
        if seen.insert(header.to_owned()) {
            headers.push(header.to_owned());
            if headers.len() >= INCLUDE_SCAN_MAX_HEADERS {
                break;
            }
        }
    }
    headers
}

fn header_in_includes(includes: &[String], header: &str) -> bool {
    includes
        .iter()
        .any(|inc| Path::new(inc).join(header).is_file())
}

fn try_add_header_root(
    root: &Path,
    cand_dir: &Path,
    header: &str,
    inc_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    seen_includes: &mut HashSet<String>,
    includes: &mut Vec<String>,
) -> bool {
    if !cand_dir.join(header).is_file() {
        return false;
    }
    if let Some(resolved) = include_cached(root, cand_dir, ".", false, inc_cache) {
        if seen_includes.insert(resolved.clone()) {
            includes.push(resolved);
        }
        return true;
    }
    false
}

fn collect_child_include_dirs(
    parent: &Path,
    started: Instant,
    visited_dirs: &mut usize,
    out: &mut Vec<PathBuf>,
) {
    if *visited_dirs >= INCLUDE_SCAN_MAX_DIRS || started.elapsed() >= INCLUDE_SCAN_BUDGET {
        return;
    }
    if !parent
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_dir())
    {
        return;
    }
    *visited_dirs += 1;
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten().take(INCLUDE_SCAN_MAX_ENTRIES_PER_DIR) {
        if started.elapsed() >= INCLUDE_SCAN_BUDGET {
            break;
        }
        let path = entry.path();
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_dir())
        {
            continue;
        }
        for sub in ["include", "inc"] {
            let inc_dir = path.join(sub);
            if inc_dir
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
            {
                out.push(inc_dir);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn probe_soong_gen_tree(
    root: &Path,
    start: &Path,
    header: &str,
    max_depth: usize,
    started: Instant,
    visited_dirs: &mut usize,
    inc_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    seen_includes: &mut HashSet<String>,
    includes: &mut Vec<String>,
) -> bool {
    if *visited_dirs >= INCLUDE_SCAN_MAX_DIRS || started.elapsed() >= INCLUDE_SCAN_BUDGET {
        return false;
    }
    if !start
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_dir())
    {
        return false;
    }
    let mut queue = VecDeque::new();
    queue.push_back((start.to_path_buf(), 0usize));
    while let Some((dir, depth)) = queue.pop_front() {
        if *visited_dirs >= INCLUDE_SCAN_MAX_DIRS || started.elapsed() >= INCLUDE_SCAN_BUDGET {
            break;
        }
        for sub in ["gen/include", "gen"] {
            let cand = dir.join(sub);
            if try_add_header_root(root, &cand, header, inc_cache, seen_includes, includes) {
                return true;
            }
        }
        if depth >= max_depth {
            continue;
        }
        *visited_dirs += 1;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten().take(INCLUDE_SCAN_MAX_ENTRIES_PER_DIR) {
            if started.elapsed() >= INCLUDE_SCAN_BUDGET {
                break;
            }
            let name = entry.file_name();
            if let Some(name_str) = name.to_str()
                && matches!(name_str, "gen" | "obj" | "meta_lic" | ".git")
            {
                continue;
            }
            let child = entry.path();
            if child
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
            {
                queue.push_back((child, depth + 1));
            }
        }
    }
    false
}

fn resolve_missing_angle_includes(
    root: &Path,
    aosp_base: &Path,
    file: &Path,
    inc_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    seen_includes: &mut HashSet<String>,
    includes: &mut Vec<String>,
) {
    let headers = extract_angle_includes(file);
    if headers.is_empty() {
        return;
    }
    let started = Instant::now();
    let mut visited_dirs = 0usize;
    let mut parent_inc_dirs: Option<Vec<PathBuf>> = None;

    for header in &headers {
        if started.elapsed() >= INCLUDE_SCAN_BUDGET {
            break;
        }
        if header_in_includes(includes, header) {
            continue;
        }

        let mut resolved = false;
        let segs: Vec<&str> = header.split('/').collect();
        if segs.len() >= 2 {
            let first = segs[0];
            let direct_candidates = [
                aosp_base.join(first).join("include"),
                aosp_base.join("system").join(first).join("include"),
                aosp_base
                    .join("system")
                    .join(format!("lib{first}"))
                    .join("include"),
                aosp_base
                    .join("system/core")
                    .join(format!("lib{first}"))
                    .join("include"),
                aosp_base
                    .join("frameworks/native/libs")
                    .join(first)
                    .join("include"),
                aosp_base
                    .join("hardware")
                    .join(format!("lib{first}"))
                    .join("include"),
                aosp_base.join("external").join(first).join("include"),
                aosp_base.join("vendor").join(first).join("include"),
                aosp_base.to_path_buf(),
            ];
            for cand in &direct_candidates {
                if try_add_header_root(root, cand, header, inc_cache, seen_includes, includes) {
                    resolved = true;
                    break;
                }
            }
            if !resolved && aosp_base != root {
                let root_cand = root.join(first).join("include");
                if try_add_header_root(root, &root_cand, header, inc_cache, seen_includes, includes)
                {
                    resolved = true;
                }
            }
        }
        if resolved || started.elapsed() >= INCLUDE_SCAN_BUDGET {
            continue;
        }

        let inc_dirs = parent_inc_dirs.get_or_insert_with(|| {
            let mut dirs = Vec::new();
            let mut scanned_containers = HashSet::new();
            if let Some(mut cur) = file.parent() {
                while cur.starts_with(aosp_base) {
                    if let Some(name) = cur.file_name().and_then(|n| n.to_str())
                        && matches!(
                            name,
                            "hardware" | "hal" | "libs" | "external" | "proprietary" | "interfaces"
                        )
                        && scanned_containers.insert(cur.to_path_buf())
                    {
                        collect_child_include_dirs(cur, started, &mut visited_dirs, &mut dirs);
                    }
                    if cur == aosp_base {
                        break;
                    }
                    let Some(next) = cur.parent() else {
                        break;
                    };
                    cur = next;
                }
            }
            for rel in [
                "vendor/mediatek/proprietary/hardware",
                "vendor/mediatek/proprietary/external",
                "vendor/mediatek/proprietary/frameworks",
                "vendor/mediatek/proprietary/system",
                "proprietary/hardware",
                "proprietary/external",
                "proprietary/frameworks",
                "proprietary/system",
                "hardware",
                "system",
                "frameworks/native/libs",
            ] {
                let container = aosp_base.join(rel);
                if scanned_containers.insert(container.clone()) {
                    collect_child_include_dirs(&container, started, &mut visited_dirs, &mut dirs);
                }
            }
            dirs
        });
        for cand in inc_dirs.iter() {
            if started.elapsed() >= INCLUDE_SCAN_BUDGET {
                break;
            }
            if try_add_header_root(root, cand, header, inc_cache, seen_includes, includes) {
                resolved = true;
                break;
            }
        }
        if resolved || started.elapsed() >= INCLUDE_SCAN_BUDGET {
            continue;
        }

        let dir_segs: &[&str] = if segs.len() >= 2 {
            &segs[..segs.len() - 1]
        } else {
            &[]
        };
        for out_name in ["out", "out_vnd", "out_sys", "out_hal", "out_krn"] {
            if started.elapsed() >= INCLUDE_SCAN_BUDGET || visited_dirs >= INCLUDE_SCAN_MAX_DIRS {
                break;
            }
            let inter = aosp_base.join(out_name).join("soong/.intermediates");
            if !inter
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
            {
                continue;
            }
            let mut targets: Vec<(PathBuf, usize)> = Vec::new();
            if dir_segs.len() >= 4 && dir_segs[0] == "android" && dir_segs[1] == "hardware" {
                targets.push((
                    inter
                        .join("hardware/interfaces")
                        .join(dir_segs[2])
                        .join(dir_segs[3]),
                    2,
                ));
            }
            if dir_segs.len() >= 4
                && dir_segs[0] == "aidl"
                && dir_segs[1] == "android"
                && dir_segs[2] == "hardware"
            {
                targets.push((
                    inter
                        .join("hardware/interfaces")
                        .join(dir_segs[3])
                        .join("aidl"),
                    2,
                ));
            }
            if dir_segs.len() >= 4 && dir_segs[0] == "aidl" {
                targets.push((
                    inter.join(dir_segs[1]).join(dir_segs[2]).join(dir_segs[3]),
                    2,
                ));
            }
            if dir_segs.len() >= 5 && dir_segs[0] == "vendor" && dir_segs[2] == "hardware" {
                let oem = dir_segs[1];
                let name = dir_segs[3];
                let ver = dir_segs[4];
                for mid in [
                    "proprietary/interfaces",
                    "hardware/interfaces",
                    "interfaces",
                ] {
                    targets.push((
                        inter
                            .join("vendor")
                            .join(oem)
                            .join(mid)
                            .join(name)
                            .join(ver),
                        2,
                    ));
                }
            }
            if dir_segs.len() >= 2 {
                targets.push((inter.join(dir_segs[0]).join(dir_segs[1]), 2));
            }
            if !dir_segs.is_empty() {
                targets.push((inter.join(dir_segs[0]), 2));
            }
            if let Some(rel_parent) = file.parent().and_then(|p| p.strip_prefix(aosp_base).ok()) {
                targets.push((inter.join(rel_parent), 2));
                if let Some(grand) = rel_parent.parent().filter(|p| !p.as_os_str().is_empty()) {
                    targets.push((inter.join(grand), 2));
                }
            }
            targets.push((inter, 1));

            for (target, depth) in targets {
                if probe_soong_gen_tree(
                    root,
                    &target,
                    header,
                    depth,
                    started,
                    &mut visited_dirs,
                    inc_cache,
                    seen_includes,
                    includes,
                ) {
                    resolved = true;
                    break;
                }
            }
            if resolved {
                break;
            }
        }
    }
}

/// Synthesize a safe, allowlisted clangd argument vector when no
/// `compile_commands.json` exists, combining local layout heuristics,
/// nearest `Android.bp`/`Android.mk` metadata, curated AOSP roots,
/// Linux kernel include directories, and bounded `#include <...>` lookup
/// strictly inside `root`.
pub(in crate::intel) fn synthesize_arguments(
    root: &Path,
    file: &Path,
    lang: &str,
) -> Result<Vec<String>, Failure> {
    let root = canonical(root)
        .filter(|r| absolute(r))
        .ok_or(Failure::Root)?;
    let file = canonical(file)
        .filter(|f| absolute(f) && f.starts_with(&root))
        .ok_or(Failure::Root)?;
    let file_str = file.to_str().ok_or(Failure::Root)?;
    let parent = file.parent().ok_or(Failure::Root)?;
    let scope = module_scope(&root, &file);
    let aosp_base = detect_aosp_base(&root, &file);

    let mut inc_cache: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut includes: Vec<String> = Vec::new();
    let mut seen_includes: HashSet<String> = HashSet::new();
    let mut push_include = |base: &Path, rel: &str| -> bool {
        if let Some(resolved) = include_cached(&root, base, rel, false, &mut inc_cache) {
            if seen_includes.insert(resolved.clone()) {
                includes.push(resolved);
            }
            true
        } else {
            false
        }
    };

    // a) Active file's own directory.
    push_include(parent, ".");

    // b) Walk up from `file.parent()` to `module_scope(root, file)` (and up to 4
    //    ancestors within `root`), collecting conventional include subdirectories
    //    and `../include` siblings of `main`/`src`/`service`.
    let mut cur = parent;
    let mut steps = 0usize;
    let mut reached_scope = scope.is_none();
    while cur.starts_with(&root) {
        if scope.as_deref() == Some(cur) {
            reached_scope = true;
        }
        for sub in [".", "include", "inc", "includes", "common", "headers"] {
            push_include(cur, sub);
        }
        if matches!(
            cur.file_name().and_then(|n| n.to_str()),
            Some("main" | "src" | "service")
        ) {
            push_include(cur, "../include");
        }
        if cur == root || (reached_scope && steps >= 4) || steps >= 16 {
            break;
        }
        let Some(next) = cur.parent() else {
            break;
        };
        cur = next;
        steps += 1;
    }

    // c) Lightweight read-only parser for nearest `Android.bp` / `Android.mk`.
    let mut raw_flags: Vec<String> = Vec::new();
    let mut found_android = aosp_base != root;
    let scope_depth = scope
        .as_deref()
        .and_then(|s| s.strip_prefix(&root).ok())
        .map_or(0, |rel| rel.components().count());
    let mut bp_dir = parent;
    while bp_dir.starts_with(&root) {
        let mut parsed_here = false;
        let bp_path = bp_dir.join("Android.bp");
        if let Some(src) = read_build_file(&root, &bp_path) {
            let mut local_inc = Vec::new();
            let mut root_inc = Vec::new();
            parse_android_bp(&src, lang, &mut local_inc, &mut root_inc, &mut raw_flags);
            for rel in &local_inc {
                push_include(bp_dir, rel);
            }
            for rel in &root_inc {
                if !push_include(&aosp_base, rel) && aosp_base != root {
                    push_include(&root, rel);
                }
            }
            found_android = true;
            parsed_here = true;
        }
        let mk_path = bp_dir.join("Android.mk");
        if let Some(src) = read_build_file(&root, &mk_path) {
            let mut local_inc = Vec::new();
            let mut root_inc = Vec::new();
            parse_android_mk(
                &src,
                bp_dir,
                &aosp_base,
                lang,
                &mut local_inc,
                &mut root_inc,
                &mut raw_flags,
            );
            for rel in &local_inc {
                push_include(bp_dir, rel);
            }
            for rel in &root_inc {
                if !push_include(&aosp_base, rel) && aosp_base != root {
                    push_include(&root, rel);
                }
            }
            found_android = true;
            parsed_here = true;
        }
        if parsed_here || bp_dir == root {
            break;
        }
        if scope.as_deref() == Some(bp_dir) && scope_depth > 2 {
            break;
        }
        let Some(next) = bp_dir.parent() else {
            break;
        };
        bp_dir = next;
    }

    // d) Curated AOSP common include roots under `aosp_base` (falling back to `root`).
    for rel in AOSP_COMMON_INCLUDES {
        let mut hit = push_include(&aosp_base, rel);
        if !hit && aosp_base != root {
            hit = push_include(&root, rel);
        }
        if hit
            && matches!(
                *rel,
                "system/core/include"
                    | "system/libhidl/transport/include"
                    | "frameworks/native/include"
            )
        {
            found_android = true;
        }
    }

    // e) Kernel include heuristic.
    let mut kdir = parent;
    while kdir.starts_with(&root) {
        let is_kernel = kdir
            .join("Kconfig")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
            && kdir
                .join("Makefile")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
            && kdir
                .join("include")
                .join("linux")
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir());
        if is_kernel {
            for rel in [
                "include",
                "include/uapi",
                "arch/arm64/include",
                "arch/arm64/include/uapi",
            ] {
                push_include(kdir, rel);
            }
            break;
        }
        if kdir == root {
            break;
        }
        let Some(next) = kdir.parent() else {
            break;
        };
        kdir = next;
    }

    // f) Bounded read-only resolution of missing `#include <...>` headers.
    resolve_missing_angle_includes(
        &root,
        &aosp_base,
        &file,
        &mut inc_cache,
        &mut seen_includes,
        &mut includes,
    );

    // Validate extracted flags through the strict allowlist validator.
    let mut validated_flags: Vec<String> = Vec::new();
    let mut seen_flags: HashSet<String> = HashSet::new();
    let mut has_std = false;
    let mut flag_iter = raw_flags.iter().map(String::as_str);
    while let Some(tok) = flag_iter.next() {
        if !is_safe_arg(tok) || tok.contains("$(") || tok.contains("${") {
            continue;
        }
        if let Some(flag) = ["-D", "-U"].into_iter().find(|f| tok.starts_with(*f)) {
            let value = if tok == flag {
                let Some(next) = flag_iter.next() else {
                    break;
                };
                if next.contains("$(") || next.contains("${") {
                    continue;
                }
                next
            } else {
                &tok[flag.len()..]
            };
            if let Some(valid) = validate_define_or_undef(flag, value)
                && seen_flags.insert(valid.clone())
            {
                validated_flags.push(valid);
            }
        } else if let Some(valid) = validate_std_or_target(tok, false)
            && std_matches_lang(&valid, lang)
            && seen_flags.insert(valid.clone())
        {
            has_std = true;
            validated_flags.push(valid);
        }
    }

    let mut result = vec![
        if lang != "c" { "clang++" } else { "clang" }.to_owned(),
        "-fsyntax-only".to_owned(),
    ];
    for inc in includes {
        result.push("-I".to_owned());
        result.push(inc);
    }
    result.extend(validated_flags);
    if !has_std {
        result.push(
            if lang == "c" {
                "-std=gnu11"
            } else {
                "-std=gnu++17"
            }
            .to_owned(),
        );
    }
    if found_android && seen_flags.insert("-D__ANDROID__".to_owned()) {
        result.push("-D__ANDROID__".to_owned());
    }
    result.extend([
        "-x".to_owned(),
        if lang == "c" { "c" } else { "c++" }.to_owned(),
        file_str.to_owned(),
    ]);
    Ok(result)
}

fn is_binary_or_private_file(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return true;
    };
    let mut probe = Vec::with_capacity(8192);
    if file.take(8192).read_to_end(&mut probe).is_err() {
        return true;
    }
    forge_project::binary_or_private(&probe)
}

fn adapt_args_for_sibling(
    active_args: &[String],
    active_file_str: &str,
    sibling_file_str: &str,
    sibling_is_c: bool,
) -> Vec<String> {
    let sibling_lang = if sibling_is_c { "c" } else { "cpp" };
    let default_std = if sibling_is_c {
        "-std=gnu11"
    } else {
        "-std=gnu++17"
    };
    let mut args = active_args.to_vec();
    if let Some(driver) = args.first_mut() {
        *driver = if sibling_is_c { "clang" } else { "clang++" }.to_owned();
    }
    for arg in &mut args {
        if arg.starts_with("-std=") && !std_matches_lang(arg, sibling_lang) {
            *arg = default_std.to_owned();
        }
    }
    let mut updated_x = false;
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == "-x" {
            args[i + 1] = if sibling_is_c { "c" } else { "c++" }.to_owned();
            updated_x = true;
        }
    }
    if let Some(last) = args.last_mut()
        && (updated_x || last == active_file_str)
    {
        *last = sibling_file_str.to_owned();
    } else {
        if !updated_x {
            args.push("-x".to_owned());
            args.push(if sibling_is_c { "c" } else { "c++" }.to_owned());
        }
        args.push(sibling_file_str.to_owned());
    }
    args
}

/// Write a bounded synthetic `compile_commands.json` covering the active file
/// and nearby module siblings when no real compilation database is present.
pub(in crate::intel) fn write_synthetic_db(
    root: &Path,
    active_file: &Path,
    active_args: &[String],
    scope: Option<&Path>,
    output_path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize, Failure> {
    if cancelled() {
        return Err(Failure::Unavailable);
    }
    let root = canonical(root)
        .filter(|r| absolute(r))
        .ok_or(Failure::Root)?;
    let active_file = canonical(active_file)
        .filter(|f| absolute(f) && f.starts_with(&root))
        .ok_or(Failure::Root)?;
    let root_str = root.to_str().ok_or(Failure::Root)?;
    let active_str = active_file.to_str().ok_or(Failure::Root)?;

    let mut output =
        BufWriter::new(File::create_new(output_path).map_err(|_| Failure::Unavailable)?);
    output.write_all(b"[").map_err(|_| Failure::Unavailable)?;
    let mut write_record =
        |first: &mut bool, file_str: &str, args: &[String]| -> Result<(), Failure> {
            if !*first {
                output.write_all(b",").map_err(|_| Failure::Unavailable)?;
            }
            *first = false;
            let record = serde_json::json!({
                "directory": root_str,
                "file": file_str,
                "arguments": args
            });
            serde_json::to_writer(&mut output, &record).map_err(|_| Failure::Unavailable)
        };

    let mut first = true;
    write_record(&mut first, active_str, active_args)?;
    let mut count = 1usize;

    let mut seen = HashSet::new();
    seen.insert(active_file.clone());

    let start_raw = scope.unwrap_or_else(|| active_file.parent().unwrap_or(&root));
    let mut queue = VecDeque::new();
    if let Some(start) = canonical(start_raw).filter(|d| d.starts_with(&root) && d.is_dir()) {
        queue.push_back((start, 0usize));
    }

    let started = Instant::now();
    let mut visited_dirs = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if count >= SYNTH_MAX_FILES
            || visited_dirs >= SYNTH_MAX_DIRS
            || started.elapsed() >= SYNTH_BUDGET
        {
            break;
        }
        if cancelled() {
            return Err(Failure::Unavailable);
        }
        visited_dirs += 1;
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if count >= SYNTH_MAX_FILES || started.elapsed() >= SYNTH_BUDGET {
                break;
            }
            if cancelled() {
                return Err(Failure::Unavailable);
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.')
                || name_str.chars().any(crate::forbidden)
                || !forge_project::public_name(name_str)
            {
                continue;
            }
            let entry_path = entry.path();
            let Ok(meta) = entry_path.symlink_metadata() else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth >= SYNTH_MAX_DEPTH
                    || matches!(
                        name_str,
                        "out"
                            | "out_sys"
                            | "out_vnd"
                            | "out_hal"
                            | "out_krn"
                            | "build"
                            | "prebuilts"
                            | "node_modules"
                    )
                {
                    continue;
                }
                if canonical(&entry_path).as_deref() == Some(entry_path.as_path())
                    && entry_path.starts_with(&root)
                {
                    queue.push_back((entry_path, depth + 1));
                }
            } else if ft.is_file() {
                let Some(ext) = entry_path.extension().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !matches!(ext, "c" | "cc" | "cpp" | "cxx") {
                    continue;
                }
                let Some(canon) = canonical(&entry_path) else {
                    continue;
                };
                if canon != entry_path
                    || !canon.starts_with(&root)
                    || seen.contains(&canon)
                    || is_binary_or_private_file(&canon)
                {
                    continue;
                }
                let Some(canon_str) = canon.to_str() else {
                    continue;
                };
                seen.insert(canon.clone());
                let sibling_args =
                    adapt_args_for_sibling(active_args, active_str, canon_str, ext == "c");
                write_record(&mut first, canon_str, &sibling_args)?;
                count += 1;
            }
        }
    }

    output.write_all(b"]").map_err(|_| Failure::Unavailable)?;
    output.flush().map_err(|_| Failure::Unavailable)?;
    Ok(count)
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
    fn matches_out_of_tree_entries_and_borrows_flags_for_uncompiled_c_drivers() {
        let root = std::env::current_dir().unwrap();
        let out_obj = root.parent().unwrap().join("out/KERNEL_OBJ");
        let charger = root.join("drivers/power/supply/mtk_charger.c");
        let sibling = root.join("drivers/power/supply/mtk_battery.c");
        // Out-of-tree entry whose `directory` is outside `root` but `file` is inside `root`.
        let exact = json!([{
            "directory": out_obj,
            "file": charger,
            "arguments": ["cc", "-Iinclude", "-DCHARGER=1"]
        }]);
        let hit = select(exact.to_string().as_bytes(), &root, &charger, "c").unwrap();
        assert_eq!(hit.file, charger);
        // Uncompiled `.c` driver borrows flags from a sibling TU in the same directory.
        let peer = json!([{
            "directory": root,
            "file": "drivers/other/foo.c",
            "arguments": ["cc", "-DOTHER=1"]
        }, {
            "directory": root,
            "file": sibling,
            "arguments": ["cc", "-DSIBLING=1"]
        }]);
        let borrowed = select(peer.to_string().as_bytes(), &root, &charger, "c").unwrap();
        assert_eq!(borrowed.file, sibling);
    }

    #[test]
    fn builds_flags_and_sanitized_db_for_out_of_tree_kernel_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let alps = canonical(tmp.path()).unwrap();
        let kernel = alps.join("kernel-5.10");
        let inc = kernel.join("include");
        let drv = kernel.join("drivers/i2c");
        let kdir = kernel.join("kernel");
        let out_obj = alps.join("out/KERNEL_OBJ");
        fs::create_dir_all(&inc).unwrap();
        fs::create_dir_all(&drv).unwrap();
        fs::create_dir_all(&kdir).unwrap();
        fs::create_dir_all(&out_obj).unwrap();
        let i2c_dev = drv.join("i2c-dev.c");
        let params = kdir.join("params.c");
        fs::write(&i2c_dev, "int i2c_dev_init(void) { return 0; }").unwrap();
        fs::write(&params, "int param_set_int(void) { return 0; }").unwrap();
        let db = kernel.join(DATABASE);
        let rows = json!([
            {
                "directory": out_obj,
                "file": "../../kernel-5.10/drivers/i2c/i2c-dev.c",
                "arguments": ["cc", "-I../../kernel-5.10/include", "-I../../external/inc", "-D__KERNEL__", "-c", "../../kernel-5.10/drivers/i2c/i2c-dev.c"]
            },
            {
                "directory": out_obj,
                "file": "../../kernel-5.10/kernel/params.c",
                "arguments": ["cc", "-I../../kernel-5.10/include", "-DKERN=1", "-c", "../../kernel-5.10/kernel/params.c"]
            },
            {
                "directory": out_obj,
                "file": "../../external/escape.c",
                "arguments": ["cc", "-c", "../../external/escape.c"]
            }
        ]);
        fs::write(&db, serde_json::to_vec(&rows).unwrap()).unwrap();

        let args = arguments(&kernel, &i2c_dev, "c", &|| false).unwrap();
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "-I" && pair[1] == inc.display().to_string()),
            "{args:?}"
        );
        assert!(args.contains(&"-D__KERNEL__".to_owned()), "{args:?}");
        assert!(
            !args.iter().any(|a| a.contains("external")),
            "external include leaked: {args:?}"
        );

        let out_dir = tempfile::tempdir().unwrap();
        let out_db = out_dir.path().join(DATABASE);
        let count = write_sanitized_db(&db, &kernel, &i2c_dev, &args, &out_db, &|| false).unwrap();
        assert_eq!(count, 2);
        let parsed = fs::read_to_string(&out_db).unwrap();
        assert!(parsed.contains("params.c"), "{parsed}");
        assert!(!parsed.contains("escape.c"), "{parsed}");
        assert!(!parsed.contains("external"), "{parsed}");
    }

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

    #[test]
    fn diagnoses_empty_db_and_discovers_out_of_tree_kernel_obj() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let kernel = root.join("kernel-5.10");
        let src_dir = kernel.join("drivers/android");
        let obj_dir = root.join("out/target/product/demo/obj/KERNEL_OBJ/drivers/android");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&obj_dir).unwrap();
        let src = src_dir.join("binder_alloc.c");
        fs::write(&src, "int x;").unwrap();
        fs::write(obj_dir.join(".binder_alloc.o.cmd"), "cmd_binder").unwrap();

        // Missing DB still discovers KERNEL_OBJ.
        let missing = diagnose(&root, &src);
        assert!(missing.contains("compile_commands.json"), "{missing}");
        assert!(missing.contains("KERNEL_OBJ"), "{missing}");
        assert!(missing.contains("-d "), "{missing}");
        assert!(missing.len() <= MAX_DIAG_BYTES);
        assert!(!missing.chars().any(char::is_control));

        // 2-byte empty [] DB reports empty + exact -d hint.
        fs::write(kernel.join(DATABASE), "[]").unwrap();
        let empty = diagnose(&root, &src);
        assert!(empty.contains("为空"), "{empty}");
        assert!(empty.contains("2 字节"), "{empty}");
        assert!(empty.contains("KERNEL_OBJ"), "{empty}");
        assert!(empty.contains("-d "), "{empty}");
        assert!(empty.len() <= MAX_DIAG_BYTES);
    }

    #[test]
    fn diagnoses_compile_db_inside_out_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let kernel = root.join("kernel-5.10");
        let src_dir = kernel.join("mm");
        let out_db_dir = root.join("out/kernel");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&out_db_dir).unwrap();
        let src = src_dir.join("page.c");
        fs::write(&src, "int x;").unwrap();
        fs::write(
            out_db_dir.join(DATABASE),
            r#"[{"directory":"/x","file":"page.c","arguments":["cc","-c","page.c"]}]"#,
        )
        .unwrap();
        let msg = diagnose(&root, &src);
        assert!(msg.contains("已有编译库"), "{msg}");
        assert!(msg.contains("out/kernel/compile_commands.json"), "{msg}");
    }

    #[cfg(unix)]
    #[test]
    fn diagnoses_symlink_compile_db() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let kernel = root.join("kernel-5.10");
        fs::create_dir_all(&kernel).unwrap();
        let real = root.join("real.json");
        fs::write(&real, "[]").unwrap();
        std::os::unix::fs::symlink(&real, kernel.join(DATABASE)).unwrap();
        let src = kernel.join("main.c");
        fs::write(&src, "int main(){}").unwrap();
        let msg = diagnose(&root, &src);
        assert!(msg.contains("符号链接"), "{msg}");
        assert!(msg.contains("cp -L"), "{msg}");
    }

    #[test]
    fn writes_sanitized_full_project_database_for_background_index() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let kernel = root.join("kernel-5.10");
        let inc = kernel.join("include");
        let drv = kernel.join("drivers/base");
        let kdir = kernel.join("kernel");
        fs::create_dir_all(&inc).unwrap();
        fs::create_dir_all(&drv).unwrap();
        fs::create_dir_all(&kdir).unwrap();
        let bus = drv.join("bus.c");
        let params = kdir.join("params.c");
        fs::write(&bus, "int param_set_int(void);").unwrap();
        fs::write(&params, "int param_set_int(void) { return 0; }").unwrap();
        let db = kernel.join(DATABASE);
        let rows = json!([
            {
                "directory": kernel,
                "file": "drivers/base/bus.c",
                "arguments": ["cc", "-Iinclude", "-fplugin=evil.so", "@rsp", "-c", "drivers/base/bus.c"]
            },
            {
                "directory": kernel,
                "file": "kernel/params.c",
                "arguments": ["cc", "-Iinclude", "-isystem", "../outside", "-DFOO=1", "-Xclang", "-load", "x.so", "-c", "kernel/params.c"]
            },
            {
                "directory": root.parent().unwrap(),
                "file": "escape.c",
                "arguments": ["cc", "-c", "escape.c"]
            }
        ]);
        fs::write(&db, serde_json::to_vec(&rows).unwrap()).unwrap();
        let active_args = arguments(&root, &bus, "c", &|| false).unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        let out_db = out_dir.path().join(DATABASE);
        let count = write_sanitized_db(&db, &root, &bus, &active_args, &out_db, &|| false).unwrap();
        assert_eq!(count, 2);
        let parsed: serde_json::Value =
            serde_json::from_slice(&fs::read(&out_db).unwrap()).unwrap();
        let arr = parsed.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        let text = serde_json::to_string(&parsed).unwrap();
        assert!(text.contains("params.c"), "{text}");
        assert!(!text.contains("evil.so"), "{text}");
        assert!(!text.contains("@rsp"), "{text}");
        assert!(!text.contains("outside"), "{text}");
        assert!(!text.contains("escape.c"), "{text}");
        assert!(text.contains("-DFOO=1"), "{text}");
    }

    #[test]
    fn finds_soong_compdb_and_prunes_huge_db_to_active_hal_module() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let soong_dir = root.join("out/soong/development/ide/compdb");
        let power = root.join("hardware/interfaces/power/aidl/default");
        let vibrator = root.join("hardware/interfaces/vibrator/aidl/default");
        let fw = root.join("frameworks/base/libs");
        fs::create_dir_all(&soong_dir).unwrap();
        fs::create_dir_all(&power).unwrap();
        fs::create_dir_all(&vibrator).unwrap();
        fs::create_dir_all(&fw).unwrap();
        fs::write(power.join("Android.bp"), "cc_binary { name: \"power\" }").unwrap();
        let power_cpp = power.join("Power.cpp");
        let power_util = power.join("PowerUtil.cpp");
        let vib_cpp = vibrator.join("Vibrator.cpp");
        let fw_cpp = fw.join("Helper.cpp");
        for f in [&power_cpp, &power_util, &vib_cpp, &fw_cpp] {
            fs::write(f, "int main() { return 0; }").unwrap();
        }
        let db = soong_dir.join(DATABASE);
        let rows = json!([
            {
                "directory": root,
                "file": "hardware/interfaces/power/aidl/default/Power.cpp",
                "arguments": ["clang++", "-DPOWER=1", "-c", "Power.cpp"]
            },
            {
                "directory": root,
                "file": "hardware/interfaces/power/aidl/default/PowerUtil.cpp",
                "arguments": ["clang++", "-DPOWER_UTIL=1", "-c", "PowerUtil.cpp"]
            },
            {
                "directory": root,
                "file": "hardware/interfaces/vibrator/aidl/default/Vibrator.cpp",
                "arguments": ["clang++", "-DVIB=1", "-c", "Vibrator.cpp"]
            },
            {
                "directory": root,
                "file": "frameworks/base/libs/Helper.cpp",
                "arguments": ["clang++", "-DFW=1", "-c", "Helper.cpp"]
            }
        ]);
        fs::write(&db, serde_json::to_vec(&rows).unwrap()).unwrap();

        // Auto-discovers standard Soong compdb path without copying.
        assert_eq!(path(&root, &power_cpp).as_deref(), Some(db.as_path()));
        // Picks the tightest Android.bp module boundary for HAL/Native.
        let scope = module_scope(&root, &power_cpp).unwrap();
        assert_eq!(scope, power);

        // Keeps active module siblings while pruning unrelated HAL/framework TUs.
        let active_args = arguments(&root, &power_cpp, "cpp", &|| false).unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        let out_db = out_dir.path().join(DATABASE);
        let count = write_sanitized_db_scoped(
            &db,
            &root,
            &power_cpp,
            &active_args,
            Some(&scope),
            &out_db,
            &|| false,
        )
        .unwrap();
        assert_eq!(count, 2);
        let text = fs::read_to_string(&out_db).unwrap();
        assert!(text.contains("PowerUtil.cpp"), "{text}");
        assert!(!text.contains("Vibrator.cpp"), "{text}");
        assert!(!text.contains("Helper.cpp"), "{text}");

        // Without Android.bp, falls back to a 3-level subsystem scope.
        let vib_scope = module_scope(&root, &vib_cpp).unwrap();
        assert_eq!(vib_scope, root.join("hardware/interfaces/vibrator"));

        // Also discovers MTK split-build `out_sys`, `out_vnd`, `out_hal`, `out_krn` compdb.
        for out_dir_name in ["out_sys", "out_vnd", "out_hal", "out_krn"] {
            let soong_out = root.join(out_dir_name).join("soong/development/ide/compdb");
            fs::create_dir_all(&soong_out).unwrap();
            let soong_db = soong_out.join(DATABASE);
            fs::write(&soong_db, serde_json::to_vec(&rows).unwrap()).unwrap();
            if db.exists() {
                fs::remove_file(&db).unwrap();
            }
            assert_eq!(path(&root, &power_cpp).as_deref(), Some(soong_db.as_path()));
            fs::remove_file(&soong_db).unwrap();
        }
    }

    #[test]
    fn synthesizes_arguments_from_android_bp_mk_aosp_and_kernel_without_escapes() {
        let tmp = tempfile::tempdir().unwrap();
        let base = canonical(tmp.path()).unwrap();
        let outside = base.join("outside/secret_inc");
        let root = base.join("aosp");
        let svc_dir = root.join("vendor/hal/power/service");
        let main_dir = svc_dir.join("main");
        let sibling_inc = svc_dir.join("include");
        let local_inc = svc_dir.join("local_inc");
        let export_inc = svc_dir.join("export_inc");
        let shared_inc = root.join("vendor/shared/inc");
        let hwbinder_inc = root.join("system/libhwbinder/include");
        let core_inc = root.join("system/core/include");
        for d in [
            &outside,
            &main_dir,
            &sibling_inc,
            &local_inc,
            &export_inc,
            &shared_inc,
            &hwbinder_inc,
            &core_inc,
        ] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(
            svc_dir.join("Android.bp"),
            r#"
            // Power HAL service
            cc_binary {
                name: "power-service",
                local_include_dirs: [
                    "local_inc",
                    "../../../../../outside/secret_inc",
                ],
                export_include_dirs: ["export_inc"],
                include_dirs: [
                    "vendor/shared/inc",
                    "../outside/secret_inc",
                ],
                cflags: [
                    "-DFOO=1",
                    "-UBAR",
                    "-DLOG_TAG=\"PowerHal\"",
                    "-fplugin=evil.so",
                    "@response.rsp",
                    "-D;evil",
                    "-Wall",
                ],
                cppflags: ["-std=gnu++20", "-DCPP_FLAG=2"],
                conlyflags: ["-std=gnu11", "-DC_ONLY=1"],
            }
            "#,
        )
        .unwrap();
        let service_cpp = main_dir.join("service.cpp");
        fs::write(&service_cpp, "int main() { return 0; }\n").unwrap();

        let args = synthesize_arguments(&root, &service_cpp, "cpp").unwrap();
        assert_eq!(args[0], "clang++");
        assert_eq!(args[1], "-fsyntax-only");
        let has_inc = |p: &Path| {
            let s = canonical(p).unwrap().display().to_string();
            args.windows(2).any(|pair| pair[0] == "-I" && pair[1] == s)
        };
        assert!(has_inc(&main_dir), "{args:?}");
        assert!(has_inc(&sibling_inc), "{args:?}");
        assert!(has_inc(&local_inc), "{args:?}");
        assert!(has_inc(&export_inc), "{args:?}");
        assert!(has_inc(&shared_inc), "{args:?}");
        assert!(has_inc(&hwbinder_inc), "{args:?}");
        assert!(has_inc(&core_inc), "{args:?}");
        assert!(
            !args
                .iter()
                .any(|a| a.contains("outside") || a.contains("secret_inc")),
            "path escaped root: {args:?}"
        );
        // Deduplicated `-I` paths.
        let inc_list: Vec<&str> = args
            .windows(2)
            .filter_map(|p| (p[0] == "-I").then_some(p[1].as_str()))
            .collect();
        let inc_set: HashSet<&str> = inc_list.iter().copied().collect();
        assert_eq!(inc_list.len(), inc_set.len(), "duplicate -I: {inc_list:?}");

        assert!(args.contains(&"-DFOO=1".to_owned()), "{args:?}");
        assert!(args.contains(&"-UBAR".to_owned()), "{args:?}");
        assert!(
            args.contains(&"-DLOG_TAG=\"PowerHal\"".to_owned()),
            "{args:?}"
        );
        assert!(args.contains(&"-DCPP_FLAG=2".to_owned()), "{args:?}");
        assert!(args.contains(&"-std=gnu++20".to_owned()), "{args:?}");
        assert!(args.contains(&"-D__ANDROID__".to_owned()), "{args:?}");
        for rejected in [
            "-DC_ONLY=1",
            "-std=gnu11",
            "-std=gnu++17",
            "-fplugin=evil.so",
            "@response.rsp",
            "-D;evil",
            "-Wall",
        ] {
            assert!(
                !args.iter().any(|a| a == rejected),
                "unexpected {rejected}: {args:?}"
            );
        }
        let service_cpp_canon = canonical(&service_cpp).unwrap();
        assert_eq!(
            &args[args.len() - 3..],
            ["-x", "c++", service_cpp_canon.to_str().unwrap()].as_slice()
        );

        // Android.mk + C file fallback (default `-std=gnu11`).
        let mk_mod = root.join("vendor/hal/legacy");
        let mk_inc = mk_mod.join("mk_inc");
        fs::create_dir_all(&mk_inc).unwrap();
        fs::write(
            mk_mod.join("Android.mk"),
            "LOCAL_PATH := $(call my-dir)\n\
             LOCAL_C_INCLUDES += \\\n\
                 $(LOCAL_PATH)/mk_inc \\\n\
                 $(TOP)/vendor/shared/inc \\\n\
                 $(LOCAL_PATH)/../../../../outside/secret_inc\n\
             LOCAL_CFLAGS += -DMK_OK=1 -fplugin=bad.so\n",
        )
        .unwrap();
        let legacy_c = mk_mod.join("legacy.c");
        fs::write(&legacy_c, "int f(void) { return 0; }\n").unwrap();
        let c_args = synthesize_arguments(&root, &legacy_c, "c").unwrap();
        let mk_inc_canon = canonical(&mk_inc).unwrap();
        let legacy_c_canon = canonical(&legacy_c).unwrap();
        assert_eq!(c_args[0], "clang");
        assert!(
            c_args
                .windows(2)
                .any(|p| p[0] == "-I" && p[1] == mk_inc_canon.display().to_string()),
            "{c_args:?}"
        );
        assert!(c_args.contains(&"-DMK_OK=1".to_owned()), "{c_args:?}");
        assert!(c_args.contains(&"-std=gnu11".to_owned()), "{c_args:?}");
        assert!(c_args.contains(&"-D__ANDROID__".to_owned()), "{c_args:?}");
        assert!(
            !c_args
                .iter()
                .any(|a| a.contains("outside") || a.contains("bad.so"))
        );
        assert_eq!(
            &c_args[c_args.len() - 3..],
            ["-x", "c", legacy_c_canon.to_str().unwrap()].as_slice()
        );

        // Kernel include heuristic.
        let kroot = base.join("kernel-6.1");
        let k_inc = kroot.join("include");
        let k_linux = k_inc.join("linux");
        let k_uapi = k_inc.join("uapi");
        let k_arch = kroot.join("arch/arm64/include");
        let k_arch_uapi = k_arch.join("uapi");
        let k_drv = kroot.join("drivers/misc");
        for d in [&k_linux, &k_uapi, &k_arch_uapi, &k_drv] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(kroot.join("Kconfig"), "mainmenu \"Linux\"\n").unwrap();
        fs::write(kroot.join("Makefile"), "VERSION = 6\n").unwrap();
        let drv_c = k_drv.join("demo.c");
        fs::write(&drv_c, "int init(void) { return 0; }\n").unwrap();
        let k_args = synthesize_arguments(&kroot, &drv_c, "c").unwrap();
        for expected in [&k_inc, &k_uapi, &k_arch, &k_arch_uapi] {
            let expected = canonical(expected).unwrap();
            assert!(
                k_args
                    .windows(2)
                    .any(|p| p[0] == "-I" && p[1] == expected.display().to_string()),
                "missing kernel include {}: {k_args:?}",
                expected.display()
            );
        }
        assert!(!k_args.contains(&"-D__ANDROID__".to_owned()), "{k_args:?}");
    }

    #[test]
    fn writes_synthetic_db_with_siblings_and_skips_excluded_or_private_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let module = root.join("hardware/interfaces/power/default");
        let sub = module.join("sub");
        let inc = module.join("include");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&inc).unwrap();

        let active = module.join("Power.cpp");
        let helper = sub.join("Helper.cc");
        let legacy_c = sub.join("legacy.c");
        let header = inc.join("power.h");
        let private_c = module.join("key_embed.c");
        let binary_cpp = module.join("blob.cpp");
        let hidden_cpp = module.join(".hidden.cpp");
        fs::write(&active, "int main() { return 0; }\n").unwrap();
        fs::write(&helper, "int helper() { return 1; }\n").unwrap();
        fs::write(&legacy_c, "int legacy(void) { return 2; }\n").unwrap();
        fs::write(&header, "int helper();\n").unwrap();
        fs::write(
            &private_c,
            "const char *k = \"-----BEGIN PRIVATE KEY-----\";\n",
        )
        .unwrap();
        fs::write(&binary_cpp, b"int x = 0;\0binary").unwrap();
        fs::write(&hidden_cpp, "int hidden() { return 0; }\n").unwrap();

        for skip in [
            ".git",
            "out",
            "out_sys",
            "out_vnd",
            "out_hal",
            "out_krn",
            "build",
            "prebuilts",
            "node_modules",
        ] {
            let dir = module.join(skip);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("ignored.cpp"), "int x = 0;\n").unwrap();
        }
        // Depth > 5 must be skipped.
        let deep = module.join("d1/d2/d3/d4/d5/d6");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("too_deep.cpp"), "int deep = 0;\n").unwrap();

        let active_args = synthesize_arguments(&root, &active, "cpp").unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        let out_db = out_dir.path().join(DATABASE);
        let count = write_synthetic_db(
            &root,
            &active,
            &active_args,
            Some(&module),
            &out_db,
            &|| false,
        )
        .unwrap();
        assert_eq!(count, 3);

        let active_canon = canonical(&active).unwrap();
        let helper_canon = canonical(&helper).unwrap();
        let legacy_c_canon = canonical(&legacy_c).unwrap();
        let parsed: serde_json::Value =
            serde_json::from_slice(&fs::read(&out_db).unwrap()).unwrap();
        let arr = parsed.as_array().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0]["directory"].as_str(), root.to_str());
        assert_eq!(arr[0]["file"].as_str(), active_canon.to_str());
        assert_eq!(
            arr[0]["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
            active_args
        );

        let find_entry = |p: &Path| {
            arr.iter()
                .find(|row| row["file"].as_str() == p.to_str())
                .expect("expected entry")
        };
        let helper_row = find_entry(&helper_canon);
        let helper_args: Vec<&str> = helper_row["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(helper_args[0], "clang++");
        assert!(helper_args.contains(&"-std=gnu++17"), "{helper_args:?}");
        assert_eq!(
            &helper_args[helper_args.len() - 3..],
            ["-x", "c++", helper_canon.to_str().unwrap()].as_slice()
        );

        let c_row = find_entry(&legacy_c_canon);
        let c_args: Vec<&str> = c_row["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(c_args[0], "clang");
        assert!(c_args.contains(&"-std=gnu11"), "{c_args:?}");
        assert!(!c_args.contains(&"-std=gnu++17"), "{c_args:?}");
        assert_eq!(
            &c_args[c_args.len() - 3..],
            ["-x", "c", legacy_c_canon.to_str().unwrap()].as_slice()
        );

        let raw = serde_json::to_string(&parsed).unwrap();
        for forbidden_name in [
            "ignored.cpp",
            "key_embed.c",
            "blob.cpp",
            ".hidden.cpp",
            "too_deep.cpp",
            "power.h",
        ] {
            assert!(
                !raw.contains(forbidden_name),
                "leaked {forbidden_name}: {raw}"
            );
        }

        // Cancelled returns Err(Failure::Unavailable).
        let cancelled_db = out_dir.path().join("cancelled.json");
        assert!(matches!(
            write_synthetic_db(
                &root,
                &active,
                &active_args,
                Some(&module),
                &cancelled_db,
                &|| true
            ),
            Err(Failure::Unavailable)
        ));
    }

    #[test]
    fn detects_nested_aosp_base_and_synthesizes_includes_and_soong_db() {
        let tmp = tempfile::tempdir().unwrap();
        let base = canonical(tmp.path()).unwrap();
        let root = base.join("operation");
        let alps = root.join("alps");
        let hidl_inc = alps.join("system/libhidl/transport/include");
        let libutils_inc = alps.join("system/core/libutils/include");
        let mtk_hw_inc = alps.join("vendor/mediatek/proprietary/hardware/libpowerhal/include");
        let custom_inc = alps.join("custom_mod/include");
        let soong_gen_inc = alps.join(
            "out/soong/.intermediates/hardware/interfaces/power/1.3/android.hardware.power@1.3_genc++_headers/gen",
        );
        let bp_shared_inc = alps.join("vendor/mediatek/shared/inc");
        let svc_dir = alps.join("vendor/mediatek/power/service");
        let main_dir = svc_dir.join("main");
        for d in [
            hidl_inc.join("hidl"),
            libutils_inc.clone(),
            mtk_hw_inc.join("powerhal"),
            custom_inc.join("custom_mod"),
            soong_gen_inc.join("android/hardware/power/1.3"),
            bp_shared_inc.clone(),
            main_dir.clone(),
        ] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(
            hidl_inc.join("hidl/HidlTransportSupport.h"),
            "namespace android::hardware { void joinRpcThreadpool(); }\n",
        )
        .unwrap();
        fs::write(
            mtk_hw_inc.join("powerhal/PowerHal.h"),
            "struct PowerHal {};\n",
        )
        .unwrap();
        fs::write(custom_inc.join("custom_mod/extra.h"), "int extra();\n").unwrap();
        fs::write(
            soong_gen_inc.join("android/hardware/power/1.3/IPower.h"),
            "struct IPower {};\n",
        )
        .unwrap();
        fs::write(
            svc_dir.join("Android.bp"),
            r#"
            cc_binary {
                name: "mtk-power-service",
                include_dirs: ["vendor/mediatek/shared/inc"],
            }
            "#,
        )
        .unwrap();

        let service_cpp = main_dir.join("service.cpp");
        fs::write(
            &service_cpp,
            "#include <hidl/HidlTransportSupport.h>\n\
             #include <powerhal/PowerHal.h>\n\
             #include <custom_mod/extra.h>\n\
             #include <android/hardware/power/1.3/IPower.h>\n\
             int main() { android::hardware::joinRpcThreadpool(); return 0; }\n",
        )
        .unwrap();

        // Outermost AOSP base below `root` is `operation/alps`.
        assert_eq!(detect_aosp_base(&root, &service_cpp), alps);

        let args = synthesize_arguments(&root, &service_cpp, "cpp").unwrap();
        let has_inc = |p: &Path| {
            let s = canonical(p).unwrap().display().to_string();
            args.windows(2).any(|pair| pair[0] == "-I" && pair[1] == s)
        };
        assert!(
            has_inc(&hidl_inc),
            "missing hidl transport include: {args:?}"
        );
        assert!(has_inc(&libutils_inc), "missing libutils include: {args:?}");
        assert!(
            has_inc(&bp_shared_inc),
            "missing Android.bp include_dirs under alps: {args:?}"
        );
        assert!(
            has_inc(&mtk_hw_inc),
            "missing mtk vendor hardware include: {args:?}"
        );
        assert!(has_inc(&custom_inc), "missing first-seg include: {args:?}");
        assert!(
            has_inc(&soong_gen_inc),
            "missing soong intermediates include: {args:?}"
        );
        assert!(args.contains(&"-D__ANDROID__".to_owned()), "{args:?}");

        // Android.mk `$(TOP)` resolves against `aosp_base` (`alps`).
        let mk_dir = alps.join("vendor/mediatek/legacy");
        fs::create_dir_all(&mk_dir).unwrap();
        fs::write(
            mk_dir.join("Android.mk"),
            "LOCAL_C_INCLUDES += $(TOP)/vendor/mediatek/shared/inc\n",
        )
        .unwrap();
        let legacy_c = mk_dir.join("legacy.c");
        fs::write(&legacy_c, "int f(void) { return 0; }\n").unwrap();
        let mk_args = synthesize_arguments(&root, &legacy_c, "c").unwrap();
        let bp_shared_str = canonical(&bp_shared_inc).unwrap().display().to_string();
        assert!(
            mk_args
                .windows(2)
                .any(|pair| pair[0] == "-I" && pair[1] == bp_shared_str),
            "missing Android.mk $(TOP) include under alps: {mk_args:?}"
        );

        // `path()` discovers Soong compdb under `alps` when `root = operation`.
        let soong_dir = alps.join("out/soong/development/ide/compdb");
        fs::create_dir_all(&soong_dir).unwrap();
        let soong_db = soong_dir.join(DATABASE);
        fs::write(&soong_db, "[]").unwrap();
        assert_eq!(
            path(&root, &service_cpp).as_deref(),
            Some(soong_db.as_path())
        );

        // `build/envsetup.sh` + `vendor/` also marks an AOSP base; absent markers fall back to `root`.
        let env_root = base.join("env_workspace");
        let env_alps = env_root.join("alps");
        let env_file = env_alps.join("vendor/demo/main.cpp");
        fs::create_dir_all(env_alps.join("build/make")).unwrap();
        fs::create_dir_all(env_file.parent().unwrap()).unwrap();
        fs::write(env_alps.join("build/make/envsetup.sh"), "# envsetup\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            env_alps.join("build/make/envsetup.sh"),
            env_alps.join("build/envsetup.sh"),
        )
        .unwrap();
        #[cfg(not(unix))]
        fs::write(env_alps.join("build/envsetup.sh"), "# envsetup\n").unwrap();
        fs::write(&env_file, "int main() { return 0; }\n").unwrap();
        assert_eq!(detect_aosp_base(&env_root, &env_file), env_alps);

        let plain_root = base.join("plain_repo");
        let plain_file = plain_root.join("src/main.cpp");
        fs::create_dir_all(plain_file.parent().unwrap()).unwrap();
        fs::write(&plain_file, "int main() { return 0; }\n").unwrap();
        assert_eq!(detect_aosp_base(&plain_root, &plain_file), plain_root);
    }

    #[test]
    fn normalizes_two_token_target_flag_and_rejects_invalid_target() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let file = root.join("service.cpp");
        fs::write(&file, "int main() { return 0; }\n").unwrap();
        let entry = Entry {
            directory: root.clone(),
            file: file.clone(),
            arguments: Some(
                [
                    "prebuilts/clang/host/linux-x86/clang-r487747c/bin/clang++",
                    "-target",
                    "aarch64-linux-android34",
                    "-target",
                    "bad;triple",
                    "-std=gnu++20",
                    "-c",
                    "service.cpp",
                ]
                .map(String::from)
                .to_vec(),
            ),
            command: None,
        };
        let rebuilt = flags(entry, &root, &file, "cpp").unwrap();
        assert!(
            rebuilt.contains(&"--target=aarch64-linux-android34".to_owned()),
            "{rebuilt:?}"
        );
        assert!(
            !rebuilt.iter().any(|a| a.contains("bad;triple")),
            "{rebuilt:?}"
        );
    }

    #[test]
    fn diagnoses_split_build_out_krn_and_resolves_subdir_aosp_includes() {
        let tmp = tempfile::tempdir().unwrap();
        let base = canonical(tmp.path()).unwrap();

        // Split-build `out_krn/.../KERNEL_OBJ` discovery in `diagnose()`.
        let krn_root = base.join("mtk_alps");
        let drv_dir = krn_root.join("kernel-5.15/drivers/misc");
        let obj_dir = krn_root.join("out_krn/target/product/demo/obj/KERNEL_OBJ/drivers/misc");
        fs::create_dir_all(&drv_dir).unwrap();
        fs::create_dir_all(&obj_dir).unwrap();
        let drv_c = drv_dir.join("demo.c");
        fs::write(&drv_c, "int x;").unwrap();
        fs::write(obj_dir.join(".demo.o.cmd"), "cmd_demo").unwrap();
        let msg = diagnose(&krn_root, &drv_c);
        assert!(msg.contains("KERNEL_OBJ"), "{msg}");
        assert!(
            msg.contains("out_krn/target/product/demo/obj/KERNEL_OBJ"),
            "{msg}"
        );

        // Curated AOSP common dirs include libsystem and libhardware/modules.
        let aosp = base.join("aosp_full");
        let libsys = aosp.join("system/core/libsystem/include");
        let hw_mod = aosp.join("hardware/libhardware/modules/include");
        let ndk_plat = aosp.join("frameworks/native/libs/binder/ndk/include_platform");
        let src_dir = aosp.join("vendor/demo");
        for d in [&libsys, &hw_mod, &ndk_plat, &src_dir] {
            fs::create_dir_all(d).unwrap();
        }
        let demo_cpp = src_dir.join("demo.cpp");
        fs::write(&demo_cpp, "int main() { return 0; }\n").unwrap();
        let args = synthesize_arguments(&aosp, &demo_cpp, "cpp").unwrap();
        for inc in [&libsys, &hw_mod, &ndk_plat] {
            let s = canonical(inc).unwrap().display().to_string();
            assert!(
                args.windows(2).any(|p| p[0] == "-I" && p[1] == s),
                "missing {}: {args:?}",
                inc.display()
            );
        }

        // Subdirectory root `alps/vendor/mediatek` still finds `proprietary/hardware/*/include`.
        let sub_root = base.join("alps/vendor/mediatek");
        let mtk_inc = sub_root.join("proprietary/hardware/libmtkfoo/include");
        let pkg_dir = sub_root.join("packages/app");
        fs::create_dir_all(mtk_inc.join("mtkfoo")).unwrap();
        fs::create_dir_all(&pkg_dir).unwrap();
        fs::write(mtk_inc.join("mtkfoo/foo.h"), "int foo();\n").unwrap();
        let pkg_cpp = pkg_dir.join("app.cpp");
        fs::write(&pkg_cpp, "#include <mtkfoo/foo.h>\nint main() { return foo(); }\n").unwrap();
        let sub_args = synthesize_arguments(&sub_root, &pkg_cpp, "cpp").unwrap();
        let mtk_inc_s = canonical(&mtk_inc).unwrap().display().to_string();
        assert!(
            sub_args
                .windows(2)
                .any(|p| p[0] == "-I" && p[1] == mtk_inc_s),
            "missing sibling MTK include under subdir root: {sub_args:?}"
        );

        // Subdirectory root named `hardware` scans its own child `include/` directories.
        let hw_root = base.join("alps/vendor/mediatek/proprietary/hardware");
        let sibling_inc = hw_root.join("libbar/include");
        let consumer_dir = hw_root.join("consumer/src");
        fs::create_dir_all(sibling_inc.join("bar")).unwrap();
        fs::create_dir_all(&consumer_dir).unwrap();
        fs::write(sibling_inc.join("bar/bar.h"), "int bar();\n").unwrap();
        let consumer_cpp = consumer_dir.join("c.cpp");
        fs::write(
            &consumer_cpp,
            "#include <bar/bar.h>\nint main() { return bar(); }\n",
        )
        .unwrap();
        let hw_args = synthesize_arguments(&hw_root, &consumer_cpp, "cpp").unwrap();
        let sibling_inc_s = canonical(&sibling_inc).unwrap().display().to_string();
        assert!(
            hw_args
                .windows(2)
                .any(|p| p[0] == "-I" && p[1] == sibling_inc_s),
            "missing child include when root itself is `hardware`: {hw_args:?}"
        );
    }
}
