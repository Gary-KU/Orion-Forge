//! Continuous stereo sources. No PCM assets, repeated clips or per-frame allocation.
use super::{HZ, RATE};
use std::f32::consts::{PI, TAU};

#[derive(Clone)]
pub(super) struct Noise(u64);
impl Noise {
    pub(super) fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    pub(super) fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    pub(super) fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / 16_777_216.
    }
    // Four uniform samples, centred with unit variance. Bounded tails keep
    // the granular impulses controlled without normalising against future PCM.
    pub(super) fn white(&mut self) -> f32 {
        let x = self.next();
        let pairs = (x & 0x0000_ffff_0000_ffff) + ((x >> 16) & 0x0000_ffff_0000_ffff);
        (((pairs as u32) + (pairs >> 32) as u32) as f32 - 131070.) * (1.7320508 / 65536.)
    }
}

pub(super) fn smooth(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

pub(super) struct Pole {
    k: f32,
    y: f32,
}
impl Pole {
    pub(super) fn new(hz: f32) -> Self {
        Self {
            k: 1. - (-TAU * hz / HZ).exp(),
            y: 0.,
        }
    }
    pub(super) fn run(&mut self, v: f32) -> f32 {
        self.y += self.k * (v - self.y);
        self.y
    }
}
pub(super) enum Kind {
    Low,
    High,
    Band,
}
use Kind::*;
pub(super) struct Filter {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}
impl Filter {
    pub(super) fn new(kind: Kind, hz: f32, q: f32) -> Self {
        let (s, c) = (TAU * hz / HZ).sin_cos();
        let a = s / (2. * q);
        let b = match kind {
            Low => [(1. - c) * 0.5, 1. - c, (1. - c) * 0.5],
            High => [(1. + c) * 0.5, -1. - c, (1. + c) * 0.5],
            Band => [a, 0., -a],
        };
        Self {
            b: b.map(|v| v / (1. + a)),
            a: [-2. * c / (1. + a), (1. - a) / (1. + a)],
            z: [0.; 2],
        }
    }
    pub(super) fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z = [
            self.b[1] * x - self.a[0] * y + self.z[1],
            self.b[2] * x - self.a[1] * y,
        ];
        y
    }
}

struct Walk {
    a: f32,
    b: f32,
    pos: f32,
    step: f32,
}
impl Walk {
    fn new(hz: f32, r: &mut Noise) -> Self {
        Self {
            a: r.unit(),
            b: r.unit(),
            pos: 0.,
            step: hz / HZ,
        }
    }
    fn run(&mut self, r: &mut Noise) -> f32 {
        self.pos += self.step;
        if self.pos >= 1. {
            self.pos -= 1.;
            self.a = self.b;
            self.b = r.unit();
        }
        self.a + (self.b - self.a) * smooth(self.pos)
    }
}
#[derive(Default)]
struct Pink([f32; 3]);
impl Pink {
    fn run(&mut self, r: &mut Noise) -> f32 {
        let x = r.white();
        let [a, b, c] = &mut self.0;
        *a = 0.99765 * (*a + 0.099046 * x);
        *b = 0.963 * (*b + 0.2965164 * x);
        *c = 0.57 * (*c + 1.0526913 * x);
        (*a + *b + *c + 0.1848 * x) * 0.25
    }
}

// Overlap-add short grains into a bounded future queue. Neither the last
// crack in a burst nor an air pocket needs more than 84 ms.
struct Grains {
    ring: Box<[f32; 4096]>,
    at: usize,
    wait: usize,
}
impl Grains {
    fn new() -> Self {
        Self {
            ring: Box::new([0.; 4096]),
            at: 0,
            wait: 1,
        }
    }
    fn tick(&mut self, r: &mut Noise, rain: bool) -> f32 {
        if self.wait == 0 {
            let rate = if rain { 140. } else { 6. };
            self.wait = (-(1. - r.unit()).ln() * HZ / rate) as usize;
            if rain {
                let omega = TAU * (2500. + 4000. * r.unit()) / HZ;
                let len = (HZ * (0.004 + 0.01 * r.unit())) as usize;
                let mut amp = 0.05 + 0.25 * r.unit().powi(3);
                let decay = (-1. / (HZ * 0.003)).exp();
                for i in 0..len {
                    self.ring[(self.at + i) & 4095] += (omega * i as f32).sin() * amp;
                    amp *= decay;
                }
            } else {
                for b in 0..=(4. * r.unit()) as usize {
                    let delay = b * (HZ * (0.004 + 0.02 * r.unit())) as usize;
                    let mut amp = 0.2 + 0.8 * r.unit();
                    let decay = (-1. / (HZ * (0.0008 + 0.002 * r.unit()))).exp();
                    for i in 0..576 {
                        self.ring[(self.at + delay + i) & 4095] += r.white() * amp;
                        amp *= decay;
                    }
                }
            }
        } else {
            self.wait -= 1;
        }
        self.pop()
    }
    fn pop(&mut self) -> f32 {
        let v = std::mem::take(&mut self.ring[self.at]);
        self.at = (self.at + 1) & 4095;
        v
    }

    // A collapsing air pocket starts with a small turbulent impulse. Use a
    // short damped oscillator whose pitch rises as its effective radius shrinks.
    // Advancing velocity before pressure keeps it stable without per-sample trig.
    fn bubble(&mut self, r: &mut Noise, delay: usize, hz: f32, gain: f32) {
        let step = TAU * hz / HZ;
        let mut detune = step * (0.11 + 0.25 * r.unit());
        let tau = HZ * ((3. + 5. * r.unit()) / hz).min(0.011);
        let bend = (-2.5 / tau).exp();
        let damping = (-1. / tau).exp();
        let len = (5. * tau) as usize;
        debug_assert!(delay + len < self.ring.len());
        let mut speed = if r.unit() < 0.5 { -1. } else { 1. };
        let mut pressure = 0.;
        for i in 0..len {
            let w = step - detune;
            detune *= bend;
            if i < 24 {
                speed += 0.055 * r.white();
            }
            speed -= w * pressure;
            pressure += w * speed;
            speed *= damping;
            pressure *= damping;
            let edge = (i.min(len - i - 1) as f32 / 16.).min(1.);
            self.ring[(self.at + delay + i) & 4095] += gain * pressure * edge;
        }
    }

    fn water(&mut self, r: &mut Noise, current: f32) -> f32 {
        if self.wait == 0 {
            // Denser runs of small bubbles alternate with slower, deeper eddies.
            let rate = 115. + 155. * current;
            self.wait = (-(1. - r.unit()).ln() * HZ / rate) as usize;
            let hz = 560. * 6.25_f32.powf(r.unit().powf(0.81));
            let gain = (0.041 + 0.138 * r.unit().powi(3)) * (0.8 + 0.38 * current);
            self.bubble(r, 0, hz, gain);
            if r.unit() < 0.36 {
                let delay = (HZ * (0.002 + 0.013 * r.unit())) as usize;
                let smaller = hz * (1.15 + 0.48 * r.unit());
                self.bubble(r, delay, smaller, gain * 0.58);
            }
        } else {
            self.wait -= 1;
        }
        self.pop()
    }
}

// One splash for the notification shares the stream's air-pocket model.
// The first pocket has weight, the smaller ones break up irregularly.
pub(super) fn splash(r: &mut Noise) -> Vec<f32> {
    let mut grains = Grains::new();
    let first = 405. + 180. * r.unit();
    grains.bubble(r, 0, first, 0.42);
    for _ in 0..8 {
        let offset = (HZ * (0.003 + 0.023 * r.unit())) as usize;
        let hz = 710. + r.unit() * 1250.;
        let gain = 0.044 + 0.13 * r.unit();
        grains.bubble(r, offset, hz, gain);
    }
    (0..grains.ring.len()).map(|_| grains.pop()).collect()
}

enum Texture {
    Wind(Pink, Pink, Filter, Filter),
    Rain(Filter, Filter, Grains, Walk),
    Creek([Filter; 4], Grains, Walk, Walk),
    Fire(Filter, Filter, Grains, Walk, Walk),
    Fjord(Filter, Walk, Walk, f32),
}
struct Channel {
    r: Noise,
    low: Pole,
    brown: f32,
    texture: Texture,
}
impl Channel {
    fn new(index: usize, seed: u64) -> Self {
        let mut r = Noise::new(seed);
        let (cutoff, texture) = match index {
            0 => (
                180.,
                Texture::Wind(
                    Pink::default(),
                    Pink::default(),
                    Filter::new(Band, 900., 0.5),
                    Filter::new(Band, 2600., 0.7),
                ),
            ),
            1 => (
                250.,
                Texture::Rain(
                    Filter::new(High, 1200., 0.6),
                    Filter::new(Low, 9000., 0.7),
                    Grains::new(),
                    Walk::new(0.2, &mut r),
                ),
            ),
            2 => (
                8200.,
                Texture::Creek(
                    [
                        Filter::new(Band, 365., 0.84),
                        Filter::new(Band, 1130., 1.22),
                        Filter::new(Band, 2630., 1.3),
                        Filter::new(Band, 7880., 1.08),
                    ],
                    Grains::new(),
                    Walk::new(0.53, &mut r),
                    Walk::new(6.7, &mut r),
                ),
            ),
            3 => (
                160.,
                Texture::Fire(
                    Filter::new(Band, 3500., 0.6),
                    Filter::new(High, 700., 0.7),
                    Grains::new(),
                    Walk::new(0.5, &mut r),
                    Walk::new(0.3, &mut r),
                ),
            ),
            _ => (
                300.,
                Texture::Fjord(
                    Filter::new(Band, 380., 0.8),
                    Walk::new(0.07, &mut r),
                    Walk::new(0.12, &mut r),
                    0.,
                ),
            ),
        };
        Self {
            r,
            low: Pole::new(cutoff),
            brown: 0.,
            texture,
        }
    }
    fn sample(&mut self, g: f32) -> f32 {
        let r = &mut self.r;
        let mut rumble = |rng: &mut Noise| {
            self.brown = 0.995 * self.brown + 0.012 * rng.white();
            self.low.run(self.brown)
        };
        match &mut self.texture {
            Texture::Wind(p, q, mid, hi) => {
                let lo = rumble(r) * 3.;
                (lo * (0.6 + 0.4 * g) + mid.run(p.run(r)) * g + hi.run(q.run(r)) * g * g * 0.5)
                    * 0.18
            }
            Texture::Rain(hp, lp, drops, strength) => {
                let sheet = lp.run(hp.run(r.white())) * 0.12 * (0.85 + 0.15 * strength.run(r));
                (sheet + drops.tick(r, true) * 0.35 + self.low.run(r.white()) * 0.25) * 0.83
            }
            Texture::Creek([pool, stones, rapids, spray], bubbles, current, eddies) => {
                let flow = current.run(r);
                let surge = eddies.run(r);
                // The pool moves slowly while turbulence over stones churns
                // faster. A nearby bubble adds a brief scattering of spray.
                let under = pool.run(r.white()) * (0.102 + 0.054 * flow);
                let wash = stones.run(r.white()) * (0.093 + 0.042 * surge);
                let surface = bubbles.water(r, 0.42 * flow + 0.58 * surge);
                let froth = rapids.run(r.white()) * (0.059 + 0.047 * surge);
                let air = spray.run(r.white()) * (0.023 + 0.021 * flow + 0.21 * surface.abs());
                self.low.run(under + wash + air + surface + froth)
            }
            Texture::Fire(bp, hp, cracks, roar, hiss) => {
                let base = rumble(r) * 3. * (0.7 + 0.3 * roar.run(r));
                (base
                    + bp.run(r.white()) * 0.025 * hiss.run(r)
                    + hp.run(cracks.tick(r, false)) * 0.35)
                    * 0.20
            }
            Texture::Fjord(bp, air, period, phase) => {
                // A moving period avoids a mechanical repeating swell.
                *phase += TAU / ((6.8 + 2.4 * period.run(r)) * HZ);
                if *phase >= TAU {
                    *phase -= TAU;
                }
                let swell = (phase.sin() * 0.5 + 0.5).powi(3);
                (rumble(r) * 2.2 * (0.5 + 0.5 * air.run(r)) + bp.run(r.white()) * swell * 0.08)
                    * 0.27
            }
        }
    }
}

pub(super) struct Bird {
    age: usize,
    freq: f32,
    pan: [f32; 2],
    phase: f32,
}
impl Bird {
    pub(super) fn new(r: &mut Noise) -> Self {
        Self {
            age: 0,
            freq: 2600. + 600. * r.unit(),
            pan: std::array::from_fn(|_| 0.3 + 0.4 * r.unit()),
            phase: 0.,
        }
    }
    pub(super) fn tick(&mut self) -> Option<[f32; 2]> {
        let t = self.age as f32 / HZ;
        self.age += 1;
        if t >= 0.44 {
            return None;
        }
        let (u, f, p) = if t < 0.22 {
            (t / 0.16, self.freq, self.pan[0])
        } else {
            ((t - 0.22) / 0.22, self.freq * 0.86, self.pan[1])
        };
        if u >= 1. {
            return Some([0.; 2]);
        }
        let arch = (PI * u).sin();
        self.phase += TAU * f * (1. + 0.06 * arch) / HZ;
        if self.phase >= TAU {
            self.phase -= TAU;
        }
        let a = self.phase.sin() * arch * arch;
        Some([a * (1. - p), a * p])
    }
}
pub(super) struct Scene {
    channels: [Channel; 2],
    wind: bool,
    gust: Walk,
    rand: Noise,
    until_bird: usize,
    bird: Option<Bird>,
}
impl Scene {
    pub(super) fn new(i: usize, seed: u64) -> Self {
        let mut rand = Noise::new(seed);
        Self {
            channels: std::array::from_fn(|_| Channel::new(i, rand.next())),
            wind: i == 0,
            gust: Walk::new(0.12, &mut rand),
            rand,
            until_bird: RATE * 4,
            bird: None,
        }
    }
    pub(super) fn sample(&mut self) -> [f32; 2] {
        let gust = if self.wind {
            0.35 + 0.65 * self.gust.run(&mut self.rand).powf(1.6)
        } else {
            0.
        };
        let mut out = self.channels.each_mut().map(|c| c.sample(gust));
        if matches!(self.channels[0].texture, Texture::Creek(..)) {
            // Keep a common centre on headphones without removing the two
            // independent banks of water or introducing phase cancellation.
            let [l, r] = out;
            out = [0.91 * l + 0.4146 * r, 0.91 * r + 0.4146 * l];
        }
        if self.wind {
            if self.until_bird == 0 {
                self.bird = Some(Bird::new(&mut self.rand));
                self.until_bird = 30 * RATE + (self.rand.unit() * 25. * HZ) as usize;
            }
            self.until_bird -= 1;
            if let Some(bird) = self.bird.as_mut() {
                if let Some([l, r]) = bird.tick() {
                    out[0] += l * 0.0063;
                    out[1] += r * 0.0063;
                } else {
                    self.bird = None;
                }
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod acoustics;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wind_whistles_are_spaced_even_across_block_boundaries() {
        let mut wind = Scene::new(0, 7);
        assert_eq!(wind.until_bird, 4 * RATE);
        for _ in 0..50 {
            wind.until_bird = 0;
            wind.sample();
            assert!(wind.bird.is_some());
            assert!((30 * RATE..55 * RATE).contains(&(wind.until_bird + 1)));
        }
    }
}
