//! Transient, non-layout scrollbars. Only the pane receiving input has a
//! timer, and neither a thumb nor a drag can outlive the document it belongs to.
use super::*;
use crate::wrapped::Wrap;
use std::{
    cell::Cell,
    rc::Weak,
    time::{Duration, Instant},
};

const HOLD: Duration = Duration::from_secs(5);
const STRIP: f32 = 9.;
const MIN_THUMB: f32 = 36.;
// The sidebar resize grip extends 4 px into the pane; split handles take 3 px.
const ENDS: f32 = 5.;
const EDGE: f32 = 3.;
const FULL_SCAN_LINE_LIMIT: usize = 2_000;
const EDGE_SAMPLE_LINES: usize = 100;
const VIEWPORT_MARGIN_LINES: usize = 250;
const SAMPLE_BAND_LINES: usize = 64;

#[cfg(test)]
mod tests;

#[derive(Clone)]
enum Owner {
    Grid(usize, Weak<()>),
    Git(UniformListScrollHandle),
}

impl Owner {
    fn grid(s: &Workspace, index: usize) -> Option<Self> {
        let id = match &s.tabs.get(index)?.content {
            Content::Code(ed) => &ed.read_id,
            Content::Shell(sh) => &sh.id,
            Content::Graph(_) => return None,
        };
        Some(Self::Grid(index, Rc::downgrade(id)))
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Grid(i, a), Self::Grid(j, b)) => i == j && a.ptr_eq(b),
            (Self::Git(a), Self::Git(b)) => Rc::ptr_eq(&a.0, &b.0),
            _ => false,
        }
    }

    fn current(&self, s: &Workspace) -> bool {
        if s.welcome.is_some()
            || s.prompt.is_some()
            || s.picker.is_some()
            || s.layout.divider_drag.is_some()
        {
            return false;
        }
        match self {
            Self::Grid(i, _) => {
                s.visible().contains(&Some(*i)) && Self::grid(s, *i).is_some_and(|o| self.same(&o))
            }
            Self::Git(list) => s.active_git().is_some_and(|g| {
                let m = g.model.borrow();
                let handle = m.patch.as_ref().map_or(&m.scroll, |p| &p.scroll);
                !m.revoked && Rc::ptr_eq(&handle.0, &list.0)
            }),
        }
    }
}

#[derive(Clone, Copy)]
enum Measure {
    Wrap {
        revision: u64,
        fold_rev: u64,
        wrap: Wrap,
        height: usize,
        end: f64,
    },
    Width {
        revision: u64,
        fold_rev: u64,
        tab: usize,
        band: usize,
        height: usize,
        columns: usize,
    },
}

#[derive(Default)]
pub(crate) struct Scrollbars {
    owner: Option<Owner>,
    deadline: Option<Instant>,
    armed: bool,
    hot: Option<Axis>,
    grab: Option<Grab>,
    measure: Cell<Option<Measure>>,
}

impl Scrollbars {
    /// Whether a scrollbar thumb is currently being dragged.
    pub(crate) fn grabbing(&self) -> bool {
        self.grab.is_some()
    }
    pub(crate) fn hide(&mut self) {
        // A sleeping task will either exit or serve the next burst.
        *self = Self {
            armed: self.armed,
            ..Self::default()
        };
    }

    pub(crate) fn reset_grid(&mut self, index: usize) {
        if matches!(self.owner, Some(Owner::Grid(i, _)) if i == index) {
            self.hide();
        }
    }

    fn showing(&self, owner: &Owner) -> bool {
        self.owner.as_ref().is_some_and(|o| o.same(owner))
    }

    fn remaining(&self, now: Instant) -> Option<Duration> {
        if self.hot.is_some() || self.grab.is_some() {
            return None;
        }
        self.deadline?
            .checked_duration_since(now)
            .filter(|d| !d.is_zero())
    }

    fn grid_spans(&self, s: &Workspace, index: usize, grid: (u16, u16)) -> (Span, Option<Span>) {
        let height = usize::from(grid.1).max(1);
        match &s.tabs[index].content {
            Content::Code(ed) if s.prefs.wrap => {
                let revision = ed.doc.stamp().0;
                let fold_rev = ed.folding.state.fold_rev();
                let wrap = Wrap::new(grid, ed.typography(s.prefs.ty));
                let end = match self.measure.get() {
                    Some(Measure::Wrap {
                        revision: r,
                        fold_rev: f,
                        wrap: w,
                        height: h,
                        end,
                    }) if (r, f, w, h) == (revision, fold_rev, wrap, height) => end,
                    _ => {
                        let end = wrap.last_page_folded(&ed.doc, &ed.folding.state, height);
                        self.measure.set(Some(Measure::Wrap {
                            revision,
                            fold_rev,
                            wrap,
                            height,
                            end,
                        }));
                        end
                    }
                };
                let vis_total = ed.folding.state.visible_lines(ed.doc.line_count());
                (
                    Span {
                        at: Wrap::position_folded(
                            &ed.doc,
                            &ed.folding.state,
                            ed.top,
                            ed.wrap_start,
                        ),
                        max: end,
                        page: (vis_total as f64 - end).max(0.),
                    },
                    None,
                )
            }
            Content::Code(ed) => {
                let ty = ed.typography(s.prefs.ty);
                let revision = ed.doc.stamp().0;
                let fold_rev = ed.folding.state.fold_rev();
                let (band, sample_height) = if ed.doc.line_count() > FULL_SCAN_LINE_LIMIT {
                    (ed.top / SAMPLE_BAND_LINES, height)
                } else {
                    (0, 0)
                };
                let columns = match self.measure.get() {
                    Some(Measure::Width {
                        revision: r,
                        fold_rev: f,
                        tab,
                        band: b,
                        height: h,
                        columns,
                    }) if (r, f, tab, b, h)
                        == (revision, fold_rev, ty.tab_width, band, sample_height) =>
                    {
                        columns
                    }
                    _ => {
                        let columns = max_columns_sampled(
                            &ed.doc,
                            &ed.folding.state,
                            ty.tab_width,
                            ed.top,
                            height,
                        );
                        self.measure.set(Some(Measure::Width {
                            revision,
                            fold_rev,
                            tab: ty.tab_width,
                            band,
                            height: sample_height,
                            columns,
                        }));
                        columns
                    }
                };
                let room = usize::from(grid.0)
                    .saturating_sub(crate::input::gutter(ty.numbers, grid.0))
                    .max(1);
                let extent = columns.max(ed.left.saturating_add(room));
                let (top_vis, vis_total) = ed.top_visual();
                (
                    Span::rows(top_vis, vis_total.saturating_sub(height), height),
                    (extent > room).then(|| Span::rows(ed.left, extent - room, room)),
                )
            }
            Content::Shell(sh) => {
                let (at, max) = sh.term.scroll_position();
                (Span::rows(at, max, height), None)
            }
            Content::Graph(_) => unreachable!(),
        }
    }
}

fn line_columns(
    doc: &Document,
    folds: &forge_editor::folding::FoldState,
    line: usize,
    tab: usize,
) -> usize {
    if !folds.is_empty() && folds.is_hidden(line) {
        return 0;
    }
    let mut column = 0;
    for c in doc.line_chars(line) {
        column += crate::input::edit_width(c, column, tab);
    }
    column
}

fn max_columns_sampled(
    doc: &Document,
    folds: &forge_editor::folding::FoldState,
    tab: usize,
    top: usize,
    height: usize,
) -> usize {
    let total = doc.line_count();
    let mut widest = 0;
    if total <= FULL_SCAN_LINE_LIMIT {
        for line in 0..total {
            widest = widest.max(line_columns(doc, folds, line, tab));
        }
        return widest;
    }
    // Large files: sample head/tail edges and a window around the visible
    // viewport so horizontal scrollbar measurement stays O(1) on the UI thread.
    let anchor = top.min(total);
    let head_end = EDGE_SAMPLE_LINES.min(total);
    let mid_start = anchor
        .saturating_sub(VIEWPORT_MARGIN_LINES)
        .clamp(head_end, total);
    let mid_end = anchor
        .saturating_add(height)
        .saturating_add(VIEWPORT_MARGIN_LINES)
        .clamp(mid_start, total);
    let tail_start = total
        .saturating_sub(EDGE_SAMPLE_LINES)
        .clamp(mid_end, total);
    for range in [0..head_end, mid_start..mid_end, tail_start..total] {
        for line in range {
            widest = widest.max(line_columns(doc, folds, line, tab));
        }
    }
    widest
}

#[cfg(test)]
fn max_columns(doc: &Document, folds: &forge_editor::folding::FoldState, tab: usize) -> usize {
    max_columns_sampled(doc, folds, tab, 0, 0)
}

#[derive(Clone, Copy)]
struct Span {
    at: f64,
    max: f64,
    page: f64,
}
impl Span {
    fn rows(at: usize, max: usize, page: usize) -> Self {
        Self {
            at: at as f64,
            max: max as f64,
            page: page as f64,
        }
    }
    fn list(handle: &ScrollHandle, axis: Axis) -> Self {
        Self {
            at: -f32::from(handle.offset().along(axis)) as f64,
            max: f32::from(handle.max_offset().along(axis)) as f64,
            page: f32::from(handle.bounds().size.along(axis)) as f64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThumbState {
    Idle,
    Hovered,
    Grabbed,
}

#[derive(Clone, Copy)]
struct Track {
    axis: Axis,
    bounds: Bounds<Pixels>,
    thumb: f32,
    length: f32,
    travel: f32,
    max: f64,
}
impl Track {
    fn new(rect: Bounds<Pixels>, axis: Axis, span: Span, corner: bool) -> Option<Self> {
        let length = f32::from(rect.size.along(axis)) - ENDS * 2. - if corner { STRIP } else { 0. };
        if span.max <= 0.
            || span.page <= 0.
            || length < 24.
            || rect.size.along(axis.invert()) < px(STRIP + EDGE)
        {
            return None;
        }
        let bounds = match axis {
            Axis::Vertical => box_at(
                f32::from(rect.right()) - STRIP - EDGE,
                f32::from(rect.top()) + ENDS,
                STRIP,
                length,
            ),
            Axis::Horizontal => box_at(
                f32::from(rect.left()) + ENDS,
                f32::from(rect.bottom()) - STRIP - EDGE,
                length,
                STRIP,
            ),
        };
        let thumb_len = (length * (span.page / (span.page + span.max)) as f32)
            .clamp(MIN_THUMB.min(length / 2.), length - 2.);
        let travel = length - thumb_len;
        Some(Self {
            axis,
            bounds,
            thumb: travel * (span.at / span.max).clamp(0., 1.) as f32,
            length: thumb_len,
            travel,
            max: span.max,
        })
    }
    fn local(self, p: Point<Pixels>) -> f32 {
        (p.along(self.axis) - self.bounds.origin.along(self.axis)).into()
    }
    fn paint(self, state: ThumbState, p: Palette, window: &mut Window) {
        let inset = match state {
            ThumbState::Grabbed => 1.0,
            ThumbState::Hovered => 1.5,
            ThumbState::Idle => 2.5,
        };
        let width = STRIP - 2. * inset;
        let (x, y) = (f32::from(self.bounds.left()), f32::from(self.bounds.top()));
        let thumb = match self.axis {
            Axis::Vertical => box_at(x + inset, y + self.thumb, width, self.length),
            Axis::Horizontal => box_at(x + self.thumb, y + inset, self.length, width),
        };
        let light = p.is_light();
        let (track, ink) = match state {
            ThumbState::Grabbed => (
                (p.accent << 8) | if light { 0x22 } else { 0x28 },
                (p.accent << 8) | 0xf2,
            ),
            ThumbState::Hovered => (
                (p.secondary << 8) | 0x18,
                (p.secondary << 8) | if light { 0xb8 } else { 0xc4 },
            ),
            ThumbState::Idle => ((p.secondary << 8) | 0x0a, (p.secondary << 8) | 0x78),
        };
        window.paint_quad(fill(self.bounds, rgba(track)).corner_radii(px(STRIP * 0.5)));
        window.paint_quad(fill(thumb, rgba(ink)).corner_radii(px(width * 0.5)));
    }
    fn grab(self, point: Point<Pixels>) -> Grab {
        let delta = self.local(point) - self.thumb;
        let offset = if (0.0..=self.length).contains(&delta) {
            delta
        } else {
            self.length * 0.5
        };
        Grab {
            track: self,
            offset,
        }
    }
}

#[derive(Clone, Copy)]
struct Grab {
    track: Track,
    offset: f32,
}
impl Grab {
    fn position(self, point: Point<Pixels>) -> f64 {
        let t = self.track;
        f64::from(((t.local(point) - self.offset) / t.travel).clamp(0., 1.)) * t.max
    }
}

enum Pointer {
    Down(Track),
    Move(bool),
    Up,
}

impl Workspace {
    pub(super) fn sync_bars(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self
            .paint
            .bars
            .owner
            .as_ref()
            .is_some_and(|o| !o.current(self))
        {
            self.paint.bars.hide();
        } else if self.paint.bars.hot.is_some()
            && self.paint.bars.grab.is_none()
            && window.is_window_active()
            && !window.is_window_hovered()
        {
            // Win32 reports leaving the client area as a hover change rather
            // than another pointer move. Don't pin an abandoned thumb forever.
            self.paint.bars.hot = None;
            self.hold_bars(cx);
        }
    }
    fn hold_bars(&mut self, cx: &mut Context<Self>) {
        self.paint.bars.deadline = Some(Instant::now() + HOLD);
        if self.paint.bars.armed || self.paint.bars.hot.is_some() || self.paint.bars.grab.is_some()
        {
            return;
        }
        self.paint.bars.armed = true;
        cx.spawn(async move |this, cx| {
            let mut delay = HOLD;
            loop {
                Timer::after(delay).await;
                let Ok(Some(next)) = this.update(cx, |s, cx| {
                    if let Some(delay) = s.paint.bars.remaining(Instant::now()) {
                        return Some(delay);
                    }
                    s.paint.bars.armed = false;
                    if s.paint.bars.owner.is_some()
                        && s.paint.bars.hot.is_none()
                        && s.paint.bars.grab.is_none()
                    {
                        s.paint.bars.hide();
                        cx.notify();
                    }
                    None
                }) else {
                    break;
                };
                delay = next;
            }
        })
        .detach();
    }
    fn show_bars(&mut self, owner: Owner, cx: &mut Context<Self>) {
        if !self.paint.bars.showing(&owner) {
            self.paint.bars.hide();
            self.paint.bars.owner = Some(owner);
            cx.notify();
        }
        self.hold_bars(cx);
    }
    pub(crate) fn show_grid_bars(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(owner) = Owner::grid(self, index) {
            self.show_bars(owner, cx);
        }
    }
    pub(crate) fn show_git_bars(&mut self, list: &UniformListScrollHandle, cx: &mut Context<Self>) {
        self.show_bars(Owner::Git(list.clone()), cx);
    }
    fn seek_bar(&mut self, owner: &Owner, grip: Grab, pos: Point<Pixels>, grid: (u16, u16)) {
        let value = grip.position(pos);
        match owner {
            Owner::Git(list) => {
                let state = list.0.borrow();
                let handle = &state.base_handle;
                let offset = handle
                    .offset()
                    .apply_along(grip.track.axis, |_| px(-value as f32));
                handle.set_offset(offset);
            }
            Owner::Grid(index, _) => {
                self.board.scroll = None;
                match &mut self.tabs[*index].content {
                    Content::Code(ed) if self.prefs.wrap => {
                        let wrap = Wrap::new(grid, ed.typography(self.prefs.ty));
                        wrap.seek_folded(ed, value);
                    }
                    Content::Code(ed) if grip.track.axis == Axis::Horizontal => {
                        ed.left = value.round() as usize;
                    }
                    Content::Code(ed) => {
                        let line_count = ed.doc.line_count();
                        let (_, vis_total) = ed.top_visual();
                        let max_vis = vis_total.saturating_sub(grid.1.into());
                        let target_vis = (value.round() as usize).min(max_vis);
                        ed.top = if ed.folding.state.is_empty() {
                            target_vis
                        } else {
                            ed.folding
                                .state
                                .visual_to_doc(target_vis, line_count)
                                .unwrap_or(0)
                        };
                    }
                    Content::Shell(sh) => {
                        // History can reach 50,000 rows plus locally cleared
                        // rows, while one wheel step is capped at 50,000. Use
                        // the public scroll path in bounded chunks for a drag.
                        let target = value.round() as i32;
                        let mut at = sh.term.scroll_position().0 as i32;
                        for _ in 0..2 {
                            let delta = at - target;
                            if delta == 0 {
                                break;
                            }
                            self.scroll_rows(*index, delta.clamp(-30_000, 30_000), grid);
                            let Content::Shell(sh) = &self.tabs[*index].content else {
                                break;
                            };
                            at = sh.term.scroll_position().0 as i32;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    fn bar_pointer(
        &mut self,
        owner: &Owner,
        grid: (u16, u16),
        event: &(Pointer, Point<Pixels>, Option<Axis>),
        cx: &mut Context<Self>,
    ) {
        if !self.paint.bars.showing(owner) || !owner.current(self) {
            return;
        }
        let (kind, pos, hot) = event;
        let changed = self.paint.bars.hot != *hot;
        self.paint.bars.hot = *hot;
        if let Pointer::Down(t) = kind {
            self.paint.bars.grab = Some(t.grab(*pos));
            self.interaction.edit_drag = None;
            self.stop_drag_autoscroll();
            self.interaction.terminal_drag = false;
        }
        if let Some(grab) = self.paint.bars.grab {
            if !matches!(kind, Pointer::Move(false)) {
                self.seek_bar(owner, grab, *pos, grid);
            }
            if matches!(kind, Pointer::Up | Pointer::Move(false)) {
                self.paint.bars.grab = None;
            }
            cx.stop_propagation();
        } else if !changed {
            return;
        }
        self.hold_bars(cx);
        cx.notify();
    }

    fn overlay_bars(
        &self,
        owner: Owner,
        grid: (u16, u16),
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.theme.palette();
        let grabbed_axis = self.paint.bars.grab.map(|g| g.track.axis);
        let hovered_axis = self.paint.bars.hot;
        let (span, horizontal) = match &owner {
            Owner::Grid(index, _) => {
                let (vertical, horizontal) = self.paint.bars.grid_spans(self, *index, grid);
                let vertical = (minimap_width <= 0.).then_some(vertical);
                (vertical, horizontal)
            }
            Owner::Git(_) => (None, None),
        };
        let handle = match &owner {
            Owner::Git(list) => Some(list.0.borrow().base_handle.clone()),
            _ => None,
        };
        let listener =
            Rc::new(cx.listener(move |s, event, _, cx| s.bar_pointer(&owner, grid, event, cx)));
        canvas(
            move |bounds, window, _| {
                // The list has just prepainted: this also reflects a deferred F7
                // jump, resize or clamp in the current frame, not the previous one.
                let x =
                    horizontal.or_else(|| handle.as_ref().map(|h| Span::list(h, Axis::Horizontal)));
                let y = span.or_else(|| handle.as_ref().map(|h| Span::list(h, Axis::Vertical)));
                let corner = x.is_some_and(|s| s.max > 0.) && y.is_some_and(|s| s.max > 0.);
                let track_bounds = if minimap_width > 0. {
                    let mut clipped = bounds;
                    clipped.size.width =
                        (clipped.size.width - px(minimap_width + INSET_X)).max(px(0.));
                    clipped
                } else {
                    bounds
                };
                [(Axis::Vertical, y), (Axis::Horizontal, x)].map(|(axis, span)| {
                    let t = Track::new(track_bounds, axis, span?, corner)?;
                    let hit =
                        window.insert_hitbox(t.bounds, HitboxBehavior::BlockMouseExceptScroll);
                    Some((t, hit))
                })
            },
            move |_, tracks, window, _| {
                let hits = tracks.map(|entry| {
                    entry.map(|(t, hit)| {
                        let state = if grabbed_axis == Some(t.axis) {
                            ThumbState::Grabbed
                        } else if hovered_axis == Some(t.axis) {
                            ThumbState::Hovered
                        } else {
                            ThumbState::Idle
                        };
                        t.paint(state, skin, window);
                        window.set_cursor_style(CursorStyle::Arrow, &hit);
                        (t, hit.id)
                    })
                });
                let hovered = move |w: &Window| {
                    hits.iter()
                        .flatten()
                        .find_map(|(t, id)| id.is_hovered(w).then_some(*t))
                };
                let down = listener.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                    if phase.bubble()
                        && e.button == MouseButton::Left
                        && let Some(track) = hovered(w)
                    {
                        down(&(Pointer::Down(track), e.position, Some(track.axis)), w, cx);
                    }
                });
                let moving = listener.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase.capture() {
                        moving(
                            &(
                                Pointer::Move(e.dragging()),
                                e.position,
                                hovered(w).map(|t| t.axis),
                            ),
                            w,
                            cx,
                        );
                    }
                });
                // Capture the release even if the pointer leaves the pane between frames.
                window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase.capture() && e.button == MouseButton::Left {
                        listener(
                            &(Pointer::Up, e.position, hovered(w).map(|t| t.axis)),
                            w,
                            cx,
                        );
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    pub(super) fn grid_bars(
        &self,
        index: usize,
        grid: (u16, u16),
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let owner = self.paint.bars.owner.as_ref()?;
        matches!(owner, Owner::Grid(i, _) if *i == index)
            .then(|| self.overlay_bars(owner.clone(), grid, minimap_width, cx))
    }

    pub(super) fn git_list(
        &self,
        list: UniformList,
        scroll: &UniformListScrollHandle,
        cx: &mut Context<Self>,
    ) -> Div {
        let owner = Owner::Git(scroll.clone());
        let overlay = self
            .paint
            .bars
            .showing(&owner)
            .then(|| self.overlay_bars(owner.clone(), (0, 0), 0., cx));
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .child(
                list.track_scroll(scroll.clone())
                    .size_full()
                    .min_h_0()
                    .min_w_0()
                    .on_scroll_wheel(cx.listener(move |s, _, _, cx| {
                        if owner.current(s) {
                            s.show_bars(owner.clone(), cx);
                        }
                    })),
            )
            .children(overlay)
    }
}
