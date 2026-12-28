//! Pure-Rust Linux `glibc` version parsing and compatibility checks for remote `clangd`.

use std::fmt;

/// Parsed GNU C Library (`glibc`) `MAJOR.MINOR` version.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GlibcVersion {
    pub major: u32,
    pub minor: u32,
}

impl GlibcVersion {
    pub const fn new(major: u32, minor: u32) -> Self {
        Self { major, minor }
    }

    pub const fn is_at_least(self, major: u32, minor: u32) -> bool {
        self.major > major || (self.major == major && self.minor >= minor)
    }
}

impl fmt::Display for GlibcVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// Compatibility verdict comparing a server's `glibc` against a binary's requirement.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GlibcCompat {
    Compatible,
    TooOld {
        server: GlibcVersion,
        required: GlibcVersion,
    },
    Unknown,
}

/// Parse the output of `ldd --version` for GNU `glibc` hosts.
///
/// Returns `None` for `musl` (e.g. Alpine), non-glibc tools, or truncated/malformed input.
pub fn parse_ldd_version(output: &str) -> Option<GlibcVersion> {
    let line = output.lines().map(str::trim).find(|l| !l.is_empty())?;
    if line.to_ascii_lowercase().contains("musl") {
        return None;
    }

    let after_ldd = line.strip_prefix("ldd")?;
    if !after_ldd.starts_with(|c: char| c.is_ascii_whitespace() || c == '(') {
        return None;
    }

    let inner_and_after = after_ldd.trim_start().strip_prefix('(')?;
    let (flavor, after_paren) = inner_and_after.split_once(')')?;
    let flavor_lower = flavor.to_ascii_lowercase();
    if !flavor_lower.contains("glibc") && !flavor_lower.contains("gnu libc") {
        return None;
    }

    let version_token = after_paren.split_ascii_whitespace().next()?;
    parse_strict_major_minor(version_token)
}

/// Extract the highest `GLIBC_<major>.<minor>` symbol version mentioned in stderr output.
///
/// Handles dynamic loader diagnostics such as:
/// `/lib/x86_64-linux-gnu/libc.so.6: version 'GLIBC_2.29' not found`.
pub fn parse_missing_glibc_symbol(stderr: &str) -> Option<GlibcVersion> {
    const PREFIX: &str = "GLIBC_";
    let bytes = stderr.as_bytes();
    let mut highest: Option<GlibcVersion> = None;
    let mut offset = 0;

    while let Some(rel) = stderr[offset..].find(PREFIX) {
        let start = offset + rel;
        let after_prefix = start + PREFIX.len();
        offset = after_prefix;

        if start > 0 {
            let prev = bytes[start - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                continue;
            }
        }

        if let Some(version) = parse_version_prefix(&stderr[after_prefix..]) {
            highest = Some(highest.map_or(version, |current| current.max(version)));
        }
    }

    highest
}

/// Compare the remote server's `glibc` version with the version required by `clangd`.
pub fn check_clangd_glibc_compat(
    server: Option<GlibcVersion>,
    required: Option<GlibcVersion>,
) -> GlibcCompat {
    match (server, required) {
        (Some(server), Some(required)) if server >= required => GlibcCompat::Compatible,
        (Some(server), Some(required)) => GlibcCompat::TooOld { server, required },
        _ => GlibcCompat::Unknown,
    }
}

/// Return a concise Chinese `clangd` deployment hint for common Linux `glibc` baselines.
pub fn recommended_clangd_hint(server: Option<GlibcVersion>) -> &'static str {
    match server {
        None => "未检测到 glibc（可能是 musl/Alpine 或受限环境）；请优先使用服务器自带 clangd、静态链接版本，或确认运行库兼容性",
        Some(v) if v < GlibcVersion::new(2, 27) => {
            "服务器 glibc 低于 2.27（如 CentOS 7 / 旧构建机）；建议使用系统包管理/SCL/预装工具链中的 clangd，或在旧基线环境中编译的静态/低依赖版本"
        }
        Some(v) if v <= GlibcVersion::new(2, 30) => {
            "服务器 glibc 在 2.27–2.30 之间（如 Ubuntu 18.04 / Debian 10）；建议使用对应旧基线构建的 clangd（避免直接上传依赖 glibc 2.31+ 的新版官方包）"
        }
        Some(_) => {
            "服务器 glibc >= 2.31（如 Ubuntu 20.04+ / 现代 Linux）；通常可直接使用较新版本的官方预编译 clangd"
        }
    }
}

/// Probe the local Linux host's `glibc` version by running `ldd --version`.
///
/// Always returns `None` on non-Linux platforms, on `musl` hosts, or on timeout/error.
pub fn probe_linux_glibc() -> Option<GlibcVersion> {
    #[cfg(target_os = "linux")]
    {
        probe_linux_glibc_inner()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
fn probe_linux_glibc_inner() -> Option<GlibcVersion> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const MAX_OUTPUT_BYTES: u64 = 4096;
    const TIMEOUT: Duration = Duration::from_secs(2);
    const POLL_INTERVAL: Duration = Duration::from_millis(10);
    const DRAIN_GRACE: Duration = Duration::from_millis(200);

    let mut child = Command::new("ldd")
        .arg("--version")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;

    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;

    let (stdout_tx, stdout_rx) = mpsc::sync_channel(1);
    let (stderr_tx, stderr_rx) = mpsc::sync_channel(1);

    let read_pipe = |pipe: Box<dyn Read + Send>, tx: mpsc::SyncSender<Vec<u8>>| {
        thread::Builder::new().spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_OUTPUT_BYTES).read_to_end(&mut buf);
            let _ = tx.send(buf);
        })
    };

    if read_pipe(Box::new(stdout), stdout_tx).is_err()
        || read_pipe(Box::new(stderr), stderr_tx).is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }

    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }

    let drain_wait = deadline
        .saturating_duration_since(Instant::now())
        .max(DRAIN_GRACE);
    let out_bytes = stdout_rx.recv_timeout(drain_wait).unwrap_or_default();
    let out_text = String::from_utf8_lossy(&out_bytes);
    if let Some(version) = parse_ldd_version(&out_text) {
        return Some(version);
    }

    let err_wait = deadline
        .saturating_duration_since(Instant::now())
        .max(DRAIN_GRACE);
    let err_bytes = stderr_rx.recv_timeout(err_wait).unwrap_or_default();
    let err_text = String::from_utf8_lossy(&err_bytes);
    parse_ldd_version(&err_text)
}

fn parse_strict_major_minor(token: &str) -> Option<GlibcVersion> {
    let (major_str, minor_str) = token.split_once('.')?;
    if major_str.is_empty()
        || minor_str.is_empty()
        || !major_str.bytes().all(|b| b.is_ascii_digit())
        || !minor_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let major = major_str.parse::<u32>().ok()?;
    let minor = minor_str.parse::<u32>().ok()?;
    Some(GlibcVersion { major, minor })
}

fn take_ascii_digits(s: &str) -> (&str, &str) {
    let len = s.bytes().take_while(u8::is_ascii_digit).count();
    s.split_at(len)
}

fn parse_version_prefix(s: &str) -> Option<GlibcVersion> {
    let (major_str, rest) = take_ascii_digits(s);
    if major_str.is_empty() {
        return None;
    }
    let rest = rest.strip_prefix('.')?;
    let (minor_str, mut rest) = take_ascii_digits(rest);
    if minor_str.is_empty() {
        return None;
    }
    while let Some(after_dot) = rest.strip_prefix('.') {
        let (patch_str, after_patch) = take_ascii_digits(after_dot);
        if patch_str.is_empty() {
            break;
        }
        rest = after_patch;
    }
    if rest
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return None;
    }
    let major = major_str.parse::<u32>().ok()?;
    let minor = minor_str.parse::<u32>().ok()?;
    Some(GlibcVersion { major, minor })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_display_ordering_and_is_at_least() {
        let v2_9 = GlibcVersion::new(2, 9);
        let v2_17 = GlibcVersion::new(2, 17);
        let v2_35 = GlibcVersion::new(2, 35);
        let v3_0 = GlibcVersion::new(3, 0);

        assert_eq!(v2_35.to_string(), "2.35");
        assert!(v2_9 < v2_17);
        assert!(v2_17 < v2_35);
        assert!(v2_35 < v3_0);

        assert!(v2_35.is_at_least(2, 35));
        assert!(v2_35.is_at_least(2, 31));
        assert!(v2_35.is_at_least(1, 99));
        assert!(!v2_35.is_at_least(2, 36));
        assert!(!v2_35.is_at_least(3, 0));
    }

    #[test]
    fn parse_ldd_version_common_distros() {
        let cases = [
            (
                "ldd (Ubuntu GLIBC 2.35-0ubuntu3.8) 2.35\nCopyright (C) 2022 Free Software Foundation, Inc.",
                GlibcVersion::new(2, 35),
            ),
            (
                "ldd (Debian GLIBC 2.36-9+deb12u7) 2.36\r\nCopyright (C) 2022 Free Software Foundation, Inc.\r\n",
                GlibcVersion::new(2, 36),
            ),
            (
                "ldd (GNU libc) 2.17\nCopyright (C) 2012 Free Software Foundation, Inc.",
                GlibcVersion::new(2, 17),
            ),
            (
                "ldd (GNU libc) 2.39\nCopyright (C) 2024 Free Software Foundation, Inc.",
                GlibcVersion::new(2, 39),
            ),
            (
                "\n  ldd (EGLIBC 2.19-0ubuntu6.15) 2.19  \n",
                GlibcVersion::new(2, 19),
            ),
            (
                "ldd(GNU libc) 2.31",
                GlibcVersion::new(2, 31),
            ),
        ];

        for (input, expected) in cases {
            assert_eq!(parse_ldd_version(input), Some(expected), "input: {input:?}");
        }
    }

    #[test]
    fn parse_ldd_version_rejects_musl_and_malformed_inputs() {
        let invalid = [
            "",
            "   \n\t\r\n",
            "musl libc (x86_64)\nVersion 1.2.4\nDynamic Program Loader",
            "ldd (musl libc) 1.2.4",
            "ldd (Ubuntu GLIBC 2.35-0ubuntu3.8)",
            "ldd (Ubuntu GLIBC 2.35-0ubuntu3.8",
            "ldd (GNU libc) ",
            "ldd (GNU libc) 2",
            "ldd (GNU libc) 2.",
            "ldd (GNU libc) .35",
            "ldd (GNU libc) +2.35",
            "ldd (GNU libc) 2.+35",
            "ldd (GNU libc) 2.35.1",
            "ldd (GNU libc) 2.35abc",
            "ldd (GNU libc) abc",
            "ldd (BSD libc) 2.35",
            "ldd_custom (GNU libc) 2.35",
            "ldd (GNU libc) 99999999999999999999.1",
            "not ldd output at all",
        ];

        for input in invalid {
            assert_eq!(parse_ldd_version(input), None, "input: {input:?}");
        }
    }

    #[test]
    fn parse_missing_glibc_symbol_single_and_multiple() {
        assert_eq!(
            parse_missing_glibc_symbol(
                "/lib/x86_64-linux-gnu/libc.so.6: version 'GLIBC_2.29' not found (required by ./clangd)"
            ),
            Some(GlibcVersion::new(2, 29))
        );
        assert_eq!(
            parse_missing_glibc_symbol(
                "/lib64/libc.so.6: version `GLIBC_2.28' not found (required by /tmp/clangd)"
            ),
            Some(GlibcVersion::new(2, 28))
        );
        assert_eq!(
            parse_missing_glibc_symbol(
                "clangd: /lib64/libc.so.6: version `GLIBC_2.9' not found\n\
                 clangd: /lib64/libc.so.6: version `GLIBC_2.34' not found\n\
                 clangd: /lib64/libc.so.6: version `GLIBC_2.29' not found\n\
                 clangd: /lib64/libstdc++.so.6: version `GLIBCXX_3.4.30' not found"
            ),
            Some(GlibcVersion::new(2, 34))
        );
        assert_eq!(
            parse_missing_glibc_symbol("version 'GLIBC_2.3.4' not found"),
            Some(GlibcVersion::new(2, 3))
        );
        assert_eq!(
            parse_missing_glibc_symbol("Binary requires GLIBC_2.32."),
            Some(GlibcVersion::new(2, 32))
        );
    }

    #[test]
    fn parse_missing_glibc_symbol_ignores_invalid_tokens() {
        let invalid = [
            "",
            "no glibc errors here",
            "version 'GLIBCXX_3.4.30' not found",
            "version 'GLIBC_PRIVATE' not found",
            "version 'GLIBC_2.' not found",
            "version 'GLIBC_2' not found",
            "version 'GLIBC_2.29abc' not found",
            "version 'MY_GLIBC_2.35' not found",
            "version 'GLIBC_99999999999999999999.1' not found",
        ];

        for input in invalid {
            assert_eq!(parse_missing_glibc_symbol(input), None, "input: {input:?}");
        }
    }

    #[test]
    fn check_compat_all_cases() {
        let v2_17 = GlibcVersion::new(2, 17);
        let v2_29 = GlibcVersion::new(2, 29);
        let v2_35 = GlibcVersion::new(2, 35);

        assert_eq!(
            check_clangd_glibc_compat(Some(v2_35), Some(v2_29)),
            GlibcCompat::Compatible
        );
        assert_eq!(
            check_clangd_glibc_compat(Some(v2_29), Some(v2_29)),
            GlibcCompat::Compatible
        );
        assert_eq!(
            check_clangd_glibc_compat(Some(v2_17), Some(v2_29)),
            GlibcCompat::TooOld {
                server: v2_17,
                required: v2_29,
            }
        );
        assert_eq!(
            check_clangd_glibc_compat(None, Some(v2_29)),
            GlibcCompat::Unknown
        );
        assert_eq!(
            check_clangd_glibc_compat(Some(v2_35), None),
            GlibcCompat::Unknown
        );
        assert_eq!(check_clangd_glibc_compat(None, None), GlibcCompat::Unknown);
    }

    #[test]
    fn recommended_hints_cover_all_baselines() {
        let old = recommended_clangd_hint(Some(GlibcVersion::new(2, 17)));
        let old_edge = recommended_clangd_hint(Some(GlibcVersion::new(2, 26)));
        let mid_low = recommended_clangd_hint(Some(GlibcVersion::new(2, 27)));
        let mid_high = recommended_clangd_hint(Some(GlibcVersion::new(2, 30)));
        let modern = recommended_clangd_hint(Some(GlibcVersion::new(2, 31)));
        let newer = recommended_clangd_hint(Some(GlibcVersion::new(2, 39)));
        let unknown = recommended_clangd_hint(None);

        assert_eq!(old, old_edge);
        assert_eq!(mid_low, mid_high);
        assert_eq!(modern, newer);
        assert!(old.contains("CentOS 7"));
        assert!(mid_low.contains("Ubuntu 18.04"));
        assert!(modern.contains("Ubuntu 20.04+"));
        assert!(unknown.contains("musl"));
    }

    #[test]
    fn probe_returns_none_on_non_linux() {
        #[cfg(not(target_os = "linux"))]
        assert_eq!(probe_linux_glibc(), None);
    }
}
