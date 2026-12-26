//! Dry source checks use the same gains as the running synthesizer, before
//! the user's volume, scene fades, ducking and output-device conversion.
use super::super::RATE;
use super::super::{CueStyle, chime};
use super::{Noise, Scene, smooth};

fn energy(stereo: &[[f32; 2]]) -> f64 {
    stereo
        .iter()
        .flatten()
        .map(|&s| f64::from(s).powi(2))
        .sum::<f64>()
        / (2 * stereo.len()) as f64
}

#[test]
fn woodstone_has_a_compact_attack_and_short_tail() {
    for ok in [true, false] {
        let render = || chime::synthesize(ok, CueStyle::WoodStone, &mut Noise::new(2026));
        let audio = render();
        assert_eq!(audio, render());
        assert!(audio.len() <= RATE * 36 / 100);
        let attack = energy(&audio[..RATE / 6]);
        let tail = energy(&audio[audio.len() - RATE / 25..]);
        assert!(attack > 1e-5 && tail < attack * 0.02);
    }
}

#[test]
fn creek_preserves_continuous_flow_in_stereo_and_mono() {
    let mut creek = Scene::new(2, 2026);
    let mut mid = 0.;
    let mut side = 0.;
    for _ in 0..RATE * 8 {
        let [left, right] = creek.sample();
        assert!(left.abs().max(right.abs()) < 0.8);
        mid += (left + right).powi(2);
        side += (left - right).powi(2);
    }
    assert!(mid / (RATE as f32 * 8.) > 0.0005);
    assert!((0.015..1.3).contains(&(side / mid)), "{side} / {mid}");
}

/// Export fixture for offline listening and metering.
#[test]
#[ignore = "requires an existing FORGETERM_TEST_AUDIO_DIR for new 48 kHz stereo f32le files"]
fn render_woodstone_stems() {
    use std::{
        fs::File,
        io::{BufWriter, Write},
        path::PathBuf,
    };
    let root = PathBuf::from(
        std::env::var_os("FORGETERM_TEST_AUDIO_DIR").expect("explicit audio output directory"),
    );
    assert!(root.is_absolute() && root.is_dir());
    let write = |name: &str, frames: &[[f32; 2]]| {
        let mut out = BufWriter::new(File::create_new(root.join(name)).unwrap());
        for &sample in frames.iter().flatten() {
            assert!(sample.is_finite() && sample.abs() <= 1.);
            out.write_all(&sample.to_le_bytes()).unwrap();
        }
        out.flush().unwrap();
        eprintln!(
            "{name} frames={} rate={RATE} channels=2 rms={:.5}",
            frames.len(),
            energy(frames).sqrt()
        );
    };
    for (success, name) in [
        (true, "woodstone-success.f32le"),
        (false, "woodstone-failure.f32le"),
    ] {
        write(
            name,
            &chime::synthesize(success, CueStyle::WoodStone, &mut Noise::new(2026)),
        );
    }
    let mut creek = Scene::new(2, 2026);
    let count = 8 * RATE;
    let frames: Vec<_> = (0..count)
        .map(|i| {
            // Apply the normal scene fade at each boundary of this standalone clip.
            let gain = smooth(i.min(count - 1 - i) as f32 / (1.5 * RATE as f32));
            creek.sample().map(|s| s * gain)
        })
        .collect();
    write("creek.f32le", &frames);
}
