use super::*;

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
                            linear_color_stop(rgba((p.accent << 8) | 0x0c), 0.),
                            linear_color_stop(rgba((base << 8) | 0x90), 1.),
                        )),
                ),
        )
    }
}
