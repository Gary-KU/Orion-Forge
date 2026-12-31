//! Local desktop tool-bundle cache manager for offline SSH deployment.
//!
//! Layout:
//! `<cache_root>/<tool>/<arch>/<version>/`
//!   - `manifest.json` — validated metadata including SHA-256 and `last_used` for LRU eviction
//!   - `payload.bin`   — cached tool bundle archive/binary
//!
//! All filesystem operations are synchronous and blocking; callers should run them
//! on a background worker thread.

mod fs_ops;
mod ops;
#[cfg(test)]
mod tests;
mod validation;

pub use ops::store_file;
pub use validation::default_cache_root;
#[cfg(test)]
pub use ops::{list_cached, prune_cache, remove_entry, verify_cached};
#[cfg(test)]
pub use validation::validate_version;

use serde::{Deserialize, Serialize};
use std::{fmt, io, path::PathBuf, str::FromStr};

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
