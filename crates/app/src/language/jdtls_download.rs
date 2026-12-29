//! Official Eclipse JDT Language Server (jdt.ls) release metadata and strict
//! HTTPS download URL allowlist validation.
//! Pure planning and safety checks (std only, no network or filesystem I/O).
//!
//! Honest provenance notes:
//! - Static SHA-256 digests are intentionally NOT pinned here (never fabricate
//!   hashes). Downloaded `.tar.gz` archives must be verified by provenance
//!   (HTTPS from an official host in [`ALLOWED_HOSTS`]), archive integrity,
//!   expected bundle layout (`plugins/`, `config_*`), and a runtime check.
//! - Eclipse JDT LS `1.44.0` and later require `JDK 21+` to run the language
//!   server itself. Earlier releases such as `1.41.0` run on `JDK 17+`.
//! - JDT LS natively targets standard Maven, Gradle, and Eclipse projects. It
//!   does NOT natively index full AOSP Soong (`Android.bp`) / Make trees, and
//!   Android Gradle Plugin (AGP) projects frequently hit sync/version limits
//!   outside Android Studio.

/// Maximum accepted URL length (matches `clangd_download::MAX_URL_LEN`).
pub const MAX_URL_LEN: usize = 8192;

/// Exact HTTPS host allowlist for official Eclipse JDT LS downloads and CDN
/// redirects.
pub const ALLOWED_HOSTS: &[&str] = &[
    "download.eclipse.org",
    "github.com",
    "objects.githubusercontent.com",
];

/// Official Eclipse JDT LS milestones index URL.
pub const OFFICIAL_MILESTONES_INDEX_URL: &str = "https://download.eclipse.org/jdtls/milestones/";

/// Metadata for a curated official Eclipse JDT LS release entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JdtlsRelease {
    pub version: &'static str,
    pub url: &'static str,
    pub requires_jdk: u32,
    pub notes: &'static str,
}

const OFFICIAL_RELEASES: &[JdtlsRelease] = &[
    JdtlsRelease {
        version: "1.45.0",
        url: "https://download.eclipse.org/jdtls/milestones/1.45.0/jdt-language-server-1.45.0-202502271238.tar.gz",
        requires_jdk: 21,
        notes: "官方里程碑归档包（未内置静态 SHA-256，下载后需自行核验归档完整性与官方来源）；需 JDK 21+ 运行语言服务器。仅适合标准 Maven/Gradle/Eclipse 工程，不支持完整 AOSP Soong/Make 索引，Android Gradle 项目可能存在 AGP 兼容限制。",
    },
    JdtlsRelease {
        version: "1.44.0",
        url: "https://download.eclipse.org/jdtls/milestones/1.44.0/jdt-language-server-1.44.0-202501221502.tar.gz",
        requires_jdk: 21,
        notes: "官方里程碑归档包（未内置静态 SHA-256，下载后需自行核验归档完整性与官方来源）；自 1.44.0 起需 JDK 21+ 运行。不支持完整 AOSP Soong/Make 工程索引，Android Gradle 项目受 AGP 同步兼容性限制。",
    },
    JdtlsRelease {
        version: "1.41.0",
        url: "https://download.eclipse.org/jdtls/milestones/1.41.0/jdt-language-server-1.41.0-202410311350.tar.gz",
        requires_jdk: 17,
        notes: "较早官方里程碑归档包（未内置静态 SHA-256）；适用于仅安装 JDK 17 的环境（1.44.0+ 需 JDK 21+）。不支持完整 AOSP Soong/Make 工程索引，Android Gradle 项目受 AGP 同步兼容性限制。",
    },
];

/// Returns curated official Eclipse JDT LS milestone entries hosted on
/// `https://download.eclipse.org/jdtls/milestones/`.
///
/// No static SHA-256 checksums are pinned; callers must surface `notes` and
/// verify downloaded archives after transfer.
pub fn official_releases() -> &'static [JdtlsRelease] {
    OFFICIAL_RELEASES
}

/// Validates a candidate Eclipse JDT LS download or redirect URL against a
/// strict HTTPS-only allowlist.
///
/// Enforces:
/// - Exact lowercase `https://` scheme and length `<= MAX_URL_LEN`
/// - Exact host match against [`ALLOWED_HOSTS`] (no suffix/subdomain tricks)
/// - No userinfo (`user:pass@` or `@`) in authority
/// - Only default HTTPS port (omitted or exact `:443`)
/// - No ASCII control chars, whitespace, backslashes, or fragments
/// - No path traversal (`.`, `..`, raw/encoded/double-encoded separators, `//`)
/// - No query redirect tricks embedding non-HTTPS, protocol-relative, or
///   off-allowlist URLs (up to two percent-decoding passes)
pub fn is_allowed_download_url(url: &str) -> bool {
    validate_url_depth(url, 0)
}

fn validate_url_depth(raw: &str, depth: u8) -> bool {
    if depth > 2 || raw.is_empty() || raw.len() > MAX_URL_LEN {
        return false;
    }
    if raw
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b' ' || b == b'\\')
    {
        return false;
    }
    if raw.contains('#') {
        return false;
    }
    let Some(after_scheme) = raw.strip_prefix("https://") else {
        return false;
    };
    let authority_end = after_scheme
        .find(['/', '?'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let rest = &after_scheme[authority_end..];
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = match authority.split_once(':') {
        None => authority,
        Some((h, port)) => {
            if port != "443" {
                return false;
            }
            h
        }
    };
    if !ALLOWED_HOSTS.contains(&host) {
        return false;
    }
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    if !validate_path(path) {
        return false;
    }
    if let Some(q) = query
        && !validate_query_tricks(q, depth)
    {
        return false;
    }
    true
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

fn has_bad_decoded_segment(bytes: &[u8]) -> bool {
    bytes.is_empty()
        || bytes == b"."
        || bytes == b".."
        || bytes
            .iter()
            .any(|&b| b < 0x20 || b == 0x7f || b == b'/' || b == b'\\')
}

fn validate_path(path: &str) -> bool {
    let Some(tail) = path.strip_prefix('/') else {
        return false;
    };
    if tail.is_empty() {
        return false;
    }
    // Allow a single trailing slash for official directory URLs such as
    // `https://download.eclipse.org/jdtls/milestones/1.45.0/`.
    let trimmed = tail.strip_suffix('/').unwrap_or(tail);
    if trimmed.is_empty() {
        return false;
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        let Some(decoded) = percent_decode_strict(segment) else {
            return false;
        };
        if has_bad_decoded_segment(&decoded) {
            return false;
        }
        // Catch double-encoded traversal or separators inside a single segment.
        if let Ok(text) = std::str::from_utf8(&decoded)
            && text.contains('%')
        {
            let Some(twice) = percent_decode_strict(text) else {
                return false;
            };
            if has_bad_decoded_segment(&twice) {
                return false;
            }
        }
    }
    true
}

fn validate_query_tricks(query: &str, depth: u8) -> bool {
    if query.is_empty() {
        return true;
    }
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        match pair.split_once('=') {
            Some((key, value)) => {
                if !validate_query_token(key, depth) || !validate_query_token(value, depth) {
                    return false;
                }
            }
            None => {
                if !validate_query_token(pair, depth) {
                    return false;
                }
            }
        }
    }
    true
}

fn validate_query_token(raw_token: &str, depth: u8) -> bool {
    let mut candidate = raw_token.to_string();
    // Decode up to two passes to catch percent-encoded and double-encoded URLs
    // or control characters hidden inside query parameters.
    for _ in 0..2 {
        let Some(bytes) = percent_decode_strict(&candidate) else {
            return false;
        };
        if bytes.iter().any(|&b| b < 0x20 || b == 0x7f) {
            return false;
        }
        let Ok(decoded) = String::from_utf8(bytes) else {
            return false;
        };
        if !check_embedded_url(&decoded, depth) {
            return false;
        }
        if decoded == candidate {
            break;
        }
        candidate = decoded;
    }
    true
}

fn check_embedded_url(value: &str, depth: u8) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("//") {
        return false;
    }
    if lower.contains("://") {
        if !trimmed.starts_with("https://") {
            return false;
        }
        return validate_url_depth(trimmed, depth + 1);
    }
    true
}

/// Returns a concise Chinese hint describing how to download an official
/// Eclipse JDT LS `.tar.gz` archive and import it offline for `arch`.
pub fn manual_download_hint(arch: &str) -> String {
    let normalized = arch.trim().to_ascii_lowercase();
    let (arch_label, config_dir) = match normalized.as_str() {
        "x86_64" | "amd64" => ("Linux x86_64", "config_linux"),
        "aarch64" | "arm64" => ("Linux aarch64", "config_linux_arm"),
        other if !other.is_empty() => (other, "config_linux"),
        _ => ("当前平台", "config_linux"),
    };
    format!(
        "请从官方 {OFFICIAL_MILESTONES_INDEX_URL} 下载 JDT LS `.tar.gz` 归档包（1.44.0+ 需 JDK 21+），未内置静态 SHA-256，请核对官方 HTTPS 来源与压缩包完整性。将 `.tar.gz` 传入目标环境（{arch_label}）后解压至独立目录（确认包含 `plugins/` 与 `{config_dir}/`），再离线导入并配置 JDK 21+ 的 `java` 路径。提示：JDT LS 不支持完整 AOSP Soong/Make 索引，Android Gradle 项目可能受 AGP 同步限制。"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_releases_are_honest_and_pass_allowlist() {
        let releases = official_releases();
        assert!(!releases.is_empty());
        assert!(releases.iter().any(|r| r.requires_jdk >= 21));
        for release in releases {
            assert!(
                release.url.starts_with(OFFICIAL_MILESTONES_INDEX_URL),
                "unexpected release origin: {}",
                release.url
            );
            assert!(
                release.url.ends_with(".tar.gz"),
                "official release must point to a .tar.gz archive, not a directory page: {}",
                release.url
            );
            assert!(
                is_allowed_download_url(release.url),
                "official release rejected by allowlist: {}",
                release.url
            );
            assert!(
                release.notes.contains("SHA-256"),
                "missing honest checksum note for {}",
                release.version
            );
            assert!(
                release.notes.contains("JDK 21+"),
                "missing JDK 21+ note for {}",
                release.version
            );
            assert!(
                release.notes.contains("AOSP") && release.notes.contains("Android Gradle"),
                "missing AOSP/Android Gradle limitation note for {}",
                release.version
            );
        }
    }

    #[test]
    fn allowlist_accepts_valid_official_and_cdn_urls() {
        let valid = [
            "https://download.eclipse.org/jdtls/milestones/1.45.0/",
            "https://download.eclipse.org/jdtls/milestones/1.44.0/jdt-language-server-1.44.0-202501221502.tar.gz",
            "https://download.eclipse.org:443/jdtls/milestones/1.41.0/jdt-language-server-1.41.0-202410311350.tar.gz",
            "https://github.com/eclipse-jdtls/eclipse.jdt.ls/releases/download/v1.44.0/jdt-language-server-1.44.0.tar.gz",
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123456/asset.tar.gz?X-Amz-Signature=abc123",
            "https://objects.githubusercontent.com/github-production-release-asset/1/asset.tar.gz?next=https%3A%2F%2Fdownload.eclipse.org%2Fjdtls%2Fmilestones%2F1.44.0%2F",
        ];
        for url in valid {
            assert!(is_allowed_download_url(url), "expected allowed: {url}");
        }
    }

    #[test]
    fn allowlist_rejects_schemes_hosts_userinfo_ports_control_chars_and_tricks() {
        let rejected = [
            "",
            // Non-HTTPS or uppercase scheme
            "http://download.eclipse.org/jdtls/milestones/1.44.0/jdt-language-server-1.44.0-202501221502.tar.gz",
            "ftp://download.eclipse.org/jdtls/milestones/1.44.0/",
            "HTTPS://download.eclipse.org/jdtls/milestones/1.44.0/",
            // Hosts outside exact allowlist
            "https://evil.example/jdtls/milestones/1.44.0/",
            "https://download.eclipse.org.evil.example/jdtls/milestones/1.44.0/",
            "https://sub.download.eclipse.org/jdtls/milestones/1.44.0/",
            "https://DOWNLOAD.ECLIPSE.ORG/jdtls/milestones/1.44.0/",
            "https://release-assets.githubusercontent.com/a/b",
            "https://github.com.evil.example/a/b",
            // Userinfo / @
            "https://user:pass@download.eclipse.org/jdtls/milestones/1.44.0/",
            "https://token@objects.githubusercontent.com/a/b",
            "https://download.eclipse.org@evil.example/jdtls/milestones/1.44.0/",
            // Non-443 ports
            "https://download.eclipse.org:80/jdtls/milestones/1.44.0/",
            "https://download.eclipse.org:8443/jdtls/milestones/1.44.0/",
            "https://objects.githubusercontent.com:444/a/b",
            "https://github.com:/a/b",
            "https://github.com:0443/a/b",
            // Control characters, whitespace, backslashes, fragments
            "https://download.eclipse.org/jdtls/milestones/1.44.0/\r\n",
            "https://download.eclipse.org/jdtls/milestones/1.44.0/\0",
            "https://download.eclipse.org/jdtls/milestones/1.44.0/file name.tar.gz",
            "https://download.eclipse.org/jdtls\\milestones/1.44.0/",
            "https://download.eclipse.org/jdtls/milestones/1.44.0/#frag",
            // Traversal / malformed paths
            "https://download.eclipse.org/",
            "https://download.eclipse.org",
            "https://download.eclipse.org/jdtls//milestones/",
            "https://download.eclipse.org/jdtls/../etc/passwd",
            "https://download.eclipse.org/jdtls/%2e%2e/etc/passwd",
            "https://download.eclipse.org/jdtls/%252e%252e/etc/passwd",
            "https://objects.githubusercontent.com/a/%2f/b",
            "https://objects.githubusercontent.com/a/%zz/b",
            // Query tricks (raw, encoded, double-encoded, protocol-relative, bare token, control chars)
            "https://objects.githubusercontent.com/a/b?redirect=https://evil.example/x.tar.gz",
            "https://objects.githubusercontent.com/a/b?redirect=http://download.eclipse.org/jdtls/milestones/",
            "https://objects.githubusercontent.com/a/b?url=https%3A%2F%2Fevil.example%2Fx.tar.gz",
            "https://objects.githubusercontent.com/a/b?url=https%253A%252F%252Fevil.example%252Fx.tar.gz",
            "https://objects.githubusercontent.com/a/b?next=//evil.example/x.tar.gz",
            "https://objects.githubusercontent.com/a/b?https://evil.example/x.tar.gz",
            "https://objects.githubusercontent.com/a/b?p=%0d%0aSet-Cookie:x",
            "https://objects.githubusercontent.com/a/b?p=https%3A%2F%2Fuser%40download.eclipse.org%2Fjdtls%2F",
            "https://objects.githubusercontent.com/a/b?p=bad%2g",
        ];
        for url in rejected {
            assert!(!is_allowed_download_url(url), "expected rejected: {url:?}");
        }
        let oversized = format!(
            "https://download.eclipse.org/jdtls/milestones/{}",
            "a".repeat(MAX_URL_LEN)
        );
        assert!(!is_allowed_download_url(&oversized));
    }

    #[test]
    fn manual_download_hint_covers_arch_offline_import_and_caveats() {
        let x64 = manual_download_hint("x86_64");
        assert!(x64.contains(".tar.gz"));
        assert!(x64.contains("download.eclipse.org/jdtls/milestones/"));
        assert!(x64.contains("config_linux"));
        assert!(x64.contains("JDK 21+"));
        assert!(x64.contains("离线导入"));
        assert!(x64.contains("AOSP"));

        let arm = manual_download_hint("aarch64");
        assert!(arm.contains("Linux aarch64"));
        assert!(arm.contains("config_linux_arm"));

        let amd = manual_download_hint("AMD64");
        assert!(amd.contains("Linux x86_64"));

        let custom = manual_download_hint("riscv64");
        assert!(custom.contains("riscv64"));
    }
}
