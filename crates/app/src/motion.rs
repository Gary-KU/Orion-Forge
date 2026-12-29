//! Position is measured in logical pixels. Critically damped, integrated in
//! closed form so a missed frame doesn't change timing or overshoot a target.
use super::{Mode, Section, Workspace};
mod details;
pub(crate) use details::Branch;
use details::Details;
use gpui::{ScrollWheelEvent, Window, px};
use std::{ops::Range, time::Instant};

/// Shared ease-out for settings, menus, and the connection sheet.
/// Resolve from elapsed time so missed frames never extend an entrance.
pub(crate) fn entrance(seconds: f32, rich: bool) -> f32 {
    let duration = if rich { 0.20 } else { 0.16 };
    let t = (seconds / duration).clamp(0., 1.);
    1. - (1. - t).powi(3) * (1. + 0.8 * t)
}

pub(crate) const SESSION_HEADER: f32 = 42.;
pub(crate) const SESSION_ROW: f32 = 32.;
pub(crate) const GROUP_HEADER: f32 = 41.;

// Clamp after subtracting the group's origin and applying overscan. Casting
// negative coordinates to usize first would mount two rows arbitrarily far
// below the viewport.
fn row_range(view: Range<f32>, y: f32, h: f32, count: usize) -> Range<usize> {
    let first = ((view.start - y) / h).floor() as usize;
    let end = ((view.end - y) / h).ceil() as usize;
    first.min(count)..end.min(count)
}

pub(crate) struct SessionGroup {
    pub height: f32,
    pub offscreen: bool,
    pub rows: Range<usize>,
}

impl SessionGroup {
    /// Reserve exactly the same vertical extent for a mounted group and its
    /// spacer. Host empty states and favorite filters add one leading row.
    pub(crate) fn layout(
        view: Range<f32>,
        top: &mut f32,
        row_h: f32,
        count: usize,
        leading_row: bool,
        overscan: usize,
    ) -> Self {
        let y = *top;
        let header = GROUP_HEADER + if leading_row { row_h } else { 0. };
        let height = header + row_h * count as f32;
        *top += height;
        let pad = overscan as f32 * row_h;
        let view = view.start - pad..view.end + pad;
        Self {
            height,
            offscreen: *top <= view.start || y >= view.end,
            rows: row_range(view, y + header, row_h, count),
        }
    }
}

/// Preserve two extra rows above and below the viewport for fractional scrolling.
fn open_range(count: usize, offset: f32, height: f32) -> Range<usize> {
    let pad = 2. * SESSION_ROW;
    row_range(
        offset - pad..offset + height + pad,
        SESSION_HEADER,
        SESSION_ROW,
        count,
    )
}

#[derive(Default)]
struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
}

impl Spring {
    fn tick(&mut self, dt: f32, omega: f32) -> bool {
        if self.value == self.target && self.velocity == 0. {
            return false;
        }
        let x = self.value - self.target;
        // Reversing the wheel can leave enough momentum to pass a closer
        // target. Bound the velocity so x and v cannot have opposite signs.
        let limit = omega * x.abs();
        self.velocity = self.velocity.clamp(-limit, limit);
        let v = self.velocity + omega * x;
        let decay = (-omega * dt).exp();
        self.value = self.target + (x + v * dt) * decay;
        self.velocity = (self.velocity - omega * v * dt) * decay;
        if (self.value - self.target).abs() < 0.20 && self.velocity.abs() < 9. {
            self.value = self.target;
            self.velocity = 0.;
            false
        } else {
            true
        }
    }
    fn bound(&mut self, max: f32) {
        self.target = self.target.clamp(0., max);
        self.clamp_position(0., max);
    }
    fn clamp_position(&mut self, min: f32, max: f32) {
        let next = self.value.clamp(min, max);
        if next != self.value {
            self.velocity = 0.;
            self.value = next;
        }
    }
    fn limit_lag(&mut self, distance: f32) {
        self.clamp_position(self.target - distance, self.target + distance);
    }
    fn scroll_by(&mut self, amount: f32, max: f32, pixel_lag: Option<f32>) -> bool {
        if !amount.is_finite() || amount == 0. {
            return false;
        }
        let before = (self.value, self.target);
        self.point_to((self.target - amount).clamp(0., max));
        // Pixel streams already carry momentum. Only reset velocity on a real
        // clamp or reversal, otherwise small, frequent deltas restart the damper.
        if let Some(distance) = pixel_lag {
            self.limit_lag(distance);
        }
        self.bound(max);
        before != (self.value, self.target)
    }
    fn point_to(&mut self, target: f32) {
        if (target - self.value) * self.velocity < 0. {
            self.velocity = 0.;
        }
        self.target = target;
    }
    fn enter(&mut self, delta: f32) {
        self.value = delta;
        self.velocity = 0.;
        self.target = 0.;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Strip {
    pub width: f32,
    pub tab: f32,
    pub limit: f32,
    pub compact: bool,
    // Grouping changes only the tab strip, never the session list below it.
    slot: Option<usize>,
}
impl Strip {
    pub fn new(room: f32, count: usize) -> Self {
        // Fixed control area prevents the strip from jumping with label widths:
        // history nav, three icon tools, panel toggles, and window buttons.
        let controls = 406. + if count > 1 { 40. } else { 0. };
        let width = (room - 60. - controls).max(110.);
        let slots = (width / 96.).floor() as usize;
        let tab = (width / count.clamp(1, slots) as f32).min(178.);
        let compact = room < 695. || tab < 132.;
        Self {
            width,
            tab,
            limit: (count as f32 * tab - width).max(0.),
            compact,
            slot: None,
        }
    }
    pub(crate) fn reveal(self, active: usize, offset: f32) -> f32 {
        let x = active as f32 * self.tab;
        let offset = (offset / self.tab).round() * self.tab;
        offset
            .clamp((x + self.tab - self.width).min(x), x)
            .clamp(0., self.limit)
    }
}

#[derive(Default)]
pub(crate) struct Motion {
    details: Details,
    session_start: Option<Instant>,
    pub(crate) session_progress: f32,
    paints: Option<u64>,
    previous: Option<Instant>,
    last_view: Option<(usize, usize, Section, Strip)>,
    pane: Spring,
    pub(crate) enter_right: bool,
    pub(crate) sliding_split: bool,
    list_filtered: bool,
    focus: Spring,
    home: [Spring; 4],
    pub(crate) home_index: Option<usize>,
    section: Spring,
    activity: Spring,
    strip: Spring,
    precise: bool,
    list: Spring,
    viewport_height: f32,
    last_list_height: f32,
    pub(crate) scroll: gpui::ScrollHandle,
}
impl Motion {
    pub(crate) fn animating(&self) -> bool {
        self.previous.is_some() || self.details.running
    }
    pub(crate) fn count_paints(&mut self) {
        self.paints = Some(0);
    }
    pub(crate) fn paint_count(&self) -> u64 {
        self.paints.unwrap_or_default()
    }
    pub(crate) fn filter_list(&mut self, filtered: bool) {
        self.list_filtered = filtered;
        self.list = Spring::default();
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
    }
    pub(crate) fn session_viewport(&self) -> Range<f32> {
        let top = self.list.value.round();
        let height = if self.last_list_height > 0. {
            self.last_list_height
        } else {
            self.viewport_height
        };
        top..top + height
    }

    pub(crate) fn session_rows(&self, count: usize) -> Range<usize> {
        let visible = self.session_viewport();
        open_range(count, visible.start, visible.end - visible.start)
    }

    pub(crate) fn indicator(&self) -> f32 {
        self.focus.value.round()
    }
    pub(crate) fn home_level(&self, i: usize) -> f32 {
        self.home[i].value / 100.
    }
    pub(crate) fn focus_home(&mut self, i: Option<usize>) {
        self.home_index = i;
        for (k, s) in self.home.iter_mut().enumerate() {
            s.point_to(if Some(k) == i { 100. } else { 0. });
        }
    }
    pub(crate) fn pane(&self) -> f32 {
        self.pane.value.round()
    }
    pub(crate) fn activity_y(&self) -> f32 {
        self.activity.value
    }

    pub(crate) fn side(&self) -> f32 {
        self.section.value.round()
    }
    pub(crate) fn offset(&self) -> f32 {
        self.strip.value.round()
    }
    pub(crate) fn wheel(&mut self, event: &ScrollWheelEvent, limit: f32) -> bool {
        let d = event.delta.pixel_delta(px(36.));
        let dx = f32::from(d.x);
        let dy = f32::from(d.y);
        let amount = if dx.abs() > dy.abs() { dx } else { dy };
        let precise = event.delta.precise();
        let changed = self.strip.scroll_by(amount, limit, precise.then_some(7.));
        if changed {
            self.precise = precise;
        }
        changed
    }
    pub(crate) fn panel_scroll(&mut self, dy: f32) {
        self.list.scroll_by(
            dy,
            f32::from(self.scroll.max_offset().height).max(0.),
            Some(0.),
        );
        self.scroll
            .set_offset(gpui::point(px(0.), px(-self.list.value)));
    }
    pub(crate) fn scroll_list(&mut self, event: &ScrollWheelEvent) -> bool {
        let max = f32::from(self.scroll.max_offset().height).max(0.);
        let amount = f32::from(event.delta.pixel_delta(px(30.)).y);
        self.list
            .scroll_by(amount, max, event.delta.precise().then_some(6.))
    }
    fn step(
        &mut self,
        now: Instant,
        active: usize,
        count: usize,
        section: Section,
        geometry: Strip,
    ) -> bool {
        let dt = self
            .previous
            .map_or(0., |last| now.duration_since(last).as_secs_f32());
        let old = self.last_view.replace((active, count, section, geometry));
        if let Some((prior, n, page, _)) = old {
            if std::mem::take(&mut self.enter_right) {
                self.sliding_split = true;
                self.pane.enter(if self.rich() { 5. } else { 18. });
            } else if active != prior && count == n && count > 1 {
                self.sliding_split = false;
                // Keep text, IME and pointer coordinates fixed in the fine mode.
                self.pane.enter(if self.rich() {
                    0.
                } else if active > prior {
                    18.
                } else {
                    -18.
                });
            } else if count != n {
                self.sliding_split = false;
                self.pane.enter(0.);
            }
            if section != page {
                self.list = Spring::default();
                let amplitude = if self.rich() { 5. } else { 24. };
                self.section.enter(if section as u8 > page as u8 {
                    amplitude
                } else {
                    -amplitude
                });
            }
        }
        // A wheel gesture may deliberately scroll away from the active tab.
        // Constrain the strip and marker only on selection or layout changes.
        if old.is_none_or(|(i, n, _, g)| (active, count, geometry) != (i, n, g)) {
            self.precise = false;
            let active = geometry.slot.unwrap_or(active);
            let left = geometry.reveal(active, self.strip.target);
            self.strip.point_to(left);
            // Stay inside the marker's 12px inset even on the first frame.
            self.strip.limit_lag(if old.is_some() { 8. } else { 0. });

            let x = active as f32 * geometry.tab;
            self.focus.point_to(x);
            let adjacent = old.is_some_and(|(i, n, _, g)| {
                n == count
                    && g.width == geometry.width
                    && g.tab == geometry.tab
                    && g.slot.unwrap_or(i).abs_diff(active) == 1
            });
            if adjacent {
                // Repeated adjacent selections can outrun the marker. Follow
                // by at most one visible slot, also after a manual scroll.
                let right = left + geometry.width - geometry.tab;
                self.focus.limit_lag(geometry.tab);
                self.focus.clamp_position(left.min(x), right.max(x));
            } else {
                self.focus.limit_lag(0.);
            }
        }
        // The shared handle may still report the previous section's extent.
        // Fixed rows guarantee this much content even before the new layout.
        let mut max = f32::from(self.scroll.max_offset().height).max(0.);
        let h = f32::from(self.scroll.bounds().size.height);
        if !self.list_filtered && section == Section::Sessions && count > 0 && h > SESSION_ROW {
            max = max.max(SESSION_HEADER + SESSION_ROW * count as f32 - h);
        }
        let resized = std::mem::replace(&mut self.last_list_height, h) != h;
        if !self.list_filtered
            && section == Section::Sessions
            && count > 0
            && h > 40.
            && (resized || old != self.last_view)
        {
            let top = SESSION_HEADER + SESSION_ROW * active as f32;
            let target = self
                .list
                .target
                .clamp(top + SESSION_ROW - h, top)
                .clamp(0., max);
            self.list.point_to(target);
            // Keep long jumps local instead of flying past every intervening row.
            if (self.list.value - target).abs() > h {
                self.list.value = target;
                self.list.velocity = 0.;
            }
        }
        self.list.bound(max);
        let mut home = false;
        if count == 0 {
            for s in &mut self.home {
                home |= s.tick(dt, 43.);
            }
        } else if self.home_index.is_some() || self.home.iter().any(|s| s.value != 0.) {
            self.home_index = None;
            self.home = Default::default();
        }
        let fine = self.rich();
        let running = home
            | self.activity.tick(dt, 42.)
            | self.focus.tick(dt, if fine { 72. } else { 47. })
            | self.list.tick(dt, 38.)
            | self.pane.tick(dt, if fine { 62. } else { 43. })
            | self.section.tick(dt, if fine { 59. } else { 36. })
            | self.strip.tick(dt, if self.precise { 65. } else { 37. });
        self.scroll
            .set_offset(gpui::point(px(0.), px(-self.list.value.round())));
        self.strip.bound(geometry.limit);
        self.previous = running.then_some(now);
        running
    }
}

impl Workspace {
    pub(crate) fn slide_frame(&mut self, room: f32, window: &Window) -> (f32, bool) {
        let count = self.tabs.len();
        let now = Instant::now();
        let session = self.session_open();
        let motion = &mut self.paint.motion;
        if session {
            let start = *motion.session_start.get_or_insert(now);
            motion.session_progress =
                if self.prefs.reduce_motion || !self.interaction.marked.is_empty() {
                    1.
                } else {
                    entrance(
                        now.duration_since(start).as_secs_f32(),
                        self.prefs.rich_motion,
                    )
                };
            if motion.session_progress < 1. {
                window.request_animation_frame();
            }
        } else {
            motion.session_start = None;
        }
        if let Some(counter) = &mut self.paint.motion.paints {
            *counter += 1;
        }
        if self.prefs.rich_motion && !self.prefs.reduce_motion && self.welcome.is_none() {
            // Security confirmations and IME composition never move.
            let dialog = self
                .prompt
                .as_ref()
                .filter(|p| {
                    self.interaction.marked.is_empty()
                        && matches!(
                            p.mode,
                            Mode::Search | Mode::Quick(_) | Mode::Switch(_) | Mode::FilterProfiles
                        )
                })
                .map(|p| std::mem::discriminant(&p.mode));
            let old = self.paint.motion.last_view;
            let selected =
                count != 0 && old.is_some_and(|(i, n, ..)| self.active != i || count != n);
            let moved = self.panels.sidebar_hidden
                || old.is_some_and(|(_, _, page, _)| page != self.panels.section);
            self.paint.motion.details.enabled = true;
            self.paint
                .motion
                .details
                .update(now, dialog, selected, moved);
        } else if self.paint.motion.rich() {
            self.paint.motion.details = Details::default();
        }
        let height = f32::from(window.viewport_size().height);
        let resized = std::mem::replace(&mut self.paint.motion.viewport_height, height) != height;
        if self.panels.sidebar_hidden {
            for spring in [&mut self.paint.motion.section, &mut self.paint.motion.list] {
                spring.value = spring.target;
                spring.velocity = 0.;
            }
        }
        // Remote only exists when a desk is available. Target visible rows,
        // not enum discriminants, so opening a desk cannot shift the marker.
        let target = self.activity_target();
        self.paint.motion.activity.point_to(target);
        if self.paint.motion.last_view.is_none() || self.panels.sidebar_hidden {
            self.paint.motion.activity.limit_lag(0.);
        }
        let groups = &self.paint.tab_names.groups;
        let entries = self.tab_strip_entries();
        let mut strip = Strip::new(room, entries.len());
        let active = groups.slot(self.tab_strip_active());
        strip.slot = entries.iter().position(|&i| groups.slot(i) == active);
        let animate = self
            .paint
            .motion
            .step(now, self.active, count, self.panels.section, strip);
        if self.prefs.reduce_motion && animate {
            let m = &mut self.paint.motion;
            for v in [
                &mut m.activity,
                &mut m.pane,
                &mut m.list,
                &mut m.strip,
                &mut m.section,
                &mut m.focus,
            ]
            .into_iter()
            .chain(m.home.iter_mut())
            {
                v.value = v.target;
                v.velocity = 0.;
            }
            m.scroll
                .set_offset(gpui::point(px(0.), px(-m.list.value.round())));
            m.previous = None;
        }
        let again = (self.paint.motion.animating() && !self.prefs.reduce_motion) || resized;
        (self.paint.motion.pane(), again)
    }
}

#[cfg(test)]
mod tests {
    use super::{Instant, Motion, Section, Spring, Strip};
    use gpui::{ScrollDelta, ScrollWheelEvent, point, px};
    use std::time::Duration;

    const RATES: [u32; 4] = [60, 120, 144, 240];

    fn check_selection(m: &Motion, g: Strip, active: usize) {
        // Match the rounded positions, inset and clipped marker in tab_bar.
        let offset = m.offset().min(g.limit);
        let left = m.indicator() - offset + 12.;
        let x = active as f32 * g.tab - offset;
        assert!(
            left >= 0. && left + 24. <= g.width,
            "{active}: {left} {g:?}"
        );
        assert!(x >= -9. && x + g.tab <= g.width + 9., "{active}: {x} {g:?}");
        assert!((m.indicator() - active as f32 * g.tab).abs() <= g.tab + 1.);
    }

    #[test]
    fn rich_keeps_text_fixed_and_sidebar_travel_bounded() {
        let mut m = Motion::default();
        m.details.enabled = true;
        let g = Strip::new(920., 4);
        let now = Instant::now();
        m.step(now, 0, 4, Section::Sessions, g);
        m.step(now, 1, 4, Section::Project, g);
        assert_eq!(m.pane(), 0.);
        assert_eq!(m.side(), 5.);
        m.step(now + Duration::from_millis(12), 0, 4, Section::Sessions, g);
        assert!(m.side().abs() <= 5.);
        assert!(!m.step(now + Duration::from_millis(500), 0, 4, Section::Sessions, g));
        assert_eq!(m.side(), 0.);
        assert!(!m.animating());
    }

    #[test]
    fn first_frame_and_rapid_switches_keep_the_marker_in_view() {
        for hz in RATES {
            let frame = Duration::from_secs_f64(1. / f64::from(hz));
            for room in [334., 422., 433., 900., 1240.] {
                let g = Strip::new(room, 100);
                let mut now = Instant::now();
                let mut m = Motion::default();
                for active in [0, 99, 0, 99, 1, 98, 0]
                    .into_iter()
                    .chain(1..100)
                    .chain((0..99).rev())
                {
                    now += frame;
                    m.step(now, active, 100, Section::Sessions, g);
                    check_selection(&m, g, active);
                }
                for _ in 0..hz / 2 {
                    now += frame;
                    m.step(now, 0, 100, Section::Sessions, g);
                    check_selection(&m, g, 0);
                }
                assert!(!m.animating());
                assert_eq!((m.offset(), m.indicator()), (0., 0.));
            }
        }
    }

    #[test]
    fn adjacent_tabs_follow_while_distant_switches_only_slide_a_few_pixels() {
        let mut m = Motion::default();
        // Adjacent indicators can interpolate only when both tabs fit.
        let g = Strip::new(60. + 406. + 40. + 2. * 110., 100);
        assert_eq!(g.width, 2. * g.tab);
        let start = Instant::now();
        for (ms, active) in [
            (0, 0),
            (1, 1),
            (17, 1),
            (400, 1),
            (401, 99),
            (800, 99),
            (801, 0),
        ] {
            m.step(
                start + Duration::from_millis(ms),
                active,
                100,
                Section::Sessions,
                g,
            );
            check_selection(&m, g, active);
            if ms == 17 {
                assert!(m.indicator() > 0. && m.indicator() < g.tab);
            }
            if ms == 401 || ms == 801 {
                assert_eq!(m.indicator(), (active as f32 * g.tab).round());
                assert_eq!((m.strip.value - m.strip.target).abs(), 8.);
            }
        }
    }

    fn wheel(delta: ScrollDelta) -> ScrollWheelEvent {
        ScrollWheelEvent {
            delta,
            ..Default::default()
        }
    }

    #[test]
    fn wheel_browsing_is_free_until_the_next_selection() {
        let g = Strip::new(433., 100);
        for (delta, initial) in [
            (ScrollDelta::Lines(point(0., -3.)), 0.),
            (ScrollDelta::Pixels(point(px(-108.), px(0.))), 101.),
        ] {
            let mut m = Motion::default();
            let now = Instant::now();
            m.step(now, 0, 100, Section::Sessions, g);
            m.wheel(&wheel(delta), g.limit);
            assert_eq!(m.strip.target, 108.);
            assert_eq!(m.offset(), initial);
            for ms in [1, 17, 500] {
                m.step(
                    now + Duration::from_millis(ms),
                    0,
                    100,
                    Section::Sessions,
                    g,
                );
            }
            assert_eq!(m.offset(), 108.);
            assert!(!m.animating());
            m.wheel(&wheel(ScrollDelta::Lines(point(-999., 0.))), g.limit);
            for ms in [501, 1200] {
                m.step(
                    now + Duration::from_millis(ms),
                    0,
                    100,
                    Section::Sessions,
                    g,
                );
            }
            assert_eq!(m.offset(), g.limit);
            m.step(
                now + Duration::from_millis(1201),
                1,
                100,
                Section::Sessions,
                g,
            );
            check_selection(&m, g, 1);
        }
    }

    #[test]
    fn repeated_wheel_at_rest_does_not_restart_list_or_tab_motion() {
        let mut list = Spring::default();
        for lag in [None, Some(6.)] {
            for _ in 0..16 {
                assert!(!list.scroll_by(3., 30., lag));
            }
            assert!(list.scroll_by(-50., 30., lag));
            for _ in 0..180 {
                list.tick(1. / 120., 38.);
            }
            assert_eq!(list.value, 30.);
            for _ in 0..16 {
                assert!(!list.scroll_by(-3., 30., lag));
                assert!(!list.tick(1. / 120., 38.));
            }
            assert!(list.scroll_by(50., 30., lag));
            for _ in 0..180 {
                list.tick(1. / 120., 38.);
            }
            assert_eq!(list.value, 0.);
        }
    }

    #[test]
    fn small_pixel_deltas_follow_consistently_across_refresh_rates() {
        // Move at 60 px/s for 250 ms. The two dampers should settle into
        // different, stable tracking distances regardless of sample rate.
        for hz in RATES {
            let mut list = Spring::default();
            let mut m = Motion::default();
            let g = Strip::new(433., 100);
            let mut now = Instant::now();
            m.step(now, 0, 100, Section::Sessions, g);
            let amount = -60. / hz as f32;
            let event = wheel(ScrollDelta::Pixels(point(px(0.), px(amount))));
            for i in 0..hz / 4 {
                now += Duration::from_secs_f64(1. / f64::from(hz));
                m.wheel(&event, g.limit);
                m.step(now, 0, 100, Section::Sessions, g);
                list.scroll_by(amount, 100., Some(6.));
                list.tick(if i == 0 { 0. } else { 1. / hz as f32 }, 38.);
            }
            assert!(
                (m.strip.value - 13.5).abs() < 0.5,
                "{hz}: {}",
                m.strip.value
            );
            assert!((list.value - 12.).abs() < 0.5, "{hz}: {}", list.value);
            list.scroll_by(6., 100., Some(6.));
            assert_eq!(list.velocity, 0.);
        }
    }

    #[test]
    fn every_selected_tab_fits_even_after_a_resize() {
        for width in [422., 660., 952., 1320., 1920.] {
            for count in [1, 2, 6, 9, 100, 256] {
                let g = Strip::new(width, count);
                for i in 0..count {
                    for offset in [0., g.limit] {
                        let x = i as f32 * g.tab - g.reveal(i, offset);
                        assert!(x >= -0.01 && x + g.tab <= g.width + 0.01);
                    }
                }
            }
        }
        assert!(Strip::new(1081., 6).limit > 0.);
        assert_eq!(Strip::new(1082., 6).limit, 0.);
        assert_eq!(Strip::new(1112., 6).limit, 0.);
        let small = Strip::new(433., 11);
        assert_eq!(small.width, small.tab);
        assert_eq!(small.reveal(10, 0.), small.tab * 10.);
    }
    #[test]
    fn monotone_settling_at_different_refresh_rates() {
        for hz in [60, 120, 144, 240] {
            let mut spring = Spring::default();
            spring.point_to(108.);
            for _ in 0..hz / 4 {
                let before = spring.value;
                spring.tick(1. / hz as f32, 37.);
                assert!(spring.value >= before && spring.value <= 108.);
            }
            assert!(!spring.tick(0., 37.));
            assert_eq!(spring.value, 108.);
        }
    }
    #[test]
    fn partial_reversal_never_passes_new_goal() {
        for direction in [1., -1.] {
            let mut s = Spring::default();
            s.point_to(direction * 324.);
            s.tick(0.06, 37.);
            let target = direction * 216.0_f32;
            assert!(s.value.abs() < target.abs() && s.velocity.abs() > 2000.);
            s.point_to(target);
            for _ in 0..30 {
                let before = s.value;
                s.tick(1. / 60., 37.);
                assert!(s.value.abs() >= before.abs() && s.value.abs() <= target.abs());
            }
            assert_eq!(s.value, target);
        }
    }

    #[test]
    fn session_group_overscan_is_relative_to_its_first_row() {
        use super::SessionGroup;
        // Header at 119, first row at 160. The viewport may be entirely
        // above the group's origin, including fractional row boundaries.
        let block = |view, pad| {
            let mut top = 119.;
            SessionGroup::layout(view, &mut top, 32., 10, false, pad)
        };
        assert!(block(-700.5..-1., 2).offscreen);
        assert_eq!(block(-700.5..-1., 2).rows, 0..0);
        assert!(block(0.0..55., 2).offscreen);
        assert!(!block(0.0..55.25, 2).offscreen);
        assert_eq!(block(0.0..96., 2).rows, 0..0);
        assert_eq!(block(0.0..96.25, 2).rows, 0..1);
        assert_eq!(block(32.0..160., 2).rows, 0..2);
        assert_eq!(block(256.0..288., 2).rows, 1..6);
        assert_eq!(block(256.0..288., 0).rows, 3..4);
        assert_eq!(block(255.75..288.25, 0).rows, 2..5);
        assert_eq!(block(543.75..650., 2).rows, 9..10);
        let after = block(544.0..700., 2);
        assert!(after.offscreen);
        assert_eq!(after.rows, 10..10);
    }

    #[test]
    fn virtual_session_blocks_preserve_total_height_and_filtered_row_positions() {
        use super::{GROUP_HEADER, SESSION_HEADER, SESSION_ROW, SessionGroup};
        for h in [32., 35.] {
            let base = SESSION_HEADER + 100. * SESSION_ROW;
            for view in [0.0..760., base..base + 760., 8000.0..8400.] {
                let mut top = base;
                // Empty SSH list, folded devices, then a filter and two favorites.
                let empty = SessionGroup::layout(view.clone(), &mut top, h, 0, true, 2);
                let folded = SessionGroup::layout(view.clone(), &mut top, h, 0, false, 0);
                let favorites = SessionGroup::layout(view.clone(), &mut top, h, 2, true, 2);
                assert_eq!(empty.height, GROUP_HEADER + h);
                assert_eq!(folded.height, GROUP_HEADER);
                assert_eq!(favorites.height, GROUP_HEADER + 3. * h);
                assert_eq!(top, base + 3. * GROUP_HEADER + 4. * h);
                let outside = view.start != base;
                assert_eq!(empty.offscreen, outside);
                assert_eq!(folded.offscreen, outside);
                assert_eq!(favorites.offscreen, outside);
                assert_eq!(favorites.rows.len(), if outside { 0 } else { 2 });
            }
            let mut top = -GROUP_HEADER - h;
            let first = SessionGroup::layout(0.0..h, &mut top, h, 3, true, 0);
            assert_eq!(first.rows, 0..1);
            assert_eq!(top, 3. * h);
        }
    }

    #[test]
    fn mounted_rows_cover_viewport_at_a_bounded_cost() {
        use super::{SESSION_HEADER, SESSION_ROW, open_range};
        for count in [0, 1, 12, 100, 1000] {
            for height in [40., 521., 760., 1440.] {
                for offset in [0., 41.9, 70.7, 1900., 2942., 29010., 30000.] {
                    let rows = open_range(count, offset, height);
                    assert!(rows.start <= rows.end && rows.end <= count);
                    assert!(rows.len() <= (height / SESSION_ROW).ceil() as usize + 5);
                    for i in 0..count {
                        let y = SESSION_HEADER + SESSION_ROW * i as f32;
                        if y < offset + height && y + SESSION_ROW > offset {
                            assert!(rows.contains(&i));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn entrance_is_bounded_and_stops_requesting_frames() {
        for rich in [false, true] {
            let mut prev = 0.;
            for ms in 0..=240 {
                let p = super::entrance(ms as f32 / 1000., rich);
                assert!(p >= prev && p <= 1.);
                prev = p;
            }
            assert_eq!(prev, 1.);
        }
    }
    #[test]
    fn rapid_reversal_and_idle_do_not_leave_a_frame_loop() {
        let mut m = Motion::default();
        let g = Strip::new(900., 35);
        let now = Instant::now();
        let step = |m: &mut Motion, ms, i| {
            m.step(
                now + std::time::Duration::from_millis(ms),
                i,
                35,
                Section::Sessions,
                g,
            )
        };
        assert!(!step(&mut m, 0, 0));
        assert!(step(&mut m, 4, 34));
        assert!(step(&mut m, 13, 1));
        assert!(m.pane() <= 0.);
        assert!(!step(&mut m, 313, 1));
        assert_eq!(m.pane(), 0.);
        assert_eq!(m.offset(), g.tab.round());
        assert!(m.previous.is_none());
    }

    #[test]
    fn compact_strip_depends_on_tab_width_not_raw_tab_count() {
        assert!(!Strip::new(1280., 4).compact);
        assert!(Strip::new(1280., 8).compact);
        assert!(Strip::new(660., 1).compact);
    }
}
