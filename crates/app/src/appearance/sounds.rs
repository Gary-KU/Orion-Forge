use super::*;
use crate::ambience::{CueStyle, Focus, FocusSource};

#[derive(Clone, Copy)]
pub(crate) enum Sound {
    Mute,
    Style(CueStyle),
    Success,
    Failure,
    Preview(bool),
    FocusScene(Option<FocusSource>),
    Scene(usize),
    Solo(usize),
    Volume(Option<usize>, i8),
    Minutes(u8),
    Adjust(bool, i8),
    Stop,
    Pause,
    PickDuration(bool),
    SetDuration(bool, u8),
    Focus,
    #[cfg(windows)]
    ToggleMusic,
    #[cfg(windows)]
    MusicVolume(bool, i8),
}

impl Sound {
    /// Percentage step used by volume stepper buttons (`0%..=100%` in 20 steps).
    pub(crate) const VOLUME_STEP: i8 = 5;
    /// Focus duration bounds in minutes.
    pub(crate) const FOCUS_MIN_RANGE: (u8, u8) = (1, 120);
    /// Break duration bounds in minutes.
    pub(crate) const BREAK_MIN_RANGE: (u8, u8) = (1, 60);
}
impl Workspace {
    pub(super) fn sound_choice(&mut self, op: Sound, _cx: &mut Context<Self>) {
        #[cfg(windows)]
        if matches!(op, Sound::ToggleMusic) {
            if self.audio.focus_active() {
                return;
            }
            if self.audio.music_playing.is_some() {
                self.audio.stop_music();
            } else if let Err(message) = self.audio.play_music(_cx) {
                self.appearance.notice = message.into();
            }
            return;
        }
        let a = &mut self.appearance;
        let p = &mut a.audio;
        let running = self.audio.focus_active();
        if running
            && matches!(
                op,
                Sound::Scene(_) | Sound::Volume(Some(_), _) | Sound::Solo(_)
            )
        {
            return;
        }
        match op {
            #[cfg(windows)]
            Sound::MusicVolume(noise, delta)
                if !running
                    || (self.audio.focus == Focus::Running
                        && p.focus_scene == Some(FocusSource::Minecraft)) =>
            {
                let level = p.music_levels()[usize::from(noise)]
                    .saturating_add_signed(delta)
                    .min(100);
                if noise {
                    p.music_noise = Some(level);
                } else {
                    p.music_volume = Some(level);
                }
                return self.audio.level(*p);
            }
            Sound::FocusScene(scene) if scene.is_none_or(FocusSource::valid) => {
                p.focus_scene = scene;
                a.duration_picker = None;
                self.audio.update(*p, None, _cx);
                #[cfg(windows)]
                self.audio.start_focus_music(_cx);
                return;
            }
            Sound::Mute => {
                p.muted = !p.muted;
                if !p.muted && p.master == 0 {
                    p.master = 30;
                }
            }
            Sound::Style(style) => {
                p.cue_style = style;
                return self.audio.level(*p);
            }
            Sound::Success => p.success = !p.success,
            Sound::Failure => p.failure = !p.failure,
            Sound::Preview(_) | Sound::Solo(_) if !p.audible() => {
                a.notice = "请先取消静音，并调高总音量".into();
                return;
            }
            Sound::Preview(ok) => return self.audio.cue(ok),
            Sound::Solo(i) if i < 5 => {
                if p.volume[i] == 0 {
                    a.notice = "请调高该声景的音量".into();
                    return;
                }
                return self.audio.audition(i);
            }
            Sound::Scene(i) => {
                if let Err(e) = p.toggle(i) {
                    a.error = e;
                    return;
                }
                if self.audio.focus == Focus::Finished {
                    a.focus_change = Some(false);
                    a.notice = "已恢复常规声景".into();
                }
            }
            Sound::Volume(which, delta) => {
                let level = match which {
                    Some(i) if i < 5 => &mut p.volume[i],
                    None => &mut p.master,
                    _ => return,
                };
                *level = level.saturating_add_signed(delta).min(100);
                return self.audio.level(*p);
            }
            Sound::Minutes(n @ (25 | 50)) => {
                a.duration_picker = None;
                p.minutes = n;
                p.break_minutes = n / 5;
                return self.audio.level(*p);
            }
            Sound::Adjust(rest, delta) => {
                a.duration_picker = None;
                let (value, (min, max)) = if rest {
                    (&mut p.break_minutes, Sound::BREAK_MIN_RANGE)
                } else {
                    (&mut p.minutes, Sound::FOCUS_MIN_RANGE)
                };
                *value = value.saturating_add_signed(delta).clamp(min, max);
                return self.audio.level(*p);
            }
            Sound::Pause => return self.audio.toggle_pause(_cx),
            Sound::PickDuration(rest) => {
                a.duration_picker = (a.duration_picker != Some(rest)).then_some(rest);
                return;
            }
            Sound::SetDuration(rest, n) => {
                if rest {
                    let (min, max) = Sound::BREAK_MIN_RANGE;
                    p.break_minutes = n.clamp(min, max);
                } else {
                    let (min, max) = Sound::FOCUS_MIN_RANGE;
                    p.minutes = n.clamp(min, max);
                }
                a.duration_picker = None;
                return self.audio.level(*p);
            }
            Sound::Stop | Sound::Focus => {
                a.duration_picker = None;
                let start =
                    matches!(op, Sound::Focus) && (!running || self.audio.focus == Focus::Break);
                a.focus_change = Some(start);
                return;
            }
            _ => return,
        }
        self.audio.update(*p, None, _cx);
    }
}
