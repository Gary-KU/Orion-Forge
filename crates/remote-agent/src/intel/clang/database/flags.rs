use super::{Failure, MAX_ENTRY, absolute, canonical};
use serde::Deserialize;
use std::{
    collections::{HashMap, hash_map::Entry as MapEntry},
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
        let path = if absolute(&self.file) {
            normalize_lexical(&self.file)
        } else {
            normalize_lexical(&self.directory.join(&self.file))
        };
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
    let resolved = match cache.entry(path) {
        MapEntry::Occupied(entry) => entry.into_mut(),
        MapEntry::Vacant(entry) => {
            let found = canonical(entry.key()).filter(|r| r.starts_with(root));
            entry.insert(found)
        }
    }
    .as_ref()?;
    let kind_ok = if file {
        resolved.is_file()
    } else {
        resolved.is_dir()
    };
    if !kind_ok {
        return None;
    }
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
    if !is_safe_arg(value) || (flag == "-U" && value.contains('=')) {
        return None;
    }
    let name = value.split('=').next().unwrap_or_default();
    if name
        .as_bytes()
        .first()
        .is_some_and(|&c| c.is_ascii_alphabetic() || c == b'_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        Some(format!("{flag}{value}"))
    } else {
        None
    }
}

pub(super) fn validate_target_value(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn include_cache_distinguishes_files_and_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let inc = root.join("inc");
        let pre = root.join("pre.h");
        let src = root.join("main.c");
        fs::create_dir_all(&inc).unwrap();
        fs::write(&pre, "#define OK 1\n").unwrap();
        fs::write(&src, "int main(void) { return 0; }\n").unwrap();

        let entry = Entry {
            directory: root.clone(),
            file: src.clone(),
            arguments: Some(
                [
                    "clang", "-I", "inc", "-include", "inc", "-I", "pre.h", "-include", "pre.h",
                ]
                .map(String::from)
                .to_vec(),
            ),
            command: None,
        };
        let rebuilt = flags(entry, &root, &src, "c").unwrap();
        let inc_s = inc.to_str().unwrap();
        let pre_s = pre.to_str().unwrap();
        assert!(rebuilt.windows(2).any(|w| w[0] == "-I" && w[1] == inc_s));
        assert!(
            !rebuilt
                .windows(2)
                .any(|w| w[0] == "-include" && w[1] == inc_s)
        );
        assert!(!rebuilt.windows(2).any(|w| w[0] == "-I" && w[1] == pre_s));
        assert!(
            rebuilt
                .windows(2)
                .any(|w| w[0] == "-include" && w[1] == pre_s)
        );
    }

    #[test]
    fn quoted_command_paths_and_defines_are_parsed_and_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let inc_dir = root.join("inc dir");
        let sys_dir = root.join("sys dir");
        let hdr_dir = root.join("hdr dir");
        let pre_h = hdr_dir.join("pre.h");
        let src = root.join("main.c");
        fs::create_dir_all(&inc_dir).unwrap();
        fs::create_dir_all(&sys_dir).unwrap();
        fs::create_dir_all(&hdr_dir).unwrap();
        fs::write(&pre_h, "").unwrap();
        fs::write(&src, "int main(void) { return 0; }\n").unwrap();

        let entry = Entry {
            directory: root.clone(),
            file: src.clone(),
            arguments: None,
            command: Some(
                r#"clang -I"inc dir" -isystem 'sys dir' -include "hdr dir/pre.h" -isystem "../outside" -DMSG="hello world" -c main.c"#
                    .to_owned(),
            ),
        };
        let rebuilt = flags(entry, &root, &src, "c").unwrap();
        assert!(
            rebuilt
                .windows(2)
                .any(|w| w[0] == "-I" && w[1] == inc_dir.to_str().unwrap())
        );
        assert!(
            rebuilt
                .windows(2)
                .any(|w| w[0] == "-isystem" && w[1] == sys_dir.to_str().unwrap())
        );
        assert!(
            rebuilt
                .windows(2)
                .any(|w| w[0] == "-include" && w[1] == pre_h.to_str().unwrap())
        );
        assert!(!rebuilt.iter().any(|a| a.contains("outside")));
        assert!(rebuilt.contains(&"-DMSG=hello world".to_owned()));

        let bad_quote = Entry {
            directory: root.clone(),
            file: src.clone(),
            arguments: None,
            command: Some(r#"clang -I"unterminated -c main.c"#.to_owned()),
        };
        assert!(matches!(
            flags(bad_quote, &root, &src, "c"),
            Err(Failure::Database)
        ));
    }

    #[test]
    fn rejects_leading_dash_targets_bad_defines_and_dangerous_flags() {
        assert!(validate_target_value("aarch64-linux-android34"));
        assert!(validate_target_value("gnu++20"));
        assert!(validate_target_value("armv7a-linux-androideabi30"));
        for bad in ["", "-c", "--help", "-fsyntax-only", ".hidden", "a;b", "a=b"] {
            assert!(!validate_target_value(bad), "expected reject for {bad:?}");
        }

        assert_eq!(validate_std_or_target("-std=-c", true), None);
        assert_eq!(
            validate_std_or_target("--target=-fsyntax-only", true),
            None
        );
        assert_eq!(
            validate_std_or_target("--target=aarch64-linux-gnu", false),
            None
        );
        assert_eq!(
            validate_std_or_target("--target=aarch64-linux-gnu", true),
            Some("--target=aarch64-linux-gnu".to_owned())
        );

        assert_eq!(
            validate_define_or_undef("-D", "FOO=1"),
            Some("-DFOO=1".to_owned())
        );
        assert_eq!(
            validate_define_or_undef("-D", "_BAR"),
            Some("-D_BAR".to_owned())
        );
        assert_eq!(
            validate_define_or_undef("-D", "EMPTY="),
            Some("-DEMPTY=".to_owned())
        );
        assert_eq!(
            validate_define_or_undef("-U", "NDEBUG"),
            Some("-UNDEBUG".to_owned())
        );
        for (flag, val) in [
            ("-D", "1BAD=1"),
            ("-D", "-fplugin=x"),
            ("-D", "=1"),
            ("-U", "FOO=1"),
            ("-U", "0BAR"),
        ] {
            assert_eq!(
                validate_define_or_undef(flag, val),
                None,
                "expected reject for {flag} {val}"
            );
        }

        let tmp = tempfile::tempdir().unwrap();
        let root = canonical(tmp.path()).unwrap();
        let src = root.join("main.c");
        fs::write(&src, "int main(void) { return 0; }\n").unwrap();
        let entry = Entry {
            directory: root.clone(),
            file: src.clone(),
            arguments: Some(
                [
                    "clang",
                    "-target",
                    "-fsyntax-only",
                    "-target",
                    "aarch64-linux-android34",
                    "-include-pch",
                    "evil.pch",
                    "-isystem",
                    "-D__KERNEL__",
                    "-D",
                    "123=1",
                    "-U",
                    "BAD=1",
                    "@resp",
                    "-I-",
                ]
                .map(String::from)
                .to_vec(),
            ),
            command: None,
        };
        let rebuilt = flags(entry, &root, &src, "c").unwrap();
        assert!(rebuilt.contains(&"--target=aarch64-linux-android34".to_owned()));
        assert!(!rebuilt.contains(&"--target=-fsyntax-only".to_owned()));
        for forbidden in [
            "-include-pch",
            "evil.pch",
            "-D__KERNEL__",
            "-D123=1",
            "-UBAD=1",
            "@resp",
            "-I-",
        ] {
            assert!(
                !rebuilt.iter().any(|a| a == forbidden),
                "unexpected {forbidden:?} in {rebuilt:?}"
            );
        }
    }
}
