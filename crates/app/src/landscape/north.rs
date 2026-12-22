//! Fjord plate. The native wallpaper renderer and the standalone artwork
//! compiler use the same geometry, with independent framing for each aspect.
pub(super) type Ink = [f32; 3];

/// Light of day for the Nordlys fjord. The two classic plates use `Day`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hour {
    Dawn,
    Day,
    Dusk,
    Night,
}

impl Hour {
    pub(crate) fn at(hour: u32) -> Self {
        match hour {
            5..=7 => Self::Dawn,
            8..=16 => Self::Day,
            17..=18 => Self::Dusk,
            _ => Self::Night,
        }
    }

    /// Colour grade applied after the daylight plate is painted. `v` is the
    /// vertical position (0 top, 1 bottom) so skies tint more than water.
    fn grade(self, c: Ink, v: f32) -> Ink {
        match self {
            Self::Day => c,
            Self::Dawn => light(tint(c, [234., 172., 164.], 0.30 * (1. - v * 0.5)), -14.),
            Self::Dusk => tint(
                tint(c, [226., 138., 92.], 0.30 * (1. - v * 0.5)),
                [44., 40., 72.],
                0.12 + v * 0.18,
            ),
            Self::Night => tint(c.map(|x| x * 0.30), [16., 26., 50.], 0.38 - v * 0.1),
        }
    }
}
pub(super) fn tint(a: Ink, b: Ink, t: f32) -> Ink {
    let k = t.clamp(0., 1.);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}
pub(super) fn light(a: Ink, v: f32) -> Ink {
    a.map(|c| c + v)
}

fn hash(x: i32, y: i32) -> f32 {
    let v = (x as u32).wrapping_mul(0x9e3779b9) ^ (y as u32).wrapping_mul(0x8da6b343);
    let v = (v ^ (v >> 16)).wrapping_mul(0x7feb352d);
    let v = (v ^ (v >> 15)).wrapping_mul(0x846ca68b);
    (v >> 8) as f32 / 8_388_608. - 1.
}
pub(super) fn noise(x: f32, y: f32) -> f32 {
    let i = x.floor() as i32;
    let j = y.floor() as i32;
    let f = |t: f32| t * t * (3. - 2. * t);
    let u = f(x - i as f32);
    let v = f(y - j as f32);
    let row = |k| hash(i, k) * (1. - u) + hash(i + 1, k) * u;
    row(j) * (1. - v) + row(j + 1) * v
}
fn profile(x: f32, points: &[f32]) -> f32 {
    let p = x.clamp(0., 0.99999) * (points.len() - 1) as f32;
    let i = p as usize;
    points[i] + (points[i + 1] - points[i]) * (p - i as f32)
}

/// One bit per sky pixel. Only active while foreground objects are painted.
#[derive(Default)]
struct SkyMask(Vec<u8>);
impl SkyMask {
    fn new(pixels: usize) -> Self {
        Self(vec![0xff; pixels.div_ceil(8)])
    }
    fn cover(&mut self, pixel: usize) {
        if let Some(bits) = self.0.get_mut(pixel / 8) {
            *bits &= !(1 << (pixel % 8));
        }
    }
    fn open(&self, pixel: usize) -> bool {
        self.0
            .get(pixel / 8)
            .is_some_and(|bits| bits & (1 << (pixel % 8)) != 0)
    }
}

struct Paper<'a> {
    sky: SkyMask,
    w: i32,
    h: i32,
    buf: &'a mut [u8],
}
impl Paper<'_> {
    fn get(&self, x: i32, y: i32) -> Ink {
        let pos = ((y * self.w + x) * 4) as usize;
        std::array::from_fn(|i| self.buf[pos + i] as f32)
    }
    fn dot(&mut self, x: i32, y: i32, c: Ink) {
        if x < 0 || x >= self.w || y < 0 || y >= self.h {
            return;
        }
        let pos = ((y * self.w + x) * 4) as usize;
        self.sky.cover(pos / 4);
        self.buf[pos..pos + 4].copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
    }

    fn fir(&mut self, x: i32, base: i32, height: i32, color: Ink) {
        let lean = hash(x, base) * 0.046;
        let spread = 0.105 + hash(x, height) * 0.035;
        for y in 0..height {
            let cy = base - height + y;
            let cx = x + ((height - y) as f32 * lean) as i32;
            self.dot(cx, cy, color);
            if y > height * 9 / 10 || y < 2 || hash(cy, cx) < -0.43 {
                continue;
            }
            for side in [-1, 1] {
                let width = (y as f32 * spread * (1. + hash(cy, side * x) * 0.62)) as i32;
                for u in 1..=width {
                    let v = cy + (u as f32 * 0.45 + hash(u, cy) * 1.5) as i32;
                    self.dot(cx + side * u, v, color);
                    if height > 60 && hash(cy, u) > -0.6 {
                        self.dot(cx + side * u, v + 1, color);
                    }
                }
            }
        }
    }

    // One small timber house gives the distant peaks a scale.
    fn cabin(&mut self, x: i32, y: i32, size: f32) {
        let timber = [159., 92., 56.];
        let pine = [46., 53., 49.];
        for j in -(size as i32)..(size as i32 / 3) {
            for i in -(size as i32)..=(size as i32) {
                let u = i as f32 / size;
                let v = j as f32 / size;
                let pitch = (u + 0.33).abs() * 0.73 - 0.73;
                let eave = pitch.min(-0.37);
                let ink = if (-0.63..-0.54).contains(&u) && v < -0.50 && v > -0.89
                    || (-0.89..0.95).contains(&u) && v > eave - 0.055 && v < eave + 0.018
                    || (0.12..0.94).contains(&u) && v > -0.73 && v < -0.37
                    || (-0.32..0.45).contains(&u) && v > -0.73 && v < eave
                {
                    pine
                } else if (-0.78..0.82).contains(&u) && v > eave && v < 0.10 {
                    if v > -0.28
                        && v < -0.09
                        && ((-0.59..-0.42).contains(&u) || (0.30..0.46).contains(&u))
                    {
                        [240., 195., 119.]
                    } else {
                        light(timber, if u > 0.12 { -30. } else { 0. } + hash(i, 1) * 12.)
                    }
                } else {
                    continue;
                };
                self.dot(x + i, y + j, ink);
            }
        }
    }
}

pub(super) fn paint(
    buf: &mut [u8],
    width: u32,
    height: u32,
    mist: bool,
    hour: Hour,
    cancelled: &impl Fn() -> bool,
) -> Option<()> {
    let (w, h) = (width as i32, height as i32);
    let mut p = Paper {
        w,
        h,
        buf,
        sky: SkyMask::default(),
    };
    let fw = w as f32;
    let fh = h as f32;
    let sky = if mist {
        [144., 160., 157.]
    } else {
        [150., 172., 183.]
    };
    let paper = [235., 231., 212.];
    let sun = if mist { 0.32 } else { 0.64 };
    let shore = if mist { h } else { (fh * 0.646) as i32 };
    let scale = fw.min(fh);
    let lens = scale * 0.068;
    for y in 0..shore {
        if y % 32 == 0 && cancelled() {
            return None;
        }
        let v = y as f32 / fh;
        let base = tint(sky, paper, v * 2.2);
        for x in 0..w {
            let u = x as f32 / fw;
            let r = ((u - sun) * fw).powi(2) + ((v - 0.222) * fh).powi(2);
            let fog = noise(u * 3.4 + 18., v * 15.) * 8. + noise(u * 12. + v, v * 50.) * 2.7;
            let c = tint(
                base,
                [245., 226., 192.],
                0.52 / (1. + r / (lens * lens * 9.)),
            );
            let disk = ((lens - r.sqrt()) * 1.4).clamp(0., 1.);
            p.dot(x, y, tint(light(c, fog), [253., 242., 211.], disk));
        }
    }
    if hour == Hour::Night {
        p.sky = SkyMask::new((shore * w) as usize);
    }

    for (x, y, r) in [
        (0.29, 0.185, 0.012),
        (0.35, 0.159, 0.008),
        (0.38, 0.176, 0.005),
    ] {
        let span = (r * scale) as i32;
        let x = if mist { 1. - x } else { x };
        for i in -span..=span {
            let t = i as f32 / span.max(1) as f32;
            let wing = (0.37 * t.abs() - 0.22 * t * t + 0.14 * t) * span as f32;
            let row = (y * fh - wing) as i32;
            p.dot((x * fw) as i32 + i, row, [76., 93., 94.]);
            if i.abs() * 2 < span {
                p.dot((x * fw) as i32 + i, row + 1, [85., 97., 96.]);
            }
        }
    }
    let ridges: [(&[f32], Ink); 6] = [
        (
            &[
                0.34, 0.38, 0.315, 0.355, 0.29, 0.355, 0.32, 0.40, 0.33, 0.36, 0.28, 0.34,
            ],
            [170., 183., 179.],
        ),
        (
            &[
                0.35, 0.31, 0.26, 0.375, 0.415, 0.38, 0.42, 0.45, 0.35, 0.37, 0.33,
            ],
            [124., 149., 155.],
        ),
        (
            &[
                0.51, 0.54, 0.56, 0.54, 0.49, 0.47, 0.41, 0.34, 0.37, 0.3, 0.255,
            ],
            [99., 129., 138.],
        ),
        (
            &[0.32, 0.38, 0.39, 0.47, 0.49, 0.54, 0.55, 0.605, 0.64, 0.73],
            [72., 103., 111.],
        ),
        (
            &[
                0.72, 0.71, 0.675, 0.625, 0.61, 0.59, 0.55, 0.53, 0.475, 0.44,
            ],
            [48., 81., 86.],
        ),
        (
            &[0.50, 0.53, 0.57, 0.61, 0.625, 0.67, 0.70],
            [32., 65., 66.],
        ),
    ];
    for (i, (points, color)) in ridges.into_iter().enumerate() {
        let id = i as f32;
        let color = if mist {
            tint(color, [84., 106., 88.], 0.25)
        } else {
            color
        };
        let crest = |u: f32| {
            let base = profile(u, points);
            let rough = 0.021 * noise(u * 14., id * 17.)
                + 0.01 * noise(u * 38., id + 76.)
                + 0.004 * noise(u * 97., id + 82.)
                + 0.002 * noise(u * 287., id + 8.);
            if mist {
                0.114 + 0.085 * id + 0.55 * base + 0.062 * noise(u * 4.7, id + 32.) + rough * 0.4
            } else {
                base + rough
            }
        };
        for x in 0..w {
            if x % 32 == 0 && cancelled() {
                return None;
            }
            let u = x as f32 / fw;
            let top = crest(u);
            let slope = (crest(u + 0.006) - crest(u - 0.006)) * 28.;
            let line = (top * fh) as i32;
            for y in line..shore {
                let v = y as f32 / fh;
                let d = v - top;
                let face = u + (v - top) * (if i % 2 == 0 { 0.38 } else { -0.43 });
                let detail = noise(face * 54., v * 7. + id) * 6. + noise(face * 190., v * 28.) * 3.;
                let mut c = light(color, slope * 4. + detail * 0.65);
                if !mist && i < 3 {
                    let snow = 0.322 - v
                        + 0.036 * slope
                        + noise(face * 126., v * 76.) * 0.017
                        + hash(x, y) * 0.006
                        + noise(face * 49., v * 24.) * 0.027;
                    c = tint(c, paper, (snow * 210.).clamp(0., 0.52));
                }
                let fog = if mist { 0.78 - id * 0.055 } else { 0.34 };
                let band = ((d + 0.023 * noise(u * 4., v * 16.)) / 0.115).clamp(0., 1.);
                p.dot(x, y, tint(c, [200., 210., 201.], fog * band));
            }
            if line < shore && (i >= 3 || mist) && hash(x, 123) > -0.2 {
                let ht = scale
                    * (0.007 + id * if mist { 0.014 } else { 0.0018 })
                    * (1. + 0.54 * hash(x, 3));
                p.fir(x, line + 2, ht as i32, light(color, hash(x, 86) * 6.));
            }
        }
    }
    // A broken reflection rather than a mirror-symmetric lower half.
    for y in shore..h {
        if y % 32 == 0 && cancelled() {
            return None;
        }
        let d = (y - shore) as f32;
        for x in 0..w {
            let u = x as f32 / fw;
            let wave = noise(u * 43., d * 0.53) + noise(u * 7., d * 0.22) * 0.63;
            let a = (x as f32 + wave * d * 0.095).clamp(0., fw - 1.) as i32;
            let b =
                (shore as f32 - 1. - d * (1.18 + wave * 0.33)).clamp(0., shore as f32 - 1.) as i32;
            let c = tint(p.get(a, b), [90., 128., 132.], 0.22 + 0.89 * d / fh);
            let stripe = (1. - (u - sun + 0.1 * wave).abs() * 8.).max(0.);
            p.dot(x, y, tint(light(c, wave * 10.), paper, stripe * 0.54));
        }
    }

    for side in 0..2 {
        if mist {
            for i in 0..160 {
                let u = hash(i, 13 + side).abs() * 0.74;
                let a = if side == 0 { u } else { 1. - u };
                let height = scale * (0.28 - u * 0.34) * (0.82 + hash(i, 145) * 0.49);
                p.fir(
                    (a * fw) as i32,
                    h + 3,
                    height as i32,
                    light([26., 50., 49.], hash(i, 14) * 12.),
                );
            }
            continue;
        }
        let pine = if side == 0 {
            [31., 58., 56.]
        } else {
            [21., 43., 44.]
        };
        let end = if side == 0 { 0.53 } else { 0.38 };
        let rise = |u: f32| {
            if side == 0 {
                0.72 + 0.13 * u
            } else {
                0.834 + 0.265 * u
            }
        };
        for x in 0..w {
            if x % 32 == 0 && cancelled() {
                return None;
            }
            let u = x as f32 / fw;
            let a = if side == 0 { x } else { w - 1 - x };
            if u > end {
                break;
            }
            let base = rise(u) + noise(u * 31., 43.) * 0.003;
            let y = (base * fh) as i32;
            let depth = ((end - u) * fh * if side == 0 { 0.21 } else { 0.59 }) as i32;
            for j in y + depth..h {
                let v = (j - y - depth) as f32 / fh;
                let ripple = noise(u * 36., v * 260.);
                let reflection = (0.71 - v * 5. + ripple * 0.17).max(0.) * (1. - u / end);
                p.dot(a, j, tint(p.get(a, j), pine, reflection));
            }
            for j in y..(y + depth).min(h) {
                p.dot(a, j, light(pine, hash(a, j) * 4.));
            }
            if u < end * 0.53 || u > 0.40 {
                let ht = ((end - u) * 0.19 * scale * (1. + hash(a, 64) * 0.58)) as i32;
                p.fir(a, y + 2, ht, light(pine, hash(a, 36) * 13.));
            }
        }
        if side == 0 {
            p.cabin((fw * 0.33) as i32, (fh * rise(0.33)) as i32, scale * 0.039);
        }
        for i in 0..55 {
            let u = hash(i, 13 + side).abs() * 0.24;
            let a = if side == 0 { u } else { 1. - u };
            let ht = (0.29 - u) * (1. + hash(i, side) * 0.5);
            p.fir(
                (a * fw) as i32,
                (rise(u) * fh) as i32 + 2,
                (ht * scale) as i32,
                light(pine, hash(i, 49) * 9.),
            );
        }
    }
    let bare_sky = std::mem::take(&mut p.sky);
    for y in 0..h {
        if y % 32 == 0 && cancelled() {
            return None;
        }
        let v = y as f32 / fh;
        for x in 0..w {
            let mut c = hour.grade(light(p.get(x, y), hash(x, y) * 4.3), v);
            if y < shore && bare_sky.open((y * w + x) as usize) {
                // Moon in place of the sun, with a cool halo.
                let u = x as f32 / fw;
                let r = (((u - sun) * fw).powi(2) + ((v - 0.222) * fh).powi(2)).sqrt();
                let halo = 0.30 / (1. + (r / (lens * 2.4)).powi(2));
                c = tint(c, [150., 170., 205.], halo);
                c = tint(
                    c,
                    [228., 234., 242.],
                    ((lens * 0.82 - r) * 1.4).clamp(0., 1.),
                );
                // Sparse stars, denser and brighter towards the zenith.
                let s = hash(x * 7 + 3, y * 5 + 11);
                let fade = (1. - v / 0.5).clamp(0., 1.);
                if s > 0.9972 - 0.0012 * fade {
                    c = tint(
                        c,
                        [236., 240., 250.],
                        (0.35 + 0.65 * fade) * ((s - 0.996) * 260.).min(1.),
                    );
                }
            }
            p.dot(x, y, c);
        }
    }
    // Lit cabin windows: warm light pooling softly on the timber and snow.
    if matches!(hour, Hour::Night | Hour::Dusk) && !mist {
        let size = scale * 0.039;
        let base_x = fw * 0.33;
        let base_y = fh * (0.72 + 0.13 * 0.33);
        let windows = [
            (base_x - 0.505 * size, base_y - 0.185 * size),
            (base_x + 0.38 * size, base_y - 0.185 * size),
        ];
        let night = hour == Hour::Night;
        let reach = size * if night { 1.6 } else { 0.9 };
        let strength = if night { 0.42 } else { 0.22 };
        let (x0, x1) = ((base_x - size * 2.6) as i32, (base_x + size * 2.4) as i32);
        let (y0, y1) = ((base_y - size * 1.6) as i32, (base_y + size * 1.2) as i32);
        for y in y0.max(0)..y1.min(h) {
            for x in x0.max(0)..x1.min(w) {
                let (fx, fy) = (x as f32, y as f32);
                let mut k = 0f32;
                let mut core = false;
                for (wx, wy) in windows {
                    let d = ((fx - wx) / 1.6).hypot(fy - wy);
                    // Falls to exactly zero at `reach`, so the pool has no edge.
                    let f = (1. - d / reach).max(0.);
                    k = k.max(strength * f * f);
                    core |= (fx - wx).abs() < 0.085 * size && (fy - wy).abs() < 0.095 * size;
                }
                if core {
                    p.dot(x, y, [255., 205., 128.]);
                } else if k > 0. {
                    p.dot(x, y, tint(p.get(x, y), [255., 178., 100.], k));
                }
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::{Paper, SkyMask};

    #[test]
    fn exact_sky_coverage_even_when_ink_matches_sky_and_rows_are_unaligned() {
        let mut buf = [0u8; 9 * 3 * 4];
        let mut p = Paper {
            w: 9,
            h: 3,
            buf: &mut buf,
            sky: SkyMask::new(18),
        };
        p.dot(8, 0, [0.; 3]);
        p.dot(8, 1, [0.; 3]);
        p.dot(1, 2, [0.; 3]);
        p.dot(-1, 1, [0.; 3]);
        for i in 0..18 {
            assert_eq!(p.sky.open(i), !matches!(i, 8 | 17));
        }
        assert_eq!(p.sky.0.len(), 3);
        assert_eq!(SkyMask::new(1920 * 697).0.len(), 167280);
        assert!(SkyMask::default().0.is_empty());
    }
}
