//! Low-level manifest verification, SHA-256 hashing, atomic staging, and directory cleanup.

use super::{ALLOWED_ARCHES, ALLOWED_TOOLS, CacheError, CacheManifest};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const COPY_BUFFER_BYTES: usize = 64 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) fn load_validated_manifest(
    path: &Path,
    expected_tool: &str,
    expected_arch: &str,
    expected_version: &str,
) -> Option<CacheManifest> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let manifest: CacheManifest = serde_json::from_slice(&bytes).ok()?;
    if manifest.tool != expected_tool
        || manifest.arch != expected_arch
        || manifest.version != expected_version
        || !is_valid_sha256_hex(&manifest.sha256)
    {
        return None;
    }
    Some(manifest)
}

pub(super) fn is_valid_sha256_hex(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(super) fn hash_file(path: &Path) -> Result<(String, u64), CacheError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; COPY_BUFFER_BYTES];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((encode_hex_lower(&hasher.finalize()), total))
}

pub(super) fn unique_temp_path(parent: &Path, prefix: &str) -> Result<PathBuf, CacheError> {
    let pid = std::process::id();
    for _ in 0..32 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let name = if seq == 0 {
            format!("{prefix}-{pid}-{nanos}")
        } else {
            format!("{prefix}-{pid}-{nanos}-{seq}")
        };
        let path = parent.join(name);
        if fs::symlink_metadata(&path).is_err() {
            return Ok(path);
        }
    }
    Err(CacheError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to allocate unique temporary path in cache directory",
    )))
}

pub(super) fn create_temp_dir(parent: &Path, prefix: &str) -> Result<PathBuf, CacheError> {
    for _ in 0..32 {
        let path = unique_temp_path(parent, prefix)?;
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(CacheError::Io(err)),
        }
    }
    Err(CacheError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to allocate unique temporary directory in cache directory",
    )))
}

fn create_temp_file(dir: &Path) -> Result<(PathBuf, File), CacheError> {
    let pid = std::process::id();
    for _ in 0..32 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let name = if seq == 0 {
            format!(".tmp-{pid}-{nanos}")
        } else {
            format!(".tmp-{pid}-{nanos}-{seq}")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(CacheError::Io(err)),
        }
    }
    Err(CacheError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to allocate unique temporary file in cache directory",
    )))
}

pub(super) fn stage_copy_and_hash(
    src: &mut File,
    dir: &Path,
) -> Result<(PathBuf, String, u64), CacheError> {
    let (tmp_path, mut tmp_file) = create_temp_file(dir)?;
    let result = (|| -> Result<(String, u64), CacheError> {
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; COPY_BUFFER_BYTES];
        let mut total: u64 = 0;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            tmp_file.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            total = total.saturating_add(n as u64);
        }
        tmp_file.flush()?;
        tmp_file.sync_all()?;
        Ok((encode_hex_lower(&hasher.finalize()), total))
    })();

    drop(tmp_file);
    match result {
        Ok((hash, total)) => Ok((tmp_path, hash, total)),
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err)
        }
    }
}

pub(super) fn write_temp_file(dir: &Path, bytes: &[u8]) -> Result<PathBuf, CacheError> {
    let (tmp_path, mut tmp_file) = create_temp_file(dir)?;
    let result = (|| -> Result<(), CacheError> {
        tmp_file.write_all(bytes)?;
        tmp_file.flush()?;
        tmp_file.sync_all()?;
        Ok(())
    })();
    drop(tmp_file);
    match result {
        Ok(()) => Ok(tmp_path),
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err)
        }
    }
}

pub(super) fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> Result<(), CacheError> {
    let Some(parent) = target.parent() else {
        return Err(CacheError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "target path has no parent directory",
        )));
    };
    fs::create_dir_all(parent)?;
    let tmp_path = write_temp_file(parent, bytes)?;
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CacheError::Io(err));
    }
    Ok(())
}

pub(super) fn remove_entry_dir(dir: &Path) -> Result<bool, CacheError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                fs::remove_file(dir).or_else(|_| fs::remove_dir(dir))?;
            } else if meta.is_dir() {
                fs::remove_dir_all(dir)?;
            } else {
                fs::remove_file(dir)?;
            }
            Ok(true)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(CacheError::Io(err)),
    }
}

pub(super) fn remove_stale_temps(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for item in rd.flatten() {
        let name = item.file_name();
        if let Some(s) = name.to_str()
            && s.starts_with(".tmp-")
            && item.file_type().is_ok_and(|ft| ft.is_file())
        {
            let _ = fs::remove_file(item.path());
        }
    }
}

pub(super) fn entry_size_bytes(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total: u64 = 0;
    for item in rd.flatten() {
        if let Ok(meta) = fs::symlink_metadata(item.path())
            && meta.is_file()
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

pub(super) fn cleanup_empty_parents(entry_dir: &Path, cache_root: &Path) {
    let mut current = entry_dir.parent();
    while let Some(dir) = current {
        if dir == cache_root {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}

pub(super) fn cleanup_empty_tool_dirs(cache_root: &Path) {
    for &tool in ALLOWED_TOOLS {
        let tool_dir = cache_root.join(tool);
        for &arch in ALLOWED_ARCHES {
            let _ = fs::remove_dir(tool_dir.join(arch));
        }
        let _ = fs::remove_dir(&tool_dir);
    }
}

pub(super) fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
