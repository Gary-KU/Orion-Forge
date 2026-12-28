//! Core semantic color tokens and WCAG contrast helpers.

/// High-contrast white icon foreground on danger close button hover/pressed states
/// (`#C42B1C` -> 5.66:1, `#B22A1C` -> 6.48:1).
pub const CLOSE_ICON_ON_DANGER: u32 = 0xffffff;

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
}
