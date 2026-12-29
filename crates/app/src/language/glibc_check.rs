//! Pre-deployment `glibc` compatibility check combining remote `ldd --version`
//! parsing with curated `clangd` release selection.
//! Pure logic only (no network, SSH, or filesystem I/O).

use forge_remote::toolchain_glibc::{
    GlibcCompat, GlibcVersion, check_clangd_glibc_compat, parse_ldd_version,
    recommended_clangd_hint,
};

use super::clangd_download::{AARCH64_MANUAL_NOTE, CENTOS7_GLIBC_NOTE, recommend_release};

const AOSP_REUSE_GUIDANCE: &str =
    "可优先复用项目自带的 AOSP prebuilts/clang 或系统工具链中的 clangd，也可改用针对低版本 glibc 构建或静态链接的版本";

/// Compatibility verdict severity for deploying a `clangd` bundle to a remote host.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PreflightLevel {
    Ok,
    Warn,
    Block,
}

/// Structured result shown before downloading or uploading a `clangd` bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreflightResult {
    pub level: PreflightLevel,
    pub headline: String,
    pub detail: String,
    pub recommended_version: Option<&'static str>,
}

fn is_aarch64_arch(arch: &str) -> bool {
    matches!(
        arch.trim().to_ascii_lowercase().as_str(),
        "aarch64" | "arm64"
    )
}

fn looks_like_musl(raw: Option<&str>) -> bool {
    raw.is_some_and(|text| text.to_ascii_lowercase().contains("musl"))
}

/// Evaluates whether a `clangd` bundle can be deployed to a Linux remote host.
///
/// - `server_glibc_raw`: raw `ldd --version` output captured from the remote host.
/// - `target_arch`: normalized or aliased remote CPU architecture (e.g. `x86_64`, `amd64`, `aarch64`, `arm64`).
/// - `bundle_min_glibc`: optional `(major, minor)` minimum `glibc` requirement of the bundle being deployed.
///   When `None`, falls back to the newest curated official release's requirement for `target_arch`.
pub fn preflight_clangd_deploy(
    server_glibc_raw: Option<&str>,
    target_arch: &str,
    bundle_min_glibc: Option<(u32, u32)>,
) -> PreflightResult {
    let server = server_glibc_raw.and_then(parse_ldd_version);
    let server_tuple = server.map(|v| (v.major, v.minor));
    let recommended = recommend_release(target_arch, server_tuple);
    let official_for_arch = recommend_release(target_arch, None);
    let is_aarch64 = is_aarch64_arch(target_arch);

    let Some(server_ver) = server else {
        let headline = if looks_like_musl(server_glibc_raw) {
            "未检测到 glibc（疑似 Alpine/musl），无法确认兼容性".to_string()
        } else {
            "未检测到服务器 glibc 版本，无法确认兼容性".to_string()
        };
        let mut detail_parts = vec![recommended_clangd_hint(None).to_string()];
        if let Some((maj, min)) = bundle_min_glibc {
            detail_parts.push(format!("目标包最低要求 glibc {maj}.{min}；部署前请确认运行库兼容。"));
        } else if let Some(spec) = official_for_arch {
            detail_parts.push(format!(
                "官方推荐包 clangd {}（{}）要求 glibc >= {}.{}，请确认目标主机满足要求或改用静态/自带工具链。",
                spec.version, spec.arch, spec.min_glibc.0, spec.min_glibc.1
            ));
        }
        if is_aarch64 {
            detail_parts.push(AARCH64_MANUAL_NOTE.to_string());
        }
        return PreflightResult {
            level: PreflightLevel::Warn,
            headline,
            detail: detail_parts.join("\n"),
            recommended_version: recommended.map(|spec| spec.version),
        };
    };

    let required = bundle_min_glibc
        .map(|(maj, min)| GlibcVersion::new(maj, min))
        .or_else(|| official_for_arch.map(|spec| GlibcVersion::new(spec.min_glibc.0, spec.min_glibc.1)));

    match check_clangd_glibc_compat(Some(server_ver), required) {
        GlibcCompat::TooOld {
            server: srv,
            required: req,
        } => {
            let source_label = if bundle_min_glibc.is_some() {
                "目标包要求"
            } else {
                "官方包要求"
            };
            let headline = format!("glibc 不兼容：服务器 {srv} < {source_label} {req}");
            let mut detail_parts = vec![
                format!("检测到服务器 glibc {srv}，低于{source_label}的 glibc {req}，直接部署会因缺少符号无法启动。"),
                AOSP_REUSE_GUIDANCE.to_string(),
            ];
            if srv < GlibcVersion::new(2, 18) {
                detail_parts.push(CENTOS7_GLIBC_NOTE.to_string());
            }
            if let Some(spec) = recommended {
                detail_parts.push(format!(
                    "如需改用官方预编译包，可参考 clangd {}（最低 glibc {}.{}）。",
                    spec.version, spec.min_glibc.0, spec.min_glibc.1
                ));
            }
            if is_aarch64 {
                detail_parts.push(AARCH64_MANUAL_NOTE.to_string());
            }
            PreflightResult {
                level: PreflightLevel::Block,
                headline,
                detail: detail_parts.join("\n"),
                recommended_version: recommended.map(|spec| spec.version),
            }
        }
        GlibcCompat::Compatible => {
            let req = required.unwrap_or(server_ver);
            let headline = format!("glibc 兼容：服务器 {server_ver} >= 要求 {req}");
            let mut detail_parts = vec![recommended_clangd_hint(Some(server_ver)).to_string()];
            if let Some(spec) = recommended {
                detail_parts.push(format!(
                    "可直接使用官方推荐包 clangd {}（{}，最低 glibc {}.{}）。",
                    spec.version, spec.arch, spec.min_glibc.0, spec.min_glibc.1
                ));
            } else if bundle_min_glibc.is_some() {
                detail_parts.push(format!(
                    "当前自定义目标包（要求 glibc {req}）与服务器 glibc {server_ver} 兼容。"
                ));
            }
            if is_aarch64 {
                detail_parts.push(AARCH64_MANUAL_NOTE.to_string());
            }
            PreflightResult {
                level: PreflightLevel::Ok,
                headline,
                detail: detail_parts.join("\n"),
                recommended_version: recommended.map(|spec| spec.version),
            }
        }
        GlibcCompat::Unknown => {
            let headline = if is_aarch64 {
                format!("架构 aarch64 暂无官方独立 clangd 包（服务器 glibc {server_ver}）")
            } else {
                let arch_display = target_arch.trim();
                let arch_label = if arch_display.is_empty() {
                    "未知架构"
                } else {
                    arch_display
                };
                format!("架构 {arch_label} 暂无官方独立 clangd 包（服务器 glibc {server_ver}）")
            };
            let mut detail_parts = vec![recommended_clangd_hint(Some(server_ver)).to_string()];
            if is_aarch64 {
                detail_parts.push(AARCH64_MANUAL_NOTE.to_string());
            } else {
                detail_parts.push(AOSP_REUSE_GUIDANCE.to_string());
            }
            PreflightResult {
                level: PreflightLevel::Warn,
                headline,
                detail: detail_parts.join("\n"),
                recommended_version: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ubuntu_22_04_x86_64_is_ok_with_recommendation() {
        let ldd = "ldd (Ubuntu GLIBC 2.35-0ubuntu3.8) 2.35\nCopyright (C) 2022 Free Software Foundation, Inc.";
        let res = preflight_clangd_deploy(Some(ldd), "x86_64", None);

        assert_eq!(res.level, PreflightLevel::Ok);
        assert_eq!(res.recommended_version, Some("20.1.8"));
        assert!(res.headline.contains("2.35"));
        assert!(res.headline.contains("2.18"));
        assert!(res.detail.contains("20.1.8"));
    }

    #[test]
    fn centos_7_glibc_2_17_is_blocked_with_actionable_guidance() {
        let ldd = "ldd (GNU libc) 2.17\nCopyright (C) 2012 Free Software Foundation, Inc.";
        let res = preflight_clangd_deploy(Some(ldd), "x86_64", Some((2, 18)));

        assert_eq!(res.level, PreflightLevel::Block);
        assert_eq!(res.recommended_version, None);
        assert!(res.headline.contains("2.17"));
        assert!(res.headline.contains("2.18"));
        assert!(res.detail.contains("2.17"));
        assert!(res.detail.contains("2.18"));
        assert!(res.detail.contains("prebuilts/clang"));
        assert!(res.detail.contains("静态"));
        assert!(res.detail.contains("CentOS 7"));

        // Implicit official minimum (None) must also block CentOS 7 on x86_64.
        let implicit = preflight_clangd_deploy(Some(ldd), "amd64", None);
        assert_eq!(implicit.level, PreflightLevel::Block);
        assert_eq!(implicit.recommended_version, None);
        assert!(implicit.headline.contains("2.17"));
        assert!(implicit.headline.contains("2.18"));
    }

    #[test]
    fn alpine_musl_and_missing_ldd_warn() {
        let musl = "musl libc (x86_64)\nVersion 1.2.4\nDynamic Program Loader";
        let res = preflight_clangd_deploy(Some(musl), "x86_64", None);

        assert_eq!(res.level, PreflightLevel::Warn);
        assert!(res.headline.contains("musl"));
        assert!(res.detail.contains("musl"));
        assert!(res.detail.contains("2.18"));
        assert_eq!(res.recommended_version, Some("20.1.8"));

        let missing = preflight_clangd_deploy(None, "x86_64", Some((2, 28)));
        assert_eq!(missing.level, PreflightLevel::Warn);
        assert!(missing.detail.contains("2.28"));
        assert_eq!(missing.recommended_version, Some("20.1.8"));
    }

    #[test]
    fn aarch64_surfaces_manual_note() {
        let ldd = "ldd (Ubuntu GLIBC 2.35-0ubuntu3.8) 2.35";
        let res = preflight_clangd_deploy(Some(ldd), "aarch64", None);

        assert_eq!(res.level, PreflightLevel::Warn);
        assert_eq!(res.recommended_version, None);
        assert!(res.headline.contains("aarch64"));
        assert!(res.detail.contains(AARCH64_MANUAL_NOTE));

        let arm64_alias = preflight_clangd_deploy(Some(ldd), " ARM64 ", None);
        assert_eq!(arm64_alias.level, PreflightLevel::Warn);
        assert!(arm64_alias.detail.contains(AARCH64_MANUAL_NOTE));

        let arm64_musl = preflight_clangd_deploy(Some("ldd (musl libc) 1.2.4"), "aarch64", None);
        assert_eq!(arm64_musl.level, PreflightLevel::Warn);
        assert_eq!(arm64_musl.recommended_version, None);
        assert!(arm64_musl.detail.contains(AARCH64_MANUAL_NOTE));
    }

    #[test]
    fn compatible_custom_bundle_cases() {
        // Exact boundary match on a custom low-glibc bundle for CentOS 7.
        let centos7 = "ldd (GNU libc) 2.17";
        let low_bundle = preflight_clangd_deploy(Some(centos7), "x86_64", Some((2, 17)));
        assert_eq!(low_bundle.level, PreflightLevel::Ok);
        assert_eq!(low_bundle.recommended_version, None);
        assert!(low_bundle.headline.contains("2.17"));
        assert!(low_bundle.detail.contains("自定义目标包"));

        // Compatible custom ARM64 bundle on a modern glibc host.
        let ubuntu = "ldd (Debian GLIBC 2.36-9+deb12u7) 2.36";
        let arm64_bundle = preflight_clangd_deploy(Some(ubuntu), "aarch64", Some((2, 28)));
        assert_eq!(arm64_bundle.level, PreflightLevel::Ok);
        assert_eq!(arm64_bundle.recommended_version, None);
        assert!(arm64_bundle.headline.contains("2.36"));
        assert!(arm64_bundle.headline.contains("2.28"));
        assert!(arm64_bundle.detail.contains(AARCH64_MANUAL_NOTE));

        // Server meets official 2.18 but falls short of a newer custom bundle requiring 2.35.
        let ubuntu18 = "ldd (Ubuntu GLIBC 2.27-3ubuntu1.6) 2.27";
        let blocked_custom = preflight_clangd_deploy(Some(ubuntu18), "x86_64", Some((2, 35)));
        assert_eq!(blocked_custom.level, PreflightLevel::Block);
        assert_eq!(blocked_custom.recommended_version, Some("20.1.8"));
        assert!(blocked_custom.headline.contains("2.27"));
        assert!(blocked_custom.headline.contains("2.35"));
        assert!(blocked_custom.detail.contains("prebuilts/clang"));
        assert!(blocked_custom.detail.contains("20.1.8"));
    }

    #[test]
    fn unknown_arch_without_bundle_warns() {
        let ldd = "ldd (GNU libc) 2.39";
        let res = preflight_clangd_deploy(Some(ldd), "riscv64", None);
        assert_eq!(res.level, PreflightLevel::Warn);
        assert_eq!(res.recommended_version, None);
        assert!(res.headline.contains("riscv64"));
        assert!(res.detail.contains("prebuilts/clang"));
    }
}
