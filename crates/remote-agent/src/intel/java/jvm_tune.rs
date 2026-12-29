//! Safe, bounded JVM memory and GC tuner for Eclipse JDT LS.
//!
//! Computes conservative heap limits, processor count caps, and GC flags
//! so a remote JDT LS process stays responsive without starving the host.

/// Coarse scale hint for the Java workspace being indexed by JDT LS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaProjectScale {
    /// Small single-module or standalone Java application.
    StandaloneApp,
    /// Single AOSP module or medium multi-module repository.
    AospModule,
    /// Large framework tree (e.g., full Android framework or monorepo).
    LargeFramework,
}

/// Computed JVM launch plan for JDT LS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JvmPlan {
    /// Initial heap size in MiB (`-Xms`).
    pub xms_mb: u32,
    /// Maximum heap size in MiB (`-Xmx`), strictly within `1024..=4096`.
    pub xmx_mb: u32,
    /// Active processor count (`-XX:ActiveProcessorCount`), strictly within `2..=4`.
    pub active_cpus: u32,
    /// Whether G1GC (`-XX:+UseG1GC`) is enabled.
    pub use_g1gc: bool,
    /// Ready-to-pass JVM command-line arguments.
    pub args: Vec<String>,
}

const MIN_XMX_MB: u32 = 1024;
const MID_XMX_MB: u32 = 2048;
const MAX_XMX_MB: u32 = 4096;

const MIN_XMS_MB: u32 = 128;
const LARGE_XMS_MB: u32 = 256;

const MIN_ACTIVE_CPUS: u32 = 2;
const MAX_ACTIVE_CPUS: u32 = 4;

const RAM_16_GIB_MB: u32 = 16 * 1024;
const RAM_32_GIB_MB: u32 = 32 * 1024;

/// Parses total physical RAM in MiB from Linux `/proc/meminfo` contents.
///
/// Expects a line such as `MemTotal:  1056789123 kB`. Returns `None` if no valid
/// `MemTotal:` entry with a `kB` unit and non-zero MiB value is present.
pub fn parse_meminfo_total_mb(meminfo: &str) -> Option<u32> {
    for line in meminfo.lines() {
        let Some(rest) = line.trim_start().strip_prefix("MemTotal:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let value_kb: u64 = parts.next()?.parse().ok()?;
        let unit = parts.next()?;
        if !unit.eq_ignore_ascii_case("kB") {
            return None;
        }
        let mb = value_kb / 1024;
        if mb == 0 {
            return None;
        }
        return Some(mb.min(u32::MAX as u64) as u32);
    }
    None
}

/// Computes a bounded [`JvmPlan`] from host resources, project scale, and an optional user cap.
///
/// Policy:
/// - Target `-Xmx`: `1024` MiB by default (and for `StandaloneApp` or small RAM),
///   `2048` MiB for `AospModule` on `>= 16 GiB` RAM (and `LargeFramework` on `16..32 GiB`),
///   `4096` MiB for `LargeFramework` on `>= 32 GiB` RAM.
/// - Caps: limited to 25% of `total_ram_mb` and `user_cap_mb` when provided, then strictly
///   clamped to `1024..=4096` MiB.
/// - `-Xms`: `256` MiB when `xmx_mb >= 2048`, otherwise `128` MiB.
/// - `active_cpus`: clamped to `2..=4` (defaults to `2` when unknown).
/// - Flags: always includes `-Dfile.encoding=UTF-8` and
///   `-Djava.import.generatesMetadataFilesAtProjectRoot=false`; adds `-XX:+UseG1GC`
///   when `xmx_mb >= 2048`.
pub fn recommend_jvm_plan(
    total_ram_mb: Option<u32>,
    total_cpus: Option<u32>,
    scale: JavaProjectScale,
    user_cap_mb: Option<u32>,
) -> JvmPlan {
    let mut xmx_mb = match scale {
        JavaProjectScale::StandaloneApp => MIN_XMX_MB,
        JavaProjectScale::AospModule => match total_ram_mb {
            Some(ram) if ram >= RAM_16_GIB_MB => MID_XMX_MB,
            _ => MIN_XMX_MB,
        },
        JavaProjectScale::LargeFramework => match total_ram_mb {
            Some(ram) if ram >= RAM_32_GIB_MB => MAX_XMX_MB,
            Some(ram) if ram >= RAM_16_GIB_MB => MID_XMX_MB,
            _ => MIN_XMX_MB,
        },
    };

    if let Some(ram_mb) = total_ram_mb {
        let quarter_ram_mb = ram_mb / 4;
        xmx_mb = xmx_mb.min(quarter_ram_mb);
    }

    if let Some(cap_mb) = user_cap_mb {
        xmx_mb = xmx_mb.min(cap_mb);
    }

    let xmx_mb = xmx_mb.clamp(MIN_XMX_MB, MAX_XMX_MB);
    let xms_mb = if xmx_mb >= MID_XMX_MB {
        LARGE_XMS_MB
    } else {
        MIN_XMS_MB
    };
    let active_cpus = total_cpus
        .unwrap_or(MIN_ACTIVE_CPUS)
        .clamp(MIN_ACTIVE_CPUS, MAX_ACTIVE_CPUS);
    let use_g1gc = xmx_mb >= MID_XMX_MB;

    let mut args = vec![
        format!("-Xms{xms_mb}m"),
        format!("-Xmx{xmx_mb}m"),
        format!("-XX:ActiveProcessorCount={active_cpus}"),
    ];
    if use_g1gc {
        args.push("-XX:+UseG1GC".to_string());
    }
    args.push("-Dfile.encoding=UTF-8".to_string());
    args.push("-Djava.import.generatesMetadataFilesAtProjectRoot=false".to_string());

    JvmPlan {
        xms_mb,
        xmx_mb,
        active_cpus,
        use_g1gc,
        args,
    }
}

/// Formats a concise Chinese summary of a [`JvmPlan`].
///
/// Example: `堆内存 256M–2048M · 2 核 · G1GC`.
pub fn format_plan_summary(plan: &JvmPlan) -> String {
    if plan.use_g1gc {
        format!(
            "堆内存 {}M–{}M · {} 核 · G1GC",
            plan.xms_mb, plan.xmx_mb, plan.active_cpus
        )
    } else {
        format!(
            "堆内存 {}M–{}M · {} 核",
            plan.xms_mb, plan.xmx_mb, plan.active_cpus
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_meminfo_handles_typical_linux_output() {
        let sample = "\
MemTotal:       1056789123 kB
MemFree:          12345678 kB
MemAvailable:     98765432 kB
";
        assert_eq!(parse_meminfo_total_mb(sample), Some(1_032_020));
    }

    #[test]
    fn parse_meminfo_handles_leading_whitespace_and_unit_case() {
        assert_eq!(
            parse_meminfo_total_mb("  MemTotal:\t16384000 kb\n"),
            Some(16_000)
        );
    }

    #[test]
    fn parse_meminfo_rejects_missing_or_malformed_lines() {
        assert_eq!(parse_meminfo_total_mb(""), None);
        assert_eq!(parse_meminfo_total_mb("MemFree: 16384 kB\n"), None);
        assert_eq!(parse_meminfo_total_mb("MemTotal: notanumber kB\n"), None);
        assert_eq!(parse_meminfo_total_mb("MemTotal: 16384 MB\n"), None);
        assert_eq!(parse_meminfo_total_mb("MemTotal: 16384\n"), None);
        assert_eq!(parse_meminfo_total_mb("MemTotal: 512 kB\n"), None);
    }

    #[test]
    fn standalone_app_uses_baseline_heap_without_g1gc() {
        let plan = recommend_jvm_plan(
            Some(64 * 1024),
            Some(16),
            JavaProjectScale::StandaloneApp,
            None,
        );
        assert_eq!(plan.xms_mb, 128);
        assert_eq!(plan.xmx_mb, 1024);
        assert_eq!(plan.active_cpus, 4);
        assert!(!plan.use_g1gc);
        assert_eq!(
            plan.args,
            vec![
                "-Xms128m",
                "-Xmx1024m",
                "-XX:ActiveProcessorCount=4",
                "-Dfile.encoding=UTF-8",
                "-Djava.import.generatesMetadataFilesAtProjectRoot=false",
            ]
        );
    }

    #[test]
    fn aosp_module_scales_at_16_gib_threshold() {
        let small = recommend_jvm_plan(
            Some(16 * 1024 - 1),
            Some(2),
            JavaProjectScale::AospModule,
            None,
        );
        assert_eq!(small.xms_mb, 128);
        assert_eq!(small.xmx_mb, 1024);
        assert!(!small.use_g1gc);

        let big = recommend_jvm_plan(
            Some(16 * 1024),
            Some(2),
            JavaProjectScale::AospModule,
            None,
        );
        assert_eq!(big.xms_mb, 256);
        assert_eq!(big.xmx_mb, 2048);
        assert_eq!(big.active_cpus, 2);
        assert!(big.use_g1gc);
        assert!(big.args.contains(&"-XX:+UseG1GC".to_string()));
        assert!(big.args.contains(&"-Dfile.encoding=UTF-8".to_string()));
        assert!(big
            .args
            .contains(&"-Djava.import.generatesMetadataFilesAtProjectRoot=false".to_string()));
    }

    #[test]
    fn large_framework_scales_and_respects_4096_cap() {
        let mid = recommend_jvm_plan(
            Some(24 * 1024),
            Some(3),
            JavaProjectScale::LargeFramework,
            None,
        );
        assert_eq!(mid.xmx_mb, 2048);
        assert_eq!(mid.xms_mb, 256);
        assert_eq!(mid.active_cpus, 3);
        assert!(mid.use_g1gc);

        let huge = recommend_jvm_plan(
            Some(1024 * 1024),
            Some(128),
            JavaProjectScale::LargeFramework,
            None,
        );
        assert_eq!(huge.xmx_mb, 4096);
        assert_eq!(huge.xms_mb, 256);
        assert_eq!(huge.active_cpus, 4);
        assert!(huge.use_g1gc);
    }

    #[test]
    fn user_cap_and_ram_bounds_are_strictly_clamped() {
        let capped = recommend_jvm_plan(
            Some(64 * 1024),
            Some(8),
            JavaProjectScale::LargeFramework,
            Some(1536),
        );
        assert_eq!(capped.xmx_mb, 1536);
        assert_eq!(capped.xms_mb, 128);
        assert!(!capped.use_g1gc);

        let below_min_user_cap = recommend_jvm_plan(
            Some(64 * 1024),
            Some(1),
            JavaProjectScale::LargeFramework,
            Some(512),
        );
        assert_eq!(below_min_user_cap.xmx_mb, 1024);
        assert_eq!(below_min_user_cap.active_cpus, 2);

        let tiny_ram = recommend_jvm_plan(
            Some(2048),
            None,
            JavaProjectScale::LargeFramework,
            None,
        );
        assert_eq!(tiny_ram.xmx_mb, 1024);
        assert_eq!(tiny_ram.xms_mb, 128);
        assert_eq!(tiny_ram.active_cpus, 2);

        let above_max_user_cap = recommend_jvm_plan(
            Some(64 * 1024),
            Some(8),
            JavaProjectScale::LargeFramework,
            Some(16384),
        );
        assert_eq!(above_max_user_cap.xmx_mb, 4096);
    }

    #[test]
    fn unknown_ram_and_cpus_use_safe_defaults() {
        let plan = recommend_jvm_plan(None, None, JavaProjectScale::LargeFramework, None);
        assert_eq!(plan.xms_mb, 128);
        assert_eq!(plan.xmx_mb, 1024);
        assert_eq!(plan.active_cpus, 2);
        assert!(!plan.use_g1gc);
    }

    #[test]
    fn format_plan_summary_matches_expected_chinese_format() {
        let g1_plan = recommend_jvm_plan(
            Some(16 * 1024),
            Some(2),
            JavaProjectScale::AospModule,
            None,
        );
        assert_eq!(
            format_plan_summary(&g1_plan),
            "堆内存 256M–2048M · 2 核 · G1GC"
        );

        let base_plan = recommend_jvm_plan(
            Some(8 * 1024),
            Some(4),
            JavaProjectScale::StandaloneApp,
            None,
        );
        assert_eq!(format_plan_summary(&base_plan), "堆内存 128M–1024M · 4 核");
    }
}
