//! Pure-Rust validator and version inspector for offline Eclipse JDT LS
//! `.tar.gz` archives.
//!
//! Mirrors the safety principles of `clangd_zip.rs` without invoking external
//! `tar`/`gzip` binaries or adding new crate dependencies: enforces member path
//! safety, symlink/script rejection, entry and uncompressed-size caps, POSIX
//! ustar/PAX header parsing with checksum verification, and SHA-256 reporting.

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{self, ErrorKind, Read},
};

pub const MAX_ENTRIES: usize = 512;
pub const MAX_UNCOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;

const TAR_BLOCK_SIZE: usize = 512;
const MAX_PATH_LEN: usize = 300;
const MAX_PATH_DEPTH: usize = 16;
const MAX_METADATA_ENTRY_BYTES: u64 = 16 * 1024;
const MAX_TRAILING_ZERO_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BYTES: u64 =
    MAX_UNCOMPRESSED_BYTES + ((MAX_ENTRIES as u64) + 32) * (TAR_BLOCK_SIZE as u64)
        + (MAX_TRAILING_ZERO_BYTES as u64);
const COPY_BUF_LEN: usize = 8192;

const LAUNCHER_PREFIX: &str = "org.eclipse.equinox.launcher_";
const CORE_PREFIX: &str = "org.eclipse.jdt.ls.core_";
const OSGI_PREFIX: &str = "org.eclipse.osgi_";
const CONFIG_LINUX_INI: &str = "config_linux/config.ini";
const CONFIG_LINUX_ARM_INI: &str = "config_linux_arm/config.ini";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JdtlsKitSummary {
    pub version: String,
    pub launcher_jar: String,
    pub core_jar: String,
    pub has_config_linux: bool,
    pub jar_count: usize,
    pub total_bytes: u64,
    pub sha256: String,
}

fn has_ascii_suffix_ci(value: &str, suffix: &str) -> bool {
    value.len() >= suffix.len()
        && value.as_bytes()[value.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or_default();
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "NUL"
            | "PRN"
            | "AUX"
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

/// Validates and normalizes an archive member path.
///
/// Rejects empty paths, absolute paths, drive-letter/stream colons, `..`
/// traversal, interior `.` segments, backslashes, control characters, Windows
/// reserved device names, and `.sh`/`.bat`/`.exe` script/executable suffixes.
/// Symlink and hardlink entries are additionally rejected at tar header level
/// in [`inspect_jdtls_tar_gz_bytes`].
pub fn validate_archive_member_path(path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("archive member path is empty".into());
    }
    if path.contains('\\') {
        return Err(format!("archive member path contains backslash: {path}"));
    }
    if path.chars().any(char::is_control) {
        return Err(format!(
            "archive member path contains control character: {}",
            path.escape_debug()
        ));
    }
    if path.starts_with('/') {
        return Err(format!("absolute archive member path rejected: {path}"));
    }
    if path.contains(':') {
        return Err(format!(
            "archive member path contains disallowed ':' character: {path}"
        ));
    }

    let mut normalized = path;
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest;
    }
    if let Some(rest) = normalized.strip_suffix('/') {
        normalized = rest;
    }
    if normalized.is_empty() || normalized == "." {
        return Err(format!("archive member path is empty or '.': {path}"));
    }
    if normalized.len() > MAX_PATH_LEN {
        return Err(format!(
            "archive member path exceeds {MAX_PATH_LEN} bytes: {path}"
        ));
    }

    let mut depth = 0usize;
    let mut last_segment = "";
    for seg in normalized.split('/') {
        depth += 1;
        if depth > MAX_PATH_DEPTH {
            return Err(format!(
                "archive member path exceeds max depth ({MAX_PATH_DEPTH}): {path}"
            ));
        }
        if seg.is_empty() {
            return Err(format!(
                "archive member path contains empty segment: {path}"
            ));
        }
        if seg == "." {
            return Err(format!(
                "archive member path contains disallowed '.' segment: {path}"
            ));
        }
        if seg == ".." {
            return Err(format!(
                "archive member path contains parent traversal (..): {path}"
            ));
        }
        if seg.trim().is_empty() || seg.ends_with('.') || seg.ends_with(' ') {
            return Err(format!(
                "archive member path contains unsafe segment '{seg}': {path}"
            ));
        }
        if is_windows_reserved_name(seg) {
            return Err(format!(
                "archive member path contains reserved device name '{seg}': {path}"
            ));
        }
        last_segment = seg;
    }

    for ext in [".sh", ".bat", ".exe"] {
        if has_ascii_suffix_ci(last_segment, ext) {
            return Err(format!(
                "disallowed script/executable entry ({ext}): {normalized}"
            ));
        }
    }

    Ok(normalized.to_owned())
}

/// Extracts the `major.minor.patch` version string from an Eclipse JDT LS core
/// bundle filename (e.g. `org.eclipse.jdt.ls.core_1.45.0.202502271238.jar` ->
/// `Some("1.45.0")`).
pub fn extract_jdtls_version(core_jar_name: &str) -> Option<String> {
    if core_jar_name.contains('\\') || core_jar_name.chars().any(char::is_control) {
        return None;
    }
    let file_name = core_jar_name.rsplit('/').next()?;
    let version_part = file_name.strip_prefix(CORE_PREFIX)?.strip_suffix(".jar")?;
    let mut parts = version_part.split('.');
    let major = parts.next()?;
    let minor = parts.next()?;
    let patch = parts.next()?;
    if ![major, minor, patch]
        .iter()
        .all(|seg| !seg.is_empty() && seg.len() <= 8 && seg.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    for qualifier in parts {
        if qualifier.is_empty()
            || !qualifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return None;
        }
    }
    Some(format!("{major}.{minor}.{patch}"))
}

/// Validates a list of archive entries `(path, uncompressed_size)` and returns
/// a [`JdtlsKitSummary`] if all JDT LS kit invariants hold.
pub fn inspect_jdtls_entries(
    entries: &[(&str, u64)],
    sha256: String,
) -> Result<JdtlsKitSummary, String> {
    if entries.is_empty() {
        return Err("archive contains no entries".into());
    }
    if entries.len() > MAX_ENTRIES {
        return Err(format!(
            "archive entry count {} exceeds limit ({MAX_ENTRIES})",
            entries.len()
        ));
    }

    let mut seen_paths = HashSet::with_capacity(entries.len());
    let mut total_bytes: u64 = 0;
    let mut jar_count: usize = 0;
    let mut launcher_jar: Option<String> = None;
    let mut core_jar: Option<String> = None;
    let mut osgi_jar: Option<String> = None;
    let mut has_config_linux = false;

    for &(raw_path, size) in entries {
        let normalized = validate_archive_member_path(raw_path)?;
        let dedup_key = normalized.to_ascii_lowercase();
        if !seen_paths.insert(dedup_key) {
            return Err(format!("duplicate archive member path: {normalized}"));
        }

        total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| "archive uncompressed size overflow".to_string())?;
        if total_bytes > MAX_UNCOMPRESSED_BYTES {
            return Err(format!(
                "archive uncompressed size exceeds limit ({MAX_UNCOMPRESSED_BYTES} bytes)"
            ));
        }

        let file_name = normalized.rsplit('/').next().unwrap_or(&normalized);
        if has_ascii_suffix_ci(file_name, ".jar") {
            jar_count += 1;
            if file_name.starts_with(LAUNCHER_PREFIX) {
                if let Some(existing) = &launcher_jar {
                    return Err(format!(
                        "multiple equinox launcher jars found: {existing} and {normalized}"
                    ));
                }
                launcher_jar = Some(normalized.clone());
            } else if file_name.starts_with(CORE_PREFIX) {
                if let Some(existing) = &core_jar {
                    return Err(format!(
                        "multiple jdt.ls.core jars found: {existing} and {normalized}"
                    ));
                }
                core_jar = Some(normalized.clone());
            } else if file_name.starts_with(OSGI_PREFIX) {
                if let Some(existing) = &osgi_jar {
                    return Err(format!(
                        "multiple org.eclipse.osgi jars found: {existing} and {normalized}"
                    ));
                }
                osgi_jar = Some(normalized.clone());
            }
        }

        if normalized == CONFIG_LINUX_INI
            || normalized.ends_with(&format!("/{CONFIG_LINUX_INI}"))
            || normalized == CONFIG_LINUX_ARM_INI
            || normalized.ends_with(&format!("/{CONFIG_LINUX_ARM_INI}"))
        {
            has_config_linux = true;
        }
    }

    let launcher_jar = launcher_jar
        .ok_or_else(|| "missing required org.eclipse.equinox.launcher_*.jar".to_string())?;
    let core_jar =
        core_jar.ok_or_else(|| "missing required org.eclipse.jdt.ls.core_*.jar".to_string())?;
    let _osgi_jar =
        osgi_jar.ok_or_else(|| "missing required org.eclipse.osgi_*.jar".to_string())?;
    if !has_config_linux {
        return Err(
            "missing required config_linux/config.ini or config_linux_arm/config.ini".into(),
        );
    }

    let version = extract_jdtls_version(&core_jar)
        .ok_or_else(|| format!("unable to parse JDT LS version from core jar: {core_jar}"))?;

    Ok(JdtlsKitSummary {
        version,
        launcher_jar,
        core_jar,
        has_config_linux,
        jar_count,
        total_bytes,
        sha256,
    })
}

struct CountingReader<R> {
    inner: R,
    bytes_read: u64,
    max_bytes: u64,
}

impl<R: Read> CountingReader<R> {
    fn new(inner: R, max_bytes: u64) -> Self {
        Self {
            inner,
            bytes_read: 0,
            max_bytes,
        }
    }
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.max_bytes.saturating_sub(self.bytes_read);
        let cap = (remaining.saturating_add(1)).min(buf.len() as u64) as usize;
        if cap == 0 {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "decompressed tar stream exceeds safety limit",
            ));
        }
        let n = self.inner.read(&mut buf[..cap])?;
        self.bytes_read = self
            .bytes_read
            .checked_add(n as u64)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "stream byte count overflow"))?;
        if self.bytes_read > self.max_bytes {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "decompressed tar stream exceeds safety limit",
            ));
        }
        Ok(n)
    }
}

fn read_header_or_eof<R: Read>(
    reader: &mut R,
    block: &mut [u8; TAR_BLOCK_SIZE],
) -> Result<bool, String> {
    let mut filled = 0usize;
    while filled < TAR_BLOCK_SIZE {
        let n = reader
            .read(&mut block[filled..])
            .map_err(|e| format!("failed to read tar header: {e}"))?;
        if n == 0 {
            if filled == 0 {
                return Ok(false);
            }
            return Err("truncated tar header block".into());
        }
        filled += n;
    }
    Ok(true)
}

fn read_exact_bytes<R: Read>(reader: &mut R, len: u64) -> Result<Vec<u8>, String> {
    let cap = usize::try_from(len).map_err(|_| "tar metadata entry size overflow".to_string())?;
    let mut out = vec![0u8; cap];
    reader
        .read_exact(&mut out)
        .map_err(|e| format!("failed to read tar entry payload: {e}"))?;
    Ok(out)
}

fn drain_bytes<R: Read>(reader: &mut R, mut remaining: u64) -> Result<(), String> {
    let mut buf = [0u8; COPY_BUF_LEN];
    while remaining > 0 {
        let chunk = remaining.min(buf.len() as u64) as usize;
        let n = reader
            .read(&mut buf[..chunk])
            .map_err(|e| format!("failed to read tar entry payload: {e}"))?;
        if n == 0 {
            return Err("unexpected EOF while reading tar entry payload".into());
        }
        remaining -= n as u64;
    }
    Ok(())
}

fn tar_padding(size: u64) -> u64 {
    let rem = size % (TAR_BLOCK_SIZE as u64);
    if rem == 0 {
        0
    } else {
        (TAR_BLOCK_SIZE as u64) - rem
    }
}

fn is_all_zero(block: &[u8; TAR_BLOCK_SIZE]) -> bool {
    block.iter().all(|&b| b == 0)
}

fn parse_octal(field: &[u8]) -> Result<u64, String> {
    let mut end = field.len();
    while end > 0 && matches!(field[end - 1], 0 | b' ') {
        end -= 1;
    }
    let mut start = 0usize;
    while start < end && field[start] == b' ' {
        start += 1;
    }
    let trimmed = &field[start..end];
    if trimmed.is_empty() {
        return Ok(0);
    }
    if trimmed[0] & 0x80 != 0 {
        return Err("unsupported binary base-256 tar header field".into());
    }
    let mut value: u64 = 0;
    for &b in trimmed {
        if !(b'0'..=b'7').contains(&b) {
            return Err(format!("invalid octal digit in tar header: {b:#04x}"));
        }
        value = value
            .checked_mul(8)
            .and_then(|v| v.checked_add(u64::from(b - b'0')))
            .ok_or_else(|| "tar header octal field overflow".to_string())?;
    }
    Ok(value)
}

fn verify_tar_checksum(header: &[u8; TAR_BLOCK_SIZE]) -> Result<(), String> {
    let expected = parse_octal(&header[148..156])?;
    if header[148..156].iter().all(|&b| b == 0 || b == b' ') {
        return Err("missing tar header checksum".into());
    }
    let mut computed: u64 = 0;
    for (idx, &b) in header.iter().enumerate() {
        computed += if (148..156).contains(&idx) {
            u64::from(b' ')
        } else {
            u64::from(b)
        };
    }
    if computed != expected {
        return Err(format!(
            "invalid tar header checksum (expected {expected:#o}, computed {computed:#o})"
        ));
    }
    Ok(())
}

fn parse_cstr(field: &[u8]) -> Result<&str, String> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    std::str::from_utf8(&field[..end]).map_err(|_| "tar header name is not valid UTF-8".into())
}

fn parse_header_name(header: &[u8; TAR_BLOCK_SIZE], is_posix_ustar: bool) -> Result<String, String> {
    let name = parse_cstr(&header[0..100])?;
    if is_posix_ustar {
        let prefix = parse_cstr(&header[345..500])?;
        if !prefix.is_empty() {
            return Ok(format!("{prefix}/{name}"));
        }
    }
    Ok(name.to_owned())
}

fn parse_pax_path(data: &[u8]) -> Result<Option<String>, String> {
    let mut pos = 0usize;
    let mut found_path = None;
    while pos < data.len() {
        let space_rel = data[pos..]
            .iter()
            .position(|&b| b == b' ')
            .ok_or_else(|| "malformed PAX extended header record".to_string())?;
        let len_str = std::str::from_utf8(&data[pos..pos + space_rel])
            .map_err(|_| "PAX record length is not valid UTF-8".to_string())?;
        let record_len: usize = len_str
            .parse()
            .map_err(|_| "invalid PAX record length".to_string())?;
        if record_len == 0 || pos + record_len > data.len() || record_len <= space_rel + 2 {
            return Err("PAX record length out of bounds".into());
        }
        let body = &data[pos + space_rel + 1..pos + record_len];
        let body = body
            .strip_suffix(b"\n")
            .ok_or_else(|| "PAX record missing trailing newline".to_string())?;
        if let Some(eq) = body.iter().position(|&b| b == b'=') {
            if &body[..eq] == b"path" {
                let value = std::str::from_utf8(&body[eq + 1..])
                    .map_err(|_| "PAX path value is not valid UTF-8".to_string())?;
                found_path = Some(value.to_owned());
            }
        } else {
            return Err("PAX record missing '=' separator".into());
        }
        pos += record_len;
    }
    Ok(found_path)
}

fn drain_trailing_zeros<R: Read>(reader: &mut R) -> Result<(), String> {
    let mut buf = [0u8; COPY_BUF_LEN];
    let mut seen = 0usize;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("failed to finalize gzip stream: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        if buf[..n].iter().any(|&b| b != 0) {
            return Err("unexpected non-zero trailing data after end of tar archive".into());
        }
        seen = seen.saturating_add(n);
        if seen > MAX_TRAILING_ZERO_BYTES {
            return Err("trailing zero padding after tar archive exceeds limit".into());
        }
    }
}

/// Computes the SHA-256 digest of `bytes` and validates the archive as a gzip-
/// compressed POSIX ustar tar stream containing a valid Eclipse JDT LS kit.
pub fn inspect_jdtls_tar_gz_bytes(bytes: &[u8]) -> Result<JdtlsKitSummary, String> {
    if bytes.is_empty() {
        return Err("archive is empty".into());
    }
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let decoder = GzDecoder::new(bytes);
    let mut reader = CountingReader::new(decoder, MAX_STREAM_BYTES);

    let mut header = [0u8; TAR_BLOCK_SIZE];
    let mut file_entries: Vec<(String, u64)> = Vec::new();
    let mut total_entries: usize = 0;
    let mut total_file_bytes: u64 = 0;
    let mut pending_pax_path: Option<String> = None;
    let mut pending_long_name: Option<String> = None;
    let mut saw_end_marker = false;

    while read_header_or_eof(&mut reader, &mut header)? {
        if is_all_zero(&header) {
            saw_end_marker = true;
            drain_trailing_zeros(&mut reader)?;
            break;
        }

        verify_tar_checksum(&header)?;
        let magic = &header[257..263];
        let is_posix_ustar = match magic {
            b"ustar\0" => true,
            b"ustar " => false,
            _ => return Err("unsupported or invalid tar header magic (expected ustar)".into()),
        };

        let size = parse_octal(&header[124..136])?;
        let pad = tar_padding(size);
        let typeflag = header[156];

        match typeflag {
            b'x' => {
                if size > MAX_METADATA_ENTRY_BYTES {
                    return Err("PAX extended header exceeds safety limit".into());
                }
                let data = read_exact_bytes(&mut reader, size)?;
                drain_bytes(&mut reader, pad)?;
                pending_pax_path = parse_pax_path(&data)?;
                continue;
            }
            b'g' => {
                if size > MAX_METADATA_ENTRY_BYTES {
                    return Err("PAX global header exceeds safety limit".into());
                }
                drain_bytes(&mut reader, size + pad)?;
                continue;
            }
            b'L' => {
                if size > MAX_METADATA_ENTRY_BYTES {
                    return Err("GNU longname header exceeds safety limit".into());
                }
                let mut data = read_exact_bytes(&mut reader, size)?;
                drain_bytes(&mut reader, pad)?;
                while data.last() == Some(&0) {
                    data.pop();
                }
                let name = String::from_utf8(data)
                    .map_err(|_| "GNU longname entry is not valid UTF-8".to_string())?;
                pending_long_name = Some(name);
                continue;
            }
            _ => {}
        }

        let pax = pending_pax_path.take();
        let long = pending_long_name.take();
        let raw_name = match pax.or(long) {
            Some(name) => name,
            None => parse_header_name(&header, is_posix_ustar)?,
        };

        total_entries += 1;
        if total_entries > MAX_ENTRIES {
            return Err(format!(
                "archive entry count exceeds limit ({MAX_ENTRIES})"
            ));
        }

        match typeflag {
            b'1' => {
                return Err(format!("hard links are not allowed in archive: {raw_name}"));
            }
            b'2' => {
                return Err(format!(
                    "symbolic links are not allowed in archive: {raw_name}"
                ));
            }
            b'3' | b'4' | b'6' | b'7' => {
                return Err(format!(
                    "special file entry (typeflag {typeflag:#04x}) not allowed in archive: {raw_name}"
                ));
            }
            b'5' => {
                if size != 0 {
                    return Err(format!(
                        "directory entry must have zero size: {raw_name}"
                    ));
                }
                let _ = validate_archive_member_path(&raw_name)?;
            }
            b'0' | 0 => {
                if raw_name.ends_with('/') {
                    return Err(format!(
                        "regular file entry must not end with '/': {raw_name}"
                    ));
                }
                let normalized = validate_archive_member_path(&raw_name)?;
                if size > MAX_UNCOMPRESSED_BYTES {
                    return Err(format!(
                        "archive entry exceeds uncompressed size limit ({MAX_UNCOMPRESSED_BYTES} bytes): {normalized}"
                    ));
                }
                total_file_bytes = total_file_bytes
                    .checked_add(size)
                    .ok_or_else(|| "archive uncompressed size overflow".to_string())?;
                if total_file_bytes > MAX_UNCOMPRESSED_BYTES {
                    return Err(format!(
                        "archive uncompressed size exceeds limit ({MAX_UNCOMPRESSED_BYTES} bytes)"
                    ));
                }
                drain_bytes(&mut reader, size + pad)?;
                file_entries.push((normalized, size));
            }
            other => {
                return Err(format!(
                    "unsupported tar entry typeflag {other:#04x}: {raw_name}"
                ));
            }
        }
    }

    if !saw_end_marker {
        return Err("tar archive missing end-of-archive zero blocks".into());
    }
    if pending_pax_path.is_some() || pending_long_name.is_some() {
        return Err("dangling tar metadata header at end of archive".into());
    }

    let entry_refs: Vec<(&str, u64)> = file_entries
        .iter()
        .map(|(path, size)| (path.as_str(), *size))
        .collect();
    inspect_jdtls_entries(&entry_refs, sha256)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    struct TarEntry<'a> {
        name: &'a str,
        prefix: &'a str,
        typeflag: u8,
        declared_size: Option<u64>,
        data: &'a [u8],
        corrupt_checksum: bool,
    }

    impl<'a> TarEntry<'a> {
        fn file(name: &'a str, data: &'a [u8]) -> Self {
            Self {
                name,
                prefix: "",
                typeflag: b'0',
                declared_size: None,
                data,
                corrupt_checksum: false,
            }
        }

        fn dir(name: &'a str) -> Self {
            Self {
                name,
                prefix: "",
                typeflag: b'5',
                declared_size: None,
                data: &[],
                corrupt_checksum: false,
            }
        }

        fn symlink(name: &'a str) -> Self {
            Self {
                name,
                prefix: "",
                typeflag: b'2',
                declared_size: None,
                data: &[],
                corrupt_checksum: false,
            }
        }

        fn hardlink(name: &'a str) -> Self {
            Self {
                name,
                prefix: "",
                typeflag: b'1',
                declared_size: None,
                data: &[],
                corrupt_checksum: false,
            }
        }
    }

    fn write_octal(dest: &mut [u8], value: u64) {
        let width = dest.len() - 1;
        let formatted = format!("{value:0width$o}\0");
        dest.copy_from_slice(formatted.as_bytes());
    }

    fn build_tar_header(entry: &TarEntry<'_>) -> [u8; TAR_BLOCK_SIZE] {
        let mut header = [0u8; TAR_BLOCK_SIZE];
        let name_bytes = entry.name.as_bytes();
        assert!(name_bytes.len() <= 100);
        header[..name_bytes.len()].copy_from_slice(name_bytes);
        write_octal(&mut header[100..108], if entry.typeflag == b'5' { 0o755 } else { 0o644 });
        write_octal(&mut header[108..116], 0);
        write_octal(&mut header[116..124], 0);
        let size = entry.declared_size.unwrap_or(entry.data.len() as u64);
        write_octal(&mut header[124..136], size);
        write_octal(&mut header[136..148], 0);
        header[148..156].fill(b' ');
        header[156] = entry.typeflag;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let prefix_bytes = entry.prefix.as_bytes();
        assert!(prefix_bytes.len() <= 155);
        header[345..345 + prefix_bytes.len()].copy_from_slice(prefix_bytes);

        let mut checksum: u64 = header.iter().map(|&b| u64::from(b)).sum();
        if entry.corrupt_checksum {
            checksum = checksum.wrapping_add(1);
        }
        let cksum = format!("{checksum:06o}\0 ");
        header[148..156].copy_from_slice(cksum.as_bytes());
        header
    }

    fn build_tar_gz(entries: &[TarEntry<'_>], trailing: &[u8]) -> Vec<u8> {
        let mut tar = Vec::new();
        for entry in entries {
            let header = build_tar_header(entry);
            tar.extend_from_slice(&header);
            tar.extend_from_slice(entry.data);
            let pad = tar_padding(entry.data.len() as u64) as usize;
            tar.resize(tar.len() + pad, 0);
        }
        tar.resize(tar.len() + TAR_BLOCK_SIZE * 2, 0);
        tar.extend_from_slice(trailing);

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&tar).unwrap();
        enc.finish().unwrap()
    }

    fn minimal_valid_entries<'a>() -> Vec<TarEntry<'a>> {
        vec![
            TarEntry::dir("config_linux/"),
            TarEntry::file(
                "plugins/org.eclipse.equinox.launcher_1.6.900.v20240613-2009.jar",
                b"launcher",
            ),
            TarEntry::file(
                "plugins/org.eclipse.jdt.ls.core_1.45.0.202502271238.jar",
                b"core-jar-data",
            ),
            TarEntry::file(
                "plugins/org.eclipse.osgi_3.22.0.v20241030-2121.jar",
                b"osgi",
            ),
            TarEntry::file("plugins/org.eclipse.equinox.launcher.gtk.linux.x86_64_1.2.jar", b"gtk"),
            TarEntry::file("config_linux/config.ini", b"osgi.bundles=ok\n"),
        ]
    }

    #[test]
    fn validates_and_normalizes_member_paths() {
        assert_eq!(
            validate_archive_member_path("plugins/org.eclipse.jdt.ls.core_1.45.0.jar").unwrap(),
            "plugins/org.eclipse.jdt.ls.core_1.45.0.jar"
        );
        assert_eq!(
            validate_archive_member_path("./config_linux/config.ini").unwrap(),
            "config_linux/config.ini"
        );
        assert_eq!(
            validate_archive_member_path("config_linux/").unwrap(),
            "config_linux"
        );

        for bad in [
            "",
            ".",
            "./",
            "/",
            "/etc/passwd",
            "C:/Windows/System32/cmd.exe",
            "plugins\\evil.jar",
            "../escape.jar",
            "plugins/../escape.jar",
            "./../escape.jar",
            "plugins/./file.jar",
            "plugins//file.jar",
            "plugins/bad\0.jar",
            "plugins/bad\n.jar",
            "plugins/bad\t.jar",
            "plugins/bad\x7f.jar",
            "plugins/CON.jar",
            "plugins/run.sh",
            "plugins/run.BAT",
            "bin/helper.ExE",
            "bin/helper.sh/",
        ] {
            assert!(
                validate_archive_member_path(bad).is_err(),
                "expected rejection for path: {bad:?}"
            );
        }
    }

    #[test]
    fn extracts_jdtls_version_from_core_jar() {
        assert_eq!(
            extract_jdtls_version("org.eclipse.jdt.ls.core_1.45.0.202502271238.jar"),
            Some("1.45.0".into())
        );
        assert_eq!(
            extract_jdtls_version("plugins/org.eclipse.jdt.ls.core_1.45.0.v20250227-1238.jar"),
            Some("1.45.0".into())
        );
        assert_eq!(
            extract_jdtls_version("org.eclipse.jdt.ls.core_2.0.1.jar"),
            Some("2.0.1".into())
        );

        for bad in [
            "org.eclipse.jdt.ls.core_1.45.jar",
            "org.eclipse.jdt.ls.core_1.x.0.jar",
            "org.eclipse.jdt.ls.core_1.45.0.202502271238.zip",
            "org.eclipse.equinox.launcher_1.6.900.jar",
            "plugins\\org.eclipse.jdt.ls.core_1.45.0.jar",
            "org.eclipse.jdt.ls.core_1.45.0..jar",
        ] {
            assert_eq!(extract_jdtls_version(bad), None, "expected None for {bad:?}");
        }
    }

    #[test]
    fn inspects_valid_tar_gz_and_computes_sha256() {
        let archive = build_tar_gz(&minimal_valid_entries(), &[]);
        let expected_sha = format!("{:x}", Sha256::digest(&archive));
        let summary = inspect_jdtls_tar_gz_bytes(&archive).unwrap();

        assert_eq!(summary.version, "1.45.0");
        assert_eq!(
            summary.launcher_jar,
            "plugins/org.eclipse.equinox.launcher_1.6.900.v20240613-2009.jar"
        );
        assert_eq!(
            summary.core_jar,
            "plugins/org.eclipse.jdt.ls.core_1.45.0.202502271238.jar"
        );
        assert!(summary.has_config_linux);
        assert_eq!(summary.jar_count, 4);
        assert_eq!(
            summary.total_bytes,
            ("launcher".len()
                + "core-jar-data".len()
                + "osgi".len()
                + "gtk".len()
                + "osgi.bundles=ok\n".len()) as u64
        );
        assert_eq!(summary.sha256, expected_sha);
    }

    #[test]
    fn supports_pax_long_path_header() {
        let long_path = "jdt-language-server-1.45.0/plugins/org.eclipse.jdt.ls.core_1.45.0.202502271238.jar";
        let payload = format!("path={long_path}\n");
        let mut total_len = payload.len() + 2;
        while format!("{total_len} {payload}").len() != total_len {
            total_len = format!("{total_len} {payload}").len();
        }
        let pax_record = format!("{total_len} {payload}");

        let archive = build_tar_gz(
            &[
                TarEntry {
                    name: "PaxHeader/core",
                    prefix: "",
                    typeflag: b'x',
                    declared_size: None,
                    data: pax_record.as_bytes(),
                    corrupt_checksum: false,
                },
                TarEntry::file("truncated_name", b"core"),
                TarEntry::file(
                    "jdt-language-server-1.45.0/plugins/org.eclipse.equinox.launcher_1.6.900.jar",
                    b"launch",
                ),
                TarEntry::file(
                    "jdt-language-server-1.45.0/plugins/org.eclipse.osgi_3.22.0.jar",
                    b"osgi",
                ),
                TarEntry::file(
                    "jdt-language-server-1.45.0/config_linux/config.ini",
                    b"ok\n",
                ),
            ],
            &[],
        );

        let summary = inspect_jdtls_tar_gz_bytes(&archive).unwrap();
        assert_eq!(summary.version, "1.45.0");
        assert_eq!(summary.core_jar, long_path);
        assert!(summary.has_config_linux);
        assert_eq!(summary.jar_count, 3);
    }

    #[test]
    fn rejects_missing_and_duplicate_required_plugins() {
        let base = [
            (
                "plugins/org.eclipse.equinox.launcher_1.6.900.jar",
                10u64,
            ),
            (
                "plugins/org.eclipse.jdt.ls.core_1.45.0.202502271238.jar",
                20u64,
            ),
            ("plugins/org.eclipse.osgi_3.22.0.jar", 15u64),
            ("config_linux/config.ini", 5u64),
        ];

        // Missing launcher (only gtk fragment present)
        let missing_launcher = [
            (
                "plugins/org.eclipse.equinox.launcher.gtk.linux.x86_64_1.2.jar",
                10u64,
            ),
            base[1],
            base[2],
            base[3],
        ];
        assert!(
            inspect_jdtls_entries(&missing_launcher, "abc".into())
                .unwrap_err()
                .contains("equinox.launcher")
        );

        // Missing core
        assert!(
            inspect_jdtls_entries(&[base[0], base[2], base[3]], "abc".into())
                .unwrap_err()
                .contains("jdt.ls.core")
        );

        // Missing osgi
        assert!(
            inspect_jdtls_entries(&[base[0], base[1], base[3]], "abc".into())
                .unwrap_err()
                .contains("org.eclipse.osgi")
        );

        // Missing config_linux/config.ini or config_linux_arm/config.ini
        let err = inspect_jdtls_entries(&[base[0], base[1], base[2]], "abc".into()).unwrap_err();
        assert!(
            err.contains("config_linux/config.ini") && err.contains("config_linux_arm/config.ini"),
            "unexpected error: {err}"
        );

        // Accepts aarch64 config_linux_arm/config.ini (root or prefixed)
        let arm_root = [
            base[0],
            base[1],
            base[2],
            ("config_linux_arm/config.ini", 5u64),
        ];
        assert!(inspect_jdtls_entries(&arm_root, "abc".into()).unwrap().has_config_linux);

        let arm_prefixed = [
            base[0],
            base[1],
            base[2],
            ("jdt-language-server-1.45.0/config_linux_arm/config.ini", 5u64),
        ];
        assert!(
            inspect_jdtls_entries(&arm_prefixed, "abc".into())
                .unwrap()
                .has_config_linux
        );

        // Rejects non-matching config dirs
        for wrong_cfg in ["config_win/config.ini", "config_linux_arm64/config.ini"] {
            let entries = [base[0], base[1], base[2], (wrong_cfg, 5u64)];
            assert!(inspect_jdtls_entries(&entries, "abc".into()).is_err());
        }

        // Duplicate core jar
        let dup_core = [
            base[0],
            base[1],
            (
                "plugins/org.eclipse.jdt.ls.core_1.46.0.202503010000.jar",
                20u64,
            ),
            base[2],
            base[3],
        ];
        assert!(
            inspect_jdtls_entries(&dup_core, "abc".into())
                .unwrap_err()
                .contains("multiple jdt.ls.core")
        );
    }

    #[test]
    fn rejects_entry_count_and_size_bomb() {
        let too_many_names: Vec<String> = (0..=MAX_ENTRIES)
            .map(|i| format!("plugins/extra_{i}.jar"))
            .collect();
        let too_many: Vec<(&str, u64)> = too_many_names.iter().map(|s| (s.as_str(), 1)).collect();
        assert!(
            inspect_jdtls_entries(&too_many, "abc".into())
                .unwrap_err()
                .contains("entry count")
        );

        let too_big = [
            (
                "plugins/org.eclipse.equinox.launcher_1.6.900.jar",
                MAX_UNCOMPRESSED_BYTES,
            ),
            (
                "plugins/org.eclipse.jdt.ls.core_1.45.0.202502271238.jar",
                1,
            ),
            ("plugins/org.eclipse.osgi_3.22.0.jar", 1),
            ("config_linux/config.ini", 1),
        ];
        assert!(
            inspect_jdtls_entries(&too_big, "abc".into())
                .unwrap_err()
                .contains("exceeds limit")
        );

        let mut bomb_entries = minimal_valid_entries();
        bomb_entries.push(TarEntry {
            name: "plugins/bomb.jar",
            prefix: "",
            typeflag: b'0',
            declared_size: Some(MAX_UNCOMPRESSED_BYTES + 1),
            data: b"",
            corrupt_checksum: false,
        });
        let bomb_archive = build_tar_gz(&bomb_entries, &[]);
        assert!(
            inspect_jdtls_tar_gz_bytes(&bomb_archive)
                .unwrap_err()
                .contains("exceeds uncompressed size limit")
        );
    }

    #[test]
    fn rejects_symlinks_hardlinks_traversal_scripts_and_corrupt_tar() {
        let mut with_symlink = minimal_valid_entries();
        with_symlink.push(TarEntry::symlink("plugins/evil_link"));
        assert!(
            inspect_jdtls_tar_gz_bytes(&build_tar_gz(&with_symlink, &[]))
                .unwrap_err()
                .contains("symbolic link")
        );

        let mut with_hardlink = minimal_valid_entries();
        with_hardlink.push(TarEntry::hardlink("plugins/evil_hardlink"));
        assert!(
            inspect_jdtls_tar_gz_bytes(&build_tar_gz(&with_hardlink, &[]))
                .unwrap_err()
                .contains("hard link")
        );

        let mut with_traversal = minimal_valid_entries();
        with_traversal.push(TarEntry::file("../escape.jar", b"x"));
        assert!(
            inspect_jdtls_tar_gz_bytes(&build_tar_gz(&with_traversal, &[]))
                .unwrap_err()
                .contains("parent traversal")
        );

        let mut with_script = minimal_valid_entries();
        with_script.push(TarEntry::file("bin/jdtls.sh", b"#!/bin/sh\n"));
        assert!(
            inspect_jdtls_tar_gz_bytes(&build_tar_gz(&with_script, &[]))
                .unwrap_err()
                .contains("script/executable")
        );

        let mut bad_cksum = minimal_valid_entries();
        bad_cksum[1].corrupt_checksum = true;
        assert!(
            inspect_jdtls_tar_gz_bytes(&build_tar_gz(&bad_cksum, &[]))
                .unwrap_err()
                .contains("checksum")
        );

        let with_trailing = build_tar_gz(&minimal_valid_entries(), b"trailing-garbage");
        assert!(
            inspect_jdtls_tar_gz_bytes(&with_trailing)
                .unwrap_err()
                .contains("non-zero trailing")
        );

        assert!(inspect_jdtls_tar_gz_bytes(b"").is_err());
        assert!(inspect_jdtls_tar_gz_bytes(b"not a gzip stream").is_err());
    }
}
