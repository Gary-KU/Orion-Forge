//! Short, bounded transitions for chrome. No timers, per-row state or snapshots.
//! The workspace samples all active transitions at one monotonic time.
use super::Motion;
use crate::{Mode, icons::icon};
use gpui::{Svg, Transformation, radians};
use std::{mem::Discriminant, path::PathBuf, time::Instant};

#[derive(PartialEq, Eq)]
pub(crate) enum Branch {
    Hosts,
    Favorites,
    Group(String),
    Folder(PathBuf),
}

#[derive(Default)]
struct Fade {
    start: Option<Instant>,
    from: f32,
    to: f32,
    value: f32,
}

impl Fade {
    fn begin(from: f32, to: f32, now: Instant) -> Self {
        Self {
            start: (from != to).then_some(now),
            from,
            to,
            value: from,
        }
    }

    fn advance(&mut self, now: Instant, ms: f32) -> bool {
        let Some(start) = self.start else {
            return false;
        };
        let t = now.saturating_duration_since(start).as_secs_f32() * (1000. / ms);
        if t >= 1. {
            self.value = self.to;
            self.start = None;
            return false;
        }
        // Cubic deceleration has zero final velocity. Reversals sample
        // the last painted value rather than queuing successive actions.
        let rem = 1. - t;
        self.value = self.to + (self.from - self.to) * rem * rem * rem;
        true
    }
}

#[derive(Default)]
pub(super) struct Details {
    pub(super) enabled: bool,
    pub(super) running: bool,
    tab: Fade,
    gear: Fade,
    dialog: Option<Discriminant<Mode>>,
    entrance: Fade,
    hover: Option<(usize, Fade)>,
    branch: Option<(Branch, Fade)>,
}

impl Details {
    pub(super) fn update(
        &mut self,
        now: Instant,
        dialog: Option<Discriminant<Mode>>,
        selection_changed: bool,
        sidebar_changed: bool,
    ) {
        if self.dialog != dialog {
            self.dialog = dialog;
            self.entrance = if dialog.is_some() {
                Fade::begin(1., 0., now)
            } else {
                Fade::default()
            };
        }
        if selection_changed {
            self.tab = Fade::begin(1., 0., now);
            self.hover = None;
        }
        if sidebar_changed {
            self.branch = None;
        }
        let mut running = self.tab.advance(now, 96.)
            | self.entrance.advance(now, 130.)
            | self.gear.advance(now, 140.);
        if let Some((_, hover)) = &mut self.hover {
            running |= hover.advance(now, 68.);
            if hover.start.is_none() && hover.to == 0. {
                self.hover = None;
            }
        }
        if let Some((_, angle)) = &mut self.branch {
            if angle.advance(now, 100.) {
                running = true;
            } else {
                self.branch = None;
            }
        }
        self.running = running;
    }
}

impl Motion {
    pub(crate) fn rich(&self) -> bool {
        self.details.enabled
    }
    pub(crate) fn overlay_y(&self) -> f32 {
        self.details.entrance.value * 3.
    }
    pub(crate) fn tab_entry(&self) -> f32 {
        self.details.tab.value
    }

    pub(crate) fn gear_hover(&mut self, inside: bool) -> bool {
        let to = if inside { 1. } else { 0. };
        if !self.rich() || self.details.gear.to == to {
            return false;
        }
        self.details.gear = Fade::begin(self.details.gear.value, to, Instant::now());
        true
    }
    pub(crate) fn gear_level(&self) -> f32 {
        self.details.gear.value
    }
    pub(crate) fn hover_tab(&mut self, i: usize, inside: bool) -> bool {
        if !self.rich() {
            return false;
        }
        let current = self.details.hover.as_ref().filter(|(id, _)| *id == i);
        let target = if inside { 1. } else { 0. };
        if current.map_or(0., |(_, f)| f.to) == target {
            return false;
        }
        let from = current.map_or(0., |(_, f)| f.value);
        self.details.hover = Some((i, Fade::begin(from, target, Instant::now())));
        true
    }
    pub(crate) fn hover_level(&self, i: usize) -> f32 {
        self.details
            .hover
            .as_ref()
            .filter(|(id, _)| *id == i)
            .map_or(0., |(_, f)| f.value)
    }

    pub(crate) fn disclose(&mut self, id: Branch, open: bool) {
        if !self.rich() {
            return;
        }
        let to = if open { 1. } else { 0. };
        let from = self
            .details
            .branch
            .as_ref()
            .filter(|(prev, _)| *prev == id)
            .map_or(1. - to, |(_, f)| f.value);
        self.details.branch = Some((id, Fade::begin(from, to, Instant::now())));
    }

    pub(crate) fn chevron(
        &self,
        open: bool,
        size: crate::icons::IconSize,
        color: u32,
        matches: impl FnOnce(&Branch) -> bool,
    ) -> Svg {
        if let Some((id, angle)) = &self.details.branch
            && (angle.to == 1.) == open
            && matches(id)
        {
            icon("right", size, color).with_transformation(Transformation::rotate(radians(
                angle.value * std::f32::consts::FRAC_PI_2,
            )))
        } else {
            icon(if open { "down" } else { "right" }, size, color)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn no_tail_or_overshoot_after_a_missed_frame() {
        let start = Instant::now();
        for hz in [60, 120, 144, 240] {
            let mut f = Fade::begin(0., 1., start);
            for frame in 0..hz / 12 {
                let before = f.value;
                assert!(f.advance(
                    start + Duration::from_secs_f64(frame as f64 / hz as f64),
                    100.
                ));
                assert!((before..=1.).contains(&f.value));
            }
            assert!(!f.advance(start + Duration::from_millis(250), 100.));
            assert_eq!(f.value, 1.);
            assert!(f.start.is_none());
        }
    }
    #[test]
    fn retargets_one_branch_and_ignores_stale_hover_leave() {
        let mut m = Motion::default();
        m.details.enabled = true;
        m.disclose(Branch::Hosts, true);
        let now = Instant::now();
        m.details
            .update(now + Duration::from_millis(25), None, false, false);
        let angle = m.details.branch.as_ref().unwrap().1.value;
        assert!(angle > 0. && angle < 1.);
        m.disclose(Branch::Hosts, false);
        assert_eq!(m.details.branch.as_ref().unwrap().1.from, angle);
        assert!(m.hover_tab(1, true));
        assert!(m.hover_tab(2, true));
        assert!(!m.hover_tab(1, false));
        m.details.update(
            Instant::now() + Duration::from_millis(150),
            None,
            false,
            false,
        );
        assert_eq!(m.hover_level(2), 1.);
        assert!(m.details.branch.is_none());
        assert!(!m.animating());
    }
}
