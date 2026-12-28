use super::{
    BLOCK, Commands, HZ, Preferences, RATE, chime,
    music::{Command as MusicCommand, Playback},
    recordings::BirdCue,
    scenes::{Noise, Scene, smooth},
};

const FADE: usize = RATE * 3 / 2;
const MUTE_FADE: usize = RATE / 10;
const PREVIEW_FADE: usize = RATE / 4;
const RELEASE: usize = RATE * 3 / 10;
const ATTACK: usize = RATE / 100;
const DUCK: f32 = 0.5011872; // -6 dB
pub(super) const PREVIEW: usize = RATE * 8;

#[derive(Clone, Copy, Default)]
pub(super) struct Ramp {
    pub(super) value: f32,
    from: f32,
    pub(super) target: f32,
    length: usize,
    pos: usize,
}
impl Ramp {
    pub(super) fn fixed(value: f32) -> Self {
        Self {
            value,
            from: value,
            target: value,
            ..Default::default()
        }
    }
    pub(super) fn set(&mut self, target: f32, length: usize) {
        if self.target != target {
            self.from = self.value;
            self.target = target;
            self.length = length;
            self.pos = 0;
        }
    }
    fn shorten(&mut self, length: usize) {
        if self.pos < self.length && self.length - self.pos > length {
            self.from = self.value;
            self.length = length;
            self.pos = 0;
        }
    }
    pub(super) fn next(&mut self) -> f32 {
        if self.pos < self.length {
            self.pos += 1;
            self.value = if self.pos == self.length {
                self.target
            } else {
                self.from + (self.target - self.from) * smooth(self.pos as f32 / self.length as f32)
            };
        }
        self.value
    }
}

// Only the upper part bends into saturation, preserving the -3 dB cue ratio.
fn limit(x: f32) -> f32 {
    if x.abs() <= 0.8 {
        x
    } else {
        x.signum() * (0.8 + 0.2 * ((x.abs() - 0.8) * 5.).tanh())
    }
}
pub(super) struct Mixer {
    prefs: Preferences,
    scenes: [Scene; 5],
    gains: [Ramp; 5],
    master: Ramp,
    gate: Ramp,
    duck: Ramp,
    rng: Noise,
    cue: Vec<[f32; 2]>,
    cursor: usize,
    preview: Option<(usize, usize)>,
    pub(super) focus: Option<usize>,
    hold: bool,
    music: Option<Playback>,
    music_next: Option<Playback>,
    pub(super) music_done: Option<u64>,
    bird: Option<BirdCue>,
    pub(super) preview_done: bool,
}

impl Mixer {
    pub(super) fn new(seed: u64, prefs: Preferences) -> Self {
        let mut rng = Noise::new(seed);
        Self {
            prefs,
            scenes: std::array::from_fn(|i| Scene::new(i, rng.next())),
            gains: [Ramp::default(); 5],
            master: Ramp::fixed(prefs.master as f32 / 100.),
            gate: Ramp::fixed(if prefs.audible() { 1. } else { 0. }),
            duck: Ramp::fixed(1.),
            rng,
            cue: vec![],
            cursor: 0,
            preview: None,
            focus: None,
            hold: false,
            music: None,
            music_next: None,
            music_done: None,
            bird: None,
            preview_done: false,
        }
    }
    pub(super) fn commands(&mut self, c: Commands, suspended: bool) {
        let mute_toggled = c.prefs.is_some_and(|p| p.audible() != self.prefs.audible());
        if let Some(p) = c.prefs {
            self.prefs = p;
            if !p.audible() {
                self.bird = None;
            }
            for playback in [&mut self.music, &mut self.music_next]
                .into_iter()
                .flatten()
            {
                playback.levels(p.music_levels());
            }
        }
        if let Some(command) = c.music {
            self.music_next = match command {
                MusicCommand::Play { id, track } => {
                    Some(Playback::new(id, track, self.prefs.music_levels()))
                }
                MusicCommand::Stop => None,
            };
            if let Some(playback) = &mut self.music {
                playback.stop();
            } else {
                self.music = self.music_next.take();
            }
        }
        if let Some(hold) = c.hold {
            self.hold = hold;
        }
        if let Some(phase) = c.focus {
            use super::Focus;
            self.focus = match phase {
                Focus::Running => {
                    Some(c.left.unwrap_or(u64::from(self.prefs.minutes) * 60) as usize * RATE)
                }
                Focus::Off => None,
                Focus::Break | Focus::Finished => {
                    if c.ring && self.prefs.audible() {
                        self.bird = Some(BirdCue::new());
                    }
                    None
                }
            };
        }
        if let Some(preview) = c.preview {
            self.preview = preview.map(|i| (i, PREVIEW));
            self.preview_done = false;
        }
        if c.exit {
            // Drain one last block even when a longer fade was in progress.
            self.gate = Ramp::fixed(self.gate.value);
            self.gate.set(0., BLOCK);
        } else if !self.prefs.audible() {
            if mute_toggled {
                self.gate = Ramp::fixed(self.gate.value);
            }
            self.gate.set(0., MUTE_FADE);
        } else if suspended {
            self.gate.set(0., FADE);
        } else {
            if !self.needs_audio() {
                self.gate = Ramp::fixed(1.);
                self.duck = Ramp::fixed(1.);
            }
            let fade = if mute_toggled { MUTE_FADE } else { FADE };
            if mute_toggled {
                self.gate = Ramp::fixed(self.gate.value);
            }
            self.gate.set(1., fade);
            self.master.set(self.prefs.master as f32 / 100., RATE / 20);
            if let Some(ok) = c.cue {
                // Duck before the attack. A second cue tapers any remaining
                // tail over this same lead-in instead of cutting it or stacking.
                let mut next = vec![[0.; 2]; ATTACK];
                for (i, (dst, src)) in next.iter_mut().zip(&self.cue[self.cursor..]).enumerate() {
                    let g = smooth(1. - i as f32 / ATTACK as f32);
                    *dst = [src[0] * g, src[1] * g];
                }
                next.extend(chime::synthesize(ok, self.prefs.cue_style, &mut self.rng));
                self.cue = next;
                self.cursor = 0;
                self.duck.set(DUCK, ATTACK);
            }
        }
    }
    pub(super) fn paused(&self) -> bool {
        self.gate.target == 0. && self.gate.value == 0.
    }
    #[cfg(windows)]
    pub(super) fn unmuted(&self) -> bool {
        self.prefs.audible()
    }
    pub(super) fn clear_transients(&mut self) {
        self.preview = None;
        self.music = None;
        self.music_next = None;
        self.bird = None;
        self.cue.clear();
        self.cursor = 0;
        self.duck = Ramp::fixed(1.);
        self.gate = Ramp::fixed(0.);
    }
    fn target(&self, i: usize) -> f32 {
        let on = match self.preview {
            Some((which, _)) => i == which,
            None if self.hold || self.focus == Some(0) => false,
            None if self.focus.is_some() => {
                self.prefs.focus_scene == Some(super::FocusSource::Nature(i))
            }
            None => self.prefs.enabled[i],
        };
        if on {
            self.prefs.volume[i] as f32 / 100.
        } else {
            0.
        }
    }
    // Drive fades from actual sample positions. A third voice waits for a
    // slot even when switching rapidly between two full pairs or previews.
    fn voices(&mut self) -> [Option<usize>; 2] {
        // Direct timer controls and preview takeovers should respond faster
        // than a background fade so preempting two active scenes stays snappy.
        let fast = self.focus.is_some() || self.preview.is_some();
        let fade = if fast { PREVIEW_FADE } else { FADE };
        let mut ids = [None; 2];
        let mut n = 0;
        for i in 0..5 {
            let target = self.target(i);
            if self.gains[i].value > 0. {
                let length = if target == 0. { fade } else { RATE / 20 };
                if self.gains[i].target == target {
                    if fast && target == 0. {
                        self.gains[i].shorten(PREVIEW_FADE);
                    }
                } else {
                    self.gains[i].set(target, length);
                }
                ids[n] = Some(i);
                n += 1;
            }
        }
        for i in 0..5 {
            if n == 2 {
                break;
            }
            let target = self.target(i);
            if self.gains[i].value == 0. && target > 0. {
                self.gains[i].set(target, fade);
                ids[n] = Some(i);
                n += 1;
            }
        }
        ids
    }
    pub(super) fn needs_audio(&self) -> bool {
        !self.cue.is_empty()
            || self
                .music
                .as_ref()
                .is_some_and(|p| p.needs_audio(self.hold))
            || self.bird.is_some()
            || self.preview.is_some()
            || (0..5).any(|i| self.gains[i].value > 0. || self.target(i) > 0.)
    }
    fn frame(&mut self, voices: &[Option<usize>; 2]) -> [f32; 2] {
        if self.paused() {
            return [0.; 2];
        }
        let mut stereo = [0.; 2];
        for &i in voices.iter().flatten() {
            let gain = self.gains[i].next();
            let sample = self.scenes[i].sample();
            stereo[0] += sample[0] * gain;
            stereo[1] += sample[1] * gain;
        }
        let mut music = [0.; 2];
        if let Some(playback) = &mut self.music {
            if let Some(sample) =
                playback.sample(self.hold || self.focus == Some(0), self.preview.is_some())
            {
                music = sample;
            } else {
                self.music_done = Some(playback.id());
                self.music = self.music_next.take();
            }
        }
        let mut bed = self.duck.next();
        if let Some((_, n)) = &mut self.preview {
            *n -= 1;
            if *n == 0 {
                self.preview = None;
                self.preview_done = true;
            }
        } else if !self.hold
            && let Some(n) = &mut self.focus
        {
            if *n <= 5 * RATE {
                bed *= smooth(*n as f32 / (5. * HZ));
            }
            if *n > 0 {
                *n -= 1;
                if *n == 0 {
                    self.gains = [Ramp::default(); 5];
                }
            }
        }
        let mut tone = [0.; 2];
        if !self.cue.is_empty() {
            tone = self.cue[self.cursor];
            self.cursor += 1;
            if self.cursor == self.cue.len() {
                self.cue.clear();
                self.cursor = 0;
                self.duck.set(1., RELEASE);
            }
        }
        let mut result = [
            (stereo[0] + music[0]) * bed + tone[0],
            (stereo[1] + music[1]) * bed + tone[1],
        ];
        if let Some(bird) = &mut self.bird {
            if let Some([l, r]) = bird.tick() {
                result[0] += l;
                result[1] += r;
            } else {
                self.bird = None;
            }
        }
        let level = self.master.next() * self.gate.next();
        if self.paused() {
            self.cue.clear();
            self.cursor = 0;
            self.duck = Ramp::fixed(1.);
            self.bird = None;
        }
        result.map(|s| limit(s * level))
    }
    pub(super) fn render(&mut self, pcm: &mut [i16; BLOCK * 2]) {
        let voices = self.voices();
        for pair in pcm.chunks_exact_mut(2) {
            let out = self.frame(&voices);
            debug_assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.));
            pair.copy_from_slice(&out.map(|v| (v * 32767.).round() as i16));
        }
    }
}
#[cfg(test)]
mod tests;
