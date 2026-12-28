use super::*;
use crate::weather::Sky;

impl Workspace {
    pub(crate) fn click_weather_preview(
        &mut self,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.weather.cancel_preview();
        cx.notify();
    }

    // Only the preview registers hit targets and keyboard focus. In particular,
    // no PTY, tab, sheet-dismiss target or drag handler is mounted underneath.
    pub(super) fn weather_preview(
        &mut self,
        sky: Sky,
        skin: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let reduced = self.prefs.motion_level() == appearance::MotionLevel::Reduced;
        let layer = self.weather.layer(skin, reduced, cx);
        if layer.is_some() && !reduced {
            window.request_animation_frame();
        }
        let backdrop_image = self.appearance.backdrop.image();
        let has_backdrop = backdrop_image.is_some();
        let has_layer = layer.is_some();
        let work_opacity = f32::from(self.appearance.backdrop.work_opacity(self.theme)) / 100.;
        let title = match sky {
            Sky::Aurora => "极光预览",
            Sky::Cloud => "遮云预览",
        };
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(skin.canvas))
            .font_family(fonts::ui())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .when_some(backdrop_image, |d, image| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .overflow_hidden()
                        .opacity(work_opacity)
                        .child(img(image).size_full().object_fit(ObjectFit::Cover)),
                )
            })
            .children(layer)
            .when(has_backdrop || has_layer, |d| {
                d.child(self.wallpaper_scrim())
            })
            .child(
                div()
                    .id("weather-preview")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor_pointer()
                    .flex()
                    .items_end()
                    .justify_center()
                    .pb(px(24.))
                    .on_click(cx.listener(Self::click_weather_preview))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(16.))
                            .h(px(36.))
                            .rounded_full()
                            .bg(rgb(skin.elevated))
                            .text_size(px(13.))
                            .text_color(rgb(skin.primary))
                            .child(title)
                            .child(
                                div()
                                    .text_color(rgb(skin.secondary))
                                    .child("点击或按 Esc 返回设置"),
                            ),
                    ),
            )
    }
}
