//! A single damped wood strike. Generation is deterministic and silent.
//! Playback is an explicit UI action, never a side effect of building the WAV.
use std::{f64::consts::TAU, sync::OnceLock};

const RATE: u32 = 44_100;
const COUNT: usize = RATE as usize * 55 / 100;
const HEADER: usize = 44;

fn ease(x: f64) -> f64 {
    let u = x.clamp(0., 1.);
    u * u * (3. - 2. * u)
}

fn strike(t: f64) -> f64 {
    // Low cavity, flexural modes of a short wooden bar and a muted contact
    // transient. Upper modes lose energy much faster than the body.
    let mut body = 0.;
    for (hz, amplitude, decay, phase) in [
        (173., 0.31, 0.062, 0.4),
        (324., 0.74, 0.095, 0.0),
        (352., 0.26, 0.048, 1.2),
        (531., 0.19, 0.033, -1.3),
        (893., 0.28, 0.038, 0.3),
        (1148., 0.11, 0.017, -0.7),
        (1749., 0.075, 0.012, 1.4),
        (2187., 0.035, 0.008, 0.8),
    ] {
        body += amplitude * (-t / decay).exp() * (TAU * hz * t + phase).sin();
    }
    // A faint, slowly emerging water resonance. Integrate the exponentially
    // settling frequency so that the pitch glide has no phase discontinuity.
    let u = (t - 0.047).max(0.);
    let phase = TAU * (626. * u - 87. * 0.046 * (1. - (-u / 0.046).exp()));
    let water = ease(u / 0.042)
        * (-u / 0.11).exp()
        * (0.118 * phase.sin() + 0.027 * (1.021 * phase + 0.8).sin());
    body * ease(t / 0.004) + water
}

fn synthesize() -> Vec<u8> {
    let len = (COUNT * 2) as u32;
    let mut wav = Vec::with_capacity(HEADER + len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(len + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&len.to_le_bytes());
    for i in 0..COUNT {
        let t = i as f64 / RATE as f64;
        let remaining = (COUNT - 1 - i) as f64 / RATE as f64;
        let pcm = (strike(t) * ease(remaining / 0.075) * 3600.).round() as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    wav
}

pub fn wave() -> &'static [u8] {
    static WAVE: OnceLock<Vec<u8>> = OnceLock::new();
    WAVE.get_or_init(synthesize)
}

#[cfg(windows)]
pub fn preview() -> Result<(), String> {
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let wav = wave();
    let mut last = LAST.lock().map_err(|_| "提示音播放状态不可用")?;
    if last.is_some_and(|start| start.elapsed() < Duration::from_millis(750)) {
        return Ok(());
    }
    // SAFETY: SND_MEMORY accepts a complete RIFF image rather than a string.
    // OnceLock owns its immutable storage for the entire asynchronous playback.
    let ok = unsafe {
        PlaySoundW(
            wav.as_ptr().cast(),
            std::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        return Err("无法播放提示音，请检查音频输出设备".into());
    }
    *last = Some(Instant::now());
    Ok(())
}

#[cfg(not(windows))]
pub fn preview() -> Result<(), String> {
    Err("当前平台暂不支持提示音试听".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_mono_pcm_has_exact_length_and_duration() {
        let w = wave();
        let field = |at| u32::from_le_bytes(w[at..at + 4].try_into().unwrap());
        assert!(std::ptr::eq(w, wave()));
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(field(4) as usize + 8, w.len());
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(field(16), 16);
        assert_eq!(&w[20..24], &[1, 0, 1, 0]);
        assert_eq!((field(24), field(28)), (44_100, 88_200));
        assert_eq!(&w[32..40], b"\x02\0\x10\0data");
        assert_eq!(field(40) as usize, w.len() - HEADER);
        assert_eq!(field(40) * 1000 / field(28), 550);
    }

    #[test]
    fn quiet_attack_decay_and_silent_boundaries() {
        let pcm: Vec<_> = wave()[HEADER..]
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]) as i32)
            .collect();
        let peak = |part: &[i32]| part.iter().map(|s| s.abs()).max().unwrap();
        let max = peak(&pcm);
        assert!((2500..=6000).contains(&max), "peak {max}");
        assert_eq!((pcm[0], pcm[COUNT - 1]), (0, 0));
        assert!(peak(&pcm[..22]) < max / 12);
        assert!(peak(&pcm[COUNT - 441..]) <= 2);
        assert!(peak(&pcm[8820..]) < max / 5);
        assert!(pcm.windows(2).all(|s| (s[0] - s[1]).abs() < 750));
    }
}
