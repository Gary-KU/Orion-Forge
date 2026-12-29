//! Safe, bounded per-module `clangd` disk index cache directory helper.
//! Never follows symlinks, never escapes `base_cache/clangd-index`, and uses
//! pure `std` alongside the existing `sha2` dependency.

use super::{absolute, canonical};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::{self, DirBuilder, Metadata},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const MAX_CACHE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_CACHE_REPOS: usize = 16;

const INDEX_DIR_NAME: &str = "clangd-index";
const KEY_BYTES: usize = 8; // 16 lowercase hex chars
const MAX_BUCKET_SCAN_ENTRIES: usize = 100_000;
const MAX_MTIME_SCAN_ENTRIES: usize = 1_024;
const MAX_PRUNE_BUCKETS: usize = 4_096;

/// Returns `true` if `meta` represents a symlink or Windows reparse point.
fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

/// Computes a deterministic 16-character lowercase hex SHA-256 cache key for
/// the `(root, compdb_path)` pair. Length-prefixing both encoded paths prevents
/// boundary ambiguity across platforms.
pub fn cache_key(root: &Path, compdb_path: &Path) -> String {
    let root_bytes = root.as_os_str().as_encoded_bytes();
    let compdb_bytes = compdb_path.as_os_str().as_encoded_bytes();
    let mut hasher = Sha256::new();
    hasher.update((root_bytes.len() as u64).to_le_bytes());
    hasher.update(root_bytes);
    hasher.update((compdb_bytes.len() as u64).to_le_bytes());
    hasher.update(compdb_bytes);
    let digest = hasher.finalize();
    let mut key = String::with_capacity(KEY_BYTES * 2);
    for byte in &digest[..KEY_BYTES] {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        key.push(HEX[(byte >> 4) as usize] as char);
        key.push(HEX[(byte & 0x0f) as usize] as char);
    }
    key
}

/// Walks upward from `path` to its nearest existing directory and confirms that
/// neither it nor any ancestor resolves through a symlink or reparse point.
fn validate_dir_or_ancestor(path: &Path) -> bool {
    let mut cur = path;
    loop {
        match cur.symlink_metadata() {
            Ok(meta) => {
                if is_link(&meta) || !meta.is_dir() {
                    return false;
                }
                return canonical(cur).as_deref() == Some(cur);
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let Some(parent) = cur.parent() else {
                    return false;
                };
                cur = parent;
            }
            Err(_) => return false,
        }
    }
}

/// Verifies every existing component from `compdb_path` up to `root` is free
/// of symlinks and resolves inside `canon_root`.
fn validate_compdb_within_root(root: &Path, compdb_path: &Path) -> bool {
    if compdb_path == root || !compdb_path.starts_with(root) {
        return false;
    }
    match root.symlink_metadata() {
        Ok(meta) if is_link(&meta) || !meta.is_dir() => return false,
        Ok(_) => {
            if canonical(root).as_deref() != Some(root) {
                return false;
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    let mut cur = compdb_path;
    loop {
        match cur.symlink_metadata() {
            Ok(meta) => {
                if is_link(&meta) {
                    return false;
                }
                if cur == compdb_path {
                    if let (Some(canon_root), Some(canon_compdb)) =
                        (canonical(root), canonical(compdb_path))
                        && (!canon_compdb.starts_with(&canon_root) || canon_compdb == canon_root)
                    {
                        return false;
                    }
                } else if !meta.is_dir() || canonical(cur).as_deref() != Some(cur) {
                    return false;
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(_) => return false,
        }
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            return false;
        };
        cur = parent;
    }
    true
}

/// Computes the per-module disk index cache path
/// `base_cache/clangd-index/<key>` after validating that all inputs are safe,
/// absolute, non-symlinked, and that `compdb_path` stays strictly inside `root`
/// while the cache root is disjoint from `root`.
pub fn module_cache_dir(base_cache: &Path, root: &Path, compdb_path: &Path) -> Option<PathBuf> {
    if !absolute(base_cache) || !absolute(root) || !absolute(compdb_path) {
        return None;
    }
    if base_cache.parent().is_none() || root.parent().is_none() {
        return None;
    }
    if base_cache.starts_with(root) || root.starts_with(base_cache) {
        return None;
    }
    if !validate_dir_or_ancestor(base_cache) {
        return None;
    }
    if !validate_compdb_within_root(root, compdb_path) {
        return None;
    }
    let index_root = base_cache.join(INDEX_DIR_NAME);
    match index_root.symlink_metadata() {
        Ok(meta) => {
            if is_link(&meta)
                || !meta.is_dir()
                || canonical(&index_root).as_deref() != Some(index_root.as_path())
            {
                return None;
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    Some(index_root.join(cache_key(root, compdb_path)))
}

/// Creates `dir` (and any missing parents) with mode `0o700` on Unix while
/// refusing symlinks, Windows reparse points, and non-directory entries.
pub fn ensure_private_cache_dir(dir: &Path) -> io::Result<()> {
    if !absolute(dir) || dir.parent().is_none() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "cache directory must be a safe absolute path",
        ));
    }
    let mut missing = Vec::new();
    let mut cur = dir;
    loop {
        match cur.symlink_metadata() {
            Ok(meta) => {
                if is_link(&meta) || !meta.is_dir() {
                    return Err(io::Error::new(
                        ErrorKind::PermissionDenied,
                        "cache directory path is a symlink or non-directory",
                    ));
                }
                if canonical(cur).as_deref() != Some(cur) {
                    return Err(io::Error::new(
                        ErrorKind::PermissionDenied,
                        "cache directory ancestor resolves through a symlink",
                    ));
                }
                break;
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let Some(name) = cur.file_name() else {
                    return Err(io::Error::new(
                        ErrorKind::InvalidInput,
                        "cache directory path has no terminal component",
                    ));
                };
                missing.push(name.to_os_string());
                let Some(parent) = cur.parent() else {
                    return Err(io::Error::new(
                        ErrorKind::InvalidInput,
                        "cache directory has no existing ancestor",
                    ));
                };
                cur = parent;
            }
            Err(err) => return Err(err),
        }
    }

    let mut path = cur.to_path_buf();
    for segment in missing.into_iter().rev() {
        path.push(segment);
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        if let Err(err) = builder.create(&path)
            && err.kind() != ErrorKind::AlreadyExists
        {
            return Err(err);
        }
        let meta = path.symlink_metadata()?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "created cache directory is a symlink or non-directory",
            ));
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }

    if canonical(dir).as_deref() != Some(dir) {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "cache directory canonical path mismatch",
        ));
    }
    Ok(())
}

/// Computes the total byte size of regular files under `dir` without following
/// symlinks and without inspecting more than `max_entries` filesystem entries.
pub fn dir_size_bounded(dir: &Path, max_entries: usize) -> u64 {
    if max_entries == 0 {
        return 0;
    }
    let Ok(root_meta) = dir.symlink_metadata() else {
        return 0;
    };
    if is_link(&root_meta) || !root_meta.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let mut visited = 0usize;
    let mut queue = VecDeque::new();
    queue.push_back(dir.to_path_buf());
    while let Some(current) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            if visited >= max_entries {
                return total;
            }
            visited += 1;
            let path = entry.path();
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                queue.push_back(path);
            }
        }
    }
    total
}

/// Returns the most recent modification time between the bucket directory and
/// a bounded sample of its non-symlink entries.
fn bucket_mtime(dir: &Path, dir_meta: &Metadata) -> SystemTime {
    let mut latest = dir_meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let mut visited = 0usize;
    let mut queue = VecDeque::new();
    queue.push_back(dir.to_path_buf());
    while let Some(current) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            if visited >= MAX_MTIME_SCAN_ENTRIES {
                return latest;
            }
            visited += 1;
            let path = entry.path();
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if let Ok(mtime) = meta.modified()
                && mtime > latest
            {
                latest = mtime;
            }
            if meta.is_dir() {
                queue.push_back(path);
            }
        }
    }
    latest
}

/// Removes a symlink or reparse point itself without touching its target.
fn remove_link(path: &Path, _meta: &Metadata) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if _meta.file_attributes() & 0x10 != 0 {
            return fs::remove_dir(path);
        }
    }
    fs::remove_file(path)
}

/// Iteratively removes a verified real directory inside `index_root` without
/// following symlinks or reparse points.
fn remove_bucket_safe(index_root: &Path, bucket: &Path) -> io::Result<()> {
    let meta = bucket.symlink_metadata()?;
    if is_link(&meta) || !meta.is_dir() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "refusing to remove non-directory or symlink cache bucket",
        ));
    }
    if bucket.parent() != Some(index_root) || canonical(bucket).as_deref() != Some(bucket) {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "cache bucket escaped cache root",
        ));
    }
    let mut stack = vec![(bucket.to_path_buf(), false)];
    while let Some((current, expanded)) = stack.pop() {
        if expanded {
            match fs::remove_dir(&current) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
            continue;
        }
        let entries = match fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        stack.push((current, true));
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let entry_meta = match path.symlink_metadata() {
                Ok(m) => m,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
            };
            if is_link(&entry_meta) {
                remove_link(&path, &entry_meta)?;
            } else if entry_meta.is_dir() {
                stack.push((path, false));
            } else {
                match fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                }
            }
        }
    }
    Ok(())
}

struct Bucket {
    path: PathBuf,
    size: u64,
    mtime: SystemTime,
}

/// Removes the oldest cache buckets under `base_cache/clangd-index` by mtime
/// until total cached size is at most `max_bytes`. Symlinks are never followed
/// and paths outside `base_cache/clangd-index` are never deleted. Returns the
/// number of removed buckets.
pub fn prune_cache_root(base_cache: &Path, max_bytes: u64) -> io::Result<usize> {
    if !absolute(base_cache) || base_cache.parent().is_none() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "base cache directory must be a safe absolute path",
        ));
    }
    match base_cache.symlink_metadata() {
        Ok(meta) => {
            if is_link(&meta)
                || !meta.is_dir()
                || canonical(base_cache).as_deref() != Some(base_cache)
            {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    "base cache directory is a symlink or non-directory",
                ));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    }

    let index_root = base_cache.join(INDEX_DIR_NAME);
    match index_root.symlink_metadata() {
        Ok(meta) => {
            if is_link(&meta)
                || !meta.is_dir()
                || !index_root.starts_with(base_cache)
                || index_root == base_cache
                || canonical(&index_root).as_deref() != Some(index_root.as_path())
            {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    "clangd-index root is a symlink or unsafe path",
                ));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    }

    let mut buckets = Vec::new();
    let mut total_bytes = 0u64;
    for entry in fs::read_dir(&index_root)? {
        if buckets.len() >= MAX_PRUNE_BUCKETS {
            break;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if is_link(&meta) || !meta.is_dir() {
            continue;
        }
        if path.parent() != Some(index_root.as_path())
            || canonical(&path).as_deref() != Some(path.as_path())
        {
            continue;
        }
        let size = dir_size_bounded(&path, MAX_BUCKET_SCAN_ENTRIES);
        let mtime = bucket_mtime(&path, &meta);
        total_bytes = total_bytes.saturating_add(size);
        buckets.push(Bucket { path, size, mtime });
    }

    if total_bytes <= max_bytes {
        return Ok(0);
    }

    buckets.sort_by(|a, b| a.mtime.cmp(&b.mtime).then_with(|| a.path.cmp(&b.path)));
    let mut removed = 0usize;
    for bucket in buckets {
        if total_bytes <= max_bytes {
            break;
        }
        match remove_bucket_safe(&index_root, &bucket.path) {
            Ok(()) => {
                total_bytes = total_bytes.saturating_sub(bucket.size);
                removed += 1;
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                total_bytes = total_bytes.saturating_sub(bucket.size);
            }
            Err(err) => return Err(err),
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn make_link(target: &Path, link: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
        #[cfg(windows)]
        {
            if target.is_dir() {
                std::os::windows::fs::symlink_dir(target, link)
            } else {
                std::os::windows::fs::symlink_file(target, link)
            }
        }
    }

    #[test]
    fn cache_key_is_deterministic_16_hex_and_separates_inputs() {
        let a = Path::new("/repo/one");
        let a_db = Path::new("/repo/one/compile_commands.json");
        let a_sub_db = Path::new("/repo/one/sub/compile_commands.json");
        let b = Path::new("/repo/two");
        let b_db = Path::new("/repo/two/compile_commands.json");

        let k1 = cache_key(a, a_db);
        let k2 = cache_key(a, a_db);
        assert_eq!(k1, k2);
        assert_eq!(k1.len(), 16);
        assert!(
            k1.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_ne!(k1, cache_key(a, a_sub_db));
        assert_ne!(k1, cache_key(b, b_db));
        // Boundary sensitivity: moving a prefix segment between root and compdb changes key.
        assert_ne!(
            cache_key(Path::new("/a"), Path::new("/a/b/c")),
            cache_key(Path::new("/a/b"), Path::new("/a/b/c"))
        );
    }

    #[test]
    fn module_cache_dir_builds_expected_path_and_rejects_unsafe_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let base_tmp = canonical(tmp.path()).unwrap();
        let base_cache = base_tmp.join("cache");
        let root = base_tmp.join("repo");
        let compdb = root.join("sub/compile_commands.json");
        fs::create_dir_all(compdb.parent().unwrap()).unwrap();
        fs::write(&compdb, "[]").unwrap();

        let dir = module_cache_dir(&base_cache, &root, &compdb).unwrap();
        assert_eq!(
            dir,
            base_cache.join("clangd-index").join(cache_key(&root, &compdb))
        );

        // Relative paths rejected.
        assert!(module_cache_dir(Path::new("cache"), &root, &compdb).is_none());
        assert!(module_cache_dir(&base_cache, Path::new("repo"), &compdb).is_none());
        assert!(module_cache_dir(&base_cache, &root, Path::new("compile_commands.json")).is_none());

        // Parent traversal rejected.
        let escaped = root.join("../outside/compile_commands.json");
        assert!(module_cache_dir(&base_cache, &root, &escaped).is_none());

        // compdb outside root or equal to root rejected.
        let outside = base_tmp.join("outside/compile_commands.json");
        assert!(module_cache_dir(&base_cache, &root, &outside).is_none());
        assert!(module_cache_dir(&base_cache, &root, &root).is_none());

        // Cache overlapping root rejected.
        assert!(module_cache_dir(&root.join(".cache"), &root, &compdb).is_none());
        assert!(module_cache_dir(&base_tmp, &root, &compdb).is_none());
    }

    #[test]
    fn module_cache_dir_rejects_symlinks_when_supported() {
        let tmp = tempfile::tempdir().unwrap();
        let base_tmp = canonical(tmp.path()).unwrap();
        let real_cache = base_tmp.join("real-cache");
        let link_cache = base_tmp.join("link-cache");
        let root = base_tmp.join("repo");
        let outside = base_tmp.join("outside");
        fs::create_dir_all(&real_cache).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let outside_db = outside.join("compile_commands.json");
        fs::write(&outside_db, "[]").unwrap();

        if make_link(&real_cache, &link_cache).is_ok() {
            let valid_db = root.join("compile_commands.json");
            fs::write(&valid_db, "[]").unwrap();
            assert!(module_cache_dir(&link_cache, &root, &valid_db).is_none());
        }

        let link_index_root = real_cache.join("clangd-index");
        let real_index_root = base_tmp.join("real-index");
        fs::create_dir_all(&real_index_root).unwrap();
        if make_link(&real_index_root, &link_index_root).is_ok() {
            let valid_db = root.join("compile_commands.json");
            assert!(module_cache_dir(&real_cache, &root, &valid_db).is_none());
        }

        let link_db = root.join("link_compile_commands.json");
        if make_link(&outside_db, &link_db).is_ok() {
            assert!(module_cache_dir(&base_tmp.join("fresh"), &root, &link_db).is_none());
        }
    }

    #[test]
    fn ensure_private_cache_dir_creates_nested_and_sets_unix_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let base_tmp = canonical(tmp.path()).unwrap();
        let target = base_tmp.join("cache/clangd-index/0123456789abcdef");

        ensure_private_cache_dir(&target).unwrap();
        assert!(target.is_dir());
        // Calling again on the already-existing directory is idempotent.
        ensure_private_cache_dir(&target).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        // Refuses relative path and existing regular file.
        assert!(ensure_private_cache_dir(Path::new("relative/cache")).is_err());
        let file = base_tmp.join("not-a-dir");
        fs::write(&file, b"x").unwrap();
        assert!(ensure_private_cache_dir(&file).is_err());

        // Refuses symlink directory if OS allows creating symlinks.
        let link = base_tmp.join("link-dir");
        if make_link(&target, &link).is_ok() {
            assert!(ensure_private_cache_dir(&link).is_err());
        }
    }

    #[test]
    fn dir_size_bounded_sums_files_respects_limit_and_skips_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let base_tmp = canonical(tmp.path()).unwrap();
        let root = base_tmp.join("bucket");
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("a.bin"), vec![1u8; 100]).unwrap();
        fs::write(nested.join("b.bin"), vec![2u8; 250]).unwrap();

        let outside = base_tmp.join("outside.bin");
        fs::write(&outside, vec![3u8; 9999]).unwrap();
        let _ = make_link(&outside, &root.join("link.bin"));

        assert_eq!(dir_size_bounded(&root, 0), 0);
        assert_eq!(dir_size_bounded(&root, 100), 350);
        assert!(dir_size_bounded(&root, 1) <= 350);
        assert_eq!(dir_size_bounded(&base_tmp.join("missing"), 100), 0);

        // Symlink as root itself returns 0.
        let root_link = base_tmp.join("bucket-link");
        if make_link(&root, &root_link).is_ok() {
            assert_eq!(dir_size_bounded(&root_link, 100), 0);
        }
    }

    #[test]
    fn prune_cache_root_removes_oldest_until_under_budget_and_never_escapes() {
        let tmp = tempfile::tempdir().unwrap();
        let base_tmp = canonical(tmp.path()).unwrap();
        let base_cache = base_tmp.join("cache");
        let index_root = base_cache.join("clangd-index");
        let outside = base_tmp.join("outside-keep");
        fs::create_dir_all(&index_root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("precious.bin"), vec![9u8; 500]).unwrap();

        // Missing index root is a no-op.
        assert_eq!(prune_cache_root(&base_tmp.join("missing"), 0).unwrap(), 0);

        let b1 = index_root.join("0000000000000001");
        let b2 = index_root.join("0000000000000002");
        let b3 = index_root.join("0000000000000003");
        fs::create_dir_all(&b1).unwrap();
        fs::write(b1.join("idx"), vec![0u8; 100]).unwrap();
        thread::sleep(Duration::from_millis(50));

        fs::create_dir_all(&b2).unwrap();
        fs::write(b2.join("idx"), vec![0u8; 100]).unwrap();
        thread::sleep(Duration::from_millis(50));

        fs::create_dir_all(&b3).unwrap();
        fs::write(b3.join("idx"), vec![0u8; 100]).unwrap();

        // Symlinked bucket pointing outside must never delete outside contents.
        let link_bucket = index_root.join("ffffffffffffffff");
        let link_created = make_link(&outside, &link_bucket).is_ok();

        // Already under budget -> removes nothing.
        assert_eq!(prune_cache_root(&base_cache, 1024).unwrap(), 0);
        assert!(b1.exists() && b2.exists() && b3.exists());

        // Budget of 200 removes oldest (b1), keeps b2 and b3.
        assert_eq!(prune_cache_root(&base_cache, 200).unwrap(), 1);
        assert!(!b1.exists());
        assert!(b2.exists());
        assert!(b3.exists());

        // Budget of 0 removes remaining real buckets while leaving outside intact.
        assert_eq!(prune_cache_root(&base_cache, 0).unwrap(), 2);
        assert!(!b2.exists());
        assert!(!b3.exists());
        assert!(outside.join("precious.bin").exists());
        if link_created {
            assert!(link_bucket.symlink_metadata().is_ok());
        }

        // Symlinked base_cache is refused.
        let cache_link = base_tmp.join("cache-link");
        if make_link(&base_cache, &cache_link).is_ok() {
            assert!(prune_cache_root(&cache_link, 0).is_err());
        }
    }

    #[test]
    fn constants_match_expected_limits() {
        assert_eq!(MAX_CACHE_BYTES, 256 * 1024 * 1024);
        assert_eq!(MAX_CACHE_REPOS, 16);
    }
}
