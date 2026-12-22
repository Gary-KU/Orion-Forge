//! Deterministic single-frame landscape studies for the workbench background.
//! All distances are in pixels at the reference print size. No user data or IO.
use image::{Rgba, RgbaImage};
mod north;
pub(crate) use north::Hour;

// Keep OS calls out of north.rs, which is also included by the standalone
// artwork compiler. The desktop phase follows local time, including DST.
impl Hour {
    pub(crate) fn now() -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::SystemInformation::GetLocalTime;
            let mut t = std::mem::MaybeUninit::uninit();
            // SAFETY: GetLocalTime fills the entire SYSTEMTIME before returning.
            let hour = unsafe {
                GetLocalTime(t.as_mut_ptr());
                t.assume_init().wHour
            };
            Self::at(u32::from(hour))
        }
        #[cfg(unix)]
        {
            // SAFETY: time accepts a null output pointer; localtime_r writes to
            // caller-owned memory. Read tm only on success, never a shared tm.
            let mut local = std::mem::MaybeUninit::uninit();
            let now = unsafe { libc::time(std::ptr::null_mut()) };
            if now == -1 || unsafe { libc::localtime_r(&now, local.as_mut_ptr()) }.is_null() {
                return Self::Day;
            }
            Self::at(unsafe { local.assume_init() }.tm_hour as u32)
        }
        #[cfg(not(any(windows, unix)))]
        Self::Day
    }
}

const W: u32 = 1920;
const H: u32 = 1080;
use north::{Ink, light as shade, noise, tint as mix};

fn pixel(c: Ink) -> Rgba<u8> {
    Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
}

fn ink(p: &Rgba<u8>) -> Ink {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

struct Seed(u32);
impl Seed {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.
    }
}

fn cloud(x: f32, y: f32) -> f32 {
    noise(x, y)
        + 0.49 * noise(x * 2.15 + 13., y * 2.04)
        + 0.24 * noise(x * 4.1, y * 4.4 + 43.)
        + 0.12 * noise(x * 8.7, y * 8.3)
}

// Poll on the outer traversal only. Never read the cancellation flag while
// shading individual pixels or generating a tree's branches.
fn checkpoint(step: u32, cancelled: &impl Fn() -> bool) -> Option<()> {
    (!step.is_multiple_of(32) || !cancelled()).then_some(())
}

fn sky(cancelled: &impl Fn() -> bool) -> Option<RgbaImage> {
    if cancelled() {
        return None;
    }
    let top = [144., 165., 171.];
    let horizon = [232., 224., 206.];
    let sun = [249., 232., 196.];
    let center = 420.;
    let mut img = RgbaImage::new(W, H);
    for y in 0..H {
        checkpoint(y + 1, cancelled)?;
        let h = y as f32;
        let base = mix(top, horizon, h / 600.);
        for x in 0..W {
            let u = x as f32;
            let light = 1. / (1. + ((u - center) / 430.).powi(2) + ((h - 480.) / 250.).powi(2));
            let haze = cloud(u / 610. + 9., h / 170. + 11.);
            let layer = cloud((u + h * 0.54) / 280., h / 52.);
            let c = mix(base, sun, light * 0.65);
            let disk = 69. - ((u - center).powi(2) + (h - 379.).powi(2)).sqrt();
            img.put_pixel(
                x,
                y,
                pixel(mix(
                    shade(c, 9. * haze + 3. * layer),
                    [253., 242., 211.],
                    disk,
                )),
            );
        }
    }
    Some(img)
}

// A shallow tide and three overlapping dune crests with wind-combed grass.
fn dunes(img: &mut RgbaImage, seed: &mut Seed, cancelled: &impl Fn() -> bool) -> Option<()> {
    for y in 568..870 {
        checkpoint(y - 568, cancelled)?;
        let d = (y - 568) as f32;
        for x in 0..W {
            let u = x as f32;
            let swell = noise(u / 133., d / 10.) + noise(u / 68., d * 0.63);
            let wave = noise(u / 320., d / 33.);
            let light = 1. / (1. + ((u - 370.) / (180. + d)).powi(2));
            let c = mix([181., 185., 175.], [107., 140., 143.], 0.14 + d / 250.);
            let c = mix(c, [245., 221., 185.], light * (0.58 + swell * 0.3));
            img.put_pixel(x, y, pixel(shade(c, 7. * swell + 6. * wave)));
        }
    }
    for (layer, (level, slope, sand, shadow)) in [
        (691., -234., [221., 211., 186.], [152., 148., 131.]),
        (820., 212., [224., 211., 184.], [138., 129., 115.]),
        (975., -283., [211., 190., 157.], [111., 106., 92.]),
    ]
    .into_iter()
    .enumerate()
    {
        let id = layer as f32;
        let ridge = |u: f32| {
            level
                + slope * (u / 1920. - 0.5)
                + 44. * noise(u / 650. + 2., id + 5.)
                + 22. * (u / 195. + id * 2.).sin()
                + 4. * cloud(u / 110., id)
        };
        for x in 0..W {
            checkpoint(x, cancelled)?;
            let u = x as f32;
            let top = ridge(u);
            let facing = (ridge(u + 33.) - ridge(u - 33.)) / 67.;
            for y in top as u32..H {
                let d = (y as f32 - top).max(0.);
                let grain = noise(u / 75., y as f32 / 28.) * 2.;
                let folds = (1. - 1. / (1. + d * 0.018)) * 0.63
                    + facing * 0.67
                    + 0.14 * noise(u / 300., d / 240.);
                let crest = (1. - d / 19.).max(0.) * 7.;
                let ripple = ((u * 0.27 + y as f32 + 16. * noise(u / 149., d / 91.)) * 0.47).sin();
                let c = mix(sand, shadow, folds);
                img.put_pixel(x, y, pixel(shade(c, grain + crest + ripple * 2.5)));
            }
        }
        for clump in 0..[180, 260, 425][layer] {
            checkpoint(clump, cancelled)?;
            let u = seed.unit() * 1920.;
            let density = noise(u / 136., id + 4.) + 0.5 * noise(u / 43., id + 1.);
            if density < -0.13 || (layer == 2 && u < 1080.) {
                continue;
            }
            let v = ridge(u) + seed.unit().powi(2) * 72.;
            let size = (15. + id * 27.) * (0.34 + seed.unit()) * (0.72 + density * 0.32);
            for _ in 0..13 {
                let h = size * (0.16 + seed.unit());
                let tilt = (seed.unit() - 0.61) * h;
                let start = u + seed.unit() * 9.;
                let grass = shade(mix(shadow, [94., 89., 56.], 0.6), seed.unit() * 70. - 20.);
                let plume = seed.unit() < 0.11;
                for line in 0..h as i32 {
                    let t = line as f32 / h;
                    let x = (start + t * tilt - h * t * t * 0.23) as i32;
                    let y = (v - line as f32) as i32;
                    if let Some(p) = img.get_pixel_mut_checked(x as u32, y as u32) {
                        let k = if plume && t > 0.83 {
                            0.85
                        } else {
                            0.85 - t * 0.43
                        };
                        *p = pixel(mix(ink(p), grass, k * (t * 5.5).min(1.)));
                    }
                }
            }
        }
    }
    Some(())
}

/// 0 mist forest, 1 fjord, 2 coastal dunes, 3 Nordlys fjord in the light of
/// the current local hour. Never publish a partial image.
pub(super) fn render_until(index: usize, cancelled: &impl Fn() -> bool) -> Option<RgbaImage> {
    render_at(index, Hour::now(), cancelled)
}

pub(super) fn render_at(
    index: usize,
    hour: Hour,
    cancelled: &impl Fn() -> bool,
) -> Option<RgbaImage> {
    if index < 2 || index == 3 {
        if cancelled() {
            return None;
        }
        let hour = if index == 3 { hour } else { Hour::Day };
        let mut img = RgbaImage::new(W, H);
        north::paint(img.as_mut(), W, H, index == 0, hour, cancelled)?;
        return (!cancelled()).then_some(img);
    }
    let mut seed = Seed(0x4e6f7264);
    let mut img = sky(cancelled)?;
    dunes(&mut img, &mut seed, cancelled)?;
    // rows_mut preserves the original row-major order of random samples.
    for (y, row) in img.rows_mut().enumerate() {
        checkpoint(y as u32, cancelled)?;
        for p in row {
            let grain = (seed.unit() - seed.unit()) * 7.;
            *p = pixel(shade(ink(p), grain));
        }
    }
    (!cancelled()).then_some(img)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn cancellation_stops_before_allocation_or_partway_through_the_sky() {
        for index in 0..4 {
            assert!(render_until(index, &|| true).is_none());
        }
        let polls = Cell::new(0);
        let image = render_until(0, &|| {
            polls.set(polls.get() + 1);
            polls.get() >= 2
        });
        assert!(image.is_none());
        assert_eq!(polls.get(), 2);
    }

    #[test]
    fn portrait_plates_are_distinct_cached_pngs_with_the_same_layout() {
        let first = crate::backdrop::cover(false);
        let second = crate::backdrop::cover(true);
        assert_ne!(first.id(), second.id());
        assert!(std::sync::Arc::ptr_eq(
            &first,
            &crate::backdrop::cover(false)
        ));
        for plate in [first, second] {
            let reader = image::ImageReader::new(std::io::Cursor::new(&plate.bytes))
                .with_guessed_format()
                .unwrap();
            assert_eq!(reader.format(), Some(image::ImageFormat::Png));
            assert_eq!(reader.into_dimensions().unwrap(), (720, 872));
        }
    }

    #[test]
    fn nordlys_hours_are_distinct_and_night_is_darkest() {
        let mean = |hour| {
            let img = render_at(3, hour, &|| false).unwrap();
            let sum: u64 = img
                .pixels()
                .step_by(97)
                .map(|p| p[0] as u64 + p[1] as u64 + p[2] as u64)
                .sum();
            if let Some(dir) = std::env::var_os("FORGETERM_DUMP") {
                img.save(std::path::Path::new(&dir).join(format!("nordlys-{hour:?}.png")))
                    .unwrap();
            }
            sum
        };
        let [dawn, day, dusk, night] = [Hour::Dawn, Hour::Day, Hour::Dusk, Hour::Night].map(mean);
        assert!(
            night * 2 < dusk && dusk < day && dawn < day,
            "{dawn} {day} {dusk} {night}"
        );
        assert_eq!(Hour::at(6), Hour::Dawn);
        assert_eq!(Hour::at(12), Hour::Day);
        assert_eq!(Hour::at(18), Hour::Dusk);
        assert_eq!(Hour::at(23), Hour::Night);
        assert_eq!(Hour::at(3), Hour::Night);
    }

    #[test]
    fn every_scene_checks_before_painting_its_first_layer() {
        let mut image = RgbaImage::new(1, 1);
        let mut seed = Seed(1);
        for forest in [true, false] {
            assert!(north::paint(image.as_mut(), W, H, forest, Hour::Day, &|| true).is_none());
        }
        assert!(dunes(&mut image, &mut seed, &|| true).is_none());
        assert_eq!(seed.0, 1);
    }
}
