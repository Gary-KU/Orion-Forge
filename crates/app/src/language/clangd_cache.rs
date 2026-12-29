//! Local desktop tool-bundle cache manager for offline SSH deployment.
//!
//! Layout:
//! `<cache_root>/<tool>/<arch>/<version>/`
//!   - `manifest.json` — validated metadata including SHA-256 and `last_used` for LRU eviction
//!   - `payload.bin`   — cached tool bundle archive/binary
//!
//! All filesystem operations are synchronous and blocking; callers should run them
//! on a background worker thread.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    env, fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
    time::{SystemTime, UNIX_EPOCH},
};

/// Default total cache size budget (512 MiB).
pub const DEFAULT_MAX_CACHE_BYTES: u64 = 512 * 1024 * 1024;
/// Metadata filename inside each cached version directory.
pub const MANIFEST_FILE: &str = "manifest.json";
/// Cached bundle payload filename inside each cached version directory.
pub const PAYLOAD_FILE: &str = "payload.bin";
/// Allowlisted tool names.
pub const ALLOWED_TOOLS: &[&str] = &["clangd", "ctags", "jdtls"];
/// Allowlisted target architectures.
pub const ALLOWED_ARCHES: &[&str] = &["x86_64", "aarch64", "noarch"];

const MAX_VERSION_LEN: usize = 64;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const COPY_BUFFER_BYTES: usize = 64 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Origin of a cached tool bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    #[serde(rename = "official-zip")]
    OfficialZip,
    #[serde(rename = "local-import")]
    LocalImport,
    #[serde(rename = "download")]
    Download,
}

impl SourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OfficialZip => "official-zip",
            Self::LocalImport => "local-import",
            Self::Download => "download",
        }
    }
}

impl fmt::Display for SourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SourceKind {
    type Err = CacheError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "official-zip" => Ok(Self::OfficialZip),
            "local-import" => Ok(Self::LocalImport),
            "download" => Ok(Self::Download),
            other => Err(CacheError::InvalidSourceKind(other.to_owned())),
        }
    }
}

/// Persisted metadata stored in `manifest.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheManifest {
    pub tool: String,
    pub version: String,
    pub arch: String,
    pub sha256: String,
    pub total_bytes: u64,
    pub cached_at_epoch_secs: u64,
    pub last_used: u64,
    pub source_kind: SourceKind,
}

/// A validated cached tool-bundle entry on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedEntry {
    pub manifest: CacheManifest,
    pub dir: PathBuf,
    pub payload_path: PathBuf,
}

/// Summary returned by [`prune_cache`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub evicted_entries: usize,
    pub evicted_bytes: u64,
    pub remaining_bytes: u64,
}

/// Errors produced by cache operations.
#[derive(Debug)]
pub enum CacheError {
    NoAppDataDir,
    InvalidTool(String),
    InvalidArch(String),
    InvalidVersion(String),
    InvalidSourceKind(String),
    InvalidSourceFile(PathBuf),
    Io(io::Error),
    Serialize(serde_json::Error),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAppDataDir => f.write_str("could not determine application data directory"),
            Self::InvalidTool(v) => write!(f, "invalid tool name: {v:?}"),
            Self::InvalidArch(v) => write!(f, "invalid architecture: {v:?}"),
            Self::InvalidVersion(v) => write!(f, "invalid version string: {v:?}"),
            Self::InvalidSourceKind(v) => write!(f, "invalid source kind: {v:?}"),
            Self::InvalidSourceFile(p) => {
                write!(f, "source path is not a regular file: {}", p.display())
            }
            Self::Io(err) => write!(f, "cache I/O error: {err}"),
            Self::Serialize(err) => write!(f, "cache manifest serialization error: {err}"),
        }
    }
}

impl std::error::Error for CacheError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Serialize(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for CacheError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for CacheError {
    fn from(err: serde_json::Error) -> Self {
        Self::Serialize(err)
    }
}

impl From<CacheError> for String {
    fn from(err: CacheError) -> Self {
        err.to_string()
    }
}

/// Returns the platform default tool-cache directory.
///
/// - Windows: `%APPDATA%\ForgeTerm\tool-cache`
/// - Unix: `$XDG_DATA_HOME/forgeterm/tool-cache` or `$HOME/.local/share/forgeterm/tool-cache`
pub fn default_cache_root() -> Result<PathBuf, CacheError> {
    #[cfg(windows)]
    let root = env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join("AppData").join("Roaming")))
        .map(|p| p.join("ForgeTerm").join("tool-cache"));

    #[cfg(not(windows))]
    let root = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".local").join("share")))
        .map(|p| p.join("forgeterm").join("tool-cache"));

    root.ok_or(CacheError::NoAppDataDir)
}

/// Validates a tool name against [`ALLOWED_TOOLS`].
pub fn validate_tool(tool: &str) -> Result<(), CacheError> {
    if ALLOWED_TOOLS.contains(&tool) {
        Ok(())
    } else {
        Err(CacheError::InvalidTool(tool.to_owned()))
    }
}

/// Validates an architecture against [`ALLOWED_ARCHES`].
pub fn validate_arch(arch: &str) -> Result<(), CacheError> {
    if ALLOWED_ARCHES.contains(&arch) {
        Ok(())
    } else {
        Err(CacheError::InvalidArch(arch.to_owned()))
    }
}

/// Validates a version string for safe use as a single path component.
///
/// Allowed characters: ASCII alphanumeric and `.`, `-`, `_`, `+`.
/// Rejects empty strings, strings longer than 64 bytes, `..`, leading or trailing `.`,
/// leading `-`, and Windows reserved device names.
pub fn validate_version(version: &str) -> Result<(), CacheError> {
    let valid_chars = !version.is_empty()
        && version.len() <= MAX_VERSION_LEN
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'));
    if !valid_chars
        || version.contains("..")
        || version.starts_with('.')
        || version.ends_with('.')
        || version.starts_with('-')
        || is_windows_reserved_name(version)
    {
        return Err(CacheError::InvalidVersion(version.to_owned()));
    }
    Ok(())
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Computes the cache directory path for `(tool, arch, version)` after validation.
pub fn entry_dir(
    cache_root: &Path,
    tool: &str,
    arch: &str,
    version: &str,
) -> Result<PathBuf, CacheError> {
    validate_tool(tool)?;
    validate_arch(arch)?;
    validate_version(version)?;
    Ok(cache_root.join(tool).join(arch).join(version))
}

/// Atomically stores `src_path` into `<cache_root>/<tool>/<arch>/<version>/payload.bin`
/// along with a freshly computed `manifest.json` by staging both files in a sibling
/// temporary directory before swapping it into place.
pub fn store_file(
    cache_root: &Path,
    tool: &str,
    arch: &str,
    version: &str,
    source_kind: SourceKind,
    src_path: &Path,
) -> Result<CachedEntry, CacheError> {
    let dir = entry_dir(cache_root, tool, arch, version)?;
    if !fs::metadata(src_path)?.is_file() {
        return Err(CacheError::InvalidSourceFile(src_path.to_path_buf()));
    }
    let mut src_file = File::open(src_path)?;
    if !src_file.metadata()?.is_file() {
        return Err(CacheError::InvalidSourceFile(src_path.to_path_buf()));
    }

    let Some(parent) = dir.parent() else {
        return Err(CacheError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cache entry directory has no parent directory",
        )));
    };
    fs::create_dir_all(parent)?;

    let stage_dir = create_temp_dir(parent, ".stage")?;
    let staged_payload = stage_dir.join(PAYLOAD_FILE);
    let staged_manifest = stage_dir.join(MANIFEST_FILE);

    let stage_result = stage_copy_and_hash(&mut src_file, &stage_dir).and_then(
        |(payload_tmp, sha256, total_bytes)| {
            let now = now_epoch_secs();
            let manifest = CacheManifest {
                tool: tool.to_owned(),
                version: version.to_owned(),
                arch: arch.to_owned(),
                sha256,
                total_bytes,
                cached_at_epoch_secs: now,
                last_used: now,
                source_kind,
            };
            let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
            let manifest_tmp = write_temp_file(&stage_dir, &manifest_bytes)?;
            fs::rename(&payload_tmp, &staged_payload)?;
            fs::rename(&manifest_tmp, &staged_manifest)?;
            Ok(manifest)
        },
    );
    drop(src_file);

    let manifest = match stage_result {
        Ok(manifest) => manifest,
        Err(err) => {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(err);
        }
    };

    let had_old = match fs::symlink_metadata(&dir) {
        Ok(_) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(CacheError::Io(err));
        }
    };

    let backup_dir = if had_old {
        let backup = unique_temp_path(parent, ".backup")?;
        if let Err(err) = fs::rename(&dir, &backup) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(CacheError::Io(err));
        }
        Some(backup)
    } else {
        None
    };

    if let Err(err) = fs::rename(&stage_dir, &dir) {
        if let Some(backup) = &backup_dir {
            let _ = fs::rename(backup, &dir);
        }
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(CacheError::Io(err));
    }

    if let Some(backup) = backup_dir {
        let _ = fs::remove_dir_all(&backup);
    }

    let payload_path = dir.join(PAYLOAD_FILE);
    Ok(CachedEntry {
        manifest,
        dir,
        payload_path,
    })
}

/// Verifies a cached entry by re-hashing `payload.bin` with SHA-256 and checking
/// its manifest metadata.
///
/// - Returns `Ok(None)` if the entry does not exist.
/// - If the entry is corrupt (missing/invalid manifest, missing payload, size mismatch,
///   or SHA-256 mismatch), deletes the corrupt entry directory and returns `Ok(None)`.
/// - On success, refreshes `last_used` in `manifest.json` (best-effort) and returns the entry.
pub fn verify_cached(
    cache_root: &Path,
    tool: &str,
    arch: &str,
    version: &str,
) -> Result<Option<CachedEntry>, CacheError> {
    let dir = entry_dir(cache_root, tool, arch, version)?;
    let dir_meta = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(CacheError::Io(err)),
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        remove_entry_dir(&dir)?;
        return Ok(None);
    }

    let manifest_path = dir.join(MANIFEST_FILE);
    let payload_path = dir.join(PAYLOAD_FILE);

    let Some(mut manifest) = load_validated_manifest(&manifest_path, tool, arch, version) else {
        remove_entry_dir(&dir)?;
        return Ok(None);
    };

    let Ok(payload_meta) = fs::symlink_metadata(&payload_path) else {
        remove_entry_dir(&dir)?;
        return Ok(None);
    };
    if payload_meta.file_type().is_symlink() || !payload_meta.is_file() {
        remove_entry_dir(&dir)?;
        return Ok(None);
    }

    let Ok((actual_hash, actual_bytes)) = hash_file(&payload_path) else {
        remove_entry_dir(&dir)?;
        return Ok(None);
    };

    if actual_bytes != manifest.total_bytes || actual_hash != manifest.sha256 {
        remove_entry_dir(&dir)?;
        return Ok(None);
    }

    let now = now_epoch_secs();
    if now > manifest.last_used {
        let mut updated = manifest.clone();
        updated.last_used = now;
        if let Ok(bytes) = serde_json::to_vec_pretty(&updated)
            && atomic_write_bytes(&manifest_path, &bytes).is_ok()
        {
            manifest = updated;
        }
    }

    Ok(Some(CachedEntry {
        manifest,
        dir,
        payload_path,
    }))
}

/// Lists valid cached entries for `(tool, arch)`, sorted newest version first.
///
/// This checks manifest structure and payload file size without re-hashing every bundle;
/// call [`verify_cached`] before deploying a bundle.
pub fn list_cached(
    cache_root: &Path,
    tool: &str,
    arch: &str,
) -> Result<Vec<CachedEntry>, CacheError> {
    validate_tool(tool)?;
    validate_arch(arch)?;

    let arch_dir = cache_root.join(tool).join(arch);
    let read_dir = match fs::read_dir(&arch_dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(CacheError::Io(err)),
    };

    let mut entries = Vec::new();
    for item in read_dir {
        let Ok(item) = item else {
            continue;
        };
        let Ok(ft) = item.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Some(version) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if validate_version(&version).is_err() {
            continue;
        }
        let dir = item.path();
        let manifest_path = dir.join(MANIFEST_FILE);
        let payload_path = dir.join(PAYLOAD_FILE);
        let Some(manifest) = load_validated_manifest(&manifest_path, tool, arch, &version) else {
            continue;
        };
        let Ok(payload_meta) = fs::symlink_metadata(&payload_path) else {
            continue;
        };
        if payload_meta.file_type().is_symlink()
            || !payload_meta.is_file()
            || payload_meta.len() != manifest.total_bytes
        {
            continue;
        }
        entries.push(CachedEntry {
            manifest,
            dir,
            payload_path,
        });
    }

    entries.sort_by(|a, b| compare_versions_desc(&a.manifest.version, &b.manifest.version));
    Ok(entries)
}

/// Removes a specific cached entry if present. Returns `true` if something was deleted.
pub fn remove_entry(
    cache_root: &Path,
    tool: &str,
    arch: &str,
    version: &str,
) -> Result<bool, CacheError> {
    let dir = entry_dir(cache_root, tool, arch, version)?;
    let removed = remove_entry_dir(&dir)?;
    if removed {
        cleanup_empty_parents(&dir, cache_root);
    }
    Ok(removed)
}

/// Evicts corrupt entries and then least-recently-used entries until total cached
/// size is at most `max_bytes`.
pub fn prune_cache(cache_root: &Path, max_bytes: u64) -> Result<PruneReport, CacheError> {
    let mut report = PruneReport::default();
    if !cache_root.exists() {
        return Ok(report);
    }

    struct Candidate {
        dir: PathBuf,
        bytes: u64,
        last_used: u64,
        cached_at: u64,
        version: String,
    }

    let mut candidates = Vec::new();
    let mut total_bytes: u64 = 0;

    for &tool in ALLOWED_TOOLS {
        let tool_dir = cache_root.join(tool);
        if !tool_dir.is_dir() {
            continue;
        }
        for &arch in ALLOWED_ARCHES {
            let arch_dir = tool_dir.join(arch);
            let read_dir = match fs::read_dir(&arch_dir) {
                Ok(rd) => rd,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(CacheError::Io(err)),
            };
            for item in read_dir {
                let item = item?;
                let ft = item.file_type()?;
                let dir = item.path();
                if ft.is_symlink() || !ft.is_dir() {
                    continue;
                }
                let Some(version) = item.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if validate_version(&version).is_err() {
                    continue;
                }

                remove_stale_temps(&dir);

                let manifest_path = dir.join(MANIFEST_FILE);
                let payload_path = dir.join(PAYLOAD_FILE);
                let valid = load_validated_manifest(&manifest_path, tool, arch, &version).and_then(
                    |manifest| {
                        let meta = fs::symlink_metadata(&payload_path).ok()?;
                        if meta.file_type().is_symlink()
                            || !meta.is_file()
                            || meta.len() != manifest.total_bytes
                        {
                            return None;
                        }
                        Some(manifest)
                    },
                );

                let Some(manifest) = valid else {
                    let bytes = entry_size_bytes(&dir);
                    if remove_entry_dir(&dir)? {
                        report.evicted_entries += 1;
                        report.evicted_bytes = report.evicted_bytes.saturating_add(bytes);
                    }
                    continue;
                };

                let bytes = manifest.total_bytes;
                total_bytes = total_bytes.saturating_add(bytes);
                candidates.push(Candidate {
                    dir,
                    bytes,
                    last_used: manifest.last_used,
                    cached_at: manifest.cached_at_epoch_secs,
                    version,
                });
            }
        }
    }

    if total_bytes > max_bytes {
        candidates.sort_by(|a, b| {
            a.last_used
                .cmp(&b.last_used)
                .then_with(|| a.cached_at.cmp(&b.cached_at))
                .then_with(|| compare_versions_asc(&a.version, &b.version))
        });

        for candidate in candidates {
            if total_bytes <= max_bytes {
                break;
            }
            if remove_entry_dir(&candidate.dir)? {
                total_bytes = total_bytes.saturating_sub(candidate.bytes);
                report.evicted_entries += 1;
                report.evicted_bytes = report.evicted_bytes.saturating_add(candidate.bytes);
                cleanup_empty_parents(&candidate.dir, cache_root);
            }
        }
    }

    cleanup_empty_tool_dirs(cache_root);
    report.remaining_bytes = total_bytes;
    Ok(report)
}

fn load_validated_manifest(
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

fn is_valid_sha256_hex(hex: &str) -> bool {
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

fn hash_file(path: &Path) -> Result<(String, u64), CacheError> {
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

fn unique_temp_path(parent: &Path, prefix: &str) -> Result<PathBuf, CacheError> {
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

fn create_temp_dir(parent: &Path, prefix: &str) -> Result<PathBuf, CacheError> {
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

fn stage_copy_and_hash(src: &mut File, dir: &Path) -> Result<(PathBuf, String, u64), CacheError> {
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

fn write_temp_file(dir: &Path, bytes: &[u8]) -> Result<PathBuf, CacheError> {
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

fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> Result<(), CacheError> {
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

fn remove_entry_dir(dir: &Path) -> Result<bool, CacheError> {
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

fn remove_stale_temps(dir: &Path) {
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

fn entry_size_bytes(dir: &Path) -> u64 {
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

fn cleanup_empty_parents(entry_dir: &Path, cache_root: &Path) {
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

fn cleanup_empty_tool_dirs(cache_root: &Path) {
    for &tool in ALLOWED_TOOLS {
        let tool_dir = cache_root.join(tool);
        for &arch in ALLOWED_ARCHES {
            let _ = fs::remove_dir(tool_dir.join(arch));
        }
        let _ = fs::remove_dir(&tool_dir);
    }
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Compares two version strings ascending, using numeric-aware segments and
/// SemVer prerelease ordering (e.g. `19.1.0-rc1 < 19.1.0`).
fn compare_versions_asc(a: &str, b: &str) -> Ordering {
    let (a_base, a_pre) = split_version_parts(a);
    let (b_base, b_pre) = split_version_parts(b);

    let base_cmp = compare_dotted_segments(a_base, b_base);
    if base_cmp != Ordering::Equal {
        return base_cmp;
    }

    match (a_pre, b_pre) {
        (None, None) => a.cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (Some(ap), Some(bp)) => {
            let pre_cmp = compare_dotted_segments(ap, bp);
            if pre_cmp != Ordering::Equal {
                pre_cmp
            } else {
                a.cmp(b)
            }
        }
    }
}

fn compare_versions_desc(a: &str, b: &str) -> Ordering {
    compare_versions_asc(b, a)
}

fn split_version_parts(version: &str) -> (&str, Option<&str>) {
    let without_build = version.split('+').next().unwrap_or(version);
    let trimmed = without_build
        .strip_prefix('v')
        .or_else(|| without_build.strip_prefix('V'))
        .unwrap_or(without_build);
    match trimmed.split_once('-') {
        Some((base, pre)) => (base, Some(pre)),
        None => (trimmed, None),
    }
}

fn compare_dotted_segments(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (Some(sa), Some(sb)) => {
                let cmp = compare_segment(sa, sb);
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn compare_segment(a: &str, b: &str) -> Ordering {
    let a_num = !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit());
    let b_num = !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit());
    match (a_num, b_num) {
        (true, true) => {
            let a_trim = a.trim_start_matches('0');
            let b_trim = b.trim_start_matches('0');
            a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim))
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => compare_alnum_runs(a, b),
    }
}

fn compare_alnum_runs(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0;
    let mut j = 0;
    while i < ab.len() && j < bb.len() {
        let ad = ab[i].is_ascii_digit();
        let bd = bb[j].is_ascii_digit();
        if ad && bd {
            let i0 = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let j0 = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_trim = &ab[i0..i];
            let b_trim = &bb[j0..j];
            let a_nz = a_trim
                .iter()
                .position(|&c| c != b'0')
                .map_or(&[][..], |p| &a_trim[p..]);
            let b_nz = b_trim
                .iter()
                .position(|&c| c != b'0')
                .map_or(&[][..], |p| &b_trim[p..]);
            let cmp = a_nz.len().cmp(&b_nz.len()).then_with(|| a_nz.cmp(b_nz));
            if cmp != Ordering::Equal {
                return cmp;
            }
        } else {
            let cmp = ab[i].cmp(&bb[j]);
            if cmp != Ordering::Equal {
                return cmp;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn write_source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).expect("write source fixture");
        path
    }

    fn set_last_used(entry: &CachedEntry, last_used: u64) {
        let mut manifest = entry.manifest.clone();
        manifest.last_used = last_used;
        let bytes = serde_json::to_vec_pretty(&manifest).expect("serialize manifest");
        atomic_write_bytes(&entry.dir.join(MANIFEST_FILE), &bytes).expect("update manifest");
    }

    #[test]
    fn store_verify_and_list_newest_first() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("tool-cache");
        let src_dir = tmp.path().join("src");
        fs::create_dir_all(&src_dir).expect("create src");

        let v18 = write_source(&src_dir, "clangd-18.zip", b"clangd-18.1.3-payload");
        let v19_rc = write_source(&src_dir, "clangd-19-rc.zip", b"clangd-19.1.0-rc1-payload");
        let v19 = write_source(&src_dir, "clangd-19.zip", b"clangd-19.1.0-payload");
        let v9 = write_source(&src_dir, "clangd-9.zip", b"clangd-9.0.1-payload");

        let stored = store_file(
            &cache,
            "clangd",
            "x86_64",
            "18.1.3",
            SourceKind::OfficialZip,
            &v18,
        )
        .expect("store 18.1.3");
        assert_eq!(stored.manifest.tool, "clangd");
        assert_eq!(stored.manifest.arch, "x86_64");
        assert_eq!(stored.manifest.version, "18.1.3");
        assert_eq!(stored.manifest.source_kind, SourceKind::OfficialZip);
        assert_eq!(stored.manifest.total_bytes, b"clangd-18.1.3-payload".len() as u64);
        assert!(is_valid_sha256_hex(&stored.manifest.sha256));
        assert_eq!(
            stored.dir,
            cache.join("clangd").join("x86_64").join("18.1.3")
        );
        assert_eq!(stored.payload_path, stored.dir.join(PAYLOAD_FILE));

        let manifest_json = fs::read_to_string(stored.dir.join(MANIFEST_FILE)).expect("read manifest");
        assert!(manifest_json.contains("\"official-zip\""));
        assert!(manifest_json.contains("\"last_used\""));

        store_file(
            &cache,
            "clangd",
            "x86_64",
            "19.1.0-rc1",
            SourceKind::Download,
            &v19_rc,
        )
        .expect("store 19.1.0-rc1");
        store_file(
            &cache,
            "clangd",
            "x86_64",
            "19.1.0",
            SourceKind::LocalImport,
            &v19,
        )
        .expect("store 19.1.0");
        store_file(
            &cache,
            "clangd",
            "x86_64",
            "9.0.1",
            SourceKind::LocalImport,
            &v9,
        )
        .expect("store 9.0.1");

        // Verify returns the valid entry and preserves payload bytes.
        let verified = verify_cached(&cache, "clangd", "x86_64", "18.1.3")
            .expect("verify ok")
            .expect("entry present");
        assert_eq!(
            fs::read(&verified.payload_path).expect("read payload"),
            b"clangd-18.1.3-payload"
        );
        assert!(verified.manifest.last_used >= stored.manifest.last_used);

        // Missing version returns Ok(None).
        assert!(
            verify_cached(&cache, "clangd", "x86_64", "20.0.0")
                .expect("verify missing")
                .is_none()
        );

        // list_cached sorts newest version first (numeric + SemVer prerelease aware).
        let versions: Vec<String> = list_cached(&cache, "clangd", "x86_64")
            .expect("list ok")
            .into_iter()
            .map(|e| e.manifest.version)
            .collect();
        assert_eq!(versions, vec!["19.1.0", "19.1.0-rc1", "18.1.3", "9.0.1"]);

        // Other arch/tool is empty.
        assert!(list_cached(&cache, "clangd", "aarch64").expect("list empty").is_empty());
        assert!(list_cached(&cache, "ctags", "x86_64").expect("list empty").is_empty());
    }

    #[test]
    fn corrupt_payload_and_manifest_are_auto_removed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("tool-cache");
        let src = write_source(tmp.path(), "ctags.bin", b"0123456789abcdef");

        let entry = store_file(
            &cache,
            "ctags",
            "aarch64",
            "6.1.0",
            SourceKind::Download,
            &src,
        )
        .expect("store ok");

        // Flip a byte while preserving file length so only SHA-256 catches it.
        fs::write(&entry.payload_path, b"X123456789abcdef").expect("corrupt payload");
        let result = verify_cached(&cache, "ctags", "aarch64", "6.1.0").expect("verify graceful");
        assert!(result.is_none());
        assert!(!entry.dir.exists(), "corrupt entry directory should be deleted");

        // Corrupt manifest JSON should also be removed gracefully.
        let entry2 = store_file(
            &cache,
            "jdtls",
            "x86_64",
            "1.43.0",
            SourceKind::LocalImport,
            &src,
        )
        .expect("store jdtls");
        fs::write(entry2.dir.join(MANIFEST_FILE), b"{not-json").expect("corrupt manifest");
        let result2 = verify_cached(&cache, "jdtls", "x86_64", "1.43.0").expect("verify graceful");
        assert!(result2.is_none());
        assert!(!entry2.dir.exists(), "bad manifest entry should be deleted");

        // Truncated payload (size mismatch) should also be removed.
        let entry3 = store_file(
            &cache,
            "clangd",
            "aarch64",
            "19.1.0",
            SourceKind::OfficialZip,
            &src,
        )
        .expect("store truncated test");
        fs::write(&entry3.payload_path, b"short").expect("truncate payload");
        assert!(
            verify_cached(&cache, "clangd", "aarch64", "19.1.0")
                .expect("verify graceful")
                .is_none()
        );
        assert!(!entry3.dir.exists());
    }

    #[test]
    fn rejects_invalid_tools_arches_versions_and_path_traversal() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("tool-cache");
        let src = write_source(tmp.path(), "bundle.bin", b"data");

        for bad_tool in ["", "rust-analyzer", "../clangd", "CLANGD", "clangd/sub", "rm"] {
            assert!(
                matches!(
                    store_file(&cache, bad_tool, "x86_64", "1.0.0", SourceKind::LocalImport, &src),
                    Err(CacheError::InvalidTool(_))
                ),
                "expected InvalidTool for {bad_tool:?}"
            );
        }

        for bad_arch in ["", "x86", "amd64", "arm64", "../x86_64", "X86_64"] {
            assert!(
                matches!(
                    store_file(&cache, "clangd", bad_arch, "1.0.0", SourceKind::LocalImport, &src),
                    Err(CacheError::InvalidArch(_))
                ),
                "expected InvalidArch for {bad_arch:?}"
            );
        }

        for bad_version in [
            "",
            ".",
            "..",
            "../18.1.3",
            "18.1.3/../../evil",
            "18.1.3\\evil",
            "18..1",
            "18.1.3.",
            ".18.1.3",
            "-18.1.3",
            "18.1.3:stream",
            "18.1.3 beta",
            "18.1.3\0",
            "CON",
            "nul.1",
        ] {
            assert!(
                matches!(
                    store_file(&cache, "clangd", "x86_64", bad_version, SourceKind::LocalImport, &src),
                    Err(CacheError::InvalidVersion(_))
                ),
                "expected InvalidVersion for {bad_version:?}"
            );
        }

        // Valid complex versions are accepted.
        for ok_version in ["18.1.3", "19.1.0-rc1", "v6.1.0", "20250101+g123_abc"] {
            assert!(validate_version(ok_version).is_ok(), "should accept {ok_version:?}");
        }

        // Overlong version is rejected.
        let too_long = "1".repeat(MAX_VERSION_LEN + 1);
        assert!(matches!(
            validate_version(&too_long),
            Err(CacheError::InvalidVersion(_))
        ));

        // SourceKind round-trip and rejection.
        assert_eq!(SourceKind::from_str("official-zip").expect("ok"), SourceKind::OfficialZip);
        assert_eq!(SourceKind::from_str("local-import").expect("ok"), SourceKind::LocalImport);
        assert_eq!(SourceKind::from_str("download").expect("ok"), SourceKind::Download);
        assert!(matches!(
            SourceKind::from_str("unknown"),
            Err(CacheError::InvalidSourceKind(_))
        ));

        // Directory passed as source file is rejected.
        assert!(matches!(
            store_file(&cache, "clangd", "x86_64", "18.1.3", SourceKind::LocalImport, tmp.path()),
            Err(CacheError::InvalidSourceFile(_))
        ));
    }

    #[test]
    fn prune_cache_evicts_lru_and_keeps_recent_under_budget() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("tool-cache");

        // Three 100-byte bundles (total 300 bytes), budget 200 bytes.
        let payload_a = write_source(tmp.path(), "a.bin", &[b'a'; 100]);
        let payload_b = write_source(tmp.path(), "b.bin", &[b'b'; 100]);
        let payload_c = write_source(tmp.path(), "c.bin", &[b'c'; 100]);

        let e_old = store_file(&cache, "clangd", "x86_64", "17.0.0", SourceKind::Download, &payload_a)
            .expect("store 17");
        let e_mid = store_file(&cache, "clangd", "x86_64", "18.0.0", SourceKind::Download, &payload_b)
            .expect("store 18");
        let e_new = store_file(&cache, "ctags", "aarch64", "6.1.0", SourceKind::LocalImport, &payload_c)
            .expect("store ctags");

        // Make 18.0.0 the OLDEST used, 17.0.0 the MOST recently used, and ctags middle.
        set_last_used(&e_mid, 100);
        set_last_used(&e_new, 200);
        set_last_used(&e_old, 300);

        let report = prune_cache(&cache, 200).expect("prune ok");
        assert_eq!(report.evicted_entries, 1);
        assert_eq!(report.evicted_bytes, 100);
        assert_eq!(report.remaining_bytes, 200);

        assert!(!e_mid.dir.exists(), "LRU entry (18.0.0) should be evicted");
        assert!(e_old.dir.exists(), "most recently used entry (17.0.0) should stay");
        assert!(e_new.dir.exists(), "second most recently used entry (ctags) should stay");

        // Also confirm a corrupt leftover entry is evicted before valid entries.
        let corrupt_dir = cache.join("jdtls").join("x86_64").join("1.0.0");
        fs::create_dir_all(&corrupt_dir).expect("create corrupt dir");
        fs::write(corrupt_dir.join(PAYLOAD_FILE), vec![0u8; 50]).expect("write stray payload");

        let report2 = prune_cache(&cache, 200).expect("prune corrupt");
        assert_eq!(report2.evicted_entries, 1);
        assert_eq!(report2.evicted_bytes, 50);
        assert_eq!(report2.remaining_bytes, 200);
        assert!(!corrupt_dir.exists());
        assert!(e_old.dir.exists());
        assert!(e_new.dir.exists());

        // Pruning down to 0 removes everything and cleans empty dirs.
        let report3 = prune_cache(&cache, 0).expect("prune all");
        assert_eq!(report3.evicted_entries, 2);
        assert_eq!(report3.remaining_bytes, 0);
        assert!(!cache.join("clangd").exists());
        assert!(!cache.join("ctags").exists());
    }

    #[test]
    fn remove_entry_and_default_cache_root_work() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("tool-cache");
        let src = write_source(tmp.path(), "bundle.bin", b"payload-data");

        store_file(&cache, "clangd", "x86_64", "19.1.0", SourceKind::OfficialZip, &src)
            .expect("store ok");
        assert!(remove_entry(&cache, "clangd", "x86_64", "19.1.0").expect("remove true"));
        assert!(!remove_entry(&cache, "clangd", "x86_64", "19.1.0").expect("remove false"));
        assert!(!cache.join("clangd").exists());

        let default_root = default_cache_root().expect("default root");
        assert!(default_root.ends_with("tool-cache"));
    }

    #[test]
    fn no_temp_files_left_after_store() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("tool-cache");
        let src = write_source(tmp.path(), "bundle.bin", b"clean-atomic-write");

        let entry = store_file(&cache, "clangd", "x86_64", "19.1.0", SourceKind::Download, &src)
            .expect("store ok");
        let mut names: Vec<String> = fs::read_dir(&entry.dir)
            .expect("read entry dir")
            .map(|e| e.expect("dir entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec![MANIFEST_FILE, PAYLOAD_FILE]);

        let arch_names: Vec<String> = fs::read_dir(cache.join("clangd").join("x86_64"))
            .expect("read arch dir")
            .map(|e| e.expect("arch entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(arch_names, vec!["19.1.0"]);
    }

    #[test]
    fn supports_noarch_and_atomically_replaces_existing_entry() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("tool-cache");
        let src1 = write_source(tmp.path(), "jdtls-v1.tar.gz", b"jdtls-old-payload");
        let src2 = write_source(tmp.path(), "jdtls-v2.tar.gz", b"jdtls-new-payload-bytes");

        let first = store_file(
            &cache,
            "jdtls",
            "noarch",
            "1.45.0",
            SourceKind::OfficialZip,
            &src1,
        )
        .expect("store noarch v1");
        assert_eq!(first.manifest.arch, "noarch");

        let second = store_file(
            &cache,
            "jdtls",
            "noarch",
            "1.45.0",
            SourceKind::OfficialZip,
            &src2,
        )
        .expect("replace noarch v1");
        assert_eq!(second.manifest.total_bytes, b"jdtls-new-payload-bytes".len() as u64);
        assert_eq!(
            fs::read(&second.payload_path).expect("read replaced payload"),
            b"jdtls-new-payload-bytes"
        );
        let verified = verify_cached(&cache, "jdtls", "noarch", "1.45.0")
            .expect("verify ok")
            .expect("entry present");
        assert_eq!(verified.manifest.sha256, second.manifest.sha256);

        let arch_names: Vec<String> = fs::read_dir(cache.join("jdtls").join("noarch"))
            .expect("read noarch dir")
            .map(|e| e.expect("arch entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(arch_names, vec!["1.45.0"]);
    }
}
