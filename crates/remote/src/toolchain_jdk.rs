//! Pure-Rust AOSP `prebuilts/jdk` ancestor auto-detection for remote `jdtls`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Maximum number of ancestor directories (including `start_dir`) inspected for `prebuilts/jdk`.
const MAX_ANCESTORS: usize = 6;

/// Upper bound on bytes read from a JDK `release` metadata file (32 KiB).
const MAX_RELEASE_BYTES: u64 = 32 * 1024;

/// Minimum JDK major version required by `jdtls`.
const MIN_JDTLS_JDK_MAJOR: u32 = 21;

/// Metadata for a discovered JDK or JRE directory candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JdkCandidate {
    pub path: PathBuf,
    pub major: u32,
    pub raw_version: String,
    pub supports_jdtls: bool,
    pub has_javac: bool,
}

/// Parse a JDK major version and raw version string from a `release` file or `java -version` output.
///
/// Supported formats include:
/// - `JAVA_VERSION="21.0.5"`
/// - `JAVA_VERSION="1.8.0_402"`
/// - `openjdk version "21.0.4"`
/// - `java version "25"`
pub fn parse_jdk_major(release_or_version: &str) -> Option<(u32, String)> {
    // First pass: prefer explicit `JAVA_VERSION=...` lines from a JDK `release` file.
    for line in release_or_version.lines() {
        let trimmed = line.trim();
        let trimmed = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim_start();
        if let Some(value) = trimmed.strip_prefix("JAVA_VERSION=")
            && let Some(parsed) = parse_quoted_or_bare_version(value)
        {
            return Some(parsed);
        }
    }

    // Second pass: handle `java -version` / `openjdk version "..."` lines.
    for line in release_or_version.lines() {
        if let Some(value) = extract_cli_version_quoted(line)
            && let Some(parsed) = parse_version_token(value)
        {
            return Some(parsed);
        }
    }

    None
}

/// Inspect a candidate JDK directory and return metadata if it contains a regular non-symlink `bin/java`.
///
/// Reads `release` (bounded to at most 32 KiB) when present as a regular non-symlink file.
/// Sets `supports_jdtls = has_javac && major >= 21`.
pub fn inspect_jdk_dir(dir: &Path) -> Option<JdkCandidate> {
    let bin_dir = dir.join("bin");
    if !is_regular_file(&bin_dir.join("java")) {
        return None;
    }

    let has_javac = is_regular_file(&bin_dir.join("javac"));
    let (major, raw_version) = read_release_version(&dir.join("release")).unwrap_or((0, String::new()));
    let supports_jdtls = has_javac && major >= MIN_JDTLS_JDK_MAJOR;

    Some(JdkCandidate {
        path: dir.to_path_buf(),
        major,
        raw_version,
        supports_jdtls,
        has_javac,
    })
}

/// Search up to `max_ancestors.min(6)` ancestor directories of `start_dir` for AOSP `prebuilts/jdk/*`
/// matching the current host architecture (`std::env::consts::ARCH`).
///
/// Results are sorted descending by `(supports_jdtls, has_javac, major, path)`.
pub fn find_aosp_jdks(start_dir: &Path, max_ancestors: usize) -> Vec<JdkCandidate> {
    find_aosp_jdks_for_arch(start_dir, max_ancestors, std::env::consts::ARCH)
}

/// Search up to `max_ancestors.min(6)` ancestor directories of `start_dir` for AOSP `prebuilts/jdk/*`
/// matching the provided architecture (e.g. `"x86_64"`, `"aarch64"`, `"linux-x86"`, `"linux-arm64"`).
///
/// Results are sorted descending by `(supports_jdtls, has_javac, major, path)`.
pub fn find_aosp_jdks_for_arch(
    start_dir: &Path,
    max_ancestors: usize,
    arch: &str,
) -> Vec<JdkCandidate> {
    let limit = max_ancestors.min(MAX_ANCESTORS);
    if limit == 0 {
        return Vec::new();
    }

    let arch_subdirs = aosp_arch_subdirs(arch);
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();

    for ancestor in start_dir.ancestors().take(limit) {
        let jdk_root = ancestor.join("prebuilts").join("jdk");
        let Ok(entries) = fs::read_dir(&jdk_root) else {
            continue;
        };

        for entry in entries.flatten() {
            let entry_path = entry.path();
            if !is_real_dir(&entry_path) {
                continue;
            }

            for subdir in arch_subdirs {
                let candidate_dir = entry_path.join(subdir);
                if let Some(candidate) = inspect_jdk_dir(&candidate_dir)
                    && seen.insert(candidate.path.clone())
                {
                    candidates.push(candidate);
                }
            }

            if let Some(candidate) = inspect_jdk_dir(&entry_path)
                && seen.insert(candidate.path.clone())
            {
                candidates.push(candidate);
            }
        }
    }

    candidates.sort_by(|a, b| {
        (b.supports_jdtls, b.has_javac, b.major, &b.path)
            .cmp(&(a.supports_jdtls, a.has_javac, a.major, &a.path))
    });

    candidates
}

/// Return a concise Chinese hint describing which JDK was selected or why no `jdtls`-capable JDK was found.
pub fn best_jdk_message(candidates: &[JdkCandidate]) -> String {
    let Some(best) = candidates
        .iter()
        .max_by(|a, b| {
            (a.supports_jdtls, a.has_javac, a.major, &a.path)
                .cmp(&(b.supports_jdtls, b.has_javac, b.major, &b.path))
        })
    else {
        return "未在祖先目录的 prebuilts/jdk 中检测到可用 JDK；jdtls 需要 JDK 21+（含 javac）"
            .to_string();
    };

    if best.supports_jdtls {
        let label = format_runtime_label("JDK", best.major, &best.raw_version);
        return format!("已选择 {label}（{}），支持 jdtls", best.path.display());
    }

    if !best.has_javac {
        let label = format_runtime_label("JRE", best.major, &best.raw_version);
        return format!(
            "仅检测到 {label}（{}，缺少 javac），无法用于 jdtls；请提供含 javac 的 JDK 21+",
            best.path.display()
        );
    }

    if best.major == 0 {
        return format!(
            "检测到未知版本的 JDK（{}），无法确认是否满足 jdtls 要求的 JDK 21+",
            best.path.display()
        );
    }

    let label = format_runtime_label("JDK", best.major, &best.raw_version);
    format!(
        "仅检测到 {label}（{}），低于 jdtls 要求的 JDK 21+",
        best.path.display()
    )
}

fn format_runtime_label(kind: &str, major: u32, raw_version: &str) -> String {
    if major == 0 {
        return format!("未知版本 {kind}");
    }
    if raw_version.is_empty() {
        format!("{kind} {major}")
    } else {
        format!("{kind} {major} ({raw_version})")
    }
}

fn aosp_arch_subdirs(arch: &str) -> &'static [&'static str] {
    match arch.to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" | "linux-x86" => &["linux-x86"],
        "aarch64" | "arm64" | "linux-arm64" => &["linux-arm64"],
        _ => &[],
    }
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false)
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_dir())
        .unwrap_or(false)
}

fn read_release_version(path: &Path) -> Option<(u32, String)> {
    if !is_regular_file(path) {
        return None;
    }

    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_RELEASE_BYTES).read_to_end(&mut buf).ok()?;
    let content = String::from_utf8_lossy(&buf);
    parse_jdk_major(&content)
}

fn parse_quoted_or_bare_version(raw: &str) -> Option<(u32, String)> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let (value, _) = rest.split_once('"')?;
        return parse_version_token(value);
    }
    if let Some(rest) = trimmed.strip_prefix('\'') {
        let (value, _) = rest.split_once('\'')?;
        return parse_version_token(value);
    }
    let token = trimmed.split_ascii_whitespace().next()?;
    parse_version_token(token)
}

fn extract_cli_version_quoted(line: &str) -> Option<&str> {
    let lower = line.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let needle = "version";
    let mut offset = 0;

    while let Some(rel) = lower[offset..].find(needle) {
        let start = offset + rel;
        let end = start + needle.len();
        offset = end;

        // Require `version` to be a standalone word.
        let prev_ok = start == 0 || bytes[start - 1].is_ascii_whitespace();
        let after = &line[end..];
        if !prev_ok || !after.starts_with(|c: char| c.is_ascii_whitespace()) {
            continue;
        }

        let after_ws = after.trim_start();
        if let Some(rest) = after_ws.strip_prefix('"')
            && let Some((quoted, _)) = rest.split_once('"')
        {
            return Some(quoted);
        }
    }

    None
}

fn parse_version_token(raw: &str) -> Option<(u32, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (first_str, rest) = take_ascii_digits(trimmed);
    if first_str.is_empty() {
        return None;
    }

    let first = first_str.parse::<u32>().ok()?;
    let major = if first == 1 {
        let after_dot = rest.strip_prefix('.')?;
        let (minor_str, after_minor) = take_ascii_digits(after_dot);
        if minor_str.is_empty() || !has_valid_version_suffix(after_minor) {
            return None;
        }
        minor_str.parse::<u32>().ok()?
    } else {
        if !has_valid_version_suffix(rest) {
            return None;
        }
        first
    };

    if major == 0 {
        return None;
    }

    Some((major, trimmed.to_string()))
}

fn has_valid_version_suffix(rest: &str) -> bool {
    match rest.as_bytes().first() {
        None => true,
        Some(b) => matches!(*b, b'.' | b'_' | b'-' | b'+'),
    }
}

fn take_ascii_digits(s: &str) -> (&str, &str) {
    let len = s.bytes().take_while(u8::is_ascii_digit).count();
    s.split_at(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "forgeterm_toolchain_jdk_{label}_{}_{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_fake_jdk(root: &Path, with_javac: bool, release_content: Option<&str>) {
        let bin = root.join("bin");
        fs::create_dir_all(&bin).expect("create bin dir");
        fs::write(bin.join("java"), b"#!/bin/sh\n").expect("write java");
        if with_javac {
            fs::write(bin.join("javac"), b"#!/bin/sh\n").expect("write javac");
        }
        if let Some(content) = release_content {
            fs::write(root.join("release"), content).expect("write release");
        }
    }

    #[test]
    fn parse_jdk_major_handles_release_and_cli_formats() {
        let cases = [
            ("JAVA_VERSION=\"21.0.5\"", (21, "21.0.5")),
            ("JAVA_VERSION=\"1.8.0_402\"", (8, "1.8.0_402")),
            ("openjdk version \"21.0.4\"", (21, "21.0.4")),
            ("java version \"25\"", (25, "25")),
            (
                "IMPLEMENTOR=\"Eclipse Adoptium\"\r\nJAVA_VERSION_DATE=\"2024-10-15\"\r\nJAVA_VERSION=\"21.0.5\"\r\n",
                (21, "21.0.5"),
            ),
            (
                "openjdk version \"17.0.12\" 2024-07-16\nOpenJDK Runtime Environment (build 17.0.12+7)",
                (17, "17.0.12"),
            ),
            ("java version \"1.7.0_80\"", (7, "1.7.0_80")),
            ("JAVA_VERSION=\"25-ea\"", (25, "25-ea")),
            ("JAVA_VERSION='11.0.24'", (11, "11.0.24")),
            ("JAVA_VERSION=21.0.6", (21, "21.0.6")),
            ("export JAVA_VERSION=\"21.0.7\"", (21, "21.0.7")),
        ];

        for (input, (major, raw)) in cases {
            assert_eq!(
                parse_jdk_major(input),
                Some((major, raw.to_string())),
                "input: {input:?}"
            );
        }
    }

    #[test]
    fn parse_jdk_major_rejects_invalid_inputs() {
        let invalid = [
            "",
            "   \n\t  ",
            "JAVA_VERSION=\"\"",
            "JAVA_VERSION=\"abc\"",
            "JAVA_VERSION=\"0\"",
            "JAVA_VERSION=\"1\"",
            "JAVA_VERSION=\"1.0.0\"",
            "JAVA_VERSION=\"21abc\"",
            "JAVA_VERSION=\"1.8abc\"",
            "JAVA_VERSION_DATE=\"2024-10-15\"",
            "my_version \"21.0.4\"",
            "openjdk version 21.0.4",
            "openjdk version \"99999999999999999999\"",
        ];

        for input in invalid {
            assert_eq!(parse_jdk_major(input), None, "input: {input:?}");
        }
    }

    #[test]
    fn inspect_jdk_dir_checks_java_javac_and_release() {
        let tmp = TempDir::new("inspect");

        let jdk21 = tmp.path().join("jdk21");
        make_fake_jdk(&jdk21, true, Some("JAVA_VERSION=\"21.0.5\"\n"));
        assert_eq!(
            inspect_jdk_dir(&jdk21),
            Some(JdkCandidate {
                path: jdk21.clone(),
                major: 21,
                raw_version: "21.0.5".to_string(),
                supports_jdtls: true,
                has_javac: true,
            })
        );

        let jdk17 = tmp.path().join("jdk17");
        make_fake_jdk(&jdk17, true, Some("JAVA_VERSION=\"17.0.11\"\n"));
        assert_eq!(
            inspect_jdk_dir(&jdk17),
            Some(JdkCandidate {
                path: jdk17,
                major: 17,
                raw_version: "17.0.11".to_string(),
                supports_jdtls: false,
                has_javac: true,
            })
        );

        let jre21 = tmp.path().join("jre21");
        make_fake_jdk(&jre21, false, Some("JAVA_VERSION=\"21.0.5\"\n"));
        assert_eq!(
            inspect_jdk_dir(&jre21),
            Some(JdkCandidate {
                path: jre21,
                major: 21,
                raw_version: "21.0.5".to_string(),
                supports_jdtls: false,
                has_javac: false,
            })
        );

        let no_release = tmp.path().join("no_release");
        make_fake_jdk(&no_release, true, None);
        assert_eq!(
            inspect_jdk_dir(&no_release),
            Some(JdkCandidate {
                path: no_release,
                major: 0,
                raw_version: String::new(),
                supports_jdtls: false,
                has_javac: true,
            })
        );

        let missing_java = tmp.path().join("missing_java");
        fs::create_dir_all(missing_java.join("bin")).expect("create bin");
        assert_eq!(inspect_jdk_dir(&missing_java), None);
    }

    #[test]
    fn inspect_jdk_dir_bounds_release_read_to_32_kib() {
        let tmp = TempDir::new("bounded_release");
        let jdk = tmp.path().join("jdk_large_release");

        // Place JAVA_VERSION past the 32 KiB boundary so it must not be read.
        let mut large = "IMPLEMENTOR=\"test\"\n".to_string();
        while (large.len() as u64) < MAX_RELEASE_BYTES + 128 {
            large.push_str("PADDING=\"0123456789abcdef0123456789abcdef\"\n");
        }
        large.push_str("JAVA_VERSION=\"21.0.5\"\n");

        make_fake_jdk(&jdk, true, Some(&large));
        let candidate = inspect_jdk_dir(&jdk).expect("candidate should still exist");
        assert_eq!(candidate.major, 0);
        assert_eq!(candidate.raw_version, "");
        assert!(!candidate.supports_jdtls);
        assert!(candidate.has_javac);
    }

    #[cfg(unix)]
    #[test]
    fn inspect_jdk_dir_rejects_symlink_java() {
        use std::os::unix::fs::symlink;

        let tmp = TempDir::new("symlink_java");
        let target = tmp.path().join("real_java");
        fs::write(&target, b"#!/bin/sh\n").expect("write target");

        let jdk = tmp.path().join("jdk_symlink");
        fs::create_dir_all(jdk.join("bin")).expect("create bin");
        symlink(&target, jdk.join("bin/java")).expect("create symlink");
        fs::write(jdk.join("release"), "JAVA_VERSION=\"21.0.5\"\n").expect("write release");

        assert_eq!(inspect_jdk_dir(&jdk), None);
    }

    #[cfg(windows)]
    #[test]
    fn inspect_jdk_dir_rejects_symlink_java_if_permitted() {
        let tmp = TempDir::new("symlink_java_win");
        let target = tmp.path().join("real_java");
        fs::write(&target, b"dummy").expect("write target");

        let jdk = tmp.path().join("jdk_symlink");
        fs::create_dir_all(jdk.join("bin")).expect("create bin");
        if std::os::windows::fs::symlink_file(&target, jdk.join("bin/java")).is_ok() {
            fs::write(jdk.join("release"), "JAVA_VERSION=\"21.0.5\"\n").expect("write release");
            assert_eq!(inspect_jdk_dir(&jdk), None);
        }
    }

    #[test]
    fn find_aosp_jdks_for_arch_walks_ancestors_and_sorts() {
        let tmp = TempDir::new("find_arch");
        let aosp_root = tmp.path().join("aosp");
        let start = aosp_root.join("frameworks").join("base").join("core");
        fs::create_dir_all(&start).expect("create start dir");

        let jdk8 = aosp_root.join("prebuilts/jdk/jdk8/linux-x86");
        let jdk17 = aosp_root.join("prebuilts/jdk/jdk17/linux-x86");
        let jdk21_x86 = aosp_root.join("prebuilts/jdk/jdk21/linux-x86");
        let jdk25_arm = aosp_root.join("prebuilts/jdk/jdk25/linux-arm64");
        let jre21_x86 = aosp_root.join("prebuilts/jdk/jre21/linux-x86");
        let direct_jdk23 = aosp_root.join("prebuilts/jdk/direct-jdk23");

        make_fake_jdk(&jdk8, true, Some("JAVA_VERSION=\"1.8.0_402\"\n"));
        make_fake_jdk(&jdk17, true, Some("JAVA_VERSION=\"17.0.10\"\n"));
        make_fake_jdk(&jdk21_x86, true, Some("JAVA_VERSION=\"21.0.5\"\n"));
        make_fake_jdk(&jdk25_arm, true, Some("JAVA_VERSION=\"25\"\n"));
        make_fake_jdk(&jre21_x86, false, Some("JAVA_VERSION=\"21.0.4\"\n"));
        make_fake_jdk(&direct_jdk23, true, Some("JAVA_VERSION=\"23.0.1\"\n"));

        let x86 = find_aosp_jdks_for_arch(&start, 6, "x86_64");
        let x86_paths: Vec<&Path> = x86.iter().map(|c| c.path.as_path()).collect();
        assert_eq!(
            x86_paths,
            vec![
                direct_jdk23.as_path(),
                jdk21_x86.as_path(),
                jdk17.as_path(),
                jdk8.as_path(),
                jre21_x86.as_path(),
            ]
        );

        let arm = find_aosp_jdks_for_arch(&start, 6, "aarch64");
        let arm_paths: Vec<&Path> = arm.iter().map(|c| c.path.as_path()).collect();
        assert_eq!(arm_paths, vec![jdk25_arm.as_path(), direct_jdk23.as_path()]);
    }

    #[test]
    fn find_aosp_jdks_respects_max_ancestors_cap_of_6() {
        let tmp = TempDir::new("max_ancestors");
        let root = tmp.path();
        let jdk21 = root.join("prebuilts/jdk/jdk21/linux-x86");
        make_fake_jdk(&jdk21, true, Some("JAVA_VERSION=\"21.0.5\"\n"));

        // 5 levels below root => root is the 6th ancestor (index 5, included by cap 6).
        let depth5 = root.join("d1/d2/d3/d4/d5");
        fs::create_dir_all(&depth5).expect("create depth5");
        assert_eq!(find_aosp_jdks_for_arch(&depth5, 20, "x86_64").len(), 1);
        assert_eq!(find_aosp_jdks_for_arch(&depth5, 5, "x86_64").len(), 0);
        assert_eq!(find_aosp_jdks_for_arch(&depth5, 0, "x86_64").len(), 0);

        // 6 levels below root => root is the 7th ancestor (excluded by cap 6).
        let depth6 = depth5.join("d6");
        fs::create_dir_all(&depth6).expect("create depth6");
        assert!(find_aosp_jdks_for_arch(&depth6, 20, "x86_64").is_empty());
    }

    #[test]
    fn best_jdk_message_covers_all_outcomes() {
        assert!(best_jdk_message(&[]).contains("JDK 21+"));

        let jdk21 = JdkCandidate {
            path: PathBuf::from("/aosp/prebuilts/jdk/jdk21/linux-x86"),
            major: 21,
            raw_version: "21.0.5".to_string(),
            supports_jdtls: true,
            has_javac: true,
        };
        let jdk17 = JdkCandidate {
            path: PathBuf::from("/aosp/prebuilts/jdk/jdk17/linux-x86"),
            major: 17,
            raw_version: "17.0.11".to_string(),
            supports_jdtls: false,
            has_javac: true,
        };
        let jre21 = JdkCandidate {
            path: PathBuf::from("/aosp/prebuilts/jdk/jre21/linux-x86"),
            major: 21,
            raw_version: "21.0.4".to_string(),
            supports_jdtls: false,
            has_javac: false,
        };
        let unknown_jdk = JdkCandidate {
            path: PathBuf::from("/aosp/prebuilts/jdk/custom"),
            major: 0,
            raw_version: String::new(),
            supports_jdtls: false,
            has_javac: true,
        };

        let ok_msg = best_jdk_message(&[jdk17.clone(), jdk21.clone()]);
        assert!(ok_msg.contains("JDK 21 (21.0.5)"));
        assert!(ok_msg.contains("支持 jdtls"));

        let old_msg = best_jdk_message(&[jre21.clone(), jdk17]);
        assert!(old_msg.contains("JDK 17 (17.0.11)"));
        assert!(old_msg.contains("低于 jdtls 要求的 JDK 21+"));

        let jre_msg = best_jdk_message(&[jre21]);
        assert!(jre_msg.contains("JRE 21 (21.0.4)"));
        assert!(jre_msg.contains("缺少 javac"));

        let unknown_msg = best_jdk_message(&[unknown_jdk]);
        assert!(unknown_msg.contains("未知版本"));
        assert!(unknown_msg.contains("JDK 21+"));
    }
}
