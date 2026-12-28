//! Nordlys weather. A long command's result is told by the sky behind the
//! terminal instead of a badge: success lets an aurora breathe once, failure
//! drifts a soft cloud bank across the moon. Each trigger paints one small
//! unpremultiplied BGRA texture (zero hard edges), composites it on the
//! background layer with gentle opacity/drift, and frees it when calm.
//! Command feedback never intercepts input. The explicit settings preview has
//! its own lifetime and a dedicated view, sharing the same background worker.
use crate::theme::Palette;
use gpui::{RenderImage, prelude::*, *};
use image::{Frame, Rgba, RgbaImage};
use std::{
    f32::consts::PI,
    sync::Arc,
    time::{Duration, Instant},
};

const AURORA_W: u32 = 960;
const AURORA_H: u32 = 300;
const CLOUD_W: u32 = 640;
const CLOUD_H: u32 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sky {
    Aurora,
    Cloud,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Recipe {
    seed: u32,
    sky: Sky,
    light: bool,
    preview: bool,
}

struct Active {
    sky: Sky,
    start: Instant,
    length: Duration,
    seed: u32,
    light: Option<bool>,
    texture: Option<Arc<RenderImage>>,
}

pub(crate) struct Weather {
    event: Option<Active>,
    preview: Option<Active>,
    // Only one CPU job per window. Repeated triggers replace the desired
    // event, without adding work to the executor's queue.
    in_flight: bool,
    expired: Vec<Arc<RenderImage>>,
    seed: u32,
}

impl Default for Weather {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x2545_f491, |d| d.subsec_nanos() | 1);
        Self {
            event: None,
            preview: None,
            in_flight: false,
            expired: Vec::new(),
            seed,
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// 0 → 1 → 0 with a soft attack, a short hold and a long release.
fn swell(t: f32, attack: f32, release: f32) -> f32 {
    if t < attack {
        smooth(t / attack)
    } else if t > 1. - release {
        smooth((1. - t) / release)
    } else {
        1.
    }
}

fn hsla(rgb: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = gpui::rgb(rgb).into();
    c.a = alpha.clamp(0., 1.);
    c
}

fn hash2(seed: u32, x: i32, y: i32) -> f32 {
    let v = seed.wrapping_add((x as u32).wrapping_mul(0x9e37_79b9))
        ^ (y as u32).wrapping_mul(0x8da6_b343);
    let v = (v ^ (v >> 16)).wrapping_mul(0x7feb_352d);
    let v = (v ^ (v >> 15)).wrapping_mul(0x846c_a68b);
    (v >> 8) as f32 / 16_777_216.
}

fn vnoise(seed: u32, x: f32, y: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = smooth(x - ix as f32);
    let fy = smooth(y - iy as f32);
    let a = hash2(seed, ix, iy);
    let b = hash2(seed, ix + 1, iy);
    let c = hash2(seed, ix, iy + 1);
    let d = hash2(seed, ix + 1, iy + 1);
    (a + (b - a) * fx) * (1. - fy) + (c + (d - c) * fx) * fy
}

fn fbm(seed: u32, x: f32, y: f32, octaves: u32) -> f32 {
    let mut sum = 0.;
    let mut amp = 0.5;
    let mut freq = 1.;
    let mut norm = 0.;
    for i in 0..octaves {
        sum += amp * vnoise(seed.wrapping_add(i.wrapping_mul(1013)), x * freq, y * freq);
        norm += amp;
        amp *= 0.5;
        freq *= 2.04;
    }
    sum / norm
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let k = t.clamp(0., 1.);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}

fn put_bgra(img: &mut RgbaImage, x: u32, y: u32, rgb: [f32; 3], alpha: f32) {
    let a = (alpha.clamp(0., 1.) * 255.).round() as u8;
    // GPUI atlas expects unpremultiplied BGRA.
    img.put_pixel(
        x,
        y,
        Rgba([
            rgb[2].clamp(0., 255.).round() as u8,
            rgb[1].clamp(0., 255.).round() as u8,
            rgb[0].clamp(0., 255.).round() as u8,
            a,
        ]),
    );
}

/// Paint two flowing, domain-warped aurora curtains with transparent borders.
fn paint_aurora(seed: u32, light: bool) -> RgbaImage {
    let mut img = RgbaImage::new(AURORA_W, AURORA_H);
    let hue_shift = (hash2(seed, 17, 3) - 0.5) * 26.;
    let (rim, mid, high) = if light {
        ([42., 158., 128.], [50., 136., 154.], [122., 94., 170.])
    } else {
        (
            [118. + hue_shift * 0.4, 240., 196. - hue_shift * 0.3],
            [92., 208. - hue_shift * 0.2, 224.],
            [168., 142., 236.],
        )
    };
    let peak = 0.18;
    let ph1 = hash2(seed, 1, 2) * PI * 2.;
    let ph2 = hash2(seed, 3, 4) * PI * 2.;
    let shift_x = (hash2(seed, 5, 6) - 0.5) * 0.14;
    let ribbons = [
        (0.50, 0.08, 1.7, ph1, 0.42, 1.0),
        (0.39, 0.07, 2.2, ph2, 0.36, 0.62),
    ];
    // Horizontal noise and ribbon profiles depend only on x. Keep rows
    // contiguous in memory, but sample the two hems just once per column.
    let columns: Vec<_> = (0..AURORA_W)
        .map(|x| {
            let u = x as f32 / (AURORA_W - 1) as f32;
            let edge_h = (u * PI).sin().max(0.).powf(1.35);
            let bands: [_; 2] = std::array::from_fn(|k| {
                let (base_y, amp, freq, ph, height, weight) = ribbons[k];
                let s = seed.wrapping_add(k as u32 * 4099);
                let wave = (u * freq * PI + ph).sin() * amp
                    + (fbm(s, (u + shift_x) * 2.4, 0.5, 3) - 0.5) * 0.12;
                (s, base_y + wave, height, weight)
            });
            (u, edge_h, bands)
        })
        .collect();
    for y in 0..AURORA_H {
        let v = y as f32 / (AURORA_H - 1) as f32;
        let edge_v = smooth(v / 0.14) * smooth((1. - v) / 0.14);
        for (x, &(u, edge_h, ref bands)) in columns.iter().enumerate() {
            let env = edge_h * edge_v;
            if env <= 0.001 {
                continue;
            }
            let warp = (fbm(seed, u * 3.1, v * 1.4, 3) - 0.5) * 0.09;
            let mut total_a = 0f32;
            let mut color_acc = [0f32; 3];
            for &(s, hem, height, weight) in bands {
                // Positive above the lower rim, negative below it.
                let above = hem - (v + warp * 0.35);
                let band = if above >= 0. {
                    let h = above / height;
                    (-h * 2.4).exp()
                } else {
                    let b = -above / (height * 0.22);
                    (-b * b * 2.6).exp()
                };
                if band <= 0.002 {
                    continue;
                }
                let rays = fbm(s.wrapping_add(77), u * 11. + warp * 4., v * 0.55, 4);
                let curtain = (0.35 + 1.05 * rays.powf(1.3)).clamp(0., 1.25);
                let a = (band * curtain * weight).clamp(0., 1.);
                let height_t = (above / height).clamp(0., 1.);
                let c = if height_t < 0.36 {
                    lerp3(rim, mid, height_t / 0.36)
                } else {
                    lerp3(mid, high, (height_t - 0.36) / 0.64)
                };
                total_a += a;
                for i in 0..3 {
                    color_acc[i] += c[i] * a;
                }
            }
            if total_a > 0.003 {
                let rgb = std::array::from_fn(|i| color_acc[i] / total_a);
                let final_a = (1. - (-total_a * 1.35).exp()) * peak * env;
                put_bgra(&mut img, x as u32, y, rgb, final_a);
            }
        }
    }
    img
}

/// Paint a soft wispy cloud bank with feathered transparent borders.
fn paint_cloud(seed: u32, light: bool) -> RgbaImage {
    let mut img = RgbaImage::new(CLOUD_W, CLOUD_H);
    let (top_rgb, bot_rgb) = if light {
        ([180., 188., 198.], [118., 128., 142.])
    } else {
        ([230., 240., 254.], [12., 18., 32.])
    };
    let peak = 0.18;
    let ox = hash2(seed, 9, 10) * 10.;
    let oy = hash2(seed, 11, 12) * 10.;
    for y in 0..CLOUD_H {
        let v = y as f32 / (CLOUD_H - 1) as f32;
        for x in 0..CLOUD_W {
            let u = x as f32 / (CLOUD_W - 1) as f32;
            let dx = (u - 0.5) / 0.47;
            let dy = (v - 0.5) / 0.45;
            // Warp the silhouette organically so it never reads as an ellipse.
            let n_warp = (fbm(seed, u * 2.6 + ox, v * 2.1 + oy, 3) - 0.5) * 0.42;
            let r = (dx * dx + dy * dy).sqrt() + n_warp;
            let mask = smooth((1. - r) / 0.55);
            if mask <= 0.002 {
                continue;
            }
            let detail = fbm(seed.wrapping_add(313), u * 5.2 + ox, v * 3.8 + oy, 5);
            // Dark canvases need a continuous body behind the silver edge.
            let opacity = smooth((detail - 0.24) / 0.56);
            let density = mask
                * if light {
                    opacity
                } else {
                    0.38 + 0.62 * opacity
                };
            if density <= 0.003 {
                continue;
            }
            // Gently flatten the underside and catch subtle silver sheen on top.
            let shade = if light {
                smooth((v - 0.12) / 0.68) * 0.72 + (1. - detail) * 0.28
            } else {
                smooth((v - 0.27 + (0.5 - detail) * 0.45) / 0.32)
            };
            let rgb = lerp3(top_rgb, bot_rgb, shade);
            let border = (u * PI).sin().max(0.) * (v * PI).sin().max(0.);
            put_bgra(&mut img, x, y, rgb, density * peak * border.powf(0.45));
        }
    }
    img
}

impl Weather {
    fn next(&mut self) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / 16_777_216.
    }

    /// Never the same twice: ±15 % duration and a fresh seed for the shapes.
    pub(crate) fn trigger(&mut self, sky: Sky) {
        if let Some(old) = self.event.take().and_then(|e| e.texture) {
            self.expired.push(old);
        }
        let base = match sky {
            Sky::Aurora => 4.6,
            Sky::Cloud => 5.6,
        };
        let length = base * (0.85 + 0.3 * self.unit());
        let seed = self.next();
        self.event = Some(Active {
            sky,
            start: Instant::now(),
            length: Duration::from_secs_f32(length),
            seed,
            light: None,
            texture: None,
        });
    }

    pub(crate) fn preview(&mut self, sky: Sky, reduced: bool) {
        self.cancel_preview();
        self.preview = Some(Active {
            sky,
            start: Instant::now(), // reset on texture delivery
            length: Duration::from_millis(if reduced { 1800 } else { 3600 }),
            seed: self.next(),
            light: None,
            texture: None,
        });
    }

    pub(crate) fn preview_sky(&self) -> Option<Sky> {
        self.preview.as_ref().map(|active| active.sky)
    }

    pub(crate) fn cancel_preview(&mut self) {
        if let Some(tex) = self.preview.take().and_then(|active| active.texture) {
            self.expired.push(tex);
        }
    }

    fn expire_preview(&mut self, seed: u32) -> bool {
        if self.preview.as_ref().is_some_and(|e| e.seed == seed) {
            self.cancel_preview();
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn active(&self) -> bool {
        self.event
            .as_ref()
            .is_some_and(|e| e.start.elapsed() < e.length)
    }

    fn request(&mut self, light: bool, reduced: bool) -> Option<Recipe> {
        let preview = self.preview.is_some();
        let e = self.preview.as_mut().or(self.event.as_mut())?;
        // Reduced motion still gets a real, stationary preview on request.
        let desired = (preview || !reduced).then_some(light);
        if e.light != desired {
            e.light = desired;
            if let Some(old) = e.texture.take() {
                self.expired.push(old);
            }
        }
        if desired.is_none() || e.texture.is_some() || self.in_flight {
            return None;
        }
        self.in_flight = true;
        Some(Recipe {
            seed: e.seed,
            sky: e.sky,
            light,
            preview,
        })
    }

    fn finish(&mut self, recipe: Recipe, pixels: RgbaImage) -> Option<Duration> {
        self.in_flight = false;
        // A different command, theme, or reduced-motion setting can win
        // while the CPU job is running. Stale pixels never reach the atlas.
        let target = if recipe.preview {
            &mut self.preview
        } else {
            &mut self.event
        };
        if let Some(e) = target.as_mut()
            && e.seed == recipe.seed
            && e.sky == recipe.sky
            && e.light == Some(recipe.light)
        {
            e.texture = Some(Arc::new(RenderImage::new([Frame::new(pixels)])));
            e.start = Instant::now();
            return recipe.preview.then_some(e.length);
        }
        None
    }

    // The native motion smoke test observes lifetime without retaining images.
    pub(crate) fn texture_probe(&self) -> Option<(Sky, std::sync::Weak<RenderImage>)> {
        let event = self.preview.as_ref().or(self.event.as_ref())?;
        Some((event.sky, Arc::downgrade(event.texture.as_ref()?)))
    }

    pub(crate) fn release(&mut self, cx: &mut App) {
        self.cancel_preview();
        if let Some(tex) = self.event.take().and_then(|e| e.texture) {
            cx.drop_image(tex, None);
        }
        for tex in self.expired.drain(..) {
            cx.drop_image(tex, None);
        }
    }

    /// Waiting for pixels needs no animation frames. Completion only holds
    /// a weak entity handle, so closing the window cannot resurrect a layer.
    pub(crate) fn layer(
        &mut self,
        p: Palette,
        reduced: bool,
        cx: &mut Context<crate::Workspace>,
    ) -> Option<Div> {
        let preview = self.preview.is_some();
        if reduced && !preview {
            if let Some(old) = self.event.take().and_then(|e| e.texture) {
                self.expired.push(old);
            }
            if !self.expired.is_empty() {
                let old = std::mem::take(&mut self.expired);
                cx.defer(move |cx| {
                    for tex in old {
                        cx.drop_image(tex, None);
                    }
                });
            }
            return None;
        }
        let light = p.is_light();
        if let Some(recipe) = self.request(light, reduced) {
            let job = cx.background_executor().spawn(async move {
                match recipe.sky {
                    Sky::Aurora => paint_aurora(recipe.seed, recipe.light),
                    Sky::Cloud => paint_cloud(recipe.seed, recipe.light),
                }
            });
            cx.spawn(async move |this, cx| {
                let pixels = job.await;
                let duration = this.update(cx, |s, cx| {
                    let duration = s.weather.finish(recipe, pixels);
                    cx.notify();
                    duration
                });
                if let Ok(Some(delay)) = duration {
                    // A single wake also works for static previews and hidden
                    // windows. A stale timer must never close a later preview.
                    Timer::after(delay).await;
                    let _ = this.update(cx, |s, cx| {
                        if s.weather.expire_preview(recipe.seed) {
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        if !self.expired.is_empty() {
            let old = std::mem::take(&mut self.expired);
            cx.defer(move |cx| {
                for tex in old {
                    cx.drop_image(tex, None);
                }
            });
        }
        let active = self.preview.as_ref().or(self.event.as_ref())?;
        active.texture.as_ref()?;
        let elapsed = active.start.elapsed();
        let length = active.length;
        if elapsed >= length {
            if preview {
                // The one-shot timer restores the sheet, not the paint pass.
                return None;
            }
            if let Some(old) = self.event.take().and_then(|e| e.texture) {
                cx.defer(move |cx| cx.drop_image(old, None));
            }
            return None;
        }
        let t = elapsed.as_secs_f32() / length.as_secs_f32();
        // Enter mid-attack so the first uploaded frame already shows the
        // effect. Keep the actual command's full fade-in untouched.
        let t = match (preview, reduced) {
            (true, true) => 0.45,
            (true, false) => 0.24 + t * 0.76,
            _ => t,
        };
        let sky = active.sky;
        let seed = active.seed;
        let tex = active.texture.clone();
        let mut layer = div().absolute().inset_0().overflow_hidden();
        match sky {
            Sky::Aurora => {
                let e = swell(t, 0.32, 0.48);
                // The whole scene brightens gently, as if clouds parted.
                layer = layer.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hsla(p.aurora_glow(), 0.045 * e)),
                );
                if let Some(tex) = tex {
                    let drift = (t - 0.5) * 0.06;
                    layer = layer.child(
                        div()
                            .absolute()
                            .left(relative(-0.04 + drift))
                            .top(relative(-0.02))
                            .w(relative(1.08))
                            .h(relative(0.42))
                            .opacity(e)
                            .child(img(tex).size_full().object_fit(ObjectFit::Fill)),
                    );
                }
            }
            Sky::Cloud => {
                let e = swell(t, 0.27, 0.42);
                layer = layer.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hsla(p.cloud_shadow(), 0.11 * e)),
                );
                if let Some(tex) = tex {
                    // Ease in from the left, linger over the moon, drift on.
                    let travel = 0.72 * smooth(t / 0.36) + 0.38 * smooth((t - 0.54) / 0.46);
                    let y = 0.01 + hash2(seed, 2, 7) * 0.05;
                    layer = layer.child(
                        div()
                            .absolute()
                            .left(relative(-0.42 + travel))
                            .top(relative(y))
                            .w(relative(0.76))
                            .h(relative(0.36))
                            .opacity(e)
                            .child(img(tex).size_full().object_fit(ObjectFit::Fill)),
                    );
                }
            }
        }
        Some(layer)
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui exports its own `test` attribute.
    use super::{
        AURORA_H, AURORA_W, CLOUD_H, CLOUD_W, Duration, Instant, Sky, Weather, paint_aurora,
        paint_cloud, swell,
    };

    #[test]
    fn swell_is_continuous_and_returns_to_calm() {
        let mut last = swell(0., 0.3, 0.45);
        assert_eq!(last, 0.);
        for i in 1..=1000 {
            let v = swell(i as f32 / 1000., 0.3, 0.45);
            assert!((v - last).abs() < 0.02, "step at {i}");
            assert!((0. ..=1.).contains(&v));
            last = v;
        }
        assert_eq!(last, 0.);
    }

    #[test]
    fn events_vary_and_expire() {
        let mut w = Weather::default();
        assert!(!w.active());
        w.trigger(Sky::Aurora);
        let first = w.event.as_ref().unwrap().seed;
        w.trigger(Sky::Aurora);
        let second = w.event.as_ref().unwrap().seed;
        assert!(w.active());
        assert_ne!(first, second);
        for (sky, base) in [(Sky::Aurora, 4.6), (Sky::Cloud, 5.6)] {
            for _ in 0..50 {
                w.trigger(sky);
                let len = w.event.as_ref().unwrap().length.as_secs_f32();
                assert!(len >= base * 0.85 - 1e-3 && len <= base * 1.15 + 1e-3);
            }
        }
        w.event.as_mut().unwrap().start = Instant::now() - Duration::from_secs(10);
        assert!(!w.active());
    }

    #[test]
    fn bursts_and_theme_changes_discard_stale_pixels_before_upload() {
        let mut w = Weather::default();
        let pixels = || image::RgbaImage::new(2, 2);
        w.trigger(Sky::Aurora);
        let old = w.request(false, false).unwrap();
        for _ in 0..32 {
            w.trigger(Sky::Cloud);
            assert!(w.request(false, false).is_none());
        }
        assert_eq!(w.finish(old, pixels()), None);
        assert!(w.event.as_ref().unwrap().texture.is_none());
        let dark = w.request(false, false).unwrap();
        assert!(w.request(true, false).is_none());
        assert_eq!(w.finish(dark, pixels()), None);
        assert!(w.event.as_ref().unwrap().texture.is_none());
        let light = w.request(true, false).unwrap();
        assert_eq!(w.finish(light, pixels()), None);
        assert!(w.event.as_ref().unwrap().texture.is_some());
        assert!(w.request(true, false).is_none());
        assert!(w.request(true, true).is_none());
        assert_eq!(w.expired.len(), 1);
        assert!(w.event.as_ref().unwrap().texture.is_none());
        assert!(!w.in_flight);
    }

    #[test]
    fn manual_preview_is_isolated_from_command_feedback_and_stale_timers() {
        let mut w = Weather::default();
        let pixels = || image::RgbaImage::new(2, 2);
        w.trigger(Sky::Cloud);
        let command = w.request(false, false).unwrap();
        w.preview(Sky::Aurora, false);
        assert!(w.request(false, false).is_none());
        assert_eq!(w.finish(command, pixels()), None);
        let preview = w.request(false, false).unwrap();
        assert!(preview.preview);
        w.preview.as_mut().unwrap().start = Instant::now() - Duration::from_secs(20);
        let since = Instant::now();
        assert_eq!(
            w.finish(preview, pixels()),
            Some(Duration::from_millis(3600))
        );
        assert!(w.preview.as_ref().unwrap().start >= since);
        assert_eq!(w.texture_probe().unwrap().0, Sky::Aurora);
        w.cancel_preview();
        assert_eq!(w.texture_probe().unwrap().0, Sky::Cloud);
        w.preview(Sky::Cloud, true);
        let still = w.request(false, true).unwrap();
        assert!(!w.expire_preview(preview.seed));
        w.trigger(Sky::Aurora);
        assert_eq!(w.finish(still, pixels()), Some(Duration::from_millis(1800)));
        assert_eq!(w.texture_probe().unwrap().0, Sky::Cloud);
        assert!(w.expire_preview(still.seed));
        let next = w.request(false, false).unwrap();
        assert!(!next.preview);
        assert_eq!(next.sky, Sky::Aurora);
    }

    #[test]
    fn cancelling_preview_while_rendering_never_installs_late_pixels() {
        let mut w = Weather::default();
        w.preview(Sky::Aurora, false);
        let old = w.request(false, false).unwrap();
        w.cancel_preview();
        w.preview(Sky::Cloud, false);
        assert_eq!(w.finish(old, image::RgbaImage::new(2, 2)), None);
        assert!(w.texture_probe().is_none());
        assert_eq!(w.request(false, false).unwrap().sky, Sky::Cloud);
    }

    #[test]
    fn dark_cloud_has_visible_highlights_over_charcoal() {
        for seed in [1, 42, 99, 1024, u32::MAX] {
            let cloud = paint_cloud(seed, false);
            // Composite the green channel over a representative dark sky.
            // With peak opacity capped at 0.18, silver cloud rims still lift
            // the charcoal backdrop by >= 10 levels across > 5% of the frame.
            let visible = cloud
                .pixels()
                .filter(|p| (i32::from(p[1]) - 36) * i32::from(p[3]) >= 10 * 255)
                .count();
            assert!(
                visible > (CLOUD_W * CLOUD_H / 20) as usize,
                "seed {seed}: {visible}"
            );
        }
    }

    #[test]
    fn weather_textures_dissolve_transparently_at_every_border() {
        for light in [false, true] {
            for (img, w, h) in [
                (paint_aurora(42, light), AURORA_W, AURORA_H),
                (paint_cloud(99, light), CLOUD_W, CLOUD_H),
            ] {
                let mut peak = 0u8;
                for p in img.pixels() {
                    peak = peak.max(p[3]);
                }
                assert!(peak >= 24, "texture too faint: {peak}");
                assert!(peak <= 46, "texture exceeds 0.18 peak opacity: {peak}");
                for x in 0..w {
                    assert_eq!(img.get_pixel(x, 0)[3], 0);
                    assert_eq!(img.get_pixel(x, h - 1)[3], 0);
                }
                for y in 0..h {
                    assert_eq!(img.get_pixel(0, y)[3], 0);
                    assert_eq!(img.get_pixel(w - 1, y)[3], 0);
                }
                // No sharp step / hard edge anywhere inside the texture.
                for x in (0..w).step_by(8) {
                    for y in 1..h {
                        let da = img.get_pixel(x, y)[3].abs_diff(img.get_pixel(x, y - 1)[3]);
                        assert!(da <= 16, "sharp vertical seam at ({x}, {y}): {da}");
                    }
                }
            }
        }
    }
}
