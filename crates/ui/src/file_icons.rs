//! Theme-aware file type badge colors (separate dark & light WCAG-safe palettes).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileBadgeSpec {
    pub label: &'static str,
    pub dark_color: u32,
    pub light_color: u32,
}

impl FileBadgeSpec {
    pub const fn color(self, light: bool) -> u32 {
        if light {
            self.light_color
        } else {
            self.dark_color
        }
    }
}

const BP_BADGE: FileBadgeSpec = FileBadgeSpec {
    label: "bp",
    dark_color: 0x8ac55c,
    light_color: 0x2b6417,
};

const MAKE_BADGE: FileBadgeSpec = FileBadgeSpec {
    label: "M",
    dark_color: 0xeca575,
    light_color: 0x943e08,
};

const KCONFIG_BADGE: FileBadgeSpec = FileBadgeSpec {
    label: "K",
    dark_color: 0xd9ad82,
    light_color: 0x824b0e,
};

const MAX_EXT_LEN: usize = 8; // longest matched extension: "markdown"

#[inline]
fn ascii_lower_stack(s: &str) -> Option<([u8; MAX_EXT_LEN], usize)> {
    let bytes = s.as_bytes();
    if bytes.len() > MAX_EXT_LEN {
        return None;
    }
    let mut buf = [0u8; MAX_EXT_LEN];
    for (dst, &src) in buf.iter_mut().zip(bytes) {
        *dst = src.to_ascii_lowercase();
    }
    Some((buf, bytes.len()))
}

/// Returns the badge specification for a filename (matched by basename or extension).
/// Uses zero-allocation ASCII case-insensitive matching so file-tree rendering can call
/// it per visible row per frame without heap churn.
/// Light-theme colors are tuned for >= 4.5:1 contrast on light surfaces (`#dacfb7`..`#fcfcfd`),
/// and dark-theme colors for >= 4.5:1 on dark surfaces (`#181818`..`#354760`).
pub fn lookup_badge(name: &str) -> Option<FileBadgeSpec> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if base.eq_ignore_ascii_case("cmakelists.txt") {
        return Some(FileBadgeSpec {
            label: "CM",
            dark_color: 0x78bbf1,
            light_color: 0x165394,
        });
    }
    if base.eq_ignore_ascii_case("dockerfile") {
        return Some(FileBadgeSpec {
            label: "dk",
            dark_color: 0x79bde8,
            light_color: 0x0f568a,
        });
    }
    if base.eq_ignore_ascii_case("android.bp") {
        return Some(BP_BADGE);
    }
    if base.eq_ignore_ascii_case("android.mk") {
        return Some(MAKE_BADGE);
    }
    if base.eq_ignore_ascii_case(".config") {
        return Some(KCONFIG_BADGE);
    }

    let stem = base.split('.').next().unwrap_or(base);
    if stem.eq_ignore_ascii_case("makefile")
        || stem.eq_ignore_ascii_case("gnumakefile")
        || stem.eq_ignore_ascii_case("kbuild")
    {
        return Some(MAKE_BADGE);
    }
    if stem.eq_ignore_ascii_case("kconfig")
        || base
            .rsplit('_')
            .next()
            .is_some_and(|token| token.eq_ignore_ascii_case("defconfig"))
    {
        return Some(KCONFIG_BADGE);
    }

    let ext = base.rsplit_once('.').map(|(_, e)| e)?;
    let (ext_buf, ext_len) = ascii_lower_stack(ext)?;
    let spec = match &ext_buf[..ext_len] {
        b"c" => FileBadgeSpec {
            label: "C",
            dark_color: 0x8bbcd1,
            light_color: 0x155c7a,
        },
        b"h" => FileBadgeSpec {
            label: "h",
            dark_color: 0x84bcdc,
            light_color: 0x1d5b82,
        },
        b"cpp" | b"cc" | b"cxx" | b"c++" => FileBadgeSpec {
            label: "C+",
            dark_color: 0xc5abdb,
            light_color: 0x62348a,
        },
        b"hpp" | b"hh" | b"hxx" | b"h++" => FileBadgeSpec {
            label: "H+",
            dark_color: 0xc7a9e0,
            light_color: 0x6c3a94,
        },
        b"rs" => FileBadgeSpec {
            label: "rs",
            dark_color: 0xdfa98a,
            light_color: 0x8e4318,
        },
        b"py" | b"pyi" | b"pyw" => FileBadgeSpec {
            label: "py",
            dark_color: 0x8bbcd1,
            light_color: 0x155c7a,
        },
        b"js" | b"mjs" | b"cjs" => FileBadgeSpec {
            label: "js",
            dark_color: 0xddca58,
            light_color: 0x705400,
        },
        b"ts" | b"tsx" | b"jsx" | b"mts" | b"cts" => FileBadgeSpec {
            label: "ts",
            dark_color: 0x8bbcd1,
            light_color: 0x155c7a,
        },
        b"go" => FileBadgeSpec {
            label: "go",
            dark_color: 0x4ec9b0,
            light_color: 0x0e6354,
        },
        b"java" | b"kt" => FileBadgeSpec {
            label: "jv",
            dark_color: 0xdfaa7d,
            light_color: 0x8c440a,
        },
        b"sh" | b"bash" | b"zsh" | b"ksh" | b"fish" => FileBadgeSpec {
            label: ">_",
            dark_color: 0x98c379,
            light_color: 0x2c641a,
        },
        b"ps1" | b"psm1" => FileBadgeSpec {
            label: "ps",
            dark_color: 0x8dbae2,
            light_color: 0x17528a,
        },
        b"dts" | b"dtsi" | b"dtso" => FileBadgeSpec {
            label: "dt",
            dark_color: 0x4ec9b0,
            light_color: 0x0e6354,
        },
        b"json" | b"jsonc" | b"jsonl" | b"ndjson" => FileBadgeSpec {
            label: "{}",
            dark_color: 0xd5af6d,
            light_color: 0x795008,
        },
        b"toml" => FileBadgeSpec {
            label: "tm",
            dark_color: 0xdcaa90,
            light_color: 0x8a3b16,
        },
        b"yaml" | b"yml" => FileBadgeSpec {
            label: "ym",
            dark_color: 0xe4a3b2,
            light_color: 0x8f243e,
        },
        b"xml" | b"html" | b"htm" | b"svg" => FileBadgeSpec {
            label: "<>",
            dark_color: 0xeba1a6,
            light_color: 0x992630,
        },
        b"css" | b"scss" | b"less" => FileBadgeSpec {
            label: "#",
            dark_color: 0x78bbf1,
            light_color: 0x165394,
        },
        b"md" | b"markdown" | b"mdx" | b"rst" => FileBadgeSpec {
            label: "M↓",
            dark_color: 0x84bcdc,
            light_color: 0x1d5b82,
        },
        b"mk" => MAKE_BADGE,
        b"bp" => BP_BADGE,
        b"s" | b"asm" => FileBadgeSpec {
            label: "S",
            dark_color: 0xd8a2e7,
            light_color: 0x732c8a,
        },
        b"sql" => FileBadgeSpec {
            label: "db",
            dark_color: 0xd9ad82,
            light_color: 0x824b0e,
        },
        b"log" => FileBadgeSpec {
            label: "lg",
            dark_color: 0xaeb5c1,
            light_color: 0x4b5563,
        },
        b"csv" | b"tsv" => FileBadgeSpec {
            label: "::",
            dark_color: 0x92c450,
            light_color: 0x39630d,
        },
        b"patch" | b"diff" => FileBadgeSpec {
            label: "±",
            dark_color: 0xeba1a6,
            light_color: 0x992630,
        },
        b"ld" | b"lds" => FileBadgeSpec {
            label: "ld",
            dark_color: 0xd6ae7a,
            light_color: 0x7c4e0a,
        },
        b"bmp" | b"png" | b"jpg" | b"jpeg" | b"webp" | b"gif" | b"ico" => FileBadgeSpec {
            label: "im",
            dark_color: 0xe89dc2,
            light_color: 0x8a245d,
        },
        _ => return None,
    };
    Some(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::contrast_ratio;

    const ALL_BADGE_SAMPLES: &[(&str, &str)] = &[
        ("Makefile", "M"),
        ("CMakeLists.txt", "CM"),
        ("Dockerfile", "dk"),
        ("Kconfig", "K"),
        ("Android.bp", "bp"),
        ("Android.mk", "M"),
        ("main.c", "C"),
        ("main.h", "h"),
        ("main.cpp", "C+"),
        ("main.hpp", "H+"),
        ("lib.rs", "rs"),
        ("app.py", "py"),
        ("index.js", "js"),
        ("index.ts", "ts"),
        ("main.go", "go"),
        ("Main.java", "jv"),
        ("build.sh", ">_"),
        ("deploy.ps1", "ps"),
        ("board.dts", "dt"),
        ("package.json", "{}"),
        ("Cargo.toml", "tm"),
        ("config.yaml", "ym"),
        ("index.xml", "<>"),
        ("style.css", "#"),
        ("README.md", "M↓"),
        ("rules.mk", "M"),
        ("boot.s", "S"),
        ("schema.sql", "db"),
        ("app.log", "lg"),
        ("table.csv", "::"),
        ("fix.patch", "±"),
        ("linker.ld", "ld"),
        ("qhd_bat_100.bmp", "im"),
    ];

    #[test]
    fn all_file_badges_meet_wcag_aa_on_light_and_dark_surfaces() {
        // Representative light surfaces from bright elevated to darkest active
        // (ModernLight elevated/surface/active, Paper surface/active, Porcelain active,
        // Rose active, Linen active).
        const LIGHT_SURFACES: [u32; 8] = [
            0xfcfcfd, 0xf1f3f4, 0xece9e1, 0xdadce0, 0xdcd7cd, 0xcddbd7, 0xdfcecf, 0xdacfb7,
        ];
        // Representative dark surfaces from deep canvas to brightest active
        // (ModernDark canvas/elevated/active, slate active #2d333d/#323842,
        // NordNight active, Aubergine active, Atlantic active, Graphite active).
        const DARK_SURFACES: [u32; 9] = [
            0x181818, 0x1e1e1e, 0x2d333d, 0x323842, 0x34373c, 0x323a4b, 0x4a3d53, 0x2e4957,
            0x354760,
        ];

        for &(sample, expected_label) in ALL_BADGE_SAMPLES {
            let spec = lookup_badge(sample).expect("badge sample must resolve");
            assert_eq!(spec.label, expected_label, "label mismatch for {sample}");
            assert_ne!(
                spec.light_color, spec.dark_color,
                "dual palette must differ for {sample}"
            );

            for bg in LIGHT_SURFACES {
                let ratio = contrast_ratio(spec.color(true), bg);
                assert!(
                    ratio >= 4.5,
                    "light badge {sample} (#{:06x}) on #{bg:06x} has contrast {ratio:.2}:1 < 4.5:1",
                    spec.color(true)
                );
            }
            for bg in DARK_SURFACES {
                let ratio = contrast_ratio(spec.color(false), bg);
                assert!(
                    ratio >= 4.5,
                    "dark badge {sample} (#{:06x}) on #{bg:06x} has contrast {ratio:.2}:1 < 4.5:1",
                    spec.color(false)
                );
            }
        }
    }

    #[test]
    fn lookup_handles_paths_case_and_kernel_configs() {
        assert_eq!(
            lookup_badge("drivers/video/ali14xx.c").map(|s| s.label),
            Some("C")
        );
        assert_eq!(
            lookup_badge(r"C:\repo\src\MAIN.CPP").map(|s| s.label),
            Some("C+")
        );
        assert_eq!(
            lookup_badge("arch/arm64/Kconfig.debug").map(|s| s.label),
            Some("K")
        );
        assert_eq!(lookup_badge(".config").map(|s| s.label), Some("K"));
        assert_eq!(
            lookup_badge("rockchip_defconfig").map(|s| s.label),
            Some("K")
        );
        assert_eq!(lookup_badge("Makefile.am").map(|s| s.label), Some("M"));
        assert!(lookup_badge("notes.txt").is_none());
        assert!(lookup_badge("README").is_none());
    }

    #[test]
    fn zero_alloc_lookup_handles_edge_cases_and_shared_specs() {
        assert_eq!(lookup_badge("Android.BP"), Some(BP_BADGE));
        assert_eq!(lookup_badge("build/rules.bp"), Some(BP_BADGE));
        assert_eq!(lookup_badge("ANDROID.MK"), Some(MAKE_BADGE));
        assert_eq!(lookup_badge("GNUmakefile.in"), Some(MAKE_BADGE));
        assert_eq!(lookup_badge("rules.Mk"), Some(MAKE_BADGE));
        assert_eq!(lookup_badge(".CONFIG"), Some(KCONFIG_BADGE));
        assert_eq!(lookup_badge("arm64_DEFCONFIG"), Some(KCONFIG_BADGE));
        assert_eq!(lookup_badge("README.MARKDOWN").map(|s| s.label), Some("M↓"));
        assert_eq!(lookup_badge("dir\\sub/file.C++").map(|s| s.label), Some("C+"));
        assert_eq!(lookup_badge("日志/系统.LOG").map(|s| s.label), Some("lg"));
        assert!(lookup_badge("file.markdownx").is_none());
        assert!(lookup_badge("file.日本語").is_none());
        assert!(lookup_badge("file.").is_none());
        assert!(lookup_badge("dir/").is_none());
        assert!(lookup_badge("").is_none());
    }
}
