//! Short stereo procedural cues (48 kHz), rendered on the audio thread.
//! Two selectable Nordic voices: felt marimba (`Marimba`) and pine wood &
//! creek stone (`WoodStone`). Both use cascaded allpass diffusion and a
//! 4-line Hadamard FDN with air-absorption damping instead of sparse echoes.
use super::{
    HZ, RATE,
    scenes::{Filter, Kind, Noise, Scene, smooth, splash},
};
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_4, TAU};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CueStyle {
    #[default]
    Marimba,
    WoodStone,
}

impl CueStyle {
    pub(crate) const ALL: [Self; 2] = [Self::Marimba, Self::WoodStone];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Marimba => "毛毡木琴",
            Self::WoodStone => "松木溪石",
        }
    }

    pub(crate) fn hint(self, ok: bool) -> &'static str {
        match (self, ok) {
            (Self::Marimba, true) => "F4 → C5 · 柔和木琴双音",
            (Self::Marimba, false) => "D4 → A3 · 低缓木琴轻落",
            (Self::WoodStone, true) => "松木轻敲 · 溪石水韵",
            (Self::WoodStone, false) => "温润木体 · 低闷落地",
        }
    }
}

fn env(t: f32, n: usize, i: usize, attack: f32, decay: f32, release_s: f32) -> f32 {
    let rel = (n - 1 - i) as f32 / HZ;
    smooth(t / attack.max(1e-5)) * (-t / decay).exp() * smooth(rel / release_s.max(1e-4))
}

fn pan(mono: f32, pos: f32) -> [f32; 2] {
    let angle = (pos.clamp(-1., 1.) + 1.) * FRAC_PI_4;
    let (s, c) = angle.sin_cos();
    [mono * c, mono * s]
}

fn place(mix: &mut [[f32; 2]], clip: &[f32], start_ms: usize, pos: f32, gain_db: f32) {
    let start = start_ms * RATE / 1000;
    if start >= mix.len() {
        return;
    }
    let [left, right] = pan(10_f32.powf(gain_db / 20.), pos);
    for (dst, &src) in mix[start..].iter_mut().zip(clip) {
        dst[0] += src * left;
        dst[1] += src * right;
    }
}

fn marimba_bar(freq: f32, dur_ms: usize, brightness: f32, r: &mut Noise, felt_hz: f32) -> Vec<f32> {
    let n = dur_ms * RATE / 1000;
    let mut mallet = Filter::new(Kind::Band, felt_hz, 0.85);
    let mut phase = 0f32;
    let body_decay = 0.32 * (0.75 + 0.45 * brightness);
    let mode2_amp = 0.14 + 0.14 * brightness;
    let mode2_decay = 0.055 * (0.7 + 0.4 * brightness);
    let mode3_amp = 0.03 + 0.04 * brightness;
    (0..n)
        .map(|i| {
            let t = i as f32 / HZ;
            // Subtle elastic pitch drop over ~12 ms adds organic wooden warmth.
            let f_inst = freq * (1. + 0.006 * (-t / 0.012).exp());
            phase += TAU * f_inst / HZ;
            if phase >= TAU {
                phase -= TAU;
            }
            let body = phase.sin() * env(t, n, i, 0.0045, body_decay, 0.12)
                + mode2_amp * (phase * 3.985 + 0.25).sin() * env(t, n, i, 0.003, mode2_decay, 0.08)
                + mode3_amp * (phase * 9.21 + 1.1).sin() * env(t, n, i, 0.002, 0.016, 0.04)
                + 0.12 * (phase + 0.08).sin() * env(t, n, i, 0.012, 0.42, 0.12);
            let tap = mallet.run(r.white()) * env(t, n, i, 0.0018, 0.0075, 0.04) * 0.24;
            let tail_fade = smooth((n - 1 - i) as f32 / (0.12 * HZ));
            (body + tap) * tail_fade
        })
        .collect()
}

/// Short impulse response of timber at the contact point. Decay times vary
/// independently: the high, brittle grain dies before the body stops moving.
fn wood(pitch: f32, soft: bool, r: &mut Noise) -> Vec<f32> {
    // Two coupled low modes beat together. The shorter transverse modes
    // colour the impact but disappear before the body has settled.
    let scale = pitch * if soft { 0.78 } else { 1. };
    let mut modes = [
        (153., 0.65, 0.040),
        (175., 0.36, 0.044),
        (257., -0.32, 0.023),
        (376., 0.45, 0.024),
        (508., 0.37, 0.015),
        (703., -0.36, 0.012),
        (876., 0.61, 0.013),
        (1338., 0.43, 0.008),
        (1720., -0.26, 0.005),
    ]
    .map(|(hz, gain, time)| {
        let step = TAU * hz * scale * (0.988 + 0.024 * r.unit()) / HZ;
        let seconds = time * (0.92 + 0.16 * r.unit()) * if soft { 0.54 } else { 1. };
        let damping = (-1. / (HZ * seconds)).exp();
        (step, damping, gain, 0.0_f32, 0.0_f32)
    });
    let mut grain = Filter::new(Kind::Band, 1390. * scale, 1.26);
    let mut contact = Filter::new(Kind::Low, 2400. * scale, 0.68);
    let rebound = (HZ * (0.031 + 0.007 * r.unit())) as usize;
    let settle = rebound + (HZ * (0.017 + 0.007 * r.unit())) as usize;
    let frames = RATE * 3 / 10;
    let mut roughness = 0.;
    let release = (-1. / (HZ * if soft { 0.008 } else { 0.005 })).exp();
    (0..frames)
        .map(|i| {
            // Alternate ends of a falling stick hit the ground in decreasing
            // intervals. A held piece barely moves after the initial knock.
            let hit = if i == 0 {
                1.
            } else if i == rebound {
                if soft { 0.29 } else { 0.10 }
            } else if i == settle {
                if soft { 0.12 } else { 0.035 }
            } else {
                0.
            };
            roughness = (roughness + hit) * release;
            let grit = grain.run(r.white()) * roughness;
            let force = contact.run(hit + 0.063 * grit);
            // A softer second contact excites little upper grain. Dampen
            // the new force only, leaving the vibrating body continuous.
            let landing = soft && i >= rebound;
            let mut out = grit
                * if landing {
                    0.055
                } else if soft {
                    0.26
                } else {
                    0.42
                };
            for (step, damp, gain, pressure, speed) in &mut modes {
                let tap = if landing && *step > TAU * 260. / HZ {
                    0.24
                } else {
                    1.
                };
                *speed += force * *gain * tap - *step * *pressure;
                *pressure += *step * *speed;
                *speed *= *damp;
                *pressure *= *damp;
                out += *pressure;
            }
            out * smooth((frames - 1 - i) as f32 / (0.045 * HZ))
        })
        .collect()
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
    g: f32,
}
impl Allpass {
    fn new(delay_ms: f32, g: f32) -> Self {
        let len = (delay_ms * HZ / 1000.).round().max(1.) as usize;
        Self {
            buf: vec![0.; len],
            idx: 0,
            g,
        }
    }
    fn run(&mut self, x: f32) -> f32 {
        let delayed = self.buf[self.idx];
        let v = x + self.g * delayed;
        self.buf[self.idx] = v;
        self.idx += 1;
        if self.idx == self.buf.len() {
            self.idx = 0;
        }
        delayed - self.g * v
    }
}

/// 4-line Hadamard FDN with cascaded allpass input diffusion and air damping.
fn fdn_reverb(dry: &mut [[f32; 2]], wet: f32, rt60: f32, damp_hz: f32) {
    let mut diff_l = [Allpass::new(4.7, 0.5), Allpass::new(7.3, 0.48)];
    let mut diff_r = [Allpass::new(5.3, 0.5), Allpass::new(8.9, 0.48)];
    let lens = [29.3_f32, 37.1, 47.7, 61.3].map(|ms| (ms * HZ / 1000.).round() as usize);
    let gains = lens.map(|d| 10_f32.powf(-3. * (d as f32 / HZ) / rt60));
    let k = 1. - (-TAU * damp_hz / HZ).exp();
    let omk = 1. - k;
    let mut bufs = lens.map(|d| vec![0f32; d]);
    let mut idxs = [0usize; 4];
    let mut lp = [0f32; 4];
    for frame in dry.iter_mut() {
        let in_l = {
            let x = diff_l[0].run(frame[0]);
            diff_l[1].run(x)
        };
        let in_r = {
            let x = diff_r[0].run(frame[1]);
            diff_r[1].run(x)
        };
        let mut y = [0f32; 4];
        for i in 0..4 {
            y[i] = bufs[i][idxs[i]];
            lp[i] = k * y[i] + omk * lp[i];
        }
        let p0 = lp[0] + lp[1];
        let p1 = lp[0] - lp[1];
        let p2 = lp[2] + lp[3];
        let p3 = lp[2] - lp[3];
        let m = [
            0.5 * (p0 + p2),
            0.5 * (p1 + p3),
            0.5 * (p0 - p2),
            0.5 * (p1 - p3),
        ];
        let ins = [
            (in_l + 0.5 * in_r) * 0.35,
            (in_r + 0.5 * in_l) * 0.35,
            (in_l - 0.5 * in_r) * 0.35,
            (in_r - 0.5 * in_l) * 0.35,
        ];
        for i in 0..4 {
            bufs[i][idxs[i]] = ins[i] + m[i] * gains[i];
            idxs[i] += 1;
            if idxs[i] == lens[i] {
                idxs[i] = 0;
            }
        }
        let rev_l = 0.55 * (y[0] + y[2]) - 0.3 * y[1];
        let rev_r = 0.55 * (y[1] + y[3]) - 0.3 * y[0];
        frame[0] = frame[0] * (1. - wet) + rev_l * wet;
        frame[1] = frame[1] * (1. - wet) + rev_r * wet;
    }
}

fn polish(buf: &mut [[f32; 2]], fade_out_ms: usize, hp_hz: f32, lp_hz: f32, target_dbfs: f32) {
    let mut hp = [
        Filter::new(Kind::High, hp_hz, 0.707),
        Filter::new(Kind::High, hp_hz, 0.707),
    ];
    let mut lp = [
        Filter::new(Kind::Low, lp_hz, 0.707),
        Filter::new(Kind::Low, lp_hz, 0.707),
    ];
    let n = buf.len();
    let fi = 4 * RATE / 1000;
    let fo = fade_out_ms * RATE / 1000;
    let mut peak = 1e-9_f32;
    for (i, frame) in buf.iter_mut().enumerate() {
        let mut w = 1.0_f32;
        if i < fi {
            w *= smooth(i as f32 / fi as f32);
        }
        if i >= n - fo {
            w *= smooth((n - 1 - i) as f32 / fo as f32);
        }
        for c in 0..2 {
            frame[c] = lp[c].run(hp[c].run(frame[c])) * w;
            peak = peak.max(frame[c].abs());
        }
    }
    let gain = 10_f32.powf(target_dbfs / 20.) / peak;
    for frame in buf.iter_mut() {
        frame[0] *= gain;
        frame[1] *= gain;
    }
}

fn marimba_success(pitch: f32, r: &mut Noise) -> Vec<[f32; 2]> {
    let mut mix = vec![[0.; 2]; RATE * 22 / 10];
    let n1 = marimba_bar(349.23 * pitch, 1400, 0.52, r, 1050.); // F4
    let n2 = marimba_bar(523.25 * pitch, 1700, 0.68, r, 1300.); // C5
    place(&mut mix, &n1, 15, -0.18, -2.5);
    place(&mut mix, &n2, 145, 0.20, 0.);
    fdn_reverb(&mut mix, 0.34, 1.10, 2600.);
    polish(&mut mix, 450, 90., 8500., -9.4);
    mix
}

fn marimba_failure(pitch: f32, r: &mut Noise) -> Vec<[f32; 2]> {
    let mut mix = vec![[0.; 2]; RATE * 19 / 10];
    let n1 = marimba_bar(293.66 * pitch, 1100, 0.22, r, 720.); // D4
    let n2 = marimba_bar(220.00 * pitch, 1400, 0.14, r, 560.); // A3
    place(&mut mix, &n1, 15, 0.08, -1.5);
    place(&mut mix, &n2, 195, -0.10, -0.5);
    fdn_reverb(&mut mix, 0.28, 0.90, 1650.);
    polish(&mut mix, 400, 95., 4200., -13.8);
    mix
}

fn wood_stone_success(pitch: f32, r: &mut Noise) -> Vec<[f32; 2]> {
    let mut mix = vec![[0.; 2]; RATE * 22 / 10];
    place(&mut mix, &wood(pitch, false, r), 12, -0.16, 0.);

    // A small splash, then a short wash of water receding over the stones.
    // Both layers use the creek generator, without a sustained pitched bell.
    // Leave a brief valley between the wooden contact and the first
    // bubbles. When they coincide, the much louder wood masks the stream.
    let onset = 182 + (r.unit() * 28.) as usize;
    place(&mut mix, &splash(r), onset, 0.20, 2.5);
    place(&mut mix, &splash(r), onset + 68, 0.05, -4.5);
    let mut stream = Scene::new(2, r.next());
    let wash = &mut mix[(onset - 17) * RATE / 1000..][..RATE * 11 / 10];
    let count = wash.len();
    for (i, frame) in wash.iter_mut().enumerate() {
        let t = i as f32 / HZ;
        let [l, r] = stream.sample();
        let amplitude = env(t, count, i, 0.039, 0.39, 0.31) * 3.1;
        frame[0] += amplitude * 0.87 * l;
        frame[1] += amplitude * r;
    }
    fdn_reverb(&mut mix, 0.24, 0.84, 2350.);
    polish(&mut mix, 410, 95., 5300., -7.);
    mix
}

fn wood_stone_failure(pitch: f32, r: &mut Noise) -> Vec<[f32; 2]> {
    let mut mix = vec![[0.; 2]; RATE * 16 / 10];
    // The landing and both rebounds share the same resonating body.
    // The slower, darker residue is ground vibration and displaced needles.
    place(&mut mix, &wood(pitch, true, r), 18, 0.10, 0.);
    let mut ground = Filter::new(Kind::Band, 134., 1.12);
    let mut rustle = Filter::new(Kind::Band, 690., 1.25);
    let soil = &mut mix[14 * RATE / 1000..][..RATE * 7 / 10];
    let count = soil.len();
    for (i, frame) in soil.iter_mut().enumerate() {
        let t = i as f32 / HZ;
        let body = ground.run(r.white()) * env(t, count, i, 0.008, 0.047, 0.2);
        let grain = rustle.run(r.white()) * env(t, count, i, 0.011, 0.021, 0.2);
        frame[0] += body * 1.15 + grain * 0.21;
        frame[1] += body * 0.93 + grain * 0.31;
    }
    fdn_reverb(&mut mix, 0.19, 0.64, 1250.);
    polish(&mut mix, 360, 86., 2550., -10.);
    mix
}

pub(super) fn synthesize(ok: bool, style: CueStyle, r: &mut Noise) -> Vec<[f32; 2]> {
    let spread = match style {
        CueStyle::Marimba => 0.03,
        CueStyle::WoodStone => 0.04,
    };
    let pitch = 1. + (r.unit() - 0.5) * spread;
    match (style, ok) {
        (CueStyle::Marimba, true) => marimba_success(pitch, r),
        (CueStyle::Marimba, false) => marimba_failure(pitch, r),
        (CueStyle::WoodStone, true) => wood_stone_success(pitch, r),
        (CueStyle::WoodStone, false) => wood_stone_failure(pitch, r),
    }
}
