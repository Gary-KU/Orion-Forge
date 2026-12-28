//! A round belongs to the window. Audio may be muted or unavailable and
//! must never determine how long a work or rest interval lasts.
use super::{Audio, Context, Focus, Preferences, Workspace};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) struct Cycle {
    start: Instant,
    paused_at: Option<Instant>,
    work: Duration,
    rest: Duration,
}

impl Cycle {
    fn new(now: Instant, p: Preferences) -> Self {
        Self {
            start: now,
            paused_at: None,
            work: Duration::from_secs(60 * u64::from(p.minutes)),
            rest: Duration::from_secs(60 * u64::from(p.break_minutes)),
        }
    }
    fn toggle(&mut self, now: Instant) {
        if let Some(at) = self.paused_at.take() {
            self.start = now - at.saturating_duration_since(self.start);
        } else {
            self.paused_at = Some(now);
        }
    }
    fn state(self, now: Instant) -> (Focus, u64) {
        let elapsed = self
            .paused_at
            .unwrap_or(now)
            .saturating_duration_since(self.start);
        let (phase, end) = if elapsed < self.work {
            (Focus::Running, self.work)
        } else if elapsed < self.work + self.rest {
            (Focus::Break, self.work + self.rest)
        } else {
            return (Focus::Finished, 0);
        };
        (
            phase,
            (end - elapsed).as_millis().div_ceil(1000).max(1) as u64,
        )
    }
}

impl Audio {
    pub(crate) fn paused(&self) -> bool {
        self.cycle.is_some_and(|c| c.paused_at.is_some())
    }
    pub(crate) fn dial(&self, p: Preferences) -> (u64, f32, u64) {
        let cycle = self.cycle.unwrap_or_else(|| Cycle::new(Instant::now(), p));
        let (phase, seconds) = cycle.state(Instant::now());
        let total = if phase == Focus::Break {
            cycle.rest
        } else {
            cycle.work
        };
        (
            seconds,
            seconds as f32 / total.as_secs_f32(),
            cycle.rest.as_secs() / 60,
        )
    }
    pub(crate) fn toggle_pause(&mut self, _cx: &mut Context<Workspace>) {
        if let Some(c) = &mut self.cycle
            && c.state(Instant::now()).0 != Focus::Finished
        {
            self.break_decision = None;
            c.toggle(Instant::now());
            #[cfg(windows)]
            {
                self.send(super::Commands {
                    hold: Some(self.paused()),
                    ..Default::default()
                });
                self.start_focus_music(_cx);
            }
        }
    }
    pub(crate) fn timer_text(&self, precise: bool) -> Option<String> {
        let cycle = self.cycle?;
        if self.break_decision.is_some() {
            return Some("专注结束".into());
        }
        let (phase, seconds) = cycle.state(Instant::now());
        let name = match phase {
            _ if self.paused() => "已暂停",
            Focus::Running => "专注",
            Focus::Break => "休息",
            Focus::Finished => return Some("休息结束".into()),
            Focus::Off => return None,
        };
        Some(if precise {
            format!("{name}  {:02}:{:02}", seconds / 60, seconds % 60)
        } else {
            format!("{name} {} 分", seconds.div_ceil(60))
        })
    }
}

impl Workspace {
    pub(crate) fn advance_pomodoro(&mut self, phase: Focus, cx: &mut Context<Self>) {
        if self.audio.focus != phase {
            if self.audio.focus == Focus::Running
                && phase == Focus::Break
                && let Some(cycle) = &mut self.audio.cycle
            {
                cycle.paused_at = Some(cycle.start + cycle.work);
                self.audio.break_decision = Some(Instant::now());
            }
            self.audio.update(self.audio.current, Some(phase), cx);
            cx.notify();
        }
    }

    pub(crate) fn choose_focus_break(&mut self, rest: bool, cx: &mut Context<Self>) {
        if self.audio.break_decision.is_none() {
            return;
        }
        if rest {
            self.audio.toggle_pause(cx);
            cx.notify();
        } else {
            self.set_pomodoro(true, cx);
        }
    }

    pub(crate) fn set_pomodoro(&mut self, start: bool, cx: &mut Context<Self>) {
        self.audio.timer_task = None;
        self.audio.break_decision = None;
        let prefs = if self.appearance_open() {
            self.appearance.audio
        } else {
            self.audio.current_prefs()
        };
        self.audio.cycle = start.then(|| Cycle::new(Instant::now(), prefs));
        self.audio.update(
            prefs,
            Some(if start { Focus::Running } else { Focus::Off }),
            cx,
        );
        if !start {
            return;
        }
        self.audio.timer_task = Some(cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                let keep = this
                    .update(cx, |s, cx| {
                        let Some(cycle) = s.audio.cycle else {
                            return false;
                        };
                        if cycle.paused_at.is_some() {
                            return true;
                        }
                        let (phase, left) = cycle.state(Instant::now());
                        if s.audio.focus == Focus::Running && phase != Focus::Running {
                            s.advance_pomodoro(Focus::Break, cx);
                            return true;
                        }
                        let changed = phase != s.audio.focus;
                        if changed {
                            s.advance_pomodoro(phase, cx);
                        }
                        let visible = s.appearance_open()
                            && (s.appearance.page == 7 || !s.appearance.search.is_empty());
                        let minutes = left.div_ceil(60);
                        if !changed && (visible || last != Some(minutes)) {
                            cx.notify();
                        }
                        last = Some(minutes);
                        phase != Focus::Finished
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
                gpui::Timer::after(Duration::from_secs(1)).await;
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_source_keeps_legacy_natural_indices_and_round_trips_minecraft() {
        let mut settings = serde_json::to_value(Preferences::default()).unwrap();
        settings["focus_scene"] = serde_json::json!(2);
        let legacy: Preferences = serde_json::from_value(settings).unwrap();
        assert_eq!(
            legacy.focus_scene,
            Some(super::super::FocusSource::Nature(2))
        );
        assert_eq!(legacy.music_levels(), [20, 7]);
        let minecraft = Preferences {
            focus_scene: Some(super::super::FocusSource::Minecraft),
            music_noise: Some(3),
            ..legacy
        };
        let encoded = serde_json::to_value(minecraft).unwrap();
        assert_eq!(encoded["focus_scene"], "minecraft");
        assert_eq!(
            serde_json::from_value::<Preferences>(encoded).unwrap(),
            minecraft
        );
    }

    #[test]
    fn muted_work_rest_and_sleep_use_elapsed_time() {
        let now = Instant::now();
        let p = Preferences {
            muted: true,
            ..Default::default()
        };
        let c = Cycle::new(now, p);
        let at = |n| c.state(now + Duration::from_secs(n));
        assert!(at(0) == (Focus::Running, 1500));
        assert!(at(1499) == (Focus::Running, 1));
        assert!(at(1500) == (Focus::Break, 300));
        assert!(at(1800) == (Focus::Finished, 0));
        assert!(at(86400) == (Focus::Finished, 0));
    }
    #[test]
    fn pause_freezes_the_current_interval() {
        let now = Instant::now();
        let mut c = Cycle::new(now, Preferences::default());
        c.toggle(now + Duration::from_secs(10));
        assert!(c.state(now + Duration::from_secs(3010)) == (Focus::Running, 1490));
        c.toggle(now + Duration::from_secs(3010));
        assert!(c.state(now + Duration::from_secs(4500)) == (Focus::Break, 300));
    }
    #[test]
    fn current_round_keeps_its_duration() {
        let now = Instant::now();
        let mut p = Preferences {
            minutes: 37,
            break_minutes: 8,
            ..Default::default()
        };
        let c = Cycle::new(now, p);
        p.minutes = 1;
        p.break_minutes = 60;
        assert!(p.valid());
        assert!(c.state(now + Duration::from_secs(37 * 60)) == (Focus::Break, 480));
        p.break_minutes = 0;
        assert!(!p.valid());
        p.break_minutes = 5;
        p.minutes = 121;
        assert!(!p.valid());
    }
}
