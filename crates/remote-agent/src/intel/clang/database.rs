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
];
const MAX_DIAG_BYTES: usize = 600;
const SCAN_MAX_DIRS: usize = 400;
const SCAN_MAX_DEPTH: usize = 6;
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

/// Locate a project-owned database at the file's own directory or nearest
/// ancestor inside the verified project. Large umbrella projects commonly
/// authorize `.../operation/alps` while the kernel database lives in
/// `kernel-5.10/compile_commands.json`.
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
            return None;
        }
        dir = dir.parent()?;
    }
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
        for sub in ["out", "build"] {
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

        // Also discovers MTK split-build `out_sys/soong/...` compdb.
        let out_sys_dir = root.join("out_sys/soong/development/ide/compdb");
        fs::create_dir_all(&out_sys_dir).unwrap();
        let out_sys_db = out_sys_dir.join(DATABASE);
        fs::write(&out_sys_db, serde_json::to_vec(&rows).unwrap()).unwrap();
        fs::remove_file(&db).unwrap();
        assert_eq!(path(&root, &power_cpp).as_deref(), Some(out_sys_db.as_path()));
    }
}
