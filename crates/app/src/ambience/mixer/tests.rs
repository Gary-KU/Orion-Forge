use super::*;

fn mix(seed: u64, p: Preferences) -> Mixer {
    Mixer::new(seed, p)
}

#[test]
fn re_trigger_preserves_tail_and_starts_new_cue_after_duck() {
    let mut m = mix(10, Preferences::default());
    let mut pcm = [0; BLOCK * 2];
    m.commands(
        Commands {
            cue: Some(true),
            ..Default::default()
        },
        false,
    );
    m.render(&mut pcm);
    let continuation = m.cue[m.cursor];
    assert!(continuation[0] != 0. || continuation[1] != 0.);
    m.commands(
        Commands {
            cue: Some(false),
            ..Default::default()
        },
        false,
    );
    assert_eq!(m.cue[0], continuation);
    assert_eq!(m.cue.len(), RATE * 19 / 10 + ATTACK);
    m.clear_transients();
    assert!(m.cue.is_empty() && m.paused());
    m.commands(
        Commands {
            cue: Some(true),
            ..Default::default()
        },
        false,
    );
    assert_eq!(m.gate.value, 1.);
}

fn correlation(x: &[f32], lag: usize) -> f64 {
    let (mut xy, mut xx, mut yy) = (0., 0., 0.);
    for i in (lag..x.len()).step_by(11) {
        let (a, b) = (x[i] as f64, x[i - lag] as f64);
        xy += a * b;
        xx += a * a;
        yy += b * b;
    }
    xy / (xx * yy).sqrt()
}
#[test]
fn fixed_seed_seamless_stereo_and_no_repeating_blocks() {
    for i in 0..5 {
        let mut scene = Scene::new(i, 7);
        let mut same = Scene::new(i, 7);
        let mut left = Vec::with_capacity(RATE * 12);
        let mut power = 0.;
        let mut width = 0.;
        for n in 0..RATE * 12 {
            let s = scene.sample();
            if n < 2 * BLOCK {
                assert_eq!(s, same.sample());
            }
            assert!(s.iter().all(|v| v.is_finite()));
            power += s[0] as f64 * s[0] as f64;
            width += (s[0] - s[1]).abs();
            left.push(s[0]);
        }
        let rms = (power / left.len() as f64).sqrt();
        let worst = (1..=90)
            .map(|k| correlation(&left, k * BLOCK).abs())
            .fold(0., f64::max);
        eprintln!("scene {i} RMS={rms:.5} max |r|={worst:.5}");
        assert!(width > 100. && (0.008..0.085).contains(&rms));
        assert!(worst < 0.32, "scene {i}: {worst}");
    }
}
#[test]
fn variation_peak_and_decay_match_the_forest_cues() {
    use super::chime::CueStyle;
    let mut r = Noise::new(7);
    for (style, ok_len, fail_len, ok_peak, fail_peak) in [
        (
            CueStyle::Marimba,
            RATE * 22 / 10,
            RATE * 19 / 10,
            10_f32.powf(-9.4 / 20.),
            10_f32.powf(-13.8 / 20.),
        ),
        (
            CueStyle::WoodStone,
            RATE * 36 / 100,
            RATE * 29 / 100,
            10_f32.powf(-8.0 / 20.),
            10_f32.powf(-11.0 / 20.),
        ),
    ] {
        for (ok, len, expected_peak) in [(true, ok_len, ok_peak), (false, fail_len, fail_peak)] {
            let pcm = chime::synthesize(ok, style, &mut r);
            assert_eq!(pcm.len(), len);
            let mut peak = 0f32;
            let mut width = 0f32;
            let mut max_step = 0f32;
            for (i, s) in pcm.iter().enumerate() {
                assert!(s[0].is_finite() && s[1].is_finite());
                assert!(s[0].abs() <= 1. && s[1].abs() <= 1.);
                peak = peak.max(s[0].abs()).max(s[1].abs());
                width += (s[0] - s[1]).abs();
                if i > 0 {
                    max_step = max_step
                        .max((s[0] - pcm[i - 1][0]).abs())
                        .max((s[1] - pcm[i - 1][1]).abs());
                }
            }
            assert!(pcm[0][0].abs() < 1e-6 && pcm[0][1].abs() < 1e-6);
            assert!(pcm.last().unwrap()[0].abs() < 1e-6 && pcm.last().unwrap()[1].abs() < 1e-6);
            assert!(
                (peak - expected_peak).abs() < 1e-4,
                "{style:?} {ok}: {peak}"
            );
            assert!(
                width / pcm.len() as f32 > 0.0003,
                "{style:?} {ok} should be stereo: {width}"
            );
            assert!(max_step < 0.20, "{style:?} {ok} click step: {max_step}");
            assert_ne!(pcm, chime::synthesize(ok, style, &mut r));
        }
    }
    let a = chime::synthesize(true, CueStyle::Marimba, &mut Noise::new(42));
    let b = chime::synthesize(true, CueStyle::WoodStone, &mut Noise::new(42));
    assert_ne!(a, b);
}
#[test]
fn simultaneous_sources_full_level_retarget_and_finite_limit() {
    let mut p = Preferences {
        master: 100,
        volume: [100; 5],
        ..Default::default()
    };
    let mut m = mix(33, p);
    for i in 0..5 {
        p.enabled = [false; 5];
        p.enabled[i] = true;
        p.enabled[(i + 1) % 5] = true;
        m.commands(
            Commands {
                prefs: Some(p),
                cue: Some(i % 2 == 0),
                ..Default::default()
            },
            false,
        );
        for _ in 0..34 {
            let ids = m.voices();
            for _ in 0..BLOCK {
                let frame = m.frame(&ids);
                assert!(frame.iter().all(|v| v.is_finite() && v.abs() <= 1.));
            }
            assert!(m.gains.iter().filter(|g| g.value > 0.).count() <= 2);
        }
        assert_eq!(m.gains.map(|g| g.value > 0.), p.enabled);
    }
    for x in [-10., -1., 0., 1., 10.] {
        assert!(limit(x).abs() <= 1.);
    }
}
#[test]
fn timer_fades_once_freezes_on_pause_and_does_not_autorestart() {
    let mut m = mix(
        7,
        Preferences {
            focus_scene: Some(crate::ambience::FocusSource::Nature(1)),
            ..Default::default()
        },
    );
    m.commands(
        Commands {
            focus: Some(crate::ambience::Focus::Running),
            ..Default::default()
        },
        false,
    );
    assert_eq!(m.focus, Some(25 * 60 * RATE));
    assert!(m.target(1) > 0. && m.target(0) == 0.);
    let mut pcm = [0; BLOCK * 2];
    for _ in 0..16 {
        m.render(&mut pcm);
    }
    assert!(pcm.iter().any(|v| *v != 0));
    m.commands(Commands::default(), true);
    for _ in 0..15 {
        m.render(&mut pcm);
    }
    let remaining = m.focus;
    assert!(m.paused());
    m.render(&mut pcm);
    assert_eq!(remaining, m.focus);
    assert_eq!(pcm, [0; BLOCK * 2]);
    m.commands(Commands::default(), false);
    m.focus = Some(RATE * 6);
    let mut energy = vec![];
    for _ in 0..60 {
        m.render(&mut pcm);
        energy.push(pcm.iter().map(|v| (*v as f64).powi(2)).sum::<f64>());
    }
    assert!(energy[59] < energy[15] * 0.001);
    assert_eq!(m.focus, Some(0));
    m.commands(
        Commands {
            focus: Some(crate::ambience::Focus::Break),
            ring: true,
            ..Default::default()
        },
        false,
    );
    m.render(&mut pcm);
    assert!(pcm.iter().any(|v| *v != 0));
    for _ in 0..20 {
        m.render(&mut pcm);
    }
    assert!(!m.needs_audio());
    assert_eq!(pcm, [0; BLOCK * 2]);
}
#[test]
fn live_scene_changes_keep_the_clock_and_pause_state() {
    let mut m = mix(7, Preferences::default());
    m.commands(
        Commands {
            focus: Some(crate::ambience::Focus::Running),
            left: Some(123),
            ..Default::default()
        },
        false,
    );
    let mut pcm = [0; BLOCK * 2];
    for (scene, hold) in [
        (Some(1), false),
        (Some(2), false),
        (None, false),
        (Some(3), true),
        (Some(4), false),
    ] {
        let left = m.focus;
        m.commands(
            Commands {
                prefs: Some(Preferences {
                    focus_scene: scene.map(crate::ambience::FocusSource::Nature),
                    ..Default::default()
                }),
                hold: Some(hold),
                ..Default::default()
            },
            false,
        );
        assert_eq!(m.focus, left);
        for i in 0..5 {
            assert_eq!(m.target(i) > 0., !hold && scene == Some(i));
        }
        for _ in 0..8 {
            m.render(&mut pcm);
        }
        assert_eq!(pcm.iter().any(|v| *v != 0), !hold && scene.is_some());
        if hold {
            assert_eq!(m.focus, left);
        }
    }
}
#[test]
fn timer_is_silent_by_default_and_chimes_at_the_end() {
    use crate::ambience::Focus;
    let mut m = mix(7, Preferences::default());
    m.commands(
        Commands {
            focus: Some(Focus::Running),
            ..Default::default()
        },
        false,
    );
    assert!(!m.needs_audio());
    m.commands(
        Commands {
            focus: Some(Focus::Break),
            ring: true,
            ..Default::default()
        },
        false,
    );
    assert!(m.needs_audio());
}
#[test]
fn silent_default_preview_ends_and_exit_reaches_digital_zero() {
    let mut m = mix(70, Preferences::default());
    let mut pcm = [0; BLOCK * 2];
    assert!(!m.needs_audio());
    m.commands(
        Commands {
            preview: Some(Some(1)),
            ..Default::default()
        },
        false,
    );
    for _ in 0..96 {
        m.render(&mut pcm);
    }
    assert!(!m.needs_audio() && m.preview_done);
    m.commands(
        Commands {
            preview: Some(Some(2)),
            ..Default::default()
        },
        false,
    );
    for _ in 0..17 {
        m.render(&mut pcm);
    }
    m.commands(
        Commands {
            exit: true,
            ..Default::default()
        },
        false,
    );
    m.render(&mut pcm);
    assert!(m.paused());
    assert_eq!(pcm[2 * BLOCK - 2..], [0, 0]);
}

#[test]
fn switches_and_duck_are_continuous_and_sample_accurate() {
    let mut m = mix(7, Preferences::default());
    m.commands(
        Commands {
            cue: Some(true),
            ..Default::default()
        },
        false,
    );
    let mut last = 1.;
    for _ in 0..ATTACK {
        m.frame(&[None; 2]);
        assert!((m.duck.value - last).abs() < 0.002);
        last = m.duck.value;
    }
    assert_eq!(m.duck.value, DUCK);
    while !m.cue.is_empty() {
        m.frame(&[None; 2]);
    }
    for _ in 0..RELEASE {
        m.frame(&[None; 2]);
        assert!((m.duck.value - last).abs() < 0.0001);
        last = m.duck.value;
    }
    assert_eq!(m.duck.value, 1.);
    let mut r = Ramp::default();
    let mut last = 0.;
    for (level, n) in [(1., FADE / 3), (0., FADE / 4), (1., FADE), (0., FADE)] {
        r.set(level, FADE);
        for _ in 0..n {
            let gain = r.next();
            assert!((gain - last).abs() < 0.00003);
            last = gain;
        }
    }
    assert_eq!(last, 0.);
}

#[test]
fn mute_fade_reaches_silence_smoothly_in_100ms() {
    assert_eq!(MUTE_FADE, RATE / 10);
    const { assert!(MUTE_FADE < FADE / 10) };

    let mut p = Preferences {
        master: 80,
        volume: [80; 5],
        ..Default::default()
    };
    p.enabled[0] = true;
    let mut m = mix(11, p);
    let mut pcm = [0; BLOCK * 2];
    for _ in 0..16 {
        m.render(&mut pcm);
    }
    assert_eq!(m.gate.value, 1.);
    assert!(m.gains[0].value > 0.7 && !m.paused());

    // Global mute tapers smoothly to digital zero within MUTE_FADE (100ms).
    p.muted = true;
    m.commands(
        Commands {
            prefs: Some(p),
            ..Default::default()
        },
        false,
    );
    let ids = m.voices();
    let mut prev = m.gate.value;
    for i in 0..MUTE_FADE {
        m.frame(&ids);
        let cur = m.gate.value;
        assert!(cur <= prev, "mute ramp should decrease monotonically");
        assert!((prev - cur) < 0.001, "mute click step: {}", prev - cur);
        if i == MUTE_FADE / 2 - 1 {
            assert!((cur - 0.5).abs() < 0.01 && !m.paused());
        }
        prev = cur;
    }
    assert_eq!(m.gate.value, 0.);
    assert!(m.paused());
    m.render(&mut pcm);
    assert_eq!(pcm, [0; BLOCK * 2]);

    // Unmuting restores the gate smoothly in the same 100ms window.
    p.muted = false;
    m.commands(
        Commands {
            prefs: Some(p),
            ..Default::default()
        },
        false,
    );
    let ids = m.voices();
    let mut prev = m.gate.value;
    for _ in 0..MUTE_FADE {
        m.frame(&ids);
        let cur = m.gate.value;
        assert!(cur >= prev, "unmute ramp should increase monotonically");
        assert!((cur - prev) < 0.001, "unmute click step: {}", cur - prev);
        prev = cur;
    }
    assert_eq!(m.gate.value, 1.);

    // Muting during an already-running slow suspend fade (1.5s) overrides it
    // and still completes within 100ms.
    m.commands(Commands::default(), true);
    m.render(&mut pcm);
    assert!(m.gate.value > 0.9 && !m.paused());
    p.muted = true;
    m.commands(
        Commands {
            prefs: Some(p),
            ..Default::default()
        },
        true,
    );
    let ids = m.voices();
    for _ in 0..MUTE_FADE {
        m.frame(&ids);
    }
    assert_eq!(m.gate.value, 0.);
    assert!(m.paused());
}

#[test]
fn preview_fade_fast_cuts_and_shortens_in_progress_fade_out() {
    assert_eq!(PREVIEW_FADE, RATE / 4);
    const { assert!(PREVIEW_FADE < FADE / 4) };

    let mut p = Preferences {
        master: 80,
        volume: [80; 5],
        ..Default::default()
    };
    p.enabled[0] = true;
    p.enabled[1] = true;
    let mut m = mix(22, p);
    let mut pcm = [0; BLOCK * 2];
    for _ in 0..16 {
        m.render(&mut pcm);
    }
    assert_eq!(m.gains[0].value, 0.8);
    assert_eq!(m.gains[1].value, 0.8);

    // Begin a slow 1.5s background fade-out on scene 0.
    p.enabled[0] = false;
    m.commands(
        Commands {
            prefs: Some(p),
            ..Default::default()
        },
        false,
    );
    m.render(&mut pcm);
    assert!(m.gains[0].value > 0.75);

    // Starting a preview on scene 2 must shorten scene 0's remaining slow
    // fade-out AND fade scene 1 out within PREVIEW_FADE (250ms).
    m.commands(
        Commands {
            preview: Some(Some(2)),
            ..Default::default()
        },
        false,
    );
    let ids = m.voices();
    assert_eq!(ids, [Some(0), Some(1)]);
    let mut prev0 = m.gains[0].value;
    let mut prev1 = m.gains[1].value;
    for _ in 0..PREVIEW_FADE {
        m.frame(&ids);
        assert!(m.gains[0].value <= prev0 && prev0 - m.gains[0].value < 0.0002);
        assert!(m.gains[1].value <= prev1 && prev1 - m.gains[1].value < 0.0002);
        prev0 = m.gains[0].value;
        prev1 = m.gains[1].value;
    }
    assert_eq!(m.gains[0].value, 0.);
    assert_eq!(m.gains[1].value, 0.);

    // Once both slots clear, preview scene 2 fades in smoothly in PREVIEW_FADE.
    let ids = m.voices();
    assert_eq!(ids, [Some(2), None]);
    let mut prev2 = m.gains[2].value;
    for _ in 0..PREVIEW_FADE {
        m.frame(&ids);
        assert!(m.gains[2].value >= prev2 && m.gains[2].value - prev2 < 0.0002);
        prev2 = m.gains[2].value;
    }
    assert_eq!(m.gains[2].value, 0.8);

    // Shortening must never extend a ramp that already has less time left.
    let mut r = Ramp::fixed(1.);
    r.set(0., FADE);
    let tail = PREVIEW_FADE / 2;
    for _ in 0..(FADE - tail) {
        r.next();
    }
    assert!(r.value > 0.);
    r.shorten(PREVIEW_FADE);
    for _ in 0..tail {
        r.next();
    }
    assert_eq!(r.value, 0.);
}

#[test]
fn minecraft_crossfade_overlaps_and_keeps_noise_bed_continuous() {
    let p = Preferences {
        master: 100,
        music_volume: Some(20),
        music_noise: Some(12),
        ..Default::default()
    };
    let mut m = mix(17, p);
    let track_a = super::super::music::Track::synthetic("a", 8000, 4);
    let track_b = super::super::music::Track::synthetic("b", 8000, 4);

    m.commands(
        Commands {
            music: Some(MusicCommand::Play {
                id: 1,
                track: track_a,
            }),
            ..Default::default()
        },
        false,
    );
    // Warm up past fade-in so outgoing track and noise bed are at steady level.
    for _ in 0..(RATE * 3 / 2) {
        m.frame(&[None; 2]);
    }
    assert!(m.music.is_some() && m.music_fading.is_none());

    // Switching tracks starts the incoming track immediately while fading the old one.
    m.commands(
        Commands {
            music: Some(MusicCommand::Play {
                id: 2,
                track: track_b,
            }),
            ..Default::default()
        },
        false,
    );
    assert!(m.music.is_some() && m.music_fading.is_some());
    let mut min_energy = f32::INFINITY;
    for _ in 0..(RATE / 2) {
        let s = m.frame(&[None; 2]);
        min_energy = min_energy.min(s[0].abs().max(s[1].abs()));
    }
    assert!(min_energy > 0.01, "crossfade should not dip to silence: {min_energy}");
    assert!(m.music_bed_on && m.music_bed.needs_audio(true, false));

    // After the fading track ends and track 2 naturally ends, the noise bed stays on.
    while m.music.is_some() || m.music_fading.is_some() {
        m.frame(&[None; 2]);
    }
    assert_eq!(m.music_done, Some(2));
    assert!(m.needs_audio(), "continuous noise bed stays alive across track gaps");

    let mut gap_energy = 0.0_f64;
    for _ in 0..(RATE / 4) {
        let s = m.frame(&[None; 2]);
        gap_energy += (s[0] as f64).powi(2);
    }
    let gap_rms = (gap_energy / (RATE / 4) as f64).sqrt();
    assert!(gap_rms > 0.001, "noise bed should stay audible in track gap: {gap_rms}");

    // Stopping during a gap keeps needs_audio true until the bed finishes fading out.
    m.commands(
        Commands {
            music: Some(MusicCommand::Stop),
            ..Default::default()
        },
        false,
    );
    assert!(m.needs_audio());
    for _ in 0..RATE {
        m.frame(&[None; 2]);
    }
    assert!(!m.needs_audio());
}
