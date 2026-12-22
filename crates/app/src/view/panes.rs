use super::*;

pub(super) const INSET_X: f32 = 14.;
pub(super) const INSET_Y: f32 = 12.;

pub(super) struct Panes {
    pub active: Bounds<Pixels>,
    pub peer: Option<Bounds<Pixels>>,
    pub divider: Option<Bounds<Pixels>>,
    #[cfg(test)]
    area: Size<Pixels>,
    #[cfg(test)]
    peer_area: Size<Pixels>,
}

impl Panes {
    #[cfg(test)]
    pub fn grid(&self, face: appearance::Face) -> (u16, u16) {
        Self::extent(self.area, face)
    }
    pub fn extent(area: Size<Pixels>, face: appearance::Face) -> (u16, u16) {
        (
            (((f32::from(area.width) - 2. * INSET_X) / face.cell()) as u16).clamp(2, 512),
            (((f32::from(area.height) - 2. * INSET_Y) / f32::from(face.height)) as u16)
                .clamp(1, 256),
        )
    }
    #[cfg(test)]
    pub fn peer_grid(&self, face: appearance::Face) -> (u16, u16) {
        Self::extent(self.peer_area, face)
    }
    #[cfg(test)]
    pub fn new(room: f32, height: f32, split: bool, stacked: bool, focus_end: bool) -> Self {
        Self::with_ratio(room, height, split, stacked, focus_end, 50)
    }
    pub fn with_ratio(
        room: f32,
        height: f32,
        split: bool,
        stacked: bool,
        focus_end: bool,
        percent: u8,
    ) -> Self {
        let (width, height) = (room.max(0.), height.max(0.));
        let mut first = box_at(0., 0., width, height);
        let mut divider = None;
        let mut peer = None;
        if split {
            // One logical pixel for the rule. Give any remainder to the trailing pane.
            let span = if stacked { height } else { width };
            let rule = span.min(1.);
            let leading = ((span - rule) * f32::from(percent.clamp(20, 80)) / 100.).floor();
            let next = leading + rule;
            if stacked {
                first.size.height = px(leading);
                divider = Some(box_at(0., leading, width, rule));
                peer = Some(box_at(0., next, width, span - next));
            } else {
                first.size.width = px(leading);
                divider = Some(box_at(leading, 0., rule, height));
                peer = Some(box_at(next, 0., span - next, height));
            }
        }
        #[cfg(test)]
        let half = first.size;
        if focus_end && let Some(other) = &mut peer {
            std::mem::swap(&mut first, other);
        }
        Self {
            active: first,
            peer,
            divider,
            #[cfg(test)]
            area: if percent == 50 { half } else { first.size },
            #[cfg(test)]
            peer_area: if percent == 50 {
                half
            } else {
                peer.map_or(first.size, |p| p.size)
            },
        }
    }
}

pub(super) struct Mosaic {
    pub panes: Vec<(usize, Bounds<Pixels>)>,
    pub lines: Vec<(tiles::Drag, Bounds<Pixels>)>,
}
impl Mosaic {
    pub fn new(root: Option<&tiles::Tree>, active: usize, w: f32, h: f32) -> Self {
        let mut result = Self {
            panes: Vec::with_capacity(4),
            lines: Vec::with_capacity(3),
        };
        let bounds = box_at(0., 0., w.max(0.), h.max(0.));
        if let Some(tree) = root {
            result.divide(tree, bounds, 1);
        } else {
            result.panes.push((active, bounds));
        }
        result
    }
    fn divide(&mut self, t: &tiles::Tree, b: Bounds<Pixels>, id: u8) {
        let tiles::Tree::Cut {
            down,
            pct,
            children,
        } = t
        else {
            if let tiles::Tree::Leaf(i) = t {
                self.panes.push((*i, b));
            }
            return;
        };
        let p = Panes::with_ratio(
            f32::from(b.size.width),
            f32::from(b.size.height),
            true,
            *down,
            false,
            *pct,
        );
        let offset = |mut a: Bounds<Pixels>| {
            a.origin += b.origin;
            a
        };
        let (start, span) = if *down {
            (b.top(), b.size.height)
        } else {
            (b.left(), b.size.width)
        };
        self.lines.push((
            tiles::Drag {
                id,
                down: *down,
                start: start.into(),
                span: span.into(),
            },
            offset(p.divider.unwrap()),
        ));
        self.divide(&children[0], offset(p.active), id * 2);
        self.divide(&children[1], offset(p.peer.unwrap()), id * 2 + 1);
    }
}
pub(super) fn pane_at(bounds: Bounds<Pixels>) -> Div {
    div()
        .absolute()
        .left(bounds.origin.x)
        .top(bounds.origin.y)
        .w(bounds.size.width)
        .h(bounds.size.height)
        .overflow_hidden()
}

pub(super) fn text_origin(bounds: Bounds<Pixels>, rail: f32, slide: f32) -> Point<Pixels> {
    point(
        bounds.origin.x + px(rail + INSET_X + slide),
        bounds.origin.y + px(TOP + INSET_Y),
    )
}

#[cfg(test)]
mod tests {
    use super::{BAR, Panes, TOP, box_at, point, px, text_origin};
    use crate::appearance;

    #[test]
    fn asymmetric_split_tracks_each_grid_across_focus_changes() {
        let face = appearance::Typography::default().terminal;
        let left = Panes::with_ratio(1401., 640., true, false, false, 35);
        let right = Panes::with_ratio(1401., 640., true, false, true, 35);
        assert!(left.grid(face).0 < left.peer_grid(face).0);
        assert_eq!(right.grid(face), left.peer_grid(face));
        assert_eq!(right.peer_grid(face), left.grid(face));
        assert_eq!(left.divider, right.divider);
    }

    #[test]
    fn stacked_preserves_columns_and_swaps_focus_without_reflow() {
        let top = Panes::new(748., 890., true, true, false);
        let bottom = Panes::new(748., 890., true, true, true);
        assert_eq!(
            top.grid(appearance::Typography::default().terminal),
            (90, 23)
        );
        assert_eq!(
            bottom.grid(appearance::Typography::default().terminal),
            top.grid(appearance::Typography::default().terminal)
        );
        assert_eq!(top.active, bottom.peer.unwrap());
        assert_eq!(top.peer, Some(bottom.active));
        assert_eq!(top.divider, Some(box_at(0., 444., 748., 1.)));
        assert_eq!(bottom.active, box_at(0., 445., 748., 445.));
        assert_eq!(
            text_origin(bottom.active, BAR, 0.),
            point(px(BAR + 14.), px(TOP + 457.))
        );
    }

    #[test]
    fn columns_preserve_rows_and_remove_offset_on_unsplit() {
        let right = Panes::new(1497., 444., true, false, true);
        assert_eq!(
            right.grid(appearance::Typography::default().terminal),
            (90, 23)
        );
        assert_eq!(right.grid(appearance::Face::default()), (80, 20));
        assert_eq!(right.grid(appearance::Face::COMPACT), (102, 28));
        assert_eq!(right.divider, Some(box_at(748., 0., 1., 444.)));
        assert_eq!(
            text_origin(right.active, 0., 0.),
            point(px(763.), px(TOP + 12.))
        );
        let one = Panes::new(1497., 444., false, true, true);
        assert_eq!(
            one.grid(appearance::Typography::default().terminal),
            (183, 23)
        );
        assert!(one.peer.is_none() && one.divider.is_none());
        assert_eq!(
            text_origin(one.active, 0., -3.),
            point(px(11.), px(TOP + 12.))
        );
    }

    #[test]
    fn collapsed_drawer_keeps_the_rail_in_mouse_and_ime_coordinates() {
        use super::{BOTTOM, ICONS};
        let room = 1065. - ICONS;
        let height = 720. - TOP - BOTTOM;
        let layout = Panes::new(room, height, true, false, true);
        assert_eq!(layout.divider, Some(box_at(506., 0., 1., 652.)));
        assert_eq!(
            text_origin(layout.active, ICONS, 0.),
            point(px(573.), px(52.))
        );
        let stack = Panes::new(room, height, true, true, true);
        assert_eq!(
            text_origin(stack.active, ICONS, 0.),
            point(px(66.), px(378.))
        );
        assert_eq!(
            stack.grid(appearance::Typography::default().terminal),
            (123, 16)
        );
    }

    #[test]
    fn minimized_window_cannot_invert_either_pane() {
        for stack in [false, true] {
            let layout = Panes::new(-BAR, 0., true, stack, true);
            assert_eq!(
                layout.grid(appearance::Typography::default().terminal),
                (2, 1)
            );
            assert_eq!(layout.active, box_at(0., 0., 0., 0.));
            assert_eq!(layout.peer, Some(layout.active));
            assert_eq!(layout.divider, Some(layout.active));
        }
    }
}
