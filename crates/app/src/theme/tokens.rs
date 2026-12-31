//! Shared workbench colors. Alpha-bearing tokens are RGBA; the rest are RGB.
use super::Palette;

fn luma(rgb: u32) -> u32 {
    ((rgb >> 16) * 54 + ((rgb >> 8) & 255) * 183 + (rgb & 255) * 19) >> 8
}

impl Palette {
    /// User-selectable literal colors must stay stable across theme changes.
    pub(crate) const SELECTION_PALETTE: [u32; 24] = [
        0x1E1E1E, 0x3A3A3A, 0x5A5A5A, 0x8A8A8A, 0xB8B8B8, 0xE8E8E8, 0x7A1F1F, 0xB33A3A, 0xE05A5A,
        0xFF7A7A, 0xC24E00, 0xE67E22, 0x9C7A00, 0xD4B106, 0x7A9A1E, 0x4CAF50, 0x1F7A5A, 0x18A999,
        0x0077B6, 0x2F80ED, 0x5B4BC4, 0x8E44AD, 0xB03A83, 0xD81B60,
    ];

    pub(crate) fn brackets(self) -> [u32; 3] {
        if self.is_light() {
            [0x7f5600, 0x8e35a0, 0x0451a5]
        } else {
            [0xd9b84e, 0xda70d6, 0x179fff]
        }
    }

    pub(crate) fn folder(self) -> u32 {
        if self.is_light() { 0x895c14 } else { 0xdcb67a }
    }

    pub(crate) fn aurora_glow(self) -> u32 {
        if self.is_light() { 0xffffff } else { 0xcfe8ff }
    }

    pub(crate) fn cloud_shadow(self) -> u32 {
        if self.is_light() { 0x26303d } else { 0x05080d }
    }

    pub(crate) fn suggestion_ink(self, surface: u32) -> u32 {
        if super::ratio(self.secondary, surface) >= 4.5 {
            self.secondary
        } else {
            self.primary
        }
    }

    pub(crate) const CLOSE_HOVER: u32 = 0xc42b1c;
    pub(crate) const CLOSE_PRESSED: u32 = 0xb22a1c;
    pub(crate) const SETTINGS_SCRIM: u32 = 0x00000042;

    pub(crate) fn is_light(self) -> bool {
        forge_ui::is_light_rgb(self.canvas)
    }

    /// Project this palette into the shared `forge_ui::UiTokens` design tokens.
    pub(crate) const fn ui_tokens(self) -> forge_ui::UiTokens {
        forge_ui::UiTokens {
            canvas: self.canvas,
            surface: self.surface,
            elevated: self.elevated,
            hover: self.hover,
            active: self.active,
            primary: self.primary,
            secondary: self.secondary,
            muted: self.muted,
            accent: self.accent,
            soft: self.soft,
            edge: self.edge,
            hairline: self.hairline,
            ok: self.ok,
            warn: self.warn,
            error: self.error,
        }
    }

    /// RGBA backdrop behind modal dialogs. Light themes dim with a neutral
    /// shadow instead of a white fog that washes out the content behind.
    pub(crate) const fn modal_scrim(self) -> u32 {
        self.ui_tokens().modal_scrim()
    }

    pub(crate) fn activity_ink(self) -> u32 {
        luma(self.primary) * 0x010101
    }

    pub(crate) const HOST_SWATCH_COUNT: u32 = 6;

    pub(crate) fn host_swatch(self, slot: u32) -> u32 {
        let colors = if self.is_light() {
            [0x00798f, 0xb43669, 0x1865af, 0x47821d, 0x7143b0, 0xa45614]
        } else {
            [0x3ec6e0, 0xe06c9f, 0x62b6ff, 0x8bd450, 0xb38cff, 0xf29f58]
        };
        colors[slot as usize % colors.len()]
    }

    pub(crate) fn cursor_band(self) -> u32 {
        if self.is_light() {
            0x0000000a
        } else {
            0xffffff0f
        }
    }

    pub(crate) fn indent_guide(self) -> u32 {
        if self.is_light() {
            0x00000018
        } else {
            0xffffff18
        }
    }

    pub(crate) fn smart_match_alpha(self) -> (u32, u32) {
        if self.is_light() {
            (0x24, 0x60)
        } else {
            (0x2e, 0x78)
        }
    }

    pub(crate) fn selection_overlay(self) -> u32 {
        (self.accent << 8) | if self.is_light() { 0x48 } else { 0x6b }
    }
}

#[cfg(test)]
mod tests {
    use crate::theme::{Palette, Theme, ratio};

    #[test]
    fn all_themes_classify_canvas_and_keep_suggestions_legible() {
        for theme in Theme::ALL {
            let p = theme.palette();
            assert_eq!(p.is_light(), forge_ui::is_light_rgb(p.canvas), "{theme:?}");
            assert_eq!(
                p.is_light(),
                ratio(p.primary, 0) < ratio(p.primary, 0xffffff),
                "{theme:?}"
            );
            for surface in [p.elevated, p.hover, p.active] {
                assert!(
                    ratio(surface, p.suggestion_ink(surface)) >= 4.5,
                    "{theme:?} {surface:x}"
                );
            }
        }
    }

    #[test]
    fn close_icon_and_brackets_meet_contrast_thresholds() {
        assert!(ratio(forge_ui::CLOSE_ICON_ON_DANGER, Palette::CLOSE_HOVER) >= 4.5);
        assert!(ratio(forge_ui::CLOSE_ICON_ON_DANGER, Palette::CLOSE_PRESSED) >= 4.5);
        for theme in Theme::ALL {
            let p = theme.palette();
            let brackets = p.brackets();
            for c in brackets {
                assert!(ratio(c, p.canvas) >= 4.5, "{theme:?} bracket {c:06x}");
            }
            if p.is_light() {
                assert!(
                    ratio(brackets[0], p.canvas) >= 5.4,
                    "{theme:?} light bracket 0"
                );
            }
        }
    }
}
