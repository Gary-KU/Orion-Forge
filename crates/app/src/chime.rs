//! Short stereo procedural cues (48 kHz), rendered on the audio thread.
//! Two selectable Nordic voices: felt marimba (`Marimba`) and birch wood &
//! creek stone (`WoodStone`). Both use cascaded allpass diffusion and a
//! 4-line Hadamard FDN with air-absorption damping instead of sparse echoes.
use super::{
    HZ, RATE,
    scenes::{Filter, Kind, Noise, smooth},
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
            (Self::WoodStone, true) => "桦木轻敲 · 溪石水韵",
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
    let gain = 10_f32.powf(gain_db / 20.);
    for (dst, &src) in mix[start..].iter_mut().zip(clip) {
        let [l, r] = pan(src * gain, pos);
        dst[0] += l;
        dst[1] += r;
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

fn soft_felt_bell(freq: f32, dur_ms: usize, r: &mut Noise) -> Vec<f32> {
    let n = dur_ms * RATE / 1000;
    let mut brush = Filter::new(Kind::Band, (freq * 2.4).min(3400.), 1.0);
    let decay = 0.44;
    (0..n)
        .map(|i| {
            let t = i as f32 / HZ;
            let ph = TAU * freq * t;
            let tone = ph.sin() * env(t, n, i, 0.007, decay, 0.14)
                + 0.20 * (ph * 2.001 + 0.1).sin() * env(t, n, i, 0.005, decay * 0.40, 0.10)
                + 0.05 * (ph * 3.004 + 0.6).sin() * env(t, n, i, 0.003, decay * 0.18, 0.06);
            let air = brush.run(r.white()) * env(t, n, i, 0.002, 0.008, 0.04) * 0.08;
            let tail_fade = smooth((n - 1 - i) as f32 / (0.14 * HZ));
            (tone + air) * tail_fade
        })
        .collect()
}

fn warm_wood_knock(base_hz: f32, dur_ms: usize, damp: f32, r: &mut Noise) -> Vec<f32> {
    let n = dur_ms * RATE / 1000;
    let mut tap_bp = Filter::new(Kind::Band, base_hz * 3.8, 1.3);
    let mut phase = 0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / HZ;
            let f = base_hz * (1. + 0.035 * (-t / 0.011).exp());
            phase += TAU * f / HZ;
            if phase >= TAU {
                phase -= TAU;
            }
            let body = 0.95 * phase.sin() * env(t, n, i, 0.0025, 0.075 * damp, 0.08)
                + 0.52 * (phase * 1.62 + 0.4).sin() * env(t, n, i, 0.002, 0.048 * damp, 0.06)
                + 0.24 * (phase * 2.71 + 1.1).sin() * env(t, n, i, 0.0015, 0.025 * damp, 0.04)
                + 0.08 * (phase * 4.08 + 0.7).sin() * env(t, n, i, 0.001, 0.012 * damp, 0.03);
            let tap = tap_bp.run(r.white()) * env(t, n, i, 0.0008, 0.0055, 0.03) * 0.34;
            body + tap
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
    let k = warm_wood_knock(265. * pitch, 550, 1.1, r);
    // Gentle low-amplitude droplet (580 -> 860 Hz), tucked behind ceramic D5 ring.
    let dn = 420 * RATE / 1000;
    let mut dph = 0f32;
    let drop: Vec<f32> = (0..dn)
        .map(|i| {
            let t = i as f32 / HZ;
            let f = (860. - 280. * (-t / 0.014).exp()) * pitch;
            dph += TAU * f / HZ;
            if dph >= TAU {
                dph -= TAU;
            }
            dph.sin() * env(t, dn, i, 0.0015, 0.038, 0.08) * 0.34
        })
        .collect();
    let ring = soft_felt_bell(587.33 * pitch, 1500, r); // D5
    place(&mut mix, &k, 15, -0.20, 0.);
    place(&mut mix, &drop, 160, 0.18, -5.0);
    place(&mut mix, &ring, 165, 0.16, -4.0);
    fdn_reverb(&mut mix, 0.36, 1.15, 2500.);
    polish(&mut mix, 450, 95., 7800., -7.0);
    mix
}

fn wood_stone_failure(pitch: f32, r: &mut Noise) -> Vec<[f32; 2]> {
    let mut mix = vec![[0.; 2]; RATE * 16 / 10];
    let pre: Vec<f32> = warm_wood_knock(240. * pitch, 250, 0.45, r)
        .into_iter()
        .map(|v| v * 0.28)
        .collect();
    let main = warm_wood_knock(168. * pitch, 700, 1.25, r);
    let mn = 350 * RATE / 1000;
    let mut moss_bp = Filter::new(Kind::Band, 310., 0.75);
    let moss: Vec<f32> = (0..mn)
        .map(|i| {
            let t = i as f32 / HZ;
            moss_bp.run(r.white()) * env(t, mn, i, 0.005, 0.045, 0.08) * 0.22
        })
        .collect();
    place(&mut mix, &pre, 15, -0.05, -2.0);
    place(&mut mix, &main, 62, 0.02, 0.);
    place(&mut mix, &moss, 62, 0.0, -1.5);
    fdn_reverb(&mut mix, 0.26, 0.82, 1450.);
    polish(&mut mix, 380, 90., 3200., -10.0);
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
