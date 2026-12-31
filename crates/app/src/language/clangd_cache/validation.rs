//! Cache root path resolution, identifier validation, and version ordering.

use super::{ALLOWED_ARCHES, ALLOWED_TOOLS, CacheError};
use std::{
    cmp::Ordering,
    env,
    path::{Path, PathBuf},
};

pub(super) const MAX_VERSION_LEN: usize = 64;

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

/// Compares two version strings ascending, using numeric-aware segments and
/// SemVer prerelease ordering (e.g. `19.1.0-rc1 < 19.1.0`).
pub(super) fn compare_versions_asc(a: &str, b: &str) -> Ordering {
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

pub(super) fn compare_versions_desc(a: &str, b: &str) -> Ordering {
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
