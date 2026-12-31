//! Core semantic color tokens, theme surface bundle ([`UiTokens`]), and WCAG
//! contrast helpers.

/// High-contrast white icon foreground on danger close button hover/pressed states
/// (`#C42B1C` -> 5.66:1, `#B22A1C` -> 6.48:1).
pub const CLOSE_ICON_ON_DANGER: u32 = 0xffffff;

/// Neutral dark modal scrim for light themes (`0x0000_0038`, alpha 56).
const LIGHT_MODAL_SCRIM: u32 = 0x0000_0038;

/// Default alpha byte for canvas-tinted dark-theme modal scrims (`0x78`, alpha 120).
const DARK_MODAL_SCRIM_ALPHA: u32 = 0x78;

/// Maximum alpha allowed for weighted light-theme overlays (`0x70`, alpha 112).
const LIGHT_MODAL_SCRIM_CAP: f32 = 112.;

/// Theme-derived semantic color bundle mirroring `app::theme::Palette`.
///
/// `soft`, `edge`, and `hairline` are 32-bit `RRGGBBAA` values for `gpui::rgba`;
/// all other fields are opaque 24-bit `RRGGBB` values for `gpui::rgb`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiTokens {
    /// Primary content canvas background (`RRGGBB`).
    pub canvas: u32,
    /// Chrome, sidebar, and toolbar surface background (`RRGGBB`).
    pub surface: u32,
    /// Floating panel, modal, and menu surface background (`RRGGBB`).
    pub elevated: u32,
    /// Hovered control background (`RRGGBB`).
    pub hover: u32,
    /// Pressed or inactive control fill background (`RRGGBB`).
    pub active: u32,
    /// Primary body and heading foreground ink (`RRGGBB`).
    pub primary: u32,
    /// Secondary and auxiliary foreground ink (`RRGGBB`).
    pub secondary: u32,
    /// Disabled or low-emphasis foreground ink (`RRGGBB`).
    pub muted: u32,
    /// Theme emphasis, active indicator, and toggle-on fill (`RRGGBB`).
    pub accent: u32,
    /// Translucent accent tint fill (`RRGGBBAA`).
    pub soft: u32,
    /// Standard control and container border stroke (`RRGGBBAA`).
    pub edge: u32,
    /// Subtle structural divider stroke (`RRGGBBAA`).
    pub hairline: u32,
    /// Semantic success color (`RRGGBB`).
    pub ok: u32,
    /// Semantic warning color (`RRGGBB`).
    pub warn: u32,
    /// Semantic error / destructive color (`RRGGBB`).
    pub error: u32,
}

impl UiTokens {
    /// Returns `true` when this theme's `canvas` surface is perceptually light.
    pub const fn is_light(self) -> bool {
        is_light_rgb(self.canvas)
    }

    /// RGBA backdrop scrim behind modal dialogs.
    ///
    /// Light themes dim with a neutral dark veil (`0x0000_0038`) rather than
    /// tinting with `canvas` (which creates white fog); dark themes tint with
    /// `canvas` at alpha `0x78`.
    pub const fn modal_scrim(self) -> u32 {
        if self.is_light() {
            LIGHT_MODAL_SCRIM
        } else {
            (self.canvas << 8) | DARK_MODAL_SCRIM_ALPHA
        }
    }

    /// Scales only the low alpha byte of [`Self::modal_scrim`] by `progress`
    /// clamped to `0.0..=1.0`, preserving RGB channels during reveal animations.
    pub fn modal_scrim_scaled(self, progress: f32) -> u32 {
        let p = if progress.is_nan() {
            0.
        } else {
            progress.clamp(0., 1.)
        };
        let base = self.modal_scrim();
        let alpha = (((base & 0xff) as f32) * p).round().clamp(0., 255.) as u32;
        (base & 0xffff_ff00) | alpha
    }

    /// Scales modal/menu scrim alpha proportionally by `weight` and reveal
    /// `progress` (`0.0..=1.0`) without introducing white fog on light themes.
    ///
    /// `weight == 1.0` matches [`Self::modal_scrim_scaled`]. Use `weight < 1.0`
    /// (e.g. `0.45`) for lighter menu backdrops and `weight > 1.0` for denser
    /// modal sheets. Light-theme alpha is capped at `0x70` (`112`) and
    /// dark-theme alpha at `0xff` (`255`).
    pub fn modal_scrim_weighted(self, weight: f32, progress: f32) -> u32 {
        let w = if weight.is_nan() { 0. } else { weight.max(0.) };
        let p = if progress.is_nan() {
            0.
        } else {
            progress.clamp(0., 1.)
        };
        let base = self.modal_scrim();
        let cap = if self.is_light() {
            LIGHT_MODAL_SCRIM_CAP
        } else {
            255.
        };
        let alpha = (((base & 0xff) as f32) * w * p).round().clamp(0., cap) as u32;
        (base & 0xffff_ff00) | alpha
    }
}

/// Single source of truth for light vs dark background detection across all views.
pub const fn is_light_rgb(rgb: u32) -> bool {
    let r = (rgb >> 16) & 0xff;
    let g = (rgb >> 8) & 0xff;
    let b = rgb & 0xff;
    (r * 299 + g * 587 + b * 114) / 1000 >= 128
}

/// sRGB relative luminance per WCAG 2.1.
pub fn relative_luminance(rgb: u32) -> f32 {
    fn channel(c: u32) -> f32 {
        let s = (c & 0xff) as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(rgb >> 16) + 0.7152 * channel(rgb >> 8) + 0.0722 * channel(rgb)
}

/// WCAG 2.1 contrast ratio between two RGB hex colors (1.0 ..= 21.0).
pub fn contrast_ratio(a: u32, b: u32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT_TOKENS: UiTokens = UiTokens {
        canvas: 0xf8f9fa,
        surface: 0xf1f3f4,
        elevated: 0xfcfcfd,
        hover: 0xe8eaed,
        active: 0xdadce0,
        primary: 0x1f1f1f,
        secondary: 0x5c6065,
        muted: 0x757b81,
        accent: 0x155dc1,
        soft: 0x155dc124,
        edge: 0x1f1f1f22,
        hairline: 0x1f1f1f17,
        ok: 0x326b49,
        warn: 0x815811,
        error: 0xa2403b,
    };

    const DARK_TOKENS: UiTokens = UiTokens {
        canvas: 0x181818,
        surface: 0x1f1f1f,
        elevated: 0x252526,
        hover: 0x2a2d2e,
        active: 0x34373c,
        primary: 0xd8dde6,
        secondary: 0x9ca2a8,
        muted: 0x7b828c,
        accent: 0x6ab0f3,
        soft: 0x6ab0f324,
        edge: 0xffffff22,
        hairline: 0xffffff14,
        ok: 0x8eb898,
        warn: 0xe4ba72,
        error: 0xea8981,
    };

    #[test]
    fn close_icon_on_danger_meets_wcag_aa() {
        assert!(
            contrast_ratio(CLOSE_ICON_ON_DANGER, 0xc42b1c) >= 4.5,
            "CLOSE_ICON_ON_DANGER on #C42B1C must be >= 4.5:1"
        );
        assert!(
            contrast_ratio(CLOSE_ICON_ON_DANGER, 0xb22a1c) >= 4.5,
            "CLOSE_ICON_ON_DANGER on #B22A1C must be >= 4.5:1"
        );
    }

    #[test]
    fn is_light_rgb_classifies_representative_surfaces() {
        for light in [
            0xffffff, 0xf8f9fa, 0xf5f3ee, 0xf1f3f4, 0xece9e1, 0xdadce0, 0xf3f5f8,
        ] {
            assert!(is_light_rgb(light), "#{light:06x} should be light");
        }
        for dark in [0x000000, 0x101318, 0x181818, 0x1e1e1e, 0x252526, 0x34373c] {
            assert!(!is_light_rgb(dark), "#{dark:06x} should be dark");
        }
    }

    #[test]
    fn contrast_ratio_bounds_and_symmetry() {
        assert!((contrast_ratio(0x000000, 0xffffff) - 21.0).abs() < 1e-3);
        assert!((contrast_ratio(0x336699, 0x336699) - 1.0).abs() < 1e-6);
        assert!(
            (contrast_ratio(0xc42b1c, 0xffffff) - contrast_ratio(0xffffff, 0xc42b1c)).abs() < 1e-6
        );
    }

    #[test]
    fn modal_scrim_uses_neutral_dark_on_light_and_canvas_on_dark() {
        assert!(LIGHT_TOKENS.is_light());
        assert!(!DARK_TOKENS.is_light());
        assert_eq!(LIGHT_TOKENS.modal_scrim(), 0x0000_0038);
        assert_eq!(DARK_TOKENS.modal_scrim(), (0x181818 << 8) | 0x78);
    }

    #[test]
    fn modal_scrim_scaled_clamps_bounds_and_preserves_rgb() {
        assert_eq!(LIGHT_TOKENS.modal_scrim_scaled(-0.5), 0x0000_0000);
        assert_eq!(LIGHT_TOKENS.modal_scrim_scaled(0.0), 0x0000_0000);
        assert_eq!(LIGHT_TOKENS.modal_scrim_scaled(0.5), 0x0000_001c);
        assert_eq!(
            LIGHT_TOKENS.modal_scrim_scaled(1.0),
            LIGHT_TOKENS.modal_scrim()
        );
        assert_eq!(
            LIGHT_TOKENS.modal_scrim_scaled(2.0),
            LIGHT_TOKENS.modal_scrim()
        );
        assert_eq!(LIGHT_TOKENS.modal_scrim_scaled(f32::NAN), 0x0000_0000);

        assert_eq!(DARK_TOKENS.modal_scrim_scaled(-1.0), 0x1818_1800);
        assert_eq!(DARK_TOKENS.modal_scrim_scaled(0.0), 0x1818_1800);
        assert_eq!(DARK_TOKENS.modal_scrim_scaled(0.5), 0x1818_183c);
        assert_eq!(
            DARK_TOKENS.modal_scrim_scaled(1.0),
            DARK_TOKENS.modal_scrim()
        );
        assert_eq!(
            DARK_TOKENS.modal_scrim_scaled(4.0),
            DARK_TOKENS.modal_scrim()
        );
        assert_eq!(DARK_TOKENS.modal_scrim_scaled(f32::NAN), 0x1818_1800);
    }

    #[test]
    fn modal_scrim_weighted_scales_proportionally_without_white_fog() {
        for progress in [0.0, 0.5, 1.0] {
            assert_eq!(
                LIGHT_TOKENS.modal_scrim_weighted(1.0, progress),
                LIGHT_TOKENS.modal_scrim_scaled(progress)
            );
            assert_eq!(
                DARK_TOKENS.modal_scrim_weighted(1.0, progress),
                DARK_TOKENS.modal_scrim_scaled(progress)
            );
        }

        // Lighter menu scrim keeps neutral dark RGB on light themes.
        let light_menu = LIGHT_TOKENS.modal_scrim_weighted(0.45, 1.0);
        assert_eq!(light_menu & 0xffff_ff00, 0x0000_0000);
        assert_eq!(light_menu & 0xff, 25);

        let dark_menu = DARK_TOKENS.modal_scrim_weighted(0.45, 1.0);
        assert_eq!(dark_menu, 0x1818_1836);

        // High weights cap light alpha at 112 (0x70) and dark alpha at 255 (0xff).
        assert_eq!(LIGHT_TOKENS.modal_scrim_weighted(10.0, 1.0), 0x0000_0070);
        assert_eq!(DARK_TOKENS.modal_scrim_weighted(10.0, 1.0), 0x1818_18ff);

        // Negative and NaN weights collapse alpha cleanly without mutating RGB.
        assert_eq!(LIGHT_TOKENS.modal_scrim_weighted(-1.0, 1.0), 0x0000_0000);
        assert_eq!(DARK_TOKENS.modal_scrim_weighted(f32::NAN, 1.0), 0x1818_1800);
    }
}
