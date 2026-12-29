use super::{Failure, MAX_ENTRY, absolute, canonical};
use serde::Deserialize;
use std::{
    collections::HashMap,
    io::Read,
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize)]
pub(super) struct Entry {
    pub(super) directory: PathBuf,
    pub(super) file: PathBuf,
    pub(super) arguments: Option<Vec<String>>,
    pub(super) command: Option<String>,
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

pub(super) fn normalize_lexical(path: &Path) -> PathBuf {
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
pub(super) fn select(
    reader: impl Read,
    root: &Path,
    source: &Path,
    lang: &str,
) -> Result<Entry, Failure> {
    select_while(reader, root, source, lang, &|| false)
}
pub(super) fn select_while(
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

pub(super) fn include_cached(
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

pub(super) fn is_source_unit(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("c" | "cc" | "cpp" | "cxx" | "C")
    )
}

pub(super) fn no_parent_dir(path: &Path) -> bool {
    path.components()
        .all(|c| !matches!(c, Component::ParentDir))
}

pub(super) fn is_safe_arg(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4096 && !s.chars().any(crate::forbidden)
}

pub(super) fn validate_define_or_undef(flag: &str, value: &str) -> Option<String> {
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

pub(super) fn validate_target_value(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
}

pub(super) fn validate_std_or_target(arg: &str, allow_target: bool) -> Option<String> {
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

pub(super) fn std_matches_lang(std_flag: &str, lang: &str) -> bool {
    let val = std_flag.strip_prefix("-std=").unwrap_or("");
    let is_cpp_std = val.contains("++");
    if lang == "c" { !is_cpp_std } else { is_cpp_std }
}

pub(super) fn flags_cached(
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

pub(super) fn flags(
    entry: Entry,
    root: &Path,
    file: &Path,
    lang: &str,
) -> Result<Vec<String>, Failure> {
    let mut dir_cache = HashMap::new();
    let mut inc_cache = HashMap::new();
    flags_cached(entry, root, file, lang, &mut dir_cache, &mut inc_cache)
}
