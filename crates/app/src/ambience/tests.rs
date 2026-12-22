//! Dry source checks use the same gains as the running synthesizer, before
//! the user's volume, scene fades, ducking and output-device conversion.
use super::super::{CueStyle, chime};
use super::{Noise, RATE, Scene, smooth};

fn energy(stereo: &[[f32; 2]]) -> f64 {
    stereo
        .iter()
        .flatten()
        .map(|&s| f64::from(s).powi(2))
        .sum::<f64>()
        / (2 * stereo.len()) as f64
}

#[test]
fn woodstone_has_a_short_contact_and_a_broken_water_tail() {
    let render = |ok| chime::synthesize(ok, CueStyle::WoodStone, &mut Noise::new(2026));
    let ok = render(true);
    let fail = render(false);
    assert_eq!(ok, render(true));
    assert_eq!(fail, render(false));
    for sound in [&ok, &fail] {
        let attack = energy(&sound[..RATE / 10]);
        assert!(attack > 1e-5);
        assert!(energy(&sound[sound.len() - RATE / 4..]) < 1e-6 * attack);
    }
    // Water remains audible after the initial knock and breaks up
    // rapidly instead of sustaining the old fixed-frequency D5 bell.
    let splash = &ok[RATE / 5..RATE / 2];
    assert!(energy(splash) > energy(&fail[RATE / 5..RATE / 2]));
    // At a single listening level the stream must survive the strike.
    // Compare equal-length sections after the impact, not peak samples.
    let water = energy(&ok[RATE / 4..RATE / 2]);
    let knock = energy(&ok[..RATE / 10]);
    assert!(
        (0.035..1.0).contains(&(water / knock)),
        "water / knock = {}",
        water / knock
    );
    let mono = |s: &[f32; 2]| (s[0] + s[1]) * 0.5;
    let tail: Vec<_> = splash.iter().map(mono).collect();
    let power = tail.iter().map(|v| v * v).sum::<f32>();
    let peak = (60..240)
        .map(|lag| {
            tail.iter()
                .zip(&tail[lag..])
                .map(|(a, b)| a * b)
                .sum::<f32>()
                .abs()
                / power
        })
        .fold(0., f32::max);
    assert!(peak < 0.65, "fixed-pitch tail correlation {peak}");
}

// First differences weight the high end. Normalizing by the original
// power makes this test insensitive to changes in playback volume.
fn brightness(frames: &[[f32; 2]]) -> f64 {
    let delta = frames
        .windows(2)
        .map(|w| f64::from(w[1][0] - w[0][0]).powi(2) + f64::from(w[1][1] - w[0][1]).powi(2))
        .sum::<f64>();
    delta / (2. * frames.len() as f64 * energy(frames))
}

#[test]
fn wood_loses_high_modes_before_the_splash_and_stream_retains_spray() {
    let ok = chime::synthesize(true, CueStyle::WoodStone, &mut Noise::new(2026));
    let contact = brightness(&ok[RATE / 200..RATE / 20]);
    let body = brightness(&ok[RATE / 20..RATE / 8]);
    assert!(
        contact > body * 2.5 && contact < 0.02,
        "wood {contact} -> {body}"
    );
    let mut creek = Scene::new(2, 2026);
    let frames: Vec<_> = (0..RATE * 3).map(|_| creek.sample()).collect();
    let spray = brightness(&frames);
    assert!((0.10..0.25).contains(&spray), "water {spray}");
}

#[test]
fn creek_flows_between_events_and_folds_down_to_mono() {
    let mut creek = Scene::new(2, 2026);
    let mut mid = 0.;
    let mut side = 0.;
    let mut loudest = 0.0f32;
    let mut softest = f32::MAX;
    for _ in 0..200 {
        let mut power = 0.;
        for _ in 0..RATE / 50 {
            let [l, r] = creek.sample();
            assert!(l.is_finite() && r.is_finite());
            assert!(l.abs().max(r.abs()) < 0.8);
            mid += (l + r).powi(2);
            side += (l - r).powi(2);
            power += l * l + r * r;
        }
        let rms = (power / (2 * RATE / 50) as f32).sqrt();
        loudest = loudest.max(rms);
        softest = softest.min(rms);
    }
    assert!(softest > 0.012 && loudest > softest * 1.35);
    assert!(
        (0.12..0.9).contains(&(side / mid)),
        "stereo power ratio {}",
        side / mid
    );
}

/// Only for listening and metering. No PCM is included in a release build.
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
