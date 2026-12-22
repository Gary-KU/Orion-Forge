use super::*;
use crate::ambience::{CueStyle, Focus};

#[derive(Clone, Copy)]
pub(crate) enum Sound {
    Mute,
    Style(CueStyle),
    Success,
    Failure,
    Preview(bool),
    Scene(usize),
    Solo(usize),
    Volume(Option<usize>, i8),
    Minutes(u8),
    Focus,
}
impl Workspace {
    pub(super) fn sound_choice(&mut self, op: Sound) {
        let a = &mut self.appearance;
        let p = &mut a.audio;
        let running = self.audio.focus == Focus::Running;
        match op {
            Sound::Mute => p.muted = !p.muted,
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
                    a.notice = "应用后恢复常规声景".into();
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
                p.minutes = n;
                if running {
                    a.notice = "时长将在下次专注时生效".into();
                }
                return;
            }
            Sound::Focus => {
                let start = !a.focus_change.unwrap_or(self.audio.focus != Focus::Off);
                if start && !p.audible() {
                    a.notice = "开启专注前，请先取消静音并调高总音量".into();
                    return;
                }
                a.focus_change = Some(start);
                a.notice = if start {
                    "应用后开始计时，未选声景时使用林间微风"
                } else {
                    "应用后返回常规声景"
                }
                .into();
                return;
            }
            _ => return,
        }
        self.audio.update(*p, None);
    }
}
