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

/// Returns the badge specification for a filename (matched by basename or extension).
/// Light-theme colors are tuned for >= 4.5:1 contrast on light surfaces (`#dacfb7`..`#fcfcfd`),
/// and dark-theme colors for >= 4.5:1 on dark surfaces (`#181818`..`#354760`).
pub fn lookup_badge(name: &str) -> Option<FileBadgeSpec> {
    let lower = name.to_ascii_lowercase();
    let base = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    match base {
        "cmakelists.txt" => {
            return Some(FileBadgeSpec {
                label: "CM",
                dark_color: 0x78bbf1,
                light_color: 0x165394,
            });
        }
        "dockerfile" => {
            return Some(FileBadgeSpec {
                label: "dk",
                dark_color: 0x79bde8,
                light_color: 0x0f568a,
            });
        }
        "android.bp" => {
            return Some(FileBadgeSpec {
                label: "bp",
                dark_color: 0x8ac55c,
                light_color: 0x2b6417,
            });
        }
        "android.mk" => {
            return Some(FileBadgeSpec {
                label: "M",
                dark_color: 0xeca575,
                light_color: 0x943e08,
            });
        }
        ".config" => {
            return Some(FileBadgeSpec {
                label: "K",
                dark_color: 0xd9ad82,
                light_color: 0x824b0e,
            });
        }
        _ => {}
    }

    let stem = base.split('.').next().unwrap_or(base);
    if matches!(stem, "makefile" | "gnumakefile" | "kbuild") {
        return Some(FileBadgeSpec {
            label: "M",
            dark_color: 0xeca575,
            light_color: 0x943e08,
        });
    }
    if stem == "kconfig"
        || base
            .rsplit('_')
            .next()
            .is_some_and(|token| token == "defconfig")
    {
        return Some(FileBadgeSpec {
            label: "K",
            dark_color: 0xd9ad82,
            light_color: 0x824b0e,
        });
    }

    let ext = base.rsplit_once('.').map(|(_, e)| e)?;
    let spec = match ext {
        "c" => FileBadgeSpec {
            label: "C",
            dark_color: 0x8bbcd1,
            light_color: 0x155c7a,
        },
        "h" => FileBadgeSpec {
            label: "h",
            dark_color: 0x84bcdc,
            light_color: 0x1d5b82,
        },
        "cpp" | "cc" | "cxx" | "c++" => FileBadgeSpec {
            label: "C+",
            dark_color: 0xc5abdb,
            light_color: 0x62348a,
        },
        "hpp" | "hh" | "hxx" | "h++" => FileBadgeSpec {
            label: "H+",
            dark_color: 0xc7a9e0,
            light_color: 0x6c3a94,
        },
        "rs" => FileBadgeSpec {
            label: "rs",
            dark_color: 0xdfa98a,
            light_color: 0x8e4318,
        },
        "py" | "pyi" | "pyw" => FileBadgeSpec {
            label: "py",
            dark_color: 0x8bbcd1,
            light_color: 0x155c7a,
        },
        "js" | "mjs" | "cjs" => FileBadgeSpec {
            label: "js",
            dark_color: 0xddca58,
            light_color: 0x705400,
        },
        "ts" | "tsx" | "jsx" | "mts" | "cts" => FileBadgeSpec {
            label: "ts",
            dark_color: 0x8bbcd1,
            light_color: 0x155c7a,
        },
        "go" => FileBadgeSpec {
            label: "go",
            dark_color: 0x4ec9b0,
            light_color: 0x0e6354,
        },
        "java" | "kt" => FileBadgeSpec {
            label: "jv",
            dark_color: 0xdfaa7d,
            light_color: 0x8c440a,
        },
        "sh" | "bash" | "zsh" | "ksh" | "fish" => FileBadgeSpec {
            label: ">_",
            dark_color: 0x98c379,
            light_color: 0x2c641a,
        },
        "ps1" | "psm1" => FileBadgeSpec {
            label: "ps",
            dark_color: 0x8dbae2,
            light_color: 0x17528a,
        },
        "dts" | "dtsi" | "dtso" => FileBadgeSpec {
            label: "dt",
            dark_color: 0x4ec9b0,
            light_color: 0x0e6354,
        },
        "json" | "jsonc" | "jsonl" | "ndjson" => FileBadgeSpec {
            label: "{}",
            dark_color: 0xd5af6d,
            light_color: 0x795008,
        },
        "toml" => FileBadgeSpec {
            label: "tm",
            dark_color: 0xdcaa90,
            light_color: 0x8a3b16,
        },
        "yaml" | "yml" => FileBadgeSpec {
            label: "ym",
            dark_color: 0xe4a3b2,
            light_color: 0x8f243e,
        },
        "xml" | "html" | "htm" | "svg" => FileBadgeSpec {
            label: "<>",
            dark_color: 0xeba1a6,
            light_color: 0x992630,
        },
        "css" | "scss" | "less" => FileBadgeSpec {
            label: "#",
            dark_color: 0x78bbf1,
            light_color: 0x165394,
        },
        "md" | "markdown" | "mdx" | "rst" => FileBadgeSpec {
            label: "M↓",
            dark_color: 0x84bcdc,
            light_color: 0x1d5b82,
        },
        "mk" => FileBadgeSpec {
            label: "M",
            dark_color: 0xeca575,
            light_color: 0x943e08,
        },
        "bp" => FileBadgeSpec {
            label: "bp",
            dark_color: 0x8ac55c,
            light_color: 0x2b6417,
        },
        "s" | "asm" => FileBadgeSpec {
            label: "S",
            dark_color: 0xd8a2e7,
            light_color: 0x732c8a,
        },
        "sql" => FileBadgeSpec {
            label: "db",
            dark_color: 0xd9ad82,
            light_color: 0x824b0e,
        },
        "log" => FileBadgeSpec {
            label: "lg",
            dark_color: 0xaeb5c1,
            light_color: 0x4b5563,
        },
        "csv" | "tsv" => FileBadgeSpec {
            label: "::",
            dark_color: 0x92c450,
            light_color: 0x39630d,
        },
        "patch" | "diff" => FileBadgeSpec {
            label: "±",
            dark_color: 0xeba1a6,
            light_color: 0x992630,
        },
        "ld" | "lds" => FileBadgeSpec {
            label: "ld",
            dark_color: 0xd6ae7a,
            light_color: 0x7c4e0a,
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
}
