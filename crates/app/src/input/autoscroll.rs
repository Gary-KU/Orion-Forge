//! Drag-selection auto-scroll for terminal and editor panes.
//!
//! When a left-button drag leaves the pane (onto the tab bar, the status bar,
//! the sidebar, …) the view keeps scrolling at a speed proportional to the
//! overshoot, even while the pointer is held still. Terminal selections are
//! anchored to absolute scrollback rows so multi-screen selections survive
//! scrolling and copy every selected line.

use super::*;

type Sel = ((usize, usize), (usize, usize));

/// Tick period for the auto-scroll timer (~60 Hz).
const TICK: std::time::Duration = std::time::Duration::from_millis(16);

/// Rows (or columns) per second for an overshoot of `distance` pixels.
pub(crate) fn drag_autoscroll_velocity(distance: f32) -> f32 {
    if !distance.is_finite() || distance <= 0. {
        return 0.;
    }
    (6. + distance * 0.9).min(180.)
}

/// Frame-rate independent accumulator: returns whole steps and the carry.
pub(crate) fn drag_autoscroll_steps(velocity: f32, dt: f32, carry: f32) -> (i32, f32) {
    if velocity <= 0. || !dt.is_finite() || dt <= 0. {
        return (0, 0.);
    }
    let total = carry + velocity * dt.min(0.1);
    let whole = total.floor();
    (whole as i32, total - whole)
}

/// Project an absolute selection onto viewport rows `top..top + rows`.
/// Endpoints above the viewport clamp to its start and endpoints below clamp
/// to its end; a selection wholly outside the viewport projects to `None`.
pub(crate) fn project_selection(sel: Sel, top: usize, rows: usize, cols: usize) -> Option<Sel> {
    if rows == 0 {
        return None;
    }
    let (lo, hi) = (sel.0.min(sel.1), sel.0.max(sel.1));
    let bottom = top + rows;
    if hi.0 < top || lo.0 >= bottom {
        return None;
    }
    let map = |p: (usize, usize)| {
        if p.0 < top {
            (0, 0)
        } else if p.0 >= bottom {
            (rows - 1, cols)
        } else {
            (p.0 - top, p.1)
        }
    };
    Some((map(sel.0), map(sel.1)))
}

impl Workspace {
    /// Signed pointer overshoot `(dx, dy)` in pixels outside the active grid.
    fn drag_overshoot(&self, pos: Point<Pixels>) -> (f32, f32) {
        if let Some(Tab {
            content: Content::Shell(s),
            ..
        }) = self.tabs.get(self.active)
            && s.term.alternate_screen()
        {
            // Full-screen TUIs (vim, htop, less) have no scrollback to pan.
            return (0., 0.);
        }
        let face = self.face(self.active);
        let height = f32::from(face.height);
        let cell = face.cell();
        let top = f32::from(self.origin.y);
        let bottom = top + f32::from(self.grid.1) * height;
        let y = f32::from(pos.y);
        let dy = if y < top {
            y - top
        } else if y > bottom {
            y - bottom
        } else {
            0.
        };
        let editor_h = matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Code(_))
        ) && !self.prefs.wrap;
        let dx = if editor_h {
            let gutter_px = gutter(self.prefs.ty.numbers, self.grid.0) as f32 * cell;
            let left = f32::from(self.origin.x) + gutter_px;
            let right = f32::from(self.origin.x) + f32::from(self.grid.0) * cell;
            let x = f32::from(pos.x);
            if x < left - cell {
                x - (left - cell)
            } else if x > right {
                x - right
            } else {
                0.
            }
        } else {
            0.
        };
        (dx, dy)
    }

    /// Update the active selection for a pointer position, clamping rows to
    /// the viewport edge when the pointer is outside the pane.
    pub(super) fn drag_select_at(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let (dx, dy) = self.drag_overshoot(pos);
        let (y, mut x) = self.coordinates(pos);
        if let Some(drag) = &mut self.interaction.edit_drag
            && let Some(Tab {
                content: Content::Code(ed),
                ..
            }) = self.tabs.get_mut(self.active)
        {
            if dx > 0. {
                // One cell past the edge: reveal nudges long lines rightwards.
                x = f32::from(self.grid.0) + 1.;
            } else if dx < 0. {
                x = gutter(self.prefs.ty.numbers, self.grid.0) as f32;
            }
            let pos = ed.hit(y, x, &self.prefs, self.grid, drag.word());
            if drag.update(&mut ed.doc, pos) {
                ed.reveal(self.grid, &self.prefs);
                cx.notify();
            }
            return;
        }
        if !self.interaction.terminal_drag {
            return;
        }
        let Some(Tab {
            content: Content::Shell(s),
            ..
        }) = self.tabs.get(self.active)
        else {
            return;
        };
        let top = s.term.viewport_top_row();
        let cols = self.grid.0 as usize;
        let Some((a, b)) = self.interaction.terminal_anchor.or_else(|| {
            // Legacy viewport selection without an anchor: adopt it.
            self.interaction
                .selection
                .map(|(a, b)| ((a.0 + top, a.1), (b.0 + top, b.1)))
        }) else {
            return;
        };
        let abs_y = top + y;
        let col = if dy < 0. {
            0
        } else if dy > 0. {
            cols
        } else if abs_y > a.0 || (abs_y == a.0 && x >= a.1 as f32) {
            // Slightly generous forward rounding keeps the trailing letter.
            (x + 0.65).floor() as usize
        } else {
            x.round() as usize
        };
        let end = (abs_y, col);
        if end == b && self.interaction.terminal_anchor.is_some() {
            return;
        }
        self.set_terminal_anchor(Some((a, end)), top);
        cx.notify();
    }

    /// Clear both the visible terminal selection and its scrollback anchor.
    pub(crate) fn clear_terminal_selection(&mut self) {
        self.interaction.selection = None;
        self.interaction.terminal_anchor = None;
        self.interaction.terminal_anchor_view = None;
    }

    /// Store an absolute terminal selection and its viewport projection.
    pub(crate) fn set_terminal_anchor(&mut self, anchor: Option<Sel>, top: usize) {
        self.interaction.terminal_anchor = anchor;
        let view = anchor.and_then(|sel| {
            project_selection(sel, top, self.grid.1 as usize, self.grid.0 as usize)
        });
        self.interaction.selection = view;
        self.interaction.terminal_anchor_view = view;
    }

    /// Whether the visible selection still belongs to the stored anchor.
    /// Returns `Some` even when an active anchored selection has scrolled
    /// completely off-screen (`None == None`), while invalidating whenever an
    /// external caller overwrites or clears `interaction.selection`.
    pub(crate) fn terminal_anchor_live(&self) -> Option<Sel> {
        let anchor = self.interaction.terminal_anchor?;
        (self.interaction.selection == self.interaction.terminal_anchor_view).then_some(anchor)
    }

    /// Re-project the anchored selection after the terminal viewport moved.
    /// Returns `false` when there is no live anchor (caller clears).
    pub(crate) fn reproject_terminal_anchor(&mut self, top: usize) -> bool {
        match self.terminal_anchor_live() {
            Some(anchor) => {
                self.set_terminal_anchor(Some(anchor), top);
                true
            }
            None => {
                self.interaction.terminal_anchor = None;
                self.interaction.terminal_anchor_view = None;
                false
            }
        }
    }

    /// Window-level capture listeners while a selection drag is active, so
    /// moves over the tab bar, status bar, sidebar or overlays still extend
    /// the selection and the release is never lost.
    pub(crate) fn drag_capture_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = (self.interaction.terminal_drag || self.interaction.edit_drag.is_some())
            && !self.paint.bars.grabbing()
            && !self.focus_route().blocks_pane();
        if !active {
            return None;
        }
        let moving = cx.listener(|s, e: &MouseMoveEvent, _, cx| {
            if !e.dragging() || s.focus_route().blocks_pane() {
                if s.interaction.terminal_drag || s.interaction.edit_drag.is_some() {
                    s.stop_drag_autoscroll();
                    s.interaction.terminal_drag = false;
                    s.interaction.edit_drag = None;
                }
                return;
            }
            if s.interaction.terminal_drag || s.interaction.edit_drag.is_some() {
                s.track_drag_pointer(e.position, cx);
                s.drag_select_at(e.position, cx);
            }
        });
        let release = cx.listener(|s, e: &MouseUpEvent, w, cx| s.end_edit_drag(e, w, cx));
        Some(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                        if phase.capture() {
                            moving(e, w, cx);
                        }
                    });
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                        if phase.capture() && e.button == MouseButton::Left {
                            release(e, w, cx);
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    /// Record the drag pointer and start the timer when it leaves the pane.
    pub(super) fn track_drag_pointer(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.interaction.drag_pos = Some(pos);
        let (dx, dy) = self.drag_overshoot(pos);
        if (dx != 0. || dy != 0.) && !self.interaction.drag_ticking {
            self.interaction.drag_ticking = true;
            self.interaction.drag_carry = (0., 0.);
            self.interaction.drag_tick_at = Some(std::time::Instant::now());
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let keep = this
                        .update(cx, |s, cx| s.drag_autoscroll_tick(cx))
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    /// Stop any pending auto-scroll (mouse released or drag cancelled).
    pub(crate) fn stop_drag_autoscroll(&mut self) {
        self.interaction.drag_pos = None;
        self.interaction.drag_ticking = false;
        self.interaction.drag_carry = (0., 0.);
        self.interaction.drag_tick_at = None;
    }

    fn drag_autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let dragging = self.interaction.terminal_drag || self.interaction.edit_drag.is_some();
        let Some(pos) = self.interaction.drag_pos.filter(|_| dragging) else {
            self.stop_drag_autoscroll();
            return false;
        };
        if !self.interaction.drag_ticking || self.focus_route().blocks_pane() {
            self.stop_drag_autoscroll();
            return false;
        }
        let (dx, dy) = self.drag_overshoot(pos);
        if dx == 0. && dy == 0. {
            self.interaction.drag_ticking = false;
            self.interaction.drag_carry = (0., 0.);
            self.interaction.drag_tick_at = None;
            return false;
        }
        let now = std::time::Instant::now();
        let dt = self
            .interaction
            .drag_tick_at
            .map_or(TICK.as_secs_f32(), |t| now.duration_since(t).as_secs_f32());
        self.interaction.drag_tick_at = Some(now);
        let (carry_x, carry_y) = self.interaction.drag_carry;
        let (rows, carry_y) = drag_autoscroll_steps(drag_autoscroll_velocity(dy.abs()), dt, carry_y);
        let (cols, carry_x) = drag_autoscroll_steps(drag_autoscroll_velocity(dx.abs()), dt, carry_x);
        self.interaction.drag_carry = (carry_x, carry_y);

        let mut moved_v = false;
        let can_v = if dy != 0. {
            let state = if rows > 0 {
                // `lines > 0` scrolls up into history; never leave a glide active.
                self.board.scroll = None;
                let lines = if dy < 0. { rows } else { -rows };
                self.scroll_rows(self.active, lines, self.grid)
            } else {
                self.scroll_rows(self.active, 0, self.grid)
            };
            moved_v = state.moved;
            if dy < 0. {
                state.can_up
            } else {
                state.can_down
            }
        } else {
            false
        };

        let mut moved_h = false;
        let mut can_h = false;
        if dx != 0.
            && !self.prefs.wrap
            && let Some(Tab {
                content: Content::Code(ed),
                ..
            }) = self.tabs.get_mut(self.active)
        {
            if dx < 0. {
                can_h = ed.left > 0;
                if cols > 0 && ed.left > 0 {
                    let prev = ed.left;
                    ed.left = ed.left.saturating_sub(cols as usize);
                    moved_h = ed.left != prev;
                    can_h = ed.left > 0;
                }
            } else {
                let (cur_line, cur_col) = ed.doc.cursor();
                let line_len = ed.doc.line_chars(cur_line).count();
                can_h = cur_col < line_len;
                if cols > 0 && can_h {
                    let prev = ed.left;
                    ed.left = ed.left.saturating_add(cols as usize);
                    moved_h = ed.left != prev;
                }
            }
        }

        if !can_v && !can_h {
            // Reached the scroll boundary on every active axis: snap once and stop
            // ticking so we do not burn 60 Hz redraws at rest.
            self.drag_select_at(pos, cx);
            if moved_v || moved_h {
                self.show_grid_bars(self.active, cx);
            }
            cx.notify();
            self.interaction.drag_ticking = false;
            self.interaction.drag_carry = (0., 0.);
            self.interaction.drag_tick_at = None;
            return false;
        }
        if !moved_v && !moved_h {
            return true;
        }
        self.drag_select_at(pos, cx);
        self.show_grid_bars(self.active, cx);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn velocity_grows_with_overshoot_and_is_bounded() {
        assert_eq!(drag_autoscroll_velocity(0.), 0.);
        assert_eq!(drag_autoscroll_velocity(-5.), 0.);
        assert_eq!(drag_autoscroll_velocity(f32::NAN), 0.);
        let near = drag_autoscroll_velocity(4.);
        let far = drag_autoscroll_velocity(80.);
        assert!(near > 0. && far > near);
        assert_eq!(drag_autoscroll_velocity(10_000.), 180.);
    }

    #[test]
    fn accumulator_is_frame_rate_independent() {
        let v = drag_autoscroll_velocity(40.);
        let run = |dt: f32, frames: usize| {
            let (mut total, mut carry) = (0, 0.);
            for _ in 0..frames {
                let (n, c) = drag_autoscroll_steps(v, dt, carry);
                total += n;
                carry = c;
            }
            total
        };
        let fast = run(1. / 120., 120);
        let slow = run(1. / 30., 30);
        assert!((fast - slow).abs() <= 1, "{fast} vs {slow}");
        assert_eq!(drag_autoscroll_steps(v, 0., 0.5), (0, 0.));
    }

    #[test]
    fn projection_clamps_offscreen_endpoints() {
        // Anchor 50 rows above the viewport, end inside it.
        let sel = ((10, 4), (65, 7));
        assert_eq!(project_selection(sel, 60, 20, 80), Some(((0, 0), (5, 7))));
        // Reversed drag (end above the anchor) keeps orientation.
        let up = ((90, 3), (62, 1));
        assert_eq!(project_selection(up, 60, 20, 80), Some(((19, 80), (2, 1))));
        // Wholly outside.
        assert_eq!(project_selection(((0, 0), (5, 2)), 60, 20, 80), None);
        assert_eq!(project_selection(((90, 0), (95, 2)), 60, 20, 80), None);
        assert_eq!(project_selection(sel, 60, 0, 80), None);
    }
}
