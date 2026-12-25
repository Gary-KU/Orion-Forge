//! Resolve only Git's explicit administrative pointers. Never pass an unchecked
//! .git link to Git, nor canonicalize a pointer to discover where it leads.
use super::{UNSAFE, access_error, checked, link, open_metadata};
use forge_remote::toolchain::printable;
use std::{
    fs::{self, Metadata},
    io::Read,
    path::{Component, Path, PathBuf},
};

const LIMIT: usize = 4096;
const SCOPE: &str = "Git 元数据超出项目授权。需自行确认工作树和元数据的最小公共项目目录";
const INVALID: &str = "无效的 .git 指针或元数据目录，请检查 Git 仓库布局";
const WORKTREE: &str = "Git worktree 的公共目录或反向指针不匹配，请检查工作树";

pub(super) struct Dirs {
    pub private: PathBuf,
    pub common: PathBuf,
}

// Windows canonical paths have a verbatim prefix. Git for Windows writes
// absolute gitfiles using drive letters and '/' and expects the same in argv.
pub(super) fn git_path(path: &Path) -> &Path {
    #[cfg(windows)]
    if let Some(p) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && Path::new(p).is_absolute()
    {
        return Path::new(p);
    }
    path
}

fn pointer(path: &Path, meta: &Metadata) -> Result<String, String> {
    if !meta.is_file() || link(meta) || meta.len() > LIMIT as u64 {
        return Err(INVALID.into());
    }
    let mut text = String::new();
    open_metadata(path)?
        .take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(access_error)?;
    if text.len() > LIMIT {
        return Err(INVALID.into());
    }
    let line = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(&text);
    if !printable(line) {
        return Err(INVALID.into());
    }
    Ok(line.to_owned())
}

// A leading run of '..' may pop known physical ancestors, never the grant.
// Reject a/../b rather than erasing a possibly missing or linked component.
fn destination(floor: &Path, base: &Path, target: &Path) -> Result<PathBuf, String> {
    let raw = target.to_str().ok_or(INVALID)?;
    if raw.is_empty() || raw.len() > LIMIT || !printable(raw) || raw.contains('\\') && cfg!(unix) {
        return Err(INVALID.into());
    }
    let (mut path, rest) = if target.is_absolute() {
        (
            floor.to_owned(),
            git_path(target)
                .strip_prefix(git_path(floor))
                .map_err(|_| SCOPE)?,
        )
    } else {
        (base.to_owned(), target)
    };
    let mut descending = false;
    for component in rest.components() {
        match component {
            Component::CurDir => (),
            Component::ParentDir if !descending => {
                if path == floor || !path.pop() {
                    return Err(SCOPE.into());
                }
            }
            Component::Normal(part) => {
                let part = part.to_str().ok_or(INVALID)?;
                if cfg!(windows) && (part.contains(':') || part.ends_with(['.', ' '])) {
                    return Err(INVALID.into());
                }
                descending = true;
                path.push(part);
            }
            _ => return Err(INVALID.into()),
        }
    }
    if !path.starts_with(floor) {
        return Err(SCOPE.into());
    }
    Ok(path)
}

fn directory(floor: &Path, base: &Path, target: &Path) -> Result<PathBuf, String> {
    let path = destination(floor, base, target)?;
    let mut current = floor.to_owned();
    for part in path.strip_prefix(floor).map_err(|_| SCOPE)? {
        current.push(part);
        let meta = current.symlink_metadata().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                INVALID
            } else {
                access_error(e)
            }
        })?;
        if link(&meta) || !meta.is_dir() {
            return Err(UNSAFE.into());
        }
    }
    Ok(path)
}

pub(super) fn resolve(floor: &Path, tree: &Path, marker: &Metadata) -> Result<Dirs, String> {
    let dot = tree.join(".git");
    let private = if link(marker) {
        if !marker.is_symlink() {
            return Err(UNSAFE.into());
        }
        directory(floor, tree, &fs::read_link(&dot).map_err(access_error)?)?
    } else if marker.is_dir() {
        dot.clone()
    } else {
        let text = pointer(&dot, marker)?;
        let path = text.strip_prefix("gitdir: ").ok_or(INVALID)?;
        directory(floor, tree, Path::new(path))?
    };
    let common = if let Some(meta) = checked(&private, "commondir")? {
        let path = pointer(&private.join("commondir"), &meta)?;
        let dir = directory(floor, &private, Path::new(&path))?;
        // Standard linked worktrees prove both directions: the private dir
        // belongs to this common store and points back to this very gitfile.
        if !marker.is_file()
            || private.parent() != Some(dir.join("worktrees").as_path())
            || checked(&dir, "commondir")?.is_some()
        {
            return Err(WORKTREE.into());
        }
        let meta = checked(&private, "gitdir")?.ok_or(WORKTREE)?;
        let back = pointer(&private.join("gitdir"), &meta)?;
        if destination(floor, &private, Path::new(&back))? != dot {
            return Err(WORKTREE.into());
        }
        dir
    } else {
        private.clone()
    };
    verified(private, common)
}

// A separate grant is for exactly one physical directory. In particular, do
// not resolve even a well-formed secondary pointer relative to its parent.
pub(super) fn external(path: &Path) -> Result<Dirs, String> {
    let root = Path::new("/");
    let private = directory(root, root, path)?;
    for name in ["commondir", "gitdir", "worktrees"] {
        if checked(&private, name)?.is_some() {
            return Err(WORKTREE.into());
        }
    }
    // Reject obvious redirects (including loose branch aliases), but never
    // walk object buckets or packs. Landlock enforces the boundary at open.
    let mut remaining = 100_000usize;
    for name in [
        "refs",
        "refs/heads",
        "refs/tags",
        "refs/remotes",
        "objects",
        "info",
    ] {
        if checked(&private, name)?.is_none() {
            continue;
        }
        for entry in fs::read_dir(private.join(name)).map_err(access_error)? {
            remaining = remaining.checked_sub(1).ok_or(UNSAFE)?;
            let kind = entry
                .map_err(access_error)?
                .file_type()
                .map_err(access_error)?;
            if !kind.is_dir() && !kind.is_file() {
                return Err(UNSAFE.into());
            }
        }
    }
    verified(private.clone(), private)
}

fn verified(private: PathBuf, common: PathBuf) -> Result<Dirs, String> {
    if !checked(&private, "HEAD")?.is_some_and(|m| m.is_file())
        || !checked(&common, "objects")?.is_some_and(|m| m.is_dir())
        || !checked(&common, "refs")?.is_some_and(|m| m.is_dir())
    {
        return Err(INVALID.into());
    }
    Ok(Dirs { private, common })
}
