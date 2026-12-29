use std::sync::Arc;

use super::{
    RATE,
    mixer::Ramp,
    scenes::{Noise, Pole, smooth},
};

const FADE: usize = RATE / 4;
const TRACK_FADE_IN: usize = RATE * 6 / 5; // 1.2s gentle entry
const TRACK_CROSSFADE: usize = RATE * 8 / 5; // 1.6s smooth crossfade
const TRACK_STOP_FADE: usize = RATE * 4 / 5; // 0.8s calm stop
const TRACK_TAIL_SECS: f32 = 2.2; // 2.2s lush S-curve end-of-track tail
const MAX_FRAMES: usize = 12 * 60 * RATE;

#[derive(Debug)]
pub(crate) struct Track {
    pub title: String,
    frames: Box<[[i16; 2]]>,
    rate: u32,
}

#[cfg(test)]
impl Track {
    pub(super) fn synthetic(title: &str, value: i16, seconds: usize) -> Arc<Self> {
        Arc::new(Self {
            title: title.into(),
            frames: vec![[value, value]; RATE * seconds].into_boxed_slice(),
            rate: RATE as u32,
        })
    }
}

#[cfg(windows)]
impl Track {
    pub fn open(path: &std::path::Path) -> Result<Arc<Self>, String> {
        use std::{fs::File, io::ErrorKind};
        use symphonia::core::{
            audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
            io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
        };

        let error = |e| format!("无法读取音乐文件 · {e}");
        let file = File::open(path).map_err(|e| error(e.to_string()))?;
        let meta = file.metadata().map_err(|e| error(e.to_string()))?;
        if !meta.is_file() || meta.len() > 256 * 1024 * 1024 {
            return Err("请选择小于 256 MB 的本地音乐文件".into());
        }

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|x| x.to_str()) {
            hint.with_extension(ext);
        }
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut reader = symphonia::default::get_probe()
            .format(
                &hint,
                stream,
                &FormatOptions {
                    enable_gapless: true,
                    ..Default::default()
                },
                &MetadataOptions::default(),
            )
            .map_err(|e| error(e.to_string()))?
            .format;
        let track = reader.default_track().ok_or("文件内没有音轨")?;
        let id = track.id;
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| error(e.to_string()))?;

        let mut frames = Vec::new();
        let mut rate = 0;
        loop {
            let packet = match reader.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(error(e.to_string())),
            };
            if packet.track_id() != id {
                continue;
            }
            let decoded = decoder.decode(&packet).map_err(|e| error(e.to_string()))?;
            let spec = *decoded.spec();
            let channels = spec.channels.count();
            if !matches!(channels, 1 | 2)
                || !(8000..=48000).contains(&spec.rate)
                || (rate != 0 && rate != spec.rate)
            {
                return Err("请选择采样率不超过 48 kHz 的单声道或立体声音乐".into());
            }
            rate = spec.rate;
            let max_frames = MAX_FRAMES * rate as usize / RATE;
            if frames.len() + decoded.frames() > max_frames {
                return Err("单首音乐最长支持 12 分钟".into());
            }
            let mut buffer = SampleBuffer::<i16>::new(decoded.capacity() as u64, spec);
            buffer.copy_interleaved_ref(decoded);
            frames.extend(
                buffer
                    .samples()
                    .chunks_exact(channels)
                    .map(|pair| [pair[0], pair[channels - 1]]),
            );
        }
        if frames.is_empty() {
            return Err("音轨为空".into());
        }
        let title = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "本地音乐".into());
        Ok(Arc::new(Self {
            title,
            frames: frames.into_boxed_slice(),
            rate,
        }))
    }
}

#[cfg(any(windows, test))]
pub(crate) const LIBRARY: &str = "本地音乐目录";

#[cfg(windows)]
const EMPTY_LIBRARY_ERROR: &str =
    "未找到本地音乐文件（可放入系统音乐目录或设置 FORGETERM_MUSIC_DIR）";

const SUPPORTED_EXTENSIONS: [&str; 4] = ["mp3", "ogg", "wav", "flac"];

fn music_dir() -> Option<std::path::PathBuf> {
    if let Some(dir) = std::env::var_os("FORGETERM_MUSIC_DIR")
        && !dir.is_empty()
    {
        return Some(std::path::PathBuf::from(dir));
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE")
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(std::env::home_dir);
    #[cfg(not(windows))]
    let home = std::env::home_dir();
    home.map(|dir| dir.join("Music"))
}

fn is_supported_audio(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            SUPPORTED_EXTENSIONS
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

fn scan_tracks(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut tracks: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_supported_audio(path))
        .collect();
    tracks.sort();
    tracks
}

fn discover_tracks_from(
    explicit_dir: Option<&std::path::Path>,
    default_dir: Option<&std::path::Path>,
    fallback_dir: Option<&std::path::Path>,
) -> Vec<std::path::PathBuf> {
    if let Some(dir) = explicit_dir {
        return scan_tracks(dir);
    }
    if let Some(dir) = default_dir {
        let found = scan_tracks(dir);
        if !found.is_empty() {
            return found;
        }
    }
    fallback_dir.map_or_else(Vec::new, scan_tracks)
}

fn discover_tracks() -> Vec<std::path::PathBuf> {
    let explicit = std::env::var_os("FORGETERM_MUSIC_DIR")
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from);
    let default = music_dir();
    #[cfg(windows)]
    let fallback = Some(std::path::Path::new(r"D:\Music"));
    #[cfg(not(windows))]
    let fallback: Option<&std::path::Path> = None;
    discover_tracks_from(explicit.as_deref(), default.as_deref(), fallback)
}

#[derive(Default)]
pub(super) struct Playlist {
    recent: [Option<usize>; 2],
    random: Option<Noise>,
}

impl Playlist {
    pub fn candidates(&mut self) -> Vec<usize> {
        self.candidates_for(discover_tracks().len())
    }

    fn candidates_for(&mut self, count: usize) -> Vec<usize> {
        if count == 0 {
            return Vec::new();
        }
        if count == 1 {
            return vec![0];
        }
        let skip = if count == 2 { 1 } else { self.recent.len() };
        let mut indices: Vec<_> = (0..count)
            .filter(|i| !self.recent[..skip].contains(&Some(*i)))
            .collect();
        if indices.is_empty() {
            indices.extend(0..count);
        }
        let random = self.random.get_or_insert_with(|| {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64;
            Noise::new(seed)
        });
        indices.sort_by_cached_key(|_| random.next());
        if self.recent[0].is_none()
            && let Some(starter) = indices.iter().position(|&i| i == 0)
        {
            indices.swap(0, starter);
        }
        indices
    }

    pub fn started(&mut self, index: usize) {
        self.recent = [Some(index), self.recent[0]];
    }
}

#[cfg(windows)]
pub(super) fn open_minecraft(candidates: Vec<usize>) -> Result<(usize, Arc<Track>), String> {
    let tracks = discover_tracks();
    if tracks.is_empty() {
        return Err(EMPTY_LIBRARY_ERROR.into());
    }
    let mut last_error = None;
    for index in candidates {
        if let Some(path) = tracks.get(index) {
            match Track::open(path) {
                Ok(track) => return Ok((index, track)),
                Err(err) => last_error = Some(err),
            }
        }
    }
    for (index, path) in tracks.iter().enumerate() {
        match Track::open(path) {
            Ok(track) => return Ok((index, track)),
            Err(err) => last_error = Some(err),
        }
    }
    Err(last_error.unwrap_or_else(|| EMPTY_LIBRARY_ERROR.into()))
}

pub(super) enum Command {
    Play { id: u64, track: Arc<Track> },
    Stop,
}

/// Continuous, decorrelated stereo warm ambient noise bed owned by the mixer
/// so track switches and natural track-end reloads never chop the room tone.
/// Gently ducks underneath louder music phrases so piano transients breathe.
pub(super) struct NoiseBed {
    gain: Ramp,
    target_level: f32,
    rng: [Noise; 2],
    rumble: [Pole; 2],
    soften1: [Pole; 2],
    soften2: [Pole; 2],
    music_env: f32,
}

impl NoiseBed {
    pub fn new(seed: u64, level: u8) -> Self {
        Self {
            gain: Ramp::default(),
            target_level: Self::linear_level(level),
            rng: [
                Noise::new(seed ^ 0x9e37_79b9_7f4a_7c15),
                Noise::new(seed.rotate_left(17) ^ 0xbf58_476d_1ce4_e5b9),
            ],
            rumble: [Pole::new(140.), Pole::new(140.)],
            soften1: [Pole::new(1_750.), Pole::new(1_750.)],
            soften2: [Pole::new(1_750.), Pole::new(1_750.)],
            music_env: 0.,
        }
    }

    fn linear_level(noise: u8) -> f32 {
        // Slightly higher than old mono gain because dual-cascaded LP + stereo
        // decorrelation lowers perceived harshness in the 2-4 kHz band.
        f32::from(noise) * 0.00145
    }

    pub fn set_level(&mut self, noise: u8) {
        self.target_level = Self::linear_level(noise);
    }

    pub fn needs_audio(&self, on: bool, paused: bool) -> bool {
        self.gain.value > 0. || (on && !paused && self.target_level > 0.)
    }

    pub fn reset(&mut self) {
        self.gain = Ramp::default();
        self.music_env = 0.;
    }

    /// Generate one stereo sample of warm ambient noise, gently ducking (up to
    /// 22%) beneath louder music passages for a cohesive ambient blend.
    pub fn sample(&mut self, silent: bool, music_sample: [f32; 2]) -> [f32; 2] {
        self.gain.set(
            if silent { 0. } else { self.target_level },
            RATE * 3 / 5, // 0.6s calm bed fade
        );
        let base_gain = self.gain.next();
        if base_gain <= 0. {
            self.music_env = 0.;
            return [0.; 2];
        }
        // Slow envelope follower (~100 ms attack, ~750 ms release) so the room
        // tone breathes naturally in the pauses between piano phrases.
        let peak = music_sample[0].abs().max(music_sample[1].abs());
        let coeff = if peak > self.music_env {
            1.0 / (RATE as f32 * 0.10)
        } else {
            1.0 / (RATE as f32 * 0.75)
        };
        self.music_env += (peak - self.music_env) * coeff;
        let duck = (1.0 - (self.music_env * 1.4).min(0.22)).clamp(0.78, 1.0);
        let g = base_gain * duck;

        std::array::from_fn(|i| {
            let white = self.rng[i].white();
            let hp = white - self.rumble[i].run(white);
            self.soften2[i].run(self.soften1[i].run(hp)) * g
        })
    }
}

pub(super) struct Playback {
    id: u64,
    track: Arc<Track>,
    position: u64,
    target_gain: f32,
    gain: Ramp,
    fade_len: usize,
    stopping: bool,
}

impl Playback {
    pub fn new(id: u64, track: Arc<Track>, music_level: u8) -> Self {
        Self {
            id,
            track,
            position: 0,
            target_gain: Self::linear_level(music_level),
            gain: Ramp::default(),
            fade_len: TRACK_FADE_IN,
            stopping: false,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn stop(&mut self) {
        self.stopping = true;
        self.fade_len = TRACK_STOP_FADE;
    }

    pub fn crossfade_out(&mut self) {
        self.stopping = true;
        self.fade_len = TRACK_CROSSFADE;
    }

    fn linear_level(music: u8) -> f32 {
        f32::from(music) * 0.0055
    }

    pub fn set_level(&mut self, music: u8) {
        self.target_gain = Self::linear_level(music);
    }

    pub fn needs_audio(&self, paused: bool) -> bool {
        self.stopping || !paused || self.gain.value > 0.
    }

    pub fn sample(&mut self, paused: bool, preview: bool) -> Option<[f32; 2]> {
        let silent = self.stopping || paused || preview;
        let fade = if paused || preview {
            FADE
        } else if self.stopping {
            self.fade_len
        } else if self.position < (self.track.rate as u64) * (RATE as u64) * 2 {
            TRACK_FADE_IN
        } else {
            FADE
        };
        self.gain
            .set(if silent { 0. } else { self.target_gain }, fade);
        let music_gain = self.gain.next();
        if music_gain == 0. {
            if self.stopping {
                return None;
            }
            if paused || preview {
                return Some([0.; 2]);
            }
        }

        let frame = (self.position / RATE as u64) as usize;
        let &a = self.track.frames.get(frame)?;
        let b = self.track.frames.get(frame + 1).copied().unwrap_or([0; 2]);
        let fraction = (self.position % RATE as u64) as f32 / RATE as f32;
        let remaining = self.track.frames.len() - frame;
        let tail = smooth(remaining as f32 / (self.track.rate as f32 * TRACK_TAIL_SECS));
        self.position += u64::from(self.track.rate);
        let scale = music_gain * tail / 32768.;
        Some(std::array::from_fn(|i| {
            let sample = f32::from(a[i]) + fraction * (f32::from(b[i]) - f32::from(a[i]));
            sample * scale
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn opens_a_local_mono_wav_and_rejects_a_bad_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local track.wav");
        let mut wav = b"RIFF".to_vec();
        wav.extend(44u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(44_100u32.to_le_bytes());
        wav.extend(88_200u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(8u32.to_le_bytes());
        for sample in [400i16, -200, 100, 0] {
            wav.extend(sample.to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();
        let track = Track::open(&path).unwrap();
        assert_eq!(track.title, "local track");
        assert_eq!(track.rate, 44_100);
        assert_eq!(
            track.frames.as_ref(),
            &[[400, 400], [-200, -200], [100, 100], [0, 0]]
        );
        std::fs::write(&path, b"invalid audio").unwrap();
        assert!(Track::open(&path).is_err());
    }

    #[test]
    fn shuffle_avoids_repeating_within_three_tracks() {
        let mut list = Playlist {
            random: Some(Noise::new(5)),
            ..Default::default()
        };
        let mut played = Vec::new();
        for _ in 0..100 {
            let candidates = list.candidates_for(10);
            assert!(
                played
                    .iter()
                    .rev()
                    .take(2)
                    .all(|index| !candidates.contains(index))
            );
            let index = candidates[0];
            list.started(index);
            played.push(index);
        }
        assert_eq!(played[0], 0);
        assert!(
            played
                .windows(3)
                .all(|s| s[0] != s[1] && s[1] != s[2] && s[0] != s[2])
        );
        assert!((0..10).all(|i| played.contains(&i)));
        assert!(list.candidates_for(0).is_empty());
        assert_eq!(list.candidates_for(1), vec![0]);
        let _ = list.candidates();
    }

    #[test]
    fn scans_supported_audio_extensions_without_hardcoded_paths() {
        assert!(!LIBRARY.contains("D:\\"));
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "a.mp3",
            "b.OGG",
            "c.wav",
            "d.Flac",
            "notes.txt",
            "cover.png",
        ] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }
        std::fs::create_dir(dir.path().join("nested.mp3")).unwrap();
        let names: Vec<_> = scan_tracks(dir.path())
            .into_iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        assert_eq!(names, vec!["a.mp3", "b.OGG", "c.wav", "d.Flac"]);
    }

    #[test]
    fn discover_tracks_falls_back_to_legacy_music_dir_when_default_empty() {
        let explicit = tempfile::tempdir().unwrap();
        let default = tempfile::tempdir().unwrap();
        let fallback = tempfile::tempdir().unwrap();
        std::fs::write(fallback.path().join("Wet Hands.mp3"), b"mp3").unwrap();
        std::fs::write(default.path().join("notes.pkf"), b"ignored").unwrap();

        let from_fallback = discover_tracks_from(
            None,
            Some(default.path()),
            Some(fallback.path()),
        );
        assert_eq!(from_fallback.len(), 1);
        assert_eq!(from_fallback[0].file_name().unwrap(), "Wet Hands.mp3");

        // Explicit override must not silently fall back to D:\Music.
        assert!(discover_tracks_from(Some(explicit.path()), Some(default.path()), Some(fallback.path())).is_empty());

        std::fs::write(default.path().join("custom.ogg"), b"ogg").unwrap();
        let from_default = discover_tracks_from(
            None,
            Some(default.path()),
            Some(fallback.path()),
        );
        assert_eq!(from_default.len(), 1);
        assert_eq!(from_default[0].file_name().unwrap(), "custom.ogg");
    }

    #[test]
    fn a_local_track_resamples_fades_and_ends() {
        let track = Arc::new(Track {
            title: "test".into(),
            frames: vec![[9000, 12000]; 44_100 * 4].into_boxed_slice(),
            rate: 44_100,
        });
        let mut play = Playback::new(7, track, 25);
        let frames: Vec<_> = std::iter::from_fn(|| play.sample(false, false)).collect();
        assert_eq!(frames.len(), RATE * 4);
        assert!(frames[0][0] < 1e-6 && frames[frames.len() - 1][1] < 1e-6);
        assert!(frames[RATE * 3 / 2][1] > frames[RATE * 3 / 2][0]);
        assert!((frames[RATE * 3 / 2][0] - 9000. / 32768. * 0.1375).abs() < 1e-4);
        // Lush tail fade begins smoothly well before the final quarter-second.
        assert!(frames[frames.len() - RATE][0] < frames[RATE * 3 / 2][0]);
    }

    #[test]
    fn stereo_noise_bed_is_decorrelated_warm_and_ducks_under_music() {
        let mut bed = NoiseBed::new(42, 12);
        // Settle the 0.6s bed fade-in before comparing steady-state levels.
        for _ in 0..RATE {
            bed.sample(false, [0.; 2]);
        }
        let mut diff_energy = 0.0_f64;
        let mut quiet_energy = 0.0_f64;
        for _ in 0..RATE {
            let s = bed.sample(false, [0.; 2]);
            diff_energy += ((s[0] - s[1]) as f64).powi(2);
            quiet_energy += (s[0] as f64).powi(2);
        }
        let quiet_rms = (quiet_energy / RATE as f64).sqrt();
        assert!(diff_energy > 1e-7, "noise bed must be stereo decorrelated");
        assert!((0.001..0.009).contains(&quiet_rms), "{quiet_rms}");

        // Settle the 100ms music envelope attack before measuring ducked level.
        for _ in 0..RATE / 2 {
            bed.sample(false, [0.5, 0.5]);
        }
        let mut ducked_energy = 0.0_f64;
        for _ in 0..RATE {
            let s = bed.sample(false, [0.5, 0.5]);
            ducked_energy += (s[0] as f64).powi(2);
        }
        let ducked_rms = (ducked_energy / RATE as f64).sqrt();
        assert!(
            ducked_rms < quiet_rms * 0.88,
            "noise bed should tuck gently beneath louder music: quiet={quiet_rms:.5} ducked={ducked_rms:.5}"
        );

        bed.set_level(0);
        for _ in 0..RATE {
            bed.sample(false, [0.; 2]);
        }
        assert_eq!(bed.sample(false, [0.; 2]), [0.; 2]);
    }

    #[test]
    fn pause_freezes_after_the_fade_and_stop_finishes() {
        let track = Arc::new(Track {
            title: "test".into(),
            frames: vec![[10000; 2]; 3 * RATE].into_boxed_slice(),
            rate: RATE as u32,
        });
        let mut play = Playback::new(1, track, 25);
        for _ in 0..TRACK_FADE_IN {
            assert!(play.sample(false, false).is_some());
        }
        for _ in 0..FADE {
            assert!(play.sample(true, false).is_some());
        }
        let position = play.position;
        assert_eq!(play.sample(true, false), Some([0.; 2]));
        assert_eq!(play.position, position);
        play.stop();
        assert!(play.sample(true, false).is_none());
    }
}
