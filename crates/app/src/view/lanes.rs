//! Git log rails are painted once per visible row. Most are single quads.
//! Only forks and converging tracks need path tessellation.
use crate::theme::Palette;
use forge_project::lanes::{COLORS, Row, VISIBLE};
use gpui::{
    Bounds, Div, PathBuilder, Pixels, SharedString, Window, canvas, div, fill, point, prelude::*,
    px, rgb, size,
};

const SPACING: f32 = 12.;
const INSET: f32 = 18.;
const STROKE: f32 = 1.6;

pub(crate) fn width(columns: usize) -> f32 {
    INSET * 2. + columns.saturating_sub(1).min(VISIBLE) as f32 * SPACING
}

fn inks(p: Palette) -> [u32; COLORS] {
    // Alternate cool and warm hues. The film palette already accounts for
    // contrast on both paper and dark surfaces. Reserve the accent for HEAD.
    let a = p.ansi();
    [p.info, p.warn, p.ok, a[5], a[6], p.error]
}

fn bar(w: &mut Window, x: f32, y: f32, end: f32, ink: u32) {
    let bounds = Bounds::new(
        point(px(x - STROKE / 2.), px(y)),
        size(px(STROKE), px(end - y)),
    );
    w.paint_quad(fill(bounds, rgb(ink)));
}

fn dot(w: &mut Window, x: f32, y: f32, r: f32, ink: u32) {
    let bounds = Bounds::new(point(px(x - r), px(y - r)), size(px(r * 2.), px(r * 2.)));
    w.paint_quad(fill(bounds, rgb(ink)).corner_radii(px(r)));
}

struct Strip {
    left: f32,
    top: f32,
    mid: f32,
    bottom: f32,
    paper: u32,
}

impl Strip {
    fn x(&self, lane: usize) -> f32 {
        self.left + INSET + SPACING * lane.min(VISIBLE) as f32
    }

    // A clipped connection ends in dots inside this row. Never draw a
    // continuous line that would identify unrelated off-screen branches.
    fn incoming(&self, w: &mut Window, lane: usize, ink: u32) {
        let x = self.x(lane);
        if lane >= VISIBLE {
            dot(w, x, self.top + 4., 1., ink);
            bar(w, x, self.top + 7., self.mid, ink);
        } else {
            bar(w, x, self.top, self.mid, ink);
        }
    }

    fn link(&self, w: &mut Window, from: usize, to: usize, ink: u32) {
        let a = self.x(from);
        let b = self.x(to);
        let mut end = self.bottom;
        if to >= VISIBLE {
            end -= 7.;
            dot(w, b, self.bottom - 4., 1., ink);
        }
        if a == b {
            bar(w, a, self.mid, end, ink);
            return;
        }
        // Vertical tangents meet the track above and below exactly. A thin
        // cutout at crossings distinguishes a bridge from a branch junction.
        let dy = (end - self.mid) * 0.55;
        let mut bend = |width, color| {
            let mut path = PathBuilder::stroke(px(width));
            path.move_to(point(px(a), px(self.mid)));
            path.cubic_bezier_to(
                point(px(b), px(end)),
                point(px(a), px(self.mid + dy)),
                point(px(b), px(end - dy)),
            );
            if let Ok(path) = path.build() {
                w.paint_path(path, rgb(color));
            }
        };
        if (a - b).abs() > SPACING {
            bend(STROKE + 2., self.paper);
        }
        bend(STROKE, ink);
    }

    fn paint(&self, w: &mut Window, row: &Row, head: bool, p: Palette) {
        let colors = inks(p);
        let track = |lane: usize| colors[lane % COLORS];
        for lane in row.through() {
            bar(w, self.x(lane), self.top, self.bottom, track(lane));
        }
        if row.incoming {
            self.incoming(w, row.lane, colors[row.color()]);
        }
        if let Some(right) = row.join_from {
            self.incoming(w, right, track(right));
            self.link(w, right, row.lane, track(right));
        }
        let mut overflow = false;
        for parent in row.parents.iter().rev() {
            if parent.lane >= VISIBLE && std::mem::replace(&mut overflow, true) {
                continue;
            }
            self.link(w, row.lane, parent.lane, colors[parent.color]);
        }

        let x = self.x(row.lane);
        let ink = if head { p.accent } else { colors[row.color()] };
        let merge = row.parents.len() > 1;
        if merge {
            dot(w, x, self.mid, 5.5, ink);
            dot(w, x, self.mid, 3.9, self.paper);
            dot(w, x, self.mid, 2.1, if head { p.primary } else { ink });
        } else {
            dot(w, x, self.mid, if head { 5. } else { 3.5 }, ink);
        }
    }
}

fn resolve_paper(selected: bool, row_bg: Option<u32>, p: Palette) -> u32 {
    row_bg.unwrap_or(if selected { p.active } else { p.canvas })
}

fn row_uses_paper(row: &Row) -> bool {
    if row.parents.len() > 1 {
        return true;
    }
    let lane = row.lane.min(VISIBLE);
    if let Some(right) = row.join_from
        && right.min(VISIBLE).abs_diff(lane) > 1
    {
        return true;
    }
    row.parents
        .iter()
        .any(|parent| parent.lane.min(VISIBLE).abs_diff(lane) > 1)
}

fn lane_canvas(row: Row, head: bool, paper: u32, p: Palette) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, w, _| {
            let top = f32::from(bounds.top());
            let bottom = f32::from(bounds.bottom());
            Strip {
                left: f32::from(bounds.left()),
                top,
                mid: (top + bottom) / 2.,
                bottom,
                paper,
            }
            .paint(w, &row, head, p);
        },
    )
    .size_full()
}

pub(crate) fn graph_row(
    row: &Row,
    columns: usize,
    head: bool,
    selected: bool,
    row_bg: Option<u32>,
    p: Palette,
) -> Div {
    graph_row_in(row, columns, head, selected, row_bg, None, p)
}

pub(crate) fn graph_row_in(
    row: &Row,
    columns: usize,
    head: bool,
    selected: bool,
    row_bg: Option<u32>,
    hover_group: Option<SharedString>,
    p: Palette,
) -> Div {
    let paper = resolve_paper(selected, row_bg, p);
    let base = div()
        .flex_none()
        .w(px(width(columns)))
        .h_full()
        .overflow_hidden();
    if !selected
        && row_bg.is_none()
        && row_uses_paper(row)
        && let Some(group) = hover_group
    {
        return base
            .relative()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .group_hover(group.clone(), |d| d.opacity(0.))
                    .child(lane_canvas(row.clone(), head, paper, p)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(0.)
                    .group_hover(group, |d| d.opacity(1.))
                    .child(lane_canvas(row.clone(), head, p.hover, p)),
            );
    }
    base.child(lane_canvas(row.clone(), head, paper, p))
}

#[cfg(test)]
mod tests {
    use super::{INSET, SPACING, Strip, VISIBLE, inks, resolve_paper, width};
    use crate::theme::Theme;

    #[test]
    fn gutter_is_bounded_without_clipping_the_node_or_drifting_between_pages() {
        let strip = Strip {
            left: 84.,
            top: 0.,
            mid: 18.,
            bottom: 36.,
            paper: 0,
        };
        assert_eq!(width(0), width(1));
        assert_eq!(width(1), 36.);
        assert_eq!(width(usize::MAX), 156.);
        for lane in 0..VISIBLE {
            assert_eq!(strip.x(lane + 1) - strip.x(lane), SPACING);
        }
        for lane in [0, 1, 7, 10, 11, 999] {
            assert_eq!(width(lane + 1) - (strip.x(lane) - strip.left), INSET);
        }
    }

    #[test]
    fn neighboring_rails_are_distinct_on_all_themes() {
        for theme in Theme::ALL {
            let colors = inks(theme.palette());
            for i in 0..colors.len() {
                assert_ne!(colors[i], colors[(i + 1) % colors.len()], "{theme:?}");
            }
        }
    }

    #[test]
    fn bridge_paper_color_respects_default_selection_and_hover_override() {
        for theme in Theme::ALL {
            let p = theme.palette();
            assert_eq!(resolve_paper(false, None, p), p.canvas);
            assert_eq!(resolve_paper(true, None, p), p.active);
            assert_eq!(resolve_paper(false, Some(p.hover), p), p.hover);
            assert_eq!(resolve_paper(true, Some(p.hover), p), p.hover);
        }
    }
}
