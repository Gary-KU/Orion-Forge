//! Embedded, stereo field recordings (OGG Vorbis). Each track decodes lazily
//! on first playback into a cached PCM buffer so the executable stays compact
//! while the audio thread performs only cursor reads and fade math.
use super::{
    RATE,
    scenes::{Noise, smooth},
};
use std::sync::OnceLock;

const BANK: [(&[u8], usize); 5] = [
    (include_bytes!("../../assets/ambience/wind.ogg"), 4),
    (include_bytes!("../../assets/ambience/rain.ogg"), 7),
    (include_bytes!("../../assets/ambience/creek.ogg"), 4),
    (include_bytes!("../../assets/ambience/fire.ogg"), 6),
    (include_bytes!("../../assets/ambience/fjord.ogg"), 5),
];
const BIRD: &[u8] = include_bytes!("../../assets/ambience/bird.pcm");
const FADE: usize = RATE * 4;

static DECODED: [OnceLock<Box<[[i16; 2]]>>; 5] = [
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
];

#[cfg(windows)]
fn decode_ogg(bytes: &'static [u8]) -> Box<[[i16; 2]]> {
    use std::io::{Cursor, ErrorKind};
    use symphonia::core::{
        audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
        io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
    };

    let mut hint = Hint::new();
    hint.with_extension("ogg");
    let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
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
        .expect("embedded ambience ogg must parse")
        .format;
    let track = reader.default_track().expect("embedded ambience track");
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .expect("embedded vorbis decoder");
    let mut frames = Vec::new();
    loop {
        let packet = match reader.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("embedded ambience decode failed: {e}"),
        };
        if packet.track_id() != id {
            continue;
        }
        let decoded = decoder
            .decode(&packet)
            .expect("embedded ambience packet decode");
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        debug_assert!(channels >= 2);
        let mut buffer = SampleBuffer::<i16>::new(decoded.capacity() as u64, spec);
        buffer.copy_interleaved_ref(decoded);
        frames.extend(
            buffer
                .samples()
                .chunks_exact(channels)
                .map(|pair| [pair[0], pair[1]]),
        );
    }
    frames.into_boxed_slice()
}

#[cfg(not(windows))]
fn decode_ogg(_bytes: &'static [u8]) -> Box<[[i16; 2]]> {
    Box::new([])
}

fn decoded_bed(index: usize) -> &'static [[i16; 2]] {
    let (ogg, _) = BANK[index];
    DECODED[index].get_or_init(|| decode_ogg(ogg))
}

fn frame_to_f32(frame: [i16; 2]) -> [f32; 2] {
    [frame[0] as f32 / 32768., frame[1] as f32 / 32768.]
}

fn stereo_at(pcm: &[u8], offset: usize) -> [f32; 2] {
    let data = &pcm[offset..offset + 4];
    [
        i16::from_le_bytes([data[0], data[1]]) as f32 / 32768.,
        i16::from_le_bytes([data[2], data[3]]) as f32 / 32768.,
    ]
}

struct Section {
    number: usize,
    frame: usize,
    end: usize,
}

pub(super) struct RecordingBed {
    pcm: &'static [[i16; 2]],
    sections: usize,
    section_frames: usize,
    random: Noise,
    current: Section,
    upcoming: Section,
}

impl RecordingBed {
    pub(super) fn new(index: usize, seed: u64) -> Self {
        let (_, sections) = BANK[index];
        let pcm = decoded_bed(index);
        // Source OGG is 24 kHz stereo. Leave a frame for interpolation.
        let section_frames = ((pcm.len() - 1) * 2 / sections) & !1;
        debug_assert!(section_frames > 3 * FADE);
        let mut random = Noise::new(seed);
        let first = random.next() as usize % sections;
        let second = (first + 1 + random.next() as usize % (sections - 1)) % sections;
        let current = Self::section(first, section_frames, &mut random);
        let upcoming = Self::section(second, section_frames, &mut random);
        Self {
            pcm,
            sections,
            section_frames,
            random,
            current,
            upcoming,
        }
    }

    fn section(number: usize, frames: usize, random: &mut Noise) -> Section {
        // Vary both length and entry point, while staying inside this part
        // of the source recording to avoid reusing the same audio nearby.
        let start = number * frames;
        let jitter = (frames - 2 * FADE).min(RATE * 5) / 2;
        Section {
            number,
            frame: start + random.next() as usize % jitter,
            end: start + frames - random.next() as usize % jitter,
        }
    }

    fn interpolated(&self, frame: usize) -> [f32; 2] {
        let idx = frame / 2;
        let [left, right] = frame_to_f32(self.pcm[idx]);
        if frame.is_multiple_of(2) {
            [left, right]
        } else {
            let [next_l, next_r] = frame_to_f32(self.pcm[idx + 1]);
            [(left + next_l) * 0.5, (right + next_r) * 0.5]
        }
    }

    pub(super) fn sample(&mut self) -> [f32; 2] {
        let [left, right] = self.interpolated(self.current.frame);
        let remaining = self.current.end - self.current.frame;
        self.current.frame += 1;
        if remaining > FADE {
            return [left, right];
        }

        let [next_l, next_r] = self.interpolated(self.upcoming.frame);
        self.upcoming.frame += 1;
        // Smooth, equal-power overlap avoids a dip or volume step when the
        // two uncorrelated passages trade places.
        let t = smooth((FADE - remaining) as f32 / (FADE - 1) as f32);
        let fade_out = (1. - t).sqrt();
        let fade_in = t.sqrt();
        if remaining == 1 {
            let previous = self.current.number;
            let active = self.upcoming.number;
            let pick = self.random.next() as usize % (self.sections - 2);
            let next = (0..self.sections)
                .filter(|&i| i != active && i != previous)
                .nth(pick)
                .expect("all ambience recordings have at least three sections");
            self.current = std::mem::replace(
                &mut self.upcoming,
                Self::section(next, self.section_frames, &mut self.random),
            );
        }
        [
            left * fade_out + next_l * fade_in,
            right * fade_out + next_r * fade_in,
        ]
    }
}

/// The timer cue is a one-shot, at the mixer's native 48 kHz.
pub(super) struct BirdCue {
    offset: usize,
}

impl BirdCue {
    pub(super) fn new() -> Self {
        Self { offset: 0 }
    }

    pub(super) fn tick(&mut self) -> Option<[f32; 2]> {
        if self.offset >= BIRD.len() {
            return None;
        }
        let sample = stereo_at(BIRD, self.offset);
        self.offset += 4;
        Some(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlaps_join_the_exact_source_samples_and_skip_recent_sections() {
        for i in 0..BANK.len() {
            let mut scene = RecordingBed::new(i, 2026);
            for _ in 0..24 {
                let previous = scene.current.number;
                scene.current.frame = scene.current.end - FADE;
                let outgoing = scene.interpolated(scene.current.frame);
                assert_eq!(scene.sample(), outgoing);
                scene.upcoming.frame += FADE - 2;
                scene.current.frame = scene.current.end - 1;
                let incoming = scene.interpolated(scene.upcoming.frame);
                let following = scene.interpolated(scene.upcoming.frame + 1);
                assert_eq!(scene.sample(), incoming);
                assert_eq!(scene.sample(), following);
                assert_ne!(scene.upcoming.number, scene.current.number);
                assert_ne!(scene.upcoming.number, previous);
            }
        }
    }

    #[test]
    fn bird_is_a_faded_one_shot() {
        let mut cue = BirdCue::new();
        assert_eq!(BIRD.len() % 4, 0);
        assert!((RATE / 2..2 * RATE).contains(&(BIRD.len() / 4)));
        assert_eq!(cue.tick(), Some([0.; 2]));
        assert!(std::iter::from_fn(|| cue.tick()).any(|frame| frame[0].abs() > 0.04));
        cue.offset = BIRD.len() - 4;
        assert_eq!(cue.tick(), Some([0.; 2]));
        assert_eq!(cue.tick(), None);
    }
}
