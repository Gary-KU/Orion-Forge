//! VS Code-style colored monospace file-type glyphs for the explorer,
//! open-editor list and top tab strip (no external icon assets needed).
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileBadge {
    pub label: &'static str,
    pub color: u32,
}

impl FileBadge {
    const fn from_spec(spec: forge_ui::file_icons::FileBadgeSpec, light: bool) -> Self {
        Self {
            label: spec.label,
            color: spec.color(light),
        }
    }
}

/// Backward-compatible badge lookup (defaults to the dark-theme badge palette).
#[cfg(test)]
pub(super) fn badge_for_name(name: &str) -> Option<FileBadge> {
    badge_for_name_themed(name, false)
}

/// Theme-aware file badge lookup selecting dark or light WCAG-safe palette colors.
pub(super) fn badge_for_name_themed(name: &str, light: bool) -> Option<FileBadge> {
    forge_ui::file_icons::lookup_badge(name).map(|spec| FileBadge::from_spec(spec, light))
}

/// Convenience badge lookup selecting dark or light palette colors from `Palette::is_light()`.
pub(super) fn badge_for_palette(name: &str, palette: crate::theme::Palette) -> Option<FileBadge> {
    badge_for_name_themed(name, palette.is_light())
}

/// Computes normalized square container size and optical glyph font size.
fn badge_metrics(label: &str, size: f32) -> (f32, f32) {
    let box_size = size.round().max(16.);
    let multi_char = label.chars().count() >= 2;
    let raw_text = if multi_char {
        (box_size * 0.62).max(forge_ui::TEXT_CAPTION)
    } else {
        (box_size * 0.72).max(11.5)
    };
    let text_size = (raw_text * 2.0).round() / 2.0;
    (box_size, text_size)
}

pub(super) fn render_badge(badge: FileBadge, size: f32) -> Div {
    let (box_size, text_size) = badge_metrics(badge.label, size);
    div()
        .w(px(box_size))
        .h(px(box_size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(forge_ui::R_XS))
        .font_family(fonts::mono())
        .font_weight(FontWeight::BOLD)
        .text_size(px(text_size))
        .line_height(px(text_size))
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

    #[test]
    fn themed_badges_switch_between_dark_and_light_palettes() {
        let dark = crate::theme::Theme::ModernDark.palette();
        let light = crate::theme::Theme::ModernLight.palette();
        let rs_dark = badge_for_palette("main.rs", dark).expect("rs dark badge");
        let rs_light = badge_for_palette("main.rs", light).expect("rs light badge");
        assert_eq!(rs_dark.label, "rs");
        assert_eq!(rs_light.label, "rs");
        assert_ne!(rs_dark.color, rs_light.color);
        assert_eq!(badge_for_name("main.rs"), Some(rs_dark));
        assert!(forge_ui::contrast_ratio(rs_light.color, light.surface) >= 4.5);
        assert!(forge_ui::contrast_ratio(rs_light.color, light.active) >= 4.5);
        assert!(
            forge_ui::contrast_ratio(rs_light.color, crate::theme::Theme::Linen.palette().active)
                >= 4.5
        );
        assert!(forge_ui::contrast_ratio(rs_dark.color, dark.canvas) >= 4.5);
        assert!(forge_ui::contrast_ratio(rs_dark.color, dark.active) >= 4.5);
        assert!(
            forge_ui::contrast_ratio(
                rs_dark.color,
                crate::theme::Theme::Graphite.palette().active
            ) >= 4.5
        );
    }

    #[test]
    fn optical_badge_metrics_scale_and_clamp_floors() {
        assert_eq!(badge_metrics("rs", 14.), (16., 11.0));
        assert_eq!(badge_metrics("rs", 16.), (16., 11.0));
        assert_eq!(badge_metrics("rs", 18.), (18., 11.0));
        assert_eq!(badge_metrics("C", 16.), (16., 11.5));
        assert_eq!(badge_metrics("C", 18.), (18., 13.0));
    }
}
