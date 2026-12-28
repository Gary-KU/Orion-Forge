use super::*;

const GLASS_TOP_ALPHA: u32 = 0xcc;
const GLASS_BOTTOM_ALPHA: u32 = 0xe8;
const GLASS_ACCENT_WEIGHT: u32 = 10;

fn mix_rgb(a: u32, b: u32, weight: u32) -> u32 {
    let channel = |shift: u32| {
        let a = (a >> shift) & 255;
        let b = (b >> shift) & 255;
        ((a * (256 - weight) + b * weight + 128) >> 8) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Workspace {
    /// Tint the cached wallpaper with the current palette. A theme-only
    /// gradient also works when the user has disabled their wallpaper.
    pub(crate) fn glass_surface(&self, base: u32, radius: f32) -> Div {
        if !self.prefs.glass {
            return div().relative().rounded(px(radius)).bg(rgb(base));
        }
        let p = self.theme.palette();
        let backdrop = &self.appearance.backdrop;
        let opacity = (backdrop.opacity() as f32 / 100.).min(0.10);
        let top_tint = mix_rgb(base, p.accent, GLASS_ACCENT_WEIGHT);
        div().relative().rounded(px(radius)).bg(rgb(base)).child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .overflow_hidden()
                .when_some(backdrop.frost().filter(|_| opacity > 0.), |d, plate| {
                    d.child(
                        img(plate)
                            .size_full()
                            .object_fit(ObjectFit::Fill)
                            .opacity(opacity),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(radius))
                        .bg(linear_gradient(
                            155.,
                            linear_color_stop(rgba((top_tint << 8) | GLASS_TOP_ALPHA), 0.),
                            linear_color_stop(rgba((base << 8) | GLASS_BOTTOM_ALPHA), 1.),
                        )),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{GLASS_ACCENT_WEIGHT, GLASS_BOTTOM_ALPHA, GLASS_TOP_ALPHA, mix_rgb};
    use crate::theme::{Theme, ratio};

    #[test]
    fn glass_veil_keeps_secondary_legible_over_extreme_wallpapers() {
        for theme in Theme::ALL {
            let p = theme.palette();
            for base in [p.surface, p.elevated] {
                let top_tint = mix_rgb(base, p.accent, GLASS_ACCENT_WEIGHT);
                for wallpaper in [0xffffff, 0x000000] {
                    // Maximum 10% frosted wallpaper bleed, then 0xcc -> 0xe8 veil.
                    let frosted = mix_rgb(base, wallpaper, 26);
                    let top = mix_rgb(frosted, top_tint, GLASS_TOP_ALPHA);
                    let bottom = mix_rgb(frosted, base, GLASS_BOTTOM_ALPHA);
                    assert!(
                        ratio(p.secondary, top) >= 4.5,
                        "{theme:?} top glass on {wallpaper:06x}"
                    );
                    assert!(
                        ratio(p.secondary, bottom) >= 4.5,
                        "{theme:?} bottom glass on {wallpaper:06x}"
                    );
                }
            }
        }
    }
}
