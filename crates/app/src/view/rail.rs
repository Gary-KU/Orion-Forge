//! Per-window navigation width. Keep the preferred width when the user
//! temporarily shrinks a window or hides the sidebar.
use super::*;

const MIN: f32 = ICONS + 200.;
const MAX: f32 = ICONS + 480.;
// Keeps `MIN + TAB + MIN_WORK == 660` (window_min_size.width) so 660–705px
// narrow windows never crush the left drawer below its 200px minimum.
const MIN_WORK: f32 = 376.;
const TAB: f32 = 32.;

pub(crate) struct Rail {
    pub(crate) preferred: f32,
    width: f32,
    limit: f32,
    grab: Option<f32>,
    wide: bool,
    explicit: bool,
    pub(super) folded_left: bool,
}

impl Default for Rail {
    fn default() -> Self {
        Self {
            preferred: BAR,
            width: BAR,
            limit: MAX,
            grab: None,
            wide: false,
            explicit: false,
            folded_left: false,
        }
    }
}

impl Rail {
    /// `width` always includes the activity rail; a hidden drawer leaves
    /// only the rail on screen.
    pub(super) fn layout(&mut self, viewport: f32, hidden: bool, tools: bool) -> (f32, f32, f32) {
        // A left-edge drag must not toggle the right column mid-gesture.
        let baseline = viewport - if hidden { ICONS } else { BAR };
        self.wide = baseline >= 820.;
        if self.wide || !tools {
            self.explicit = false;
        }
        // Keep a non-overlapping entry even when the footer is disabled.
        // Only a deliberate click can trade a narrow drawer for the other.
        let right = if tools && self.wide {
            (baseline * 0.21).clamp(204., 292.)
        } else if tools && self.explicit {
            (viewport - ICONS - MIN_WORK).clamp(186., 204.)
        } else {
            TAB
        };
        self.limit = (viewport - right - MIN_WORK).clamp(ICONS, MAX);
        self.folded_left = !hidden && self.limit < MIN;
        self.width = if hidden || self.folded_left {
            ICONS
        } else {
            self.preferred.max(MIN).min(self.limit)
        };
        (self.width, (viewport - self.width - right).max(0.), right)
    }

    fn press(&mut self, x: f32, double: bool) {
        if self.limit <= MIN {
            self.release();
        } else if double {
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
        if self.limit <= MIN {
            self.release();
            return false;
        }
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
    /// The host smoke fixture uses two ordinary text tabs at the default 50% split.
    /// Use the actual two rectangles: the trailing pane gets a spare logical pixel.
    pub(crate) fn smoke_pair_grids(
        &mut self,
        viewport: Size<Pixels>,
        down: bool,
    ) -> [(u16, u16); 2] {
        assert!(!self.prefs.hide_status);
        let (_, room, _) = self.panels.rail.layout(
            viewport.width.into(),
            self.panels.sidebar_hidden,
            self.panels.right_tools || self.panels.shortcut_rail,
        );
        let halves = Panes::with_ratio(
            room,
            f32::from(viewport.height) - TOP - BOTTOM,
            true,
            down,
            false,
            50,
        );
        // Both fixture tabs are editors. A wide pane has a minimap; the
        // grid reports editable columns, not the width of the whole pane.
        let expected = |i, area| {
            let face = self.face(i);
            let (cols, rows) = Panes::extent(area, face);
            let map = (minimap::WIDTH / face.cell()).ceil() as u16;
            let reserved = if !self.minimap.hidden && cols > 44 + map {
                map
            } else {
                0
            };
            (cols - reserved, rows)
        };
        [
            expected(0, halves.active.size),
            expected(1, halves.peer.expect("smoke pair requires a split").size),
        ]
    }

    pub(crate) fn right_expanded(&self) -> bool {
        (self.panels.shortcut_rail || self.panels.right_tools)
            && (self.panels.rail.wide || self.panels.rail.explicit)
    }

    pub(crate) fn request_right(&mut self, open: bool) {
        self.panels.rail.explicit = open && !self.panels.rail.wide;
        self.layout.reveal_layout = true;
    }

    pub(super) fn left_resizable(&self) -> bool {
        !self.panels.sidebar_hidden && !self.panels.rail.folded_left && self.panels.rail.limit > MIN
    }

    pub(crate) fn reveal_left(&mut self) {
        if self.panels.rail.width == ICONS {
            self.panels.rail.explicit = false;
        }
    }

    pub(crate) fn rail_width(&self) -> f32 {
        self.panels.rail.width
    }

    fn persist_sidebar_width(&mut self, cx: &mut Context<Self>) {
        let width = (self.panels.rail.preferred.round() as u16).clamp(252, 532);
        if self.prefs.sidebar_width != width {
            self.prefs.sidebar_width = width;
            self.persist_options_toggle(cx);
        }
    }

    pub(super) fn rail_grip(&self, cx: &mut Context<Self>) -> Div {
        let color = self.theme.palette().secondary;
        let active = self.panels.rail.grab.is_some();
        let end = |s: &mut Self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            if s.panels.rail.finish(e.position.x.into()) {
                s.persist_sidebar_width(cx);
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
                    let double = e.click_count == 2;
                    let can_reset = double && s.panels.rail.limit > MIN;
                    s.panels.rail.press(e.position.x.into(), double);
                    if can_reset {
                        s.persist_sidebar_width(cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if s.panels.rail.grab.is_some() {
                    if !e.dragging() {
                        s.panels.rail.release();
                        s.persist_sidebar_width(cx);
                    } else if !s.panels.rail.update(e.position.x.into()) {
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
    use super::{BAR, ICONS, MAX, MIN, MIN_WORK, Rail, TAB};

    #[test]
    fn drag_preserves_grab_offset_and_double_click_resets() {
        let mut rail = Rail::default();
        assert_eq!(
            rail.layout(1200., false, false),
            (BAR, 1200. - BAR - TAB, TAB)
        );
        rail.press(BAR + 3., false);
        assert!(rail.update(363.));
        rail.release();
        assert!(!rail.update(100.));
        assert_eq!(rail.layout(1200., false, false), (360., 840. - TAB, TAB));
        assert_eq!(
            rail.layout(660., false, false),
            (660. - MIN_WORK - TAB, MIN_WORK, TAB)
        );
        assert_eq!(
            rail.layout(1200., true, false),
            (ICONS, 1200. - ICONS - TAB, TAB)
        );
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
    fn narrow_reference_reserves_a_real_column_and_restores_the_drawer() {
        let mut rail = Rail::default();
        for width in [660., 704., 800., 900., 1024., 1119.] {
            let (left, room, tab) = rail.layout(width, false, true);
            assert_eq!(tab, TAB);
            assert!(room >= MIN_WORK);
            rail.explicit = true;
            let (drawer, room, right) = rail.layout(width, false, true);
            assert!(room >= MIN_WORK && right >= 186.);
            assert_eq!(drawer + room + right, width);
            assert_eq!(rail.folded_left, drawer == ICONS);
            assert_eq!(rail.layout(width, false, false).0, left);
            assert!(!rail.folded_left);
        }
        assert!(rail.layout(1200., false, true).2 > TAB);
        assert_eq!(rail.layout(720., false, true).2, TAB);
        assert!(rail.layout(1200., false, true).2 > TAB);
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

    #[test]
    fn narrow_windows_keep_drawer_at_least_min_and_fold_below_floor() {
        let mut rail = Rail::default();
        for width in [660., 680., 700., 705.] {
            let (left, room, right) = rail.layout(width, false, false);
            assert_eq!(right, TAB);
            assert!(!rail.folded_left);
            assert!(left >= MIN && left - ICONS >= 200., "{width}: left={left}");
            assert!(room >= MIN_WORK, "{width}: room={room}");
            assert_eq!(left + room + right, width);
        }
        // Below 660px the drawer folds cleanly instead of crushing below 200px.
        let (folded, _, right) = rail.layout(620., false, false);
        assert_eq!(right, TAB);
        assert!(rail.folded_left);
        assert_eq!(folded, ICONS);
    }
}
