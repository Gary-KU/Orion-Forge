//! VS Code-style colored monospace file-type glyphs for the explorer,
//! open-editor list and top tab strip (no external icon assets needed).
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileBadge {
    pub label: &'static str,
    pub color: u32,
}

pub(super) fn badge_for_name(name: &str) -> Option<FileBadge> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = base.split('.').next().unwrap_or(base);
    if stem.eq_ignore_ascii_case("Makefile")
        || stem.eq_ignore_ascii_case("GNUmakefile")
        || stem.eq_ignore_ascii_case("Kbuild")
    {
        return Some(FileBadge {
            label: "M",
            color: 0xe08c4f,
        });
    }
    if stem.eq_ignore_ascii_case("Kconfig")
        || base.eq_ignore_ascii_case(".config")
        || base
            .rsplit('_')
            .next()
            .is_some_and(|t| t.eq_ignore_ascii_case("defconfig"))
    {
        return Some(FileBadge {
            label: "K",
            color: 0x6f9fb8,
        });
    }
    let ext = base
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let (label, color) = match ext.as_str() {
        "c" => ("C", 0x519aba),
        "h" => ("h", 0x7eb8da),
        "cpp" | "cc" | "cxx" | "c++" => ("C+", 0xa074c4),
        "hpp" | "hxx" | "hh" | "h++" => ("H+", 0xb38cff),
        "mk" => ("M", 0xe08c4f),
        "bp" => ("bp", 0x5ea8e0),
        "dts" | "dtsi" | "dtso" => ("dt", 0x4ec9b0),
        "xml" | "html" | "htm" | "svg" => ("<>", 0xe37933),
        "sh" | "bash" | "zsh" | "ksh" => (">_", 0x98c379),
        "py" | "pyi" | "pyw" => ("py", 0x5ca4d6),
        "rs" => ("rs", 0xde935f),
        "json" | "jsonl" | "ndjson" => ("{}", 0xcb9b43),
        "toml" => ("tm", 0xb886c9),
        "yaml" | "yml" => ("ym", 0xc678dd),
        "md" | "markdown" | "mdx" => ("M↓", 0x519aba),
        "csv" | "tsv" => ("::", 0x8dc149),
        "go" => ("go", 0x4ec9b0),
        "js" | "mjs" | "cjs" => ("js", 0xddca58),
        "ts" | "mts" | "cts" => ("ts", 0x4d9ad6),
        "patch" | "diff" => ("±", 0xe06c75),
        "s" | "asm" => ("S", 0x9e9aa8),
        "ld" | "lds" => ("ld", 0xc99652),
        _ => return None,
    };
    Some(FileBadge { label, color })
}

pub(super) fn render_badge(badge: FileBadge, size: f32) -> Div {
    let text_size = if badge.label.chars().count() >= 2 {
        10.5
    } else {
        13.
    };
    div()
        .w(px(size))
        .h(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .font_family(fonts::mono())
        .font_weight(FontWeight::BOLD)
        .text_size(px(text_size))
        .text_color(rgb(badge.color))
        .child(badge.label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn maps_embedded_and_kernel_file_badges() {
        assert_eq!(badge_for_name("ali14xx.c").map(|b| b.label), Some("C"));
        assert_eq!(badge_for_name("hdmitx_sys.h").map(|b| b.label), Some("h"));
        assert_eq!(badge_for_name("AudioALSA.cpp").map(|b| b.label), Some("C+"));
        assert_eq!(badge_for_name("Makefile").map(|b| b.label), Some("M"));
        assert_eq!(badge_for_name("Kconfig").map(|b| b.label), Some("K"));
        assert_eq!(badge_for_name("X1015.dts").map(|b| b.label), Some("dt"));
        assert_eq!(badge_for_name("buildinfo.sh").map(|b| b.label), Some(">_"));
        assert_eq!(
            badge_for_name("audio_policy.xml").map(|b| b.label),
            Some("<>")
        );
        assert_eq!(badge_for_name("ko_order.csv").map(|b| b.label), Some("::"));
        assert!(badge_for_name("notes.txt").is_none());
    }
}
