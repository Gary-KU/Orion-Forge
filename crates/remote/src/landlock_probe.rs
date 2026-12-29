//! Pure-std Linux kernel / Landlock ABI preflight checker for JDT LS sandbox compatibility.

/// Minimum Landlock ABI required by JDT LS sandbox (`LANDLOCK_ACCESS_FS_TRUNCATE`).
///
/// Upstream Linux introduced Landlock ABI 1 in 5.13, ABI 2 in 5.19, and ABI 3 in 6.2.
const MIN_JDTLS_LANDLOCK_ABI: u32 = 3;
/// First upstream Linux kernel version shipping Landlock ABI 3.
const MIN_KERNEL_MAJOR: u32 = 6;
const MIN_KERNEL_MINOR: u32 = 2;

/// Preflight compatibility status for running JDT LS inside a Landlock sandbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LandlockStatus {
    /// An explicit Landlock ABI probe confirmed ABI 3 or newer.
    Supported { abi: u32 },
    /// No explicit ABI was supplied, but the kernel release is 6.2 or newer.
    LikelySupported { major: u32, minor: u32 },
    /// The kernel release or explicit ABI does not satisfy Landlock ABI 3.
    TooOld { major: u32, minor: u32 },
    /// Neither a usable kernel release nor an ABI >= 3 result was available.
    Unknown,
}

/// Parse the `MAJOR.MINOR` pair from a `uname -r` or `/proc/sys/kernel/osrelease` string.
///
/// Accepts standard release strings such as `5.15.0-105-generic`, `6.6.14`,
/// `4.18.0-348.el8.x86_64`, `3.10.0-1160.el7.x86_64`, and `6.2-rc1`.
pub fn parse_kernel_release(release: &str) -> Option<(u32, u32)> {
    let trimmed = release.trim();
    let (major_str, rest) = trimmed.split_once('.')?;
    if major_str.is_empty() || !major_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let minor_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if minor_len == 0 {
        return None;
    }
    if rest
        .as_bytes()
        .get(minor_len)
        .is_some_and(u8::is_ascii_alphabetic)
    {
        return None;
    }

    let major = major_str.parse::<u32>().ok()?;
    let minor = rest[..minor_len].parse::<u32>().ok()?;
    Some((major, minor))
}

/// Evaluate whether a Linux host satisfies Landlock ABI 3 for the JDT LS sandbox.
///
/// Upstream Linux introduced Landlock ABI 1 in 5.13, ABI 2 in 5.19, and ABI 3
/// (`LANDLOCK_ACCESS_FS_TRUNCATE`) in 6.2. When `explicit_abi` is `Some(abi)`,
/// it takes precedence over the kernel release heuristic (for example, to recognize
/// distributions that backported ABI 3 or kernels with Landlock disabled).
pub fn evaluate_kernel_for_jdtls(release: &str, explicit_abi: Option<u32>) -> LandlockStatus {
    if let Some(abi) = explicit_abi {
        if abi >= MIN_JDTLS_LANDLOCK_ABI {
            return LandlockStatus::Supported { abi };
        }
        return match parse_kernel_release(release) {
            Some((major, minor)) => LandlockStatus::TooOld { major, minor },
            None => LandlockStatus::Unknown,
        };
    }

    match parse_kernel_release(release) {
        Some((major, minor)) if (major, minor) >= (MIN_KERNEL_MAJOR, MIN_KERNEL_MINOR) => {
            LandlockStatus::LikelySupported { major, minor }
        }
        Some((major, minor)) => LandlockStatus::TooOld { major, minor },
        None => LandlockStatus::Unknown,
    }
}

/// Return a concise, calm one-line Chinese explanation of the preflight result.
pub fn user_guidance(status: LandlockStatus) -> &'static str {
    match status {
        LandlockStatus::Supported { .. } => {
            "当前内核已确认支持 Landlock ABI 3+，可启用 JDT LS 沙箱模式。"
        }
        LandlockStatus::LikelySupported { .. } => {
            "当前内核版本（6.2+）通常支持 Landlock ABI 3，可尝试启用 JDT LS 沙箱模式。"
        }
        LandlockStatus::TooOld { .. } => {
            "当前内核不支持 JDT LS 沙箱所需的 Landlock ABI 3（需 Linux 6.2+），已自动回退到零配置 Java 快速跳转 / Ctags。"
        }
        LandlockStatus::Unknown => {
            "未能确认当前内核的 Landlock ABI 支持情况，已自动回退到零配置 Java 快速跳转 / Ctags。"
        }
    }
}

/// Return `true` when the JDT LS Landlock sandbox can be used or attempted.
pub fn supports_jdtls_sandbox(status: LandlockStatus) -> bool {
    matches!(
        status,
        LandlockStatus::Supported { .. } | LandlockStatus::LikelySupported { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_kernel_release_common_distros() {
        let cases = [
            ("5.15.0-105-generic", (5, 15)),
            ("6.6.14", (6, 6)),
            ("4.18.0-348.el8.x86_64", (4, 18)),
            ("3.10.0-1160.el7.x86_64", (3, 10)),
            ("6.2", (6, 2)),
            ("6.2-rc1", (6, 2)),
            ("6.8.0-45-generic\n", (6, 8)),
            ("  5.19.17-051917-generic \r\n", (5, 19)),
            ("6.6.87.2-microsoft-standard-WSL2", (6, 6)),
            ("6.2+deb12", (6, 2)),
        ];

        for (input, expected) in cases {
            assert_eq!(
                parse_kernel_release(input),
                Some(expected),
                "input: {input:?}"
            );
        }
    }

    #[test]
    fn parse_kernel_release_rejects_invalid_inputs() {
        let invalid = [
            "",
            "   \n\t",
            "6",
            "6.",
            ".2",
            "v6.2.0",
            "abc.def",
            "6.abc",
            "6.2abc",
            "Linux 6.6.14",
            "99999999999999999999.1.0",
            "6.99999999999999999999.0",
        ];

        for input in invalid {
            assert_eq!(parse_kernel_release(input), None, "input: {input:?}");
        }
    }

    #[test]
    fn evaluate_without_explicit_abi_uses_linux_6_2_threshold() {
        assert_eq!(
            evaluate_kernel_for_jdtls("3.10.0-1160.el7.x86_64", None),
            LandlockStatus::TooOld {
                major: 3,
                minor: 10
            }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("4.18.0-348.el8.x86_64", None),
            LandlockStatus::TooOld {
                major: 4,
                minor: 18
            }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("5.13.0", None),
            LandlockStatus::TooOld {
                major: 5,
                minor: 13
            }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("5.15.0-105-generic", None),
            LandlockStatus::TooOld {
                major: 5,
                minor: 15
            }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("5.19.0", None),
            LandlockStatus::TooOld {
                major: 5,
                minor: 19
            }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("6.1.99", None),
            LandlockStatus::TooOld { major: 6, minor: 1 }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("6.2.0", None),
            LandlockStatus::LikelySupported { major: 6, minor: 2 }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("6.6.14", None),
            LandlockStatus::LikelySupported { major: 6, minor: 6 }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("7.0.0", None),
            LandlockStatus::LikelySupported { major: 7, minor: 0 }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("unknown", None),
            LandlockStatus::Unknown
        );
    }

    #[test]
    fn evaluate_with_explicit_abi_overrides_release_heuristic() {
        // Backported ABI 3 on an older kernel release still counts as supported.
        assert_eq!(
            evaluate_kernel_for_jdtls("5.15.0-105-generic", Some(3)),
            LandlockStatus::Supported { abi: 3 }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("unparseable", Some(4)),
            LandlockStatus::Supported { abi: 4 }
        );

        // Explicitly reported ABI < 3 fails even on a 6.2+ kernel release.
        assert_eq!(
            evaluate_kernel_for_jdtls("6.6.14", Some(2)),
            LandlockStatus::TooOld { major: 6, minor: 6 }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("5.15.0-105-generic", Some(1)),
            LandlockStatus::TooOld {
                major: 5,
                minor: 15
            }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("6.6.14", Some(0)),
            LandlockStatus::TooOld { major: 6, minor: 6 }
        );
        assert_eq!(
            evaluate_kernel_for_jdtls("unparseable", Some(2)),
            LandlockStatus::Unknown
        );
    }

    #[test]
    fn supports_jdtls_sandbox_matches_status() {
        assert!(supports_jdtls_sandbox(LandlockStatus::Supported { abi: 3 }));
        assert!(supports_jdtls_sandbox(LandlockStatus::LikelySupported {
            major: 6,
            minor: 2
        }));
        assert!(!supports_jdtls_sandbox(LandlockStatus::TooOld {
            major: 5,
            minor: 15
        }));
        assert!(!supports_jdtls_sandbox(LandlockStatus::Unknown));
    }

    #[test]
    fn user_guidance_is_concise_single_line_chinese() {
        let statuses = [
            LandlockStatus::Supported { abi: 3 },
            LandlockStatus::LikelySupported { major: 6, minor: 6 },
            LandlockStatus::TooOld {
                major: 5,
                minor: 15,
            },
            LandlockStatus::Unknown,
        ];

        for status in statuses {
            let msg = user_guidance(status);
            assert!(!msg.is_empty(), "status: {status:?}");
            assert!(!msg.contains('\n'), "status: {status:?}");
        }

        assert!(user_guidance(LandlockStatus::Supported { abi: 3 }).contains("JDT LS"));
        assert!(user_guidance(LandlockStatus::LikelySupported { major: 6, minor: 6 }).contains("6.2+"));
        assert!(
            user_guidance(LandlockStatus::TooOld {
                major: 5,
                minor: 15,
            })
            .contains("Ctags")
        );
        assert!(user_guidance(LandlockStatus::Unknown).contains("Ctags"));
    }
}
