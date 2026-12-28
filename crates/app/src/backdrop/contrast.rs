//! CPU-side visibility limits. Compute once at decode, never sample the
//! compositor or change explicit SGR colours to compensate for a picture.
use crate::theme::{Theme, ratio};

use forge_editor::token;

pub(super) const TOKENS: [u32; 9] = [
    token::COMMENT,
    token::KEYWORD,
    token::TYPE,
    token::FUNCTION,
    token::STRING,
    token::NUMBER,
    token::STORAGE,
    token::MACRO,
    token::FIELD,
];

const PRIMARY_MIN: f64 = 7.0;
const INACTIVE_PRIMARY_MIN: f64 = 5.0;
const TOKEN_MIN: f64 = 3.5;

/// Per-channel bounds also enclose bilinear interpolation and every crop.
pub(super) struct Range {
    low: [u8; 3],
    high: [u8; 3],
}
impl Default for Range {
    fn default() -> Self {
        Self {
            low: [255; 3],
            high: [0; 3],
        }
    }
}
impl Range {
    pub(super) fn include(&mut self, rgba: &[u8]) {
        if rgba[3] == 0 {
            return;
        }
        for (i, &v) in rgba[..3].iter().enumerate() {
            self.low[i] = self.low[i].min(v);
            self.high[i] = self.high[i].max(v);
        }
    }

    fn worst(&self, t: Theme, pct: u8) -> u32 {
        let p = t.palette();
        let dark = !p.is_light();
        let mut channels = p.canvas.to_be_bytes();
        for (i, base) in channels[1..].iter_mut().enumerate() {
            // Treat nonzero alpha as opaque. Round towards the foreground.
            let source = if dark {
                self.high[i].max(*base)
            } else {
                self.low[i].min(*base)
            };
            let v = i32::from(*base);
            let delta = (i32::from(source) - v) * i32::from(pct);
            *base = (v + (delta + delta.signum() * 99) / 100) as u8;
        }
        u32::from_be_bytes(channels)
    }

    pub(super) fn limit(&self, t: Theme) -> u8 {
        let p = t.palette();
        // The lowest-contrast preset ink bounds all of its brighter (dark
        // themes) or darker (paper themes) siblings on the same canvas.
        let weakest = p
            .ansi()
            .into_iter()
            .skip(1)
            .chain(TOKENS.map(|v| p.ink(v, true)))
            .map(|v| p.contrast(v, false))
            .min_by(|a, b| ratio(*a, p.canvas).total_cmp(&ratio(*b, p.canvas)))
            .unwrap_or(p.primary);
        let mut lo = 0;
        let mut hi = 41;
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            let bg = self.worst(t, mid);
            if ratio(p.primary, bg) >= PRIMARY_MIN
                && ratio(p.contrast(p.primary, false), bg) >= INACTIVE_PRIMARY_MIN
                && ratio(weakest, bg) >= TOKEN_MIN
            {
                lo = mid;
            } else {
                hi = mid
            }
        }
        lo
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_presets_survive_extreme_pixels_and_focus_changes() {
        let mut bounds = Range::default();
        bounds.include(&[0, 0, 0, 255]);
        bounds.include(&[255; 4]);
        for t in Theme::ALL {
            let p = t.palette();
            let cap = bounds.limit(t);
            assert!((5..40).contains(&cap), "{t:?} {cap}");
            for strength in [5, 10, 15, 20, 28, 35, 40] {
                let bg = bounds.worst(t, strength.min(cap));
                for active in [true, false] {
                    let fg = p.contrast(p.primary, active);
                    assert!(
                        ratio(fg, bg)
                            >= if active {
                                PRIMARY_MIN
                            } else {
                                INACTIVE_PRIMARY_MIN
                            },
                        "{t:?}: {strength}"
                    );
                    for color in p
                        .ansi()
                        .into_iter()
                        .skip(1)
                        .chain(TOKENS.map(|id| p.ink(id, true)))
                    {
                        assert!(
                            ratio(p.contrast(color, active), bg) >= TOKEN_MIN,
                            "{t:?}: {color:x}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn canvas_matched_images_keep_full_range() {
        for t in Theme::ALL {
            let mut bounds = Range::default();
            let [_, r, g, b] = t.palette().canvas.to_be_bytes();
            bounds.include(&[r, g, b, 255]);
            bounds.include(&[255 - r, 255 - g, 255 - b, 0]);
            assert_eq!(bounds.limit(t), 40);
        }
    }
}
