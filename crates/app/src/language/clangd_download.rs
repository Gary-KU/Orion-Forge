//! Official LLVM/clangd release selection and HTTPS URL allowlist validation.
//! Pure planning and safety checks (std only, no network or filesystem I/O).
//!
//! Honest provenance notes:
//! - Static SHA-256 digests are intentionally NOT pinned here (never fabricate
//!   hashes). Downloaded archives must be verified after download via ELF
//!   header inspection, manifest validation, and a `--version` probe (or an
//!   API-supplied digest when the caller explicitly fetches release metadata).
//! - Upstream `github.com/clangd/clangd` releases only publish standalone
//!   Linux `.zip` archives for `x86_64`, and those builds require
//!   `glibc >= 2.18` (incompatible with CentOS 7 / `glibc 2.17`).
//! - Standalone `aarch64` Linux `.zip` archives are NOT published under
//!   `github.com/clangd/clangd/releases`; ARM64 Linux requires manual install
//!   from distro packages or full `llvm/llvm-project` release tarballs.

/// Maximum accepted URL length (matches `updates::network`).
pub const MAX_URL_LEN: usize = 8192;

/// Upper bound for a standalone clangd release zip download (256 MiB).
pub const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

/// Guidance shown when a remote host runs `glibc < 2.18` (e.g. CentOS 7).
pub const CENTOS7_GLIBC_NOTE: &str = "官方 clangd-linux-*.zip 需要 glibc >= 2.18；CentOS 7（glibc 2.17）无法直接运行，请手动构建、使用容器或提供兼容 glibc 2.17 的静态构建";

/// Guidance shown for Linux `aarch64` / `arm64` remotes.
pub const AARCH64_MANUAL_NOTE: &str = "官方 github.com/clangd/clangd/releases 不发布独立的 Linux aarch64 zip 包；请通过系统包管理器（apt/dnf）或从 llvm/llvm-project 官方发布页手动获取 ARM64 构建";

const GITHUB_RELEASE_HOST: &str = "github.com";
const GITHUB_RELEASE_PREFIX: &str = "/clangd/clangd/releases/download/";
const ALLOWED_CDN_HOSTS: &[&str] = &[
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

const ERR_BAD_URL: &str = "下载地址无效或含有不安全字符，已拒绝下载";
const ERR_SCHEME: &str = "仅允许使用 HTTPS 官方下载地址";
const ERR_CREDENTIALS: &str = "下载地址禁止包含账号或凭据信息";
const ERR_PORT: &str = "下载地址仅允许默认 HTTPS 443 端口";
const ERR_HOST: &str = "下载地址不在 clangd 官方发布域名白名单内";
const ERR_PATH: &str = "下载路径不符合官方发布格式或包含越界片段";
const ERR_QUERY_REDIRECT: &str = "下载查询参数包含指向白名单外地址的跳转，已拒绝";

/// Metadata for a curated official `github.com/clangd/clangd` Linux archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseSpec {
    pub version: &'static str,
    pub arch: &'static str,
    pub filename: &'static str,
    pub url: &'static str,
    pub min_glibc: (u32, u32),
    pub approx_download_bytes: u64,
    pub note: &'static str,
}

/// Curated official standalone `github.com/clangd/clangd` Linux releases.
///
/// Only verified `clangd/clangd` release assets are listed:
/// - `x86_64`: `20.1.8`, `19.1.2`, `18.1.3` (`glibc >= 2.18`).
/// - `aarch64`: intentionally omitted because `github.com/clangd/clangd` does
///   not ship standalone `aarch64` Linux `.zip` packages; see
///   [`AARCH64_MANUAL_NOTE`].
///
/// `approx_download_bytes` is a conservative download-size estimate for UI
/// planning, not an exact Content-Length pin. SHA-256 is not statically pinned
/// in this table; verify downloaded payloads via ELF + manifest + `--version`.
pub const OFFICIAL_CLANGD_RELEASES: &[ReleaseSpec] = &[
    ReleaseSpec {
        version: "20.1.8",
        arch: "x86_64",
        filename: "clangd-linux-20.1.8.zip",
        url: "https://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
        min_glibc: (2, 18),
        approx_download_bytes: 90 * 1024 * 1024,
        note: "未内置静态 SHA-256，下载后需通过 ELF、清单与 --version 校验；不支持 CentOS 7（glibc 2.17）",
    },
    ReleaseSpec {
        version: "19.1.2",
        arch: "x86_64",
        filename: "clangd-linux-19.1.2.zip",
        url: "https://github.com/clangd/clangd/releases/download/19.1.2/clangd-linux-19.1.2.zip",
        min_glibc: (2, 18),
        approx_download_bytes: 90 * 1024 * 1024,
        note: "未内置静态 SHA-256，下载后需通过 ELF、清单与 --version 校验；不支持 CentOS 7（glibc 2.17）",
    },
    ReleaseSpec {
        version: "18.1.3",
        arch: "x86_64",
        filename: "clangd-linux-18.1.3.zip",
        url: "https://github.com/clangd/clangd/releases/download/18.1.3/clangd-linux-18.1.3.zip",
        min_glibc: (2, 18),
        approx_download_bytes: 85 * 1024 * 1024,
        note: "未内置静态 SHA-256，下载后需通过 ELF、清单与 --version 校验；不支持 CentOS 7（glibc 2.17）",
    },
];

fn normalize_arch(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" => Some("x86_64"),
        "aarch64" | "arm64" => Some("aarch64"),
        _ => None,
    }
}

fn parse_version(raw: &str) -> Option<(u32, u32, u32)> {
    let mut parts = raw.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = parse_numeric_part(parts.next()?)?;
    let patch = parse_numeric_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_numeric_part(part: &str) -> Option<u32> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse().ok()
}

/// Returns the newest curated official `clangd` release compatible with `arch`
/// and `server_glibc`.
///
/// - When `server_glibc` is `Some(v)`, any release with `min_glibc > v` is
///   filtered out (for example, CentOS 7 `Some((2, 17))` returns `None`).
/// - When `server_glibc` is `None` (unknown), the newest release for `arch` is
///   returned and callers must surface `spec.min_glibc` to the user.
/// - For `aarch64` / `arm64`, returns `None` because official
///   `github.com/clangd/clangd` releases do not publish standalone ARM64 Linux
///   zip archives (display [`AARCH64_MANUAL_NOTE`]).
pub fn recommend_release(
    arch: &str,
    server_glibc: Option<(u32, u32)>,
) -> Option<&'static ReleaseSpec> {
    let normalized = normalize_arch(arch)?;
    let mut best: Option<((u32, u32, u32), &'static ReleaseSpec)> = None;
    for spec in OFFICIAL_CLANGD_RELEASES {
        if spec.arch != normalized {
            continue;
        }
        if let Some(glibc) = server_glibc
            && glibc < spec.min_glibc
        {
            continue;
        }
        let Some(ver) = parse_version(spec.version) else {
            continue;
        };
        if best.is_none_or(|(best_ver, _)| ver > best_ver) {
            best = Some((ver, spec));
        }
    }
    best.map(|(_, spec)| spec)
}

/// Returns the expected official standalone Linux `.zip` filename for a valid
/// `major.minor.patch` version and architecture.
///
/// Official `clangd/clangd` releases only publish `clangd-linux-{version}.zip`
/// for `x86_64`, so `aarch64` / `arm64` and invalid versions return `None`.
pub fn expected_zip_filename(version: &str, arch: &str) -> Option<String> {
    let normalized = normalize_arch(arch)?;
    if normalized != "x86_64" {
        return None;
    }
    let _ = parse_version(version)?;
    Some(format!("clangd-linux-{version}.zip"))
}

/// Formats a concise Chinese download plan for UI display before downloading
/// or reusing a cached archive.
pub fn format_download_plan(spec: &ReleaseSpec, cached: bool) -> String {
    let mib = spec.approx_download_bytes.div_ceil(1024 * 1024);
    let action = if cached {
        "本地缓存已命中，可直接校验后上传".to_string()
    } else {
        format!("将从官方 GitHub Release 下载至本地缓存（约 {mib} MiB）")
    };
    format!(
        "clangd {}（{}）· {}\n{}\n最低 glibc：{}.{}（CentOS 7 / glibc 2.17 需手动或静态构建）\n校验说明：{}",
        spec.version,
        spec.arch,
        spec.filename,
        action,
        spec.min_glibc.0,
        spec.min_glibc.1,
        spec.note,
    )
}

/// Validates a candidate `clangd` release download or redirect URL against a
/// strict HTTPS-only allowlist.
///
/// Accepted URL origins:
/// - `https://github.com/clangd/clangd/releases/download/<tag>/<file>.zip`
/// - `https://objects.githubusercontent.com/<safe-path>[?<query>]`
/// - `https://release-assets.githubusercontent.com/<safe-path>[?<query>]`
///
/// Rejects non-HTTPS schemes, credentials (`user:pass@`), non-443 ports,
/// control characters, backslashes, fragments, path traversal (`.` / `..`,
/// raw or percent-encoded), and query parameters embedding redirects outside
/// the allowlist. Error messages never echo raw signed query strings.
pub fn validate_download_url(raw: &str) -> Result<(), String> {
    validate_url_depth(raw, 0)
}

fn validate_url_depth(raw: &str, depth: u8) -> Result<(), String> {
    if depth > 2 {
        return Err(ERR_QUERY_REDIRECT.into());
    }
    if raw.is_empty() || raw.len() > MAX_URL_LEN {
        return Err(ERR_BAD_URL.into());
    }
    if raw
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b' ' || b == b'\\')
    {
        return Err(ERR_BAD_URL.into());
    }
    if raw.contains('#') {
        return Err(ERR_BAD_URL.into());
    }
    let Some(after_scheme) = raw.strip_prefix("https://") else {
        return Err(ERR_SCHEME.into());
    };
    let authority_end = after_scheme
        .find(['/', '?'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let rest = &after_scheme[authority_end..];
    if authority.is_empty() {
        return Err(ERR_BAD_URL.into());
    }
    if authority.contains('@') {
        return Err(ERR_CREDENTIALS.into());
    }
    let host = match authority.split_once(':') {
        None => authority,
        Some((h, port)) => {
            if port != "443" {
                return Err(ERR_PORT.into());
            }
            h
        }
    };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
        return Err(ERR_HOST.into());
    }
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    if host == GITHUB_RELEASE_HOST {
        validate_github_release_path(path)?;
    } else if ALLOWED_CDN_HOSTS.contains(&host) {
        validate_cdn_path(path)?;
    } else {
        return Err(ERR_HOST.into());
    }
    if let Some(q) = query {
        validate_query_redirects(q, depth)?;
    }
    Ok(())
}

fn is_safe_release_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn validate_github_release_path(path: &str) -> Result<(), String> {
    let Some(tail) = path.strip_prefix(GITHUB_RELEASE_PREFIX) else {
        return Err(ERR_PATH.into());
    };
    let Some((tag, file)) = tail.split_once('/') else {
        return Err(ERR_PATH.into());
    };
    if file.contains('/') {
        return Err(ERR_PATH.into());
    }
    if !is_safe_release_segment(tag) || !is_safe_release_segment(file) {
        return Err(ERR_PATH.into());
    }
    if !file.ends_with(".zip") {
        return Err(ERR_PATH.into());
    }
    Ok(())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_strict(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

fn validate_cdn_path(path: &str) -> Result<(), String> {
    let Some(tail) = path.strip_prefix('/') else {
        return Err(ERR_PATH.into());
    };
    if tail.is_empty() {
        return Err(ERR_PATH.into());
    }
    for segment in tail.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(ERR_PATH.into());
        }
        let decoded = percent_decode_strict(segment).ok_or(ERR_PATH)?;
        if decoded.is_empty()
            || decoded.iter().any(|&b| b < 0x20 || b == 0x7f || b == b'/' || b == b'\\')
        {
            return Err(ERR_PATH.into());
        }
        if decoded == b"." || decoded == b".." {
            return Err(ERR_PATH.into());
        }
        // Catch double-encoded traversal or separators inside a single segment.
        if let Ok(text) = std::str::from_utf8(&decoded)
            && text.contains('%')
            && let Some(twice) = percent_decode_strict(text)
            && (twice == b"."
                || twice == b".."
                || twice.iter().any(|&b| b < 0x20 || b == 0x7f || b == b'/' || b == b'\\'))
        {
            return Err(ERR_PATH.into());
        }
    }
    Ok(())
}

fn validate_query_redirects(query: &str, depth: u8) -> Result<(), String> {
    if query.is_empty() {
        return Ok(());
    }
    for pair in query.split('&') {
        let Some((_, raw_value)) = pair.split_once('=') else {
            continue;
        };
        let mut candidate = raw_value.to_string();
        // Decode up to two passes to catch percent-encoded and double-encoded URLs.
        for _ in 0..2 {
            let Some(bytes) = percent_decode_strict(&candidate) else {
                return Err(ERR_BAD_URL.into());
            };
            if bytes.iter().any(|&b| b < 0x20 || b == 0x7f) {
                return Err(ERR_BAD_URL.into());
            }
            let decoded = String::from_utf8(bytes).map_err(|_| ERR_BAD_URL)?;
            check_embedded_url(&decoded, depth)?;
            if decoded == candidate {
                break;
            }
            candidate = decoded;
        }
    }
    Ok(())
}

fn check_embedded_url(value: &str, depth: u8) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("//") {
        return Err(ERR_QUERY_REDIRECT.into());
    }
    if lower.contains("://") {
        if !trimmed.starts_with("https://") {
            return Err(ERR_QUERY_REDIRECT.into());
        }
        validate_url_depth(trimmed, depth + 1).map_err(|_| ERR_QUERY_REDIRECT.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curated_releases_all_pass_url_and_filename_validation() {
        assert!(!OFFICIAL_CLANGD_RELEASES.is_empty());
        for spec in OFFICIAL_CLANGD_RELEASES {
            assert_eq!(
                validate_download_url(spec.url),
                Ok(()),
                "curated URL rejected: {}",
                spec.url
            );
            assert_eq!(
                expected_zip_filename(spec.version, spec.arch).as_deref(),
                Some(spec.filename),
                "curated filename mismatch for {}",
                spec.version
            );
            assert!(spec.approx_download_bytes <= MAX_DOWNLOAD_BYTES);
            assert!(spec.min_glibc >= (2, 18));
            assert!(spec.note.contains("SHA-256"));
        }
    }

    #[test]
    fn allowlist_accepts_valid_github_and_cdn_urls() {
        let valid_urls = [
            "https://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://github.com/clangd/clangd/releases/download/19.1.2/clangd-linux-19.1.2.zip",
            "https://github.com/clangd/clangd/releases/download/18.1.3/clangd-linux-18.1.3.zip",
            "https://github.com:443/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123456/01234567-89ab-cdef-0123-456789abcdef?X-Amz-Signature=abc123",
            "https://release-assets.githubusercontent.com/github-production-release-asset/123456/01234567-89ab-cdef-0123-456789abcdef?sig=example",
            "https://release-assets.githubusercontent.com:443/github-production-release-asset/123456/asset.zip?sig=example&next=https%3A%2F%2Fgithub.com%2Fclangd%2Fclangd%2Freleases%2Fdownload%2F20.1.8%2Fclangd-linux-20.1.8.zip",
        ];
        for url in valid_urls {
            assert_eq!(validate_download_url(url), Ok(()), "expected ok: {url}");
        }
    }

    #[test]
    fn allowlist_rejects_unsafe_schemes_hosts_credentials_ports_and_traversal() {
        let rejected_urls = [
            "",
            // Non-HTTPS schemes
            "http://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "ftp://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "HTTPS://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            // Arbitrary hosts / wrong repo / suffix tricks
            "https://evil.example/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://github.com.evil.example/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://release-assets.githubusercontent.com.evil.example/a/b",
            "https://github.com/other/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://github.com/clangd/clangd/releases/tag/20.1.8",
            "https://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.exe",
            // Credentials
            "https://user:pass@github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://token@objects.githubusercontent.com/github-production-release-asset/1/a",
            "https://github.com@evil.example/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            // Non-443 ports
            "https://github.com:80/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://github.com:8443/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://objects.githubusercontent.com:444/a/b",
            "https://release-assets.githubusercontent.com:/a/b",
            // Control chars, whitespace, backslash, fragment
            "https://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip\r\n",
            "https://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip\0",
            "https://github.com/clangd/clangd/releases/download/20.1.8/clangd linux.zip",
            "https://release-assets.githubusercontent.com/a\\b",
            "https://release-assets.githubusercontent.com/a/b#frag",
            // Path traversal (raw and encoded)
            "https://github.com/clangd/clangd/releases/download/../20.1.8/clangd-linux-20.1.8.zip",
            "https://github.com/clangd/clangd/releases/download/20.1.8/../evil.zip",
            "https://github.com/clangd/clangd/releases/download/20.1.8/sub/clangd-linux-20.1.8.zip",
            "https://github.com/clangd/clangd/releases/download/20.1.8/%2e%2e/evil.zip",
            "https://release-assets.githubusercontent.com/a/../b",
            "https://release-assets.githubusercontent.com/a/%2e%2e/b",
            "https://release-assets.githubusercontent.com/a/%252e%252e/b",
            "https://objects.githubusercontent.com/a/%2f/b",
            "https://objects.githubusercontent.com/a//b",
            "https://objects.githubusercontent.com/",
            // Query redirect outside allowlist (raw, encoded, double-encoded, protocol-relative)
            "https://release-assets.githubusercontent.com/a/b?redirect=https://evil.example/x.zip",
            "https://release-assets.githubusercontent.com/a/b?redirect=http://github.com/clangd/clangd/releases/download/20.1.8/clangd-linux-20.1.8.zip",
            "https://release-assets.githubusercontent.com/a/b?url=https%3A%2F%2Fevil.example%2Fx.zip",
            "https://release-assets.githubusercontent.com/a/b?url=https%253A%252F%252Fevil.example%252Fx.zip",
            "https://release-assets.githubusercontent.com/a/b?next=//evil.example/x.zip",
        ];
        for url in rejected_urls {
            assert!(
                validate_download_url(url).is_err(),
                "expected err for: {url:?}"
            );
        }
        let oversized = format!(
            "https://release-assets.githubusercontent.com/{}",
            "a".repeat(MAX_URL_LEN)
        );
        assert!(validate_download_url(&oversized).is_err());
    }

    #[test]
    fn recommend_release_matches_arch_and_filters_glibc() {
        let Some(latest) = recommend_release("x86_64", Some((2, 31))) else {
            panic!("expected x86_64 recommendation for glibc 2.31");
        };
        assert_eq!(latest.version, "20.1.8");
        assert_eq!(latest.arch, "x86_64");

        let Some(exact_min) = recommend_release("amd64", Some((2, 18))) else {
            panic!("expected amd64 alias recommendation at glibc 2.18");
        };
        assert_eq!(exact_min.version, "20.1.8");

        let Some(unknown) = recommend_release(" X86_64 ", None) else {
            panic!("expected recommendation when glibc is unknown");
        };
        assert_eq!(unknown.version, "20.1.8");

        // CentOS 7 (glibc 2.17) and older must be rejected cleanly.
        assert!(recommend_release("x86_64", Some((2, 17))).is_none());
        assert!(recommend_release("x86_64", Some((2, 12))).is_none());

        // Official clangd/clangd releases do not ship standalone ARM64 Linux zips.
        assert!(recommend_release("aarch64", Some((2, 35))).is_none());
        assert!(recommend_release("arm64", None).is_none());
        assert!(recommend_release("riscv64", Some((2, 39))).is_none());
    }

    #[test]
    fn expected_zip_filename_validates_version_and_arch() {
        assert_eq!(
            expected_zip_filename("20.1.8", "x86_64").as_deref(),
            Some("clangd-linux-20.1.8.zip")
        );
        assert_eq!(
            expected_zip_filename("18.1.3", "amd64").as_deref(),
            Some("clangd-linux-18.1.3.zip")
        );
        assert!(expected_zip_filename("20.1.8", "aarch64").is_none());
        assert!(expected_zip_filename("20.1.8", "arm64").is_none());
        assert!(expected_zip_filename("20.1", "x86_64").is_none());
        assert!(expected_zip_filename("01.2.3", "x86_64").is_none());
        assert!(expected_zip_filename("20.1.8/../../x", "x86_64").is_none());
        assert!(expected_zip_filename("v20.1.8", "x86_64").is_none());
    }

    #[test]
    fn format_download_plan_reports_cache_glibc_and_verification() {
        let Some(spec) = recommend_release("x86_64", Some((2, 35))) else {
            panic!("expected curated x86_64 release");
        };
        let fresh = format_download_plan(spec, false);
        assert!(fresh.contains("20.1.8"));
        assert!(fresh.contains("clangd-linux-20.1.8.zip"));
        assert!(fresh.contains("下载至本地缓存"));
        assert!(fresh.contains("glibc 2.17"));
        assert!(fresh.contains("SHA-256"));

        let cached = format_download_plan(spec, true);
        assert!(cached.contains("本地缓存已命中"));
        assert!(!cached.contains("将从官方 GitHub Release 下载"));
    }
}
