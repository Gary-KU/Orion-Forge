//! Per-window navigation width. Keep the preferred width when the user
//! temporarily shrinks a window or hides the sidebar.
use super::*;

const MIN: f32 = ICONS + 200.;
const MAX: f32 = ICONS + 480.;
const MIN_WORK: f32 = 422.;

pub(crate) struct Rail {
    preferred: f32,
    width: f32,
    limit: f32,
    grab: Option<f32>,
}

impl Default for Rail {
    fn default() -> Self {
        Self {
            preferred: BAR,
            width: BAR,
            limit: MAX,
            grab: None,
        }
    }
}

impl Rail {
    /// `width` always includes the activity rail; a hidden drawer leaves
    /// only the rail on screen.
    pub(super) fn layout(&mut self, viewport: f32, hidden: bool, tools: bool) -> (f32, f32, f32) {
        // A left-edge drag must not toggle the right column mid-gesture.
        let baseline = viewport - if hidden { ICONS } else { BAR };
        let right = if tools && baseline >= 820. {
            (baseline * 0.21).clamp(204., 292.)
        } else {
            0.
        };
        self.limit = (viewport - right - MIN_WORK).clamp(MIN, MAX);
        self.width = if hidden {
            ICONS
        } else {
            self.preferred.clamp(MIN, self.limit)
        };
        (self.width, (viewport - self.width - right).max(0.), right)
    }

    fn press(&mut self, x: f32, double: bool) {
        if double {
            self.preferred = BAR;
            self.release();
        } else {
            self.grab = Some(x - self.width);
        }
    }

    fn update(&mut self, x: f32) -> bool {
        let Some(offset) = self.grab else {
            return false;
        };
        let width = (x - offset).round().clamp(MIN, self.limit);
        if self.preferred == width {
            return false;
        }
        self.preferred = width;
        true
    }

    pub(super) fn release(&mut self) {
        self.grab = None;
    }

    // Windows may deliver button-up before the next frame expands the grip,
    // or coalesce the last pointer move. The release carries the final x.
    fn finish(&mut self, x: f32) -> bool {
        if self.grab.is_none() {
            return false;
        }
        self.update(x);
        self.release();
        true
    }
}

impl Workspace {
    pub(crate) fn rail_width(&self) -> f32 {
        self.rail.width
    }

    pub(super) fn rail_grip(&self, cx: &mut Context<Self>) -> Div {
        let color = self.theme.palette().secondary;
        let active = self.rail.grab.is_some();
        let end = |s: &mut Self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            if s.rail.finish(e.position.x.into()) {
                cx.stop_propagation();
                cx.notify();
            }
        };
        div()
            .absolute()
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            // Never occlude the native title row while awaiting a repaint.
            .top(px(TOP))
            .bottom_0()
            .when(active, |d| d.left_0().right_0())
            .when(!active, |d| {
                d.left(px(self.rail_width() - 4.))
                    .w(px(8.))
                    .hover(move |d| d.bg(rgba((color << 8) | 0x24)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    s.rail.press(e.position.x.into(), e.click_count == 2);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if s.rail.grab.is_some() {
                    if !e.dragging() {
                        s.rail.release();
                    } else if !s.rail.update(e.position.x.into()) {
                        return;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(end))
            // Register capture even on the original 8px grip. Unrelated
            // releases pass through without consuming the click or redrawing.
            .on_mouse_up_out(MouseButton::Left, cx.listener(end))
    }
}

#[cfg(test)]
mod tests {
    use super::{BAR, ICONS, MAX, MIN, MIN_WORK, Rail};

    #[test]
    fn drag_preserves_grab_offset_and_double_click_resets() {
        let mut rail = Rail::default();
        assert_eq!(rail.layout(1200., false, false), (BAR, 1200. - BAR, 0.));
        rail.press(BAR + 3., false);
        assert!(rail.update(363.));
        rail.release();
        assert!(!rail.update(100.));
        assert_eq!(rail.layout(1200., false, false), (360., 840., 0.));
        assert_eq!(rail.layout(660., false, false), (MIN, 660. - MIN, 0.));
        assert_eq!(rail.layout(1200., true, false), (ICONS, 1200. - ICONS, 0.));
        assert_eq!(rail.layout(1200., false, false).0, 360.);
        rail.press(360., true);
        assert_eq!(rail.layout(1200., false, false).0, BAR);
    }

    #[test]
    fn release_outside_commits_final_position_even_without_a_drag_frame() {
        let mut rail = Rail::default();
        let width = |rail: &mut Rail| rail.layout(1200., false, false).0;
        assert_eq!(width(&mut rail), BAR);
        assert!(!rail.finish(460.));
        rail.press(BAR + 3., false);
        assert!(rail.finish(413.));
        assert_eq!(width(&mut rail), 410.);
        assert!(!rail.update(305.));
        assert!(!rail.finish(287.));
        assert_eq!(width(&mut rail), 410.);

        rail.press(408., false);
        assert!(rail.update(330.));
        assert!(rail.finish(BAR - 2.));
        assert_eq!(width(&mut rail), BAR);
        rail.press(BAR, true);
        assert!(!rail.finish(410.));
        assert_eq!(width(&mut rail), BAR);
    }

    #[test]
    fn drag_reserves_terminal_space_and_never_flickers_the_tool_column() {
        let mut rail = Rail::default();
        let right = rail.layout(1400., false, true).2;
        assert!(right > 0.);
        rail.press(BAR, false);
        rail.update(2000.);
        let (width, room, again) = rail.layout(1400., false, true);
        assert_eq!(again, right);
        assert!(width <= MAX && room >= MIN_WORK.min(1400. - MAX - right));
        rail.update(-300.);
        assert_eq!(rail.layout(1400., false, true).0, MIN);
        rail.layout(1920., false, false);
        rail.update(1000.);
        assert_eq!(rail.layout(1920., false, false).0, MAX);
    }
}
