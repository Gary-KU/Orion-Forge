//! Lazy local project directories. Every expansion starts at the chosen root
//! and checks only the ancestors of the requested directory and its children.
use super::{binary_or_private, is_link, public_name};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    fs::{self, File, Metadata},
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_DEPTH: usize = 48;
const MAX_SCANNED: usize = 8192;
const MAX_ENTRIES: usize = 1024;
const RULE_BYTES: u64 = 128 * 1024;
const BUDGET: &str = "目录过大或层级过深，请打开更小的项目目录";
const UNSAFE: &str = "请选择本机普通项目路径，不能包含链接、隐藏项或敏感文件";

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub relative: PathBuf,
    pub is_dir: bool,
}

fn valid_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$")
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|n| {
                n.chars().count() == 1 && n.starts_with(['0','1','2','3','4','5','6','7','8','9','¹','²','³'])
            })
        })
        && public_name(name)
}

fn visible(name: &str) -> bool {
    !name.starts_with('.') && valid_name(name)
}

fn local_root(root: &Path) -> Result<&Path, String> {
    let raw = root.to_str().ok_or(UNSAFE)?;
    #[cfg(windows)]
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let root = Path::new(raw);
    #[cfg(windows)]
    if !matches!(root.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return Err(UNSAFE.into());
    }
    if raw.len() > 4096
        || raw.starts_with("//")
        || !root.is_absolute()
        || root.parent().is_none()
        || raw.split(['/', '\\']).any(|s| matches!(s, "." | ".."))
        || root.components().any(|c| match c {
            Component::ParentDir | Component::CurDir => true,
            Component::Normal(s) => !s.to_str().is_some_and(valid_name),
            _ => false,
        })
    {
        return Err(UNSAFE.into());
    }
    // Inspect top down. Starting at the leaf could follow a parent junction.
    for path in root.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(UNSAFE.into());
        }
    }
    Ok(root)
}

fn ordinary(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x06 != 0 {
            // hidden or system
            return false;
        }
    }
    !is_link(meta) && (meta.is_file() || meta.is_dir())
}

#[derive(Default)]
struct Rules {
    matchers: Vec<Gitignore>,
    bytes: u64,
}

impl Rules {
    fn enter(&mut self, dir: &Path) -> Result<(), String> {
        let path = dir.join(".gitignore");
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        if is_link(&meta) || !meta.is_file() {
            return Err("不支持链接或特殊类型的 .gitignore".into());
        }
        // Never let a linked, oversized or invalid rules file silently expose
        // ignored entries. No parent or global Git config is read.
        let mut text = String::new();
        File::open(path)
            .and_then(|file| {
                file.take(RULE_BYTES - self.bytes + 1)
                    .read_to_string(&mut text)
            })
            .map_err(|e| format!("无法读取 .gitignore · {e}"))?;
        self.bytes += text.len() as u64;
        if self.bytes > RULE_BYTES {
            return Err(".gitignore 规则超过 128 KiB".into());
        }
        let mut builder = GitignoreBuilder::new(dir);
        for line in text.trim_start_matches('\u{feff}').lines() {
            builder
                .add_line(None, line)
                .map_err(|e| format!(".gitignore · {e}"))?;
        }
        self.matchers
            .push(builder.build().map_err(|e| format!(".gitignore · {e}"))?);
        Ok(())
    }

    fn ignored(&self, path: &Path, dir: bool) -> bool {
        self.matchers
            .iter()
            .rev()
            .map(|matcher| matcher.matched(path, dir))
            .find(|m| !m.is_none())
            .is_some_and(|m| m.is_ignore())
    }
}

fn directory(
    root: &Path,
    relative: &Path,
    cancel: &AtomicBool,
) -> Result<(PathBuf, Rules), String> {
    let root = local_root(root)?;
    if root.as_os_str().len() + relative.as_os_str().len() + 1 > 4096
        || relative.components().count() >= MAX_DEPTH
    {
        return Err(BUDGET.into());
    }
    let mut dir = root.to_owned();
    let mut rules = Rules::default();
    rules.enter(&dir)?;
    for c in relative.components() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        let Component::Normal(part) = c else {
            return Err(UNSAFE.into());
        };
        if !part.to_str().is_some_and(visible) {
            return Err(UNSAFE.into());
        }
        dir.push(part);
        let meta = dir.symlink_metadata().map_err(|e| e.to_string())?;
        if !ordinary(&meta) || !meta.is_dir() || rules.ignored(&dir, true) {
            return Err(UNSAFE.into());
        }
        rules.enter(&dir)?;
    }
    Ok((dir, rules))
}

/// An empty relative path lists the root. No descendant or file body is scanned.
/// The caller must discard cancelled requests, including late completions.
pub fn list(root: &Path, relative: &Path, cancel: &AtomicBool) -> Result<Vec<Entry>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    let (dir, rules) = directory(root, relative, cancel)?;
    let mut entries = Vec::new();
    for (n, child) in fs::read_dir(dir).map_err(|e| e.to_string())?.enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        if n >= MAX_SCANNED {
            return Err(BUDGET.into());
        }
        let child = child.map_err(|e| e.to_string())?;
        let name = child.file_name();
        if !name.to_str().is_some_and(visible) || child.path().as_os_str().len() > 4096 {
            continue;
        }
        let Ok(meta) = child.metadata() else { continue };
        if !ordinary(&meta) || rules.ignored(&child.path(), meta.is_dir()) {
            continue;
        }
        if entries.len() >= MAX_ENTRIES {
            return Err(BUDGET.into());
        }
        entries.push(Entry {
            relative: relative.join(name),
            is_dir: meta.is_dir(),
        });
    }
    entries.sort_unstable_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.relative.cmp(&b.relative))
    });
    Ok(entries)
}

/// Recheck stale rows against rules and metadata immediately before opening.
/// Only the selected file gets a bounded binary/private key header check.
pub fn check_file(root: &Path, path: &Path) -> Result<(), String> {
    let relative = path.strip_prefix(root).map_err(|_| UNSAFE)?;
    let parent = relative.parent().ok_or(UNSAFE)?;
    let name = relative
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| visible(n))
        .ok_or(UNSAFE)?;
    let (dir, rules) = directory(root, parent, &AtomicBool::new(false))?;
    let disk = dir.join(name);
    let meta = disk.symlink_metadata().map_err(|e| e.to_string())?;
    if !ordinary(&meta)
        || !meta.is_file()
        || rules.ignored(&disk, false)
        || disk.as_os_str().len() > 4096
    {
        return Err(UNSAFE.into());
    }
    let mut header = Vec::new();
    File::open(disk)
        .and_then(|file| file.take(8192).read_to_end(&mut header))
        .map_err(|e| e.to_string())?;
    if binary_or_private(&header) {
        return Err("不支持打开二进制文件或私钥".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn names(root: &Path, relative: &str) -> Vec<PathBuf> {
        list(root, Path::new(relative), &AtomicBool::new(false))
            .unwrap()
            .into_iter()
            .map(|entry| entry.relative)
            .collect()
    }

    #[test]
    fn lists_only_one_level_and_honours_nested_git_rules_without_a_repository() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("src/子目录")).unwrap();
        fs::create_dir(root.join("cache")).unwrap();
        fs::write(root.join(".gitignore"), "*.tmp\ncache/\nsrc/gen.rs\n").unwrap();
        fs::write(root.join("src/.gitignore"), "!keep.tmp\n*.log\n").unwrap();
        for file in [
            "a.txt",
            "src/子目录/file",
            "src/keep.tmp",
            "src/part.tmp",
            "src/gen.rs",
            "src/build.log",
            "src/中文.rs",
            "cache/file",
        ] {
            fs::write(root.join(file), "test").unwrap();
        }
        assert_eq!(names(&root, ""), [Path::new("src"), Path::new("a.txt")]);
        assert_eq!(
            names(&root, "src"),
            [
                Path::new("src/子目录"),
                Path::new("src/keep.tmp"),
                Path::new("src/中文.rs")
            ]
        );
        assert!(check_file(&root, &root.join("src/keep.tmp")).is_ok());
        for file in ["src/part.tmp", "src/gen.rs", "src/build.log", "cache/file"] {
            assert!(check_file(&root, &root.join(file)).is_err(), "{file}");
        }
        assert!(list(&root, Path::new("cache"), &AtomicBool::new(false)).is_err());
        // Rules can change between listing a row and clicking it.
        fs::write(root.join(".gitignore"), "src/\n").unwrap();
        assert!(check_file(&root, &root.join("src/keep.tmp")).is_err());
    }

    #[test]
    fn filters_names_before_listing_and_checks_only_selected_file_header() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for file in ["credentials.json", ".env", "id_rsa", "token.KEY", ".hidden"] {
            fs::write(root.join(file), "test").unwrap();
            assert!(check_file(&root, &root.join(file)).is_err());
        }
        fs::write(root.join("binary"), b"a\0b").unwrap();
        fs::write(
            root.join("private.txt"),
            "-----BEGIN OPENSSH PRIVATE KEY-----",
        )
        .unwrap();
        assert_eq!(
            names(&root, ""),
            [Path::new("binary"), Path::new("private.txt")]
        );
        for file in ["binary", "private.txt"] {
            assert!(check_file(&root, &root.join(file)).is_err());
        }
        for name in [
            "..",
            "COM1.txt",
            "lpt²",
            "NUL",
            "test:stream",
            "name.",
            "foo ",
            "a\u{202e}txt",
            "a\nb",
            "a\\b",
        ] {
            assert!(!visible(name), "{name:?}");
        }
    }

    #[test]
    fn rejects_escape_and_cancelled_requests_and_bounds_rules() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("project");
        fs::create_dir(&project).unwrap();
        fs::write(root.join("outside"), "test").unwrap();
        assert!(check_file(&project, &root.join("outside")).is_err());
        assert!(check_file(&project, &project.join("../outside")).is_err());
        assert!(list(&project, &root, &AtomicBool::new(false)).is_err());
        assert!(list(&project, Path::new(".."), &AtomicBool::new(false)).is_err());
        assert!(list(&project, Path::new(""), &AtomicBool::new(true)).is_err());
        fs::write(
            project.join(".gitignore"),
            vec![b'#'; RULE_BYTES as usize + 1],
        )
        .unwrap();
        assert!(list(&project, Path::new(""), &AtomicBool::new(false)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn blocks_linked_root_ancestors_children_and_ignore_files() {
        use std::os::unix::fs::symlink;
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("real/sub")).unwrap();
        fs::write(root.join("real/file"), "test").unwrap();
        symlink("real", root.join("linked")).unwrap();
        symlink("real/file", root.join("alias")).unwrap();
        assert_eq!(names(&root, ""), [Path::new("real")]);
        assert!(
            list(
                &root.join("linked/sub"),
                Path::new(""),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(check_file(&root, &root.join("linked/file")).is_err());
        assert!(check_file(&root, &root.join("alias")).is_err());
        symlink("real/file", root.join(".gitignore")).unwrap();
        assert!(list(&root, Path::new(""), &AtomicBool::new(false)).is_err());
    }
}
