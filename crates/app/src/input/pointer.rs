use super::*;

impl Workspace {
    pub(super) fn coordinates(&self, pos: Point<Pixels>) -> (usize, f32) {
        let row =
            (f32::from(pos.y - self.origin.y) / f32::from(self.face(self.active).height)) as usize;
        let col = f32::from(pos.x - self.origin.x) / self.face(self.active).cell();
        (
            row.min(self.grid.1.saturating_sub(1) as usize),
            col.clamp(0., self.grid.0.into()),
        )
    }
    pub(super) fn in_minimap(&self, pos: Point<Pixels>) -> bool {
        self.minimap
            .rect
            .get()
            .is_some_and(|[left, top, width, height]| {
                let x = f32::from(pos.x);
                let y = f32::from(pos.y);
                x >= left && x <= left + width && y >= top && y <= top + height
            })
    }
    fn scroll_minimap_to(&mut self, y: f32, grab_offset: f32, cx: &mut Context<Self>) -> bool {
        let Some([_, top, _, height]) = self.minimap.rect.get() else {
            return false;
        };
        if height <= 0. {
            return false;
        }
        let frac = if let Some(layout) = self.minimap.layout.get() {
            layout.scroll_frac(y - top, grab_offset)
        } else {
            (((y - top) / height).clamp(0., 1.)) as f64
        };
        let Some(Tab {
            content: Content::Code(ed),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return false;
        };
        if self.prefs.wrap {
            let wrap = wrapped::Wrap::new(self.grid, ed.typography(self.prefs.ty));
            let last = wrap
                .last_page_folded(&ed.doc, &ed.folding.state, self.grid.1 as usize)
                .max(0.);
            wrap.seek_folded(ed, frac * last);
        } else {
            let line_count = ed.doc.line_count();
            let (_, vis_total) = ed.top_visual();
            let max_vis = vis_total.saturating_sub(self.grid.1 as usize);
            let target_vis = (frac * max_vis as f64).round() as usize;
            ed.top = if ed.folding.state.is_empty() {
                target_vis.min(max_vis)
            } else {
                ed.folding
                    .state
                    .visual_to_doc(target_vis.min(max_vis), line_count)
                    .unwrap_or(0)
            };
        }
        self.interaction.selection = None;
        self.interaction.link_hover = None;
        crate::folding_ui::clear_hover(&mut self.interaction);
        self.dismiss_hover_if_unpinned();
        cx.notify();
        true
    }
    pub(crate) fn click_grid_fold_only(&mut self, e: &MouseDownEvent) -> bool {
        if !self.prefs.code_folding {
            return false;
        }
        let local_y = f32::from(e.position.y - self.origin.y);
        let max_y = f32::from(self.grid.1) * f32::from(self.face(self.active).height);
        if e.position.x < self.origin.x || local_y < 0. || local_y >= max_y {
            return false;
        }
        let (y, x) = self.coordinates(e.position);
        let gutter_cells = gutter(self.prefs.ty.numbers, self.grid.0);
        let grid = self.grid;
        let prefs = self.prefs;
        let Some(Tab {
            content: Content::Code(ed),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return false;
        };
        let row_meta = ed.folding.overlay.borrow().rows.get(y).copied();
        if gutter_cells >= 9
            && (7. ..9.).contains(&x)
            && let Some(meta) = row_meta
            && meta.is_first_visual_row
            && meta.foldable
        {
            if e.modifiers.shift {
                ed.toggle_fold_recursive(meta.line);
            } else {
                ed.toggle_fold(meta.line);
            }
            ed.clamp_top(grid, &prefs);
            self.interaction.gutter_hover = Some((self.active, Some(y)));
            self.interaction.pill_hover = None;
            return true;
        }
        if let Some(meta) = row_meta
            && meta.collapsed
            && let Some((ps, pe)) = meta.pill_cells
            && x >= ps as f32
            && x < pe as f32
        {
            ed.unfold_line(meta.line);
            ed.clamp_top(grid, &prefs);
            self.interaction.pill_hover = None;
            return true;
        }
        false
    }
    pub fn click_grid(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus);
        self.interaction.edit_drag = None;
        if self.focus_route().blocks_pane() || self.hub_open() {
            return;
        }
        if self.in_minimap(e.position) {
            let grab = self
                .minimap
                .rect
                .get()
                .zip(self.minimap.layout.get())
                .map_or(0., |([_, top, _, _], layout)| {
                    layout.grab_offset(f32::from(e.position.y) - top)
                });
            self.minimap.drag = true;
            self.minimap.grab = Some(grab);
            self.interaction.terminal_drag = false;
            if self.scroll_minimap_to(f32::from(e.position.y), grab, cx) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            self.minimap.drag = false;
            self.minimap.grab = None;
        }
        self.minimap.drag = false;
        self.minimap.grab = None;
        let (y, x) = self.coordinates(e.position);
        self.interaction.terminal_drag = false;
        self.stop_drag_autoscroll();
        if self.click_symbol(e, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if e.modifiers.control
            && let Some(link) = self.link_at(y, x.floor() as usize)
        {
            self.open_link(link, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let max_y = f32::from(self.grid.1) * f32::from(self.face(self.active).height);
        let local_y = f32::from(e.position.y - self.origin.y);
        let in_bounds = e.position.x >= self.origin.x && local_y >= 0. && local_y < max_y;
        if let Some(t) = self.tabs.get_mut(self.active) {
            match &mut t.content {
                Content::Graph(_) => return,
                Content::Code(ed) => {
                    self.interaction.selection = None;
                    let gutter_cells = gutter(self.prefs.ty.numbers, self.grid.0);
                    let row_meta = ed.folding.overlay.borrow().rows.get(y).copied();
                    if self.prefs.code_folding
                        && in_bounds
                        && gutter_cells >= 9
                        && (7. ..9.).contains(&x)
                        && let Some(meta) = row_meta
                        && meta.is_first_visual_row
                        && meta.foldable
                    {
                        if e.modifiers.shift {
                            ed.toggle_fold_recursive(meta.line);
                        } else {
                            ed.toggle_fold(meta.line);
                        }
                        ed.clamp_top(self.grid, &self.prefs);
                        self.interaction.gutter_hover = Some((self.active, Some(y)));
                        self.interaction.pill_hover = None;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if self.prefs.code_folding
                        && in_bounds
                        && let Some(meta) = row_meta
                        && meta.collapsed
                        && let Some((ps, pe)) = meta.pill_cells
                        && x >= ps as f32
                        && x < pe as f32
                    {
                        ed.unfold_line(meta.line);
                        ed.clamp_top(self.grid, &self.prefs);
                        self.interaction.pill_hover = None;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    let unit = Unit::at(e.click_count, x < gutter_cells as f32);
                    let pos = ed.hit(y, x, &self.prefs, self.grid, unit == Unit::Word);
                    self.interaction.edit_drag =
                        Some(EditDrag::start(&mut ed.doc, pos, unit, e.modifiers.shift));
                    self.dismiss_hover_if_unpinned();
                }
                Content::Shell(s) => {
                    if let Some(prefix) = s.prompt_text() {
                        s.recall.dismissed = Some(prefix);
                        s.recall.engaged = false;
                        s.recall.pick = 0;
                    }
                    if e.click_count == 2 {
                        self.interaction.terminal_drag = false;
                        let top = s.term.viewport_top_row();
                        let sel = s.frame.word_bounds(y, x.floor() as usize);
                        self.interaction.terminal_anchor =
                            sel.map(|(a, b)| ((top + a.0, a.1), (top + b.0, b.1)));
                        self.interaction.selection = sel;
                        self.interaction.terminal_anchor_view = sel;
                        if self.prefs.auto_copy
                            && self.interaction.selection.is_some_and(|(a, b)| a != b)
                        {
                            self.copy(cx);
                        }
                    } else if e.click_count >= 3 {
                        self.interaction.terminal_drag = false;
                        let top = s.term.viewport_top_row();
                        let sel = s.frame.line_bounds(y);
                        self.interaction.terminal_anchor =
                            sel.map(|(a, b)| ((top + a.0, a.1), (top + b.0, b.1)));
                        self.interaction.selection = sel;
                        self.interaction.terminal_anchor_view = sel;
                        if self.prefs.auto_copy
                            && self.interaction.selection.is_some_and(|(a, b)| a != b)
                        {
                            self.copy(cx);
                        }
                    } else {
                        let pos = (y, x.round() as usize);
                        let top = s.term.viewport_top_row();
                        self.interaction.terminal_drag = true;
                        let abs = (top + pos.0, pos.1);
                        self.interaction.terminal_anchor = Some((abs, abs));
                        self.interaction.selection = Some((pos, pos));
                        self.interaction.terminal_anchor_view = Some((pos, pos));
                    }
                }
            }
            cx.notify();
        }
    }
    pub fn drag(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.minimap.drag {
            if e.dragging() && self.prompt.is_none() && self.picker.is_none() {
                let grab = self.minimap.grab.unwrap_or(0.);
                self.scroll_minimap_to(f32::from(e.position.y), grab, cx);
            } else if !e.dragging() {
                self.minimap.drag = false;
                self.minimap.grab = None;
            }
            return;
        }
        let hovering_minimap =
            self.prompt.is_none() && self.picker.is_none() && self.in_minimap(e.position);
        if hovering_minimap != self.minimap.hover {
            self.minimap.hover = hovering_minimap;
            cx.notify();
        }
        if self.picker.is_some() || self.prompt.is_some() || !e.dragging() {
            self.interaction.edit_drag = None;
            self.interaction.terminal_drag = false;
            self.stop_drag_autoscroll();
            let (row, col) = self.coordinates(e.position);
            if self.picker.is_none()
                && self.prompt.is_none()
                && matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                )
            {
                let gutter_cells = gutter(self.prefs.ty.numbers, self.grid.0);
                let local_x = f32::from(e.position.x - self.origin.x);
                let local_y = f32::from(e.position.y - self.origin.y);
                let cell_w = self.face(self.active).cell();
                let pane_h = f32::from(self.grid.1) * f32::from(self.face(self.active).height);
                if self.minimap.rect.get().is_none() && local_y >= 0. && local_y < pane_h {
                    let right_edge = f32::from(self.grid.0) * cell_w + view::INSET_X;
                    if local_x >= (right_edge - 16.).max(0.) && local_x <= right_edge + cell_w {
                        self.show_grid_bars(self.active, cx);
                    }
                }
                let in_gutter = self.prefs.code_folding
                    && gutter_cells >= 9
                    && local_x >= -view::INSET_X
                    && local_x < gutter_cells as f32 * cell_w
                    && local_y >= 0.
                    && local_y < pane_h;
                let next_gutter = in_gutter.then_some((
                    self.active,
                    (e.position.x >= self.origin.x && (7. ..9.).contains(&col)).then_some(row),
                ));
                let next_pill = if self.prefs.code_folding
                    && e.position.x >= self.origin.x
                    && local_y >= 0.
                    && local_y < pane_h
                    && let Some(Content::Code(ed)) = self.tabs.get(self.active).map(|t| &t.content)
                    && let Some(meta) = ed.folding.overlay.borrow().rows.get(row)
                    && meta.collapsed
                    && let Some((ps, pe)) = meta.pill_cells
                    && col >= ps as f32
                    && col < pe as f32
                {
                    Some((self.active, row))
                } else {
                    None
                };
                if self.interaction.gutter_hover != next_gutter
                    || self.interaction.pill_hover != next_pill
                {
                    self.interaction.gutter_hover = next_gutter;
                    self.interaction.pill_hover = next_pill;
                    cx.notify();
                }
            } else if self.interaction.gutter_hover.is_some()
                || self.interaction.pill_hover.is_some()
            {
                crate::folding_ui::clear_hover(&mut self.interaction);
                cx.notify();
            }
            let hover = if self.picker.is_none()
                && self.prompt.is_none()
                && e.position.x >= self.origin.x
                && e.position.y >= self.origin.y
                && matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                self.link_at(row, col.floor() as usize)
            } else {
                None
            };
            if hover != self.interaction.link_hover {
                self.interaction.link_hover = hover;
                cx.notify();
            }
            return;
        }
        if self.interaction.terminal_drag || self.interaction.edit_drag.is_some() {
            self.track_drag_pointer(e.position, cx);
            self.drag_select_at(e.position, cx);
        }
    }
    pub(super) fn toggle_line_numbers(&mut self, cx: &mut Context<Self>) {
        let message = match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Code(_)) => {
                if self.config_file.manages(appearance::Choice::Numbers) {
                    self.status = crate::config_file::MANAGED.into();
                    cx.notify();
                    return;
                }
                self.prefs.ty.numbers = !self.prefs.ty.numbers;
                if self.prefs.ty.numbers {
                    "已显示编辑器行号"
                } else {
                    "已隐藏编辑器行号"
                }
            }
            Some(Content::Shell(_)) => {
                if self
                    .config_file
                    .manages(appearance::Choice::TerminalNumbers)
                {
                    self.status = crate::config_file::MANAGED.into();
                    cx.notify();
                    return;
                }
                self.prefs.terminal_numbers = !self.prefs.terminal_numbers;
                if self.prefs.terminal_numbers {
                    "已显示终端行号"
                } else {
                    "已隐藏终端行号"
                }
            }
            _ => return,
        };
        self.layout.reveal_layout = true;
        self.status = message.into();
        self.persist_options_toggle(cx);
        cx.notify();
    }

    pub fn wheel(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.picker {
            let y = f32::from(e.delta.pixel_delta(px(H_SCROLL)).y);
            if y == 0. || !y.is_finite() {
                return;
            }
            let old = p.selected;
            if y > 0. {
                p.selected = p.selected.saturating_sub(1)
            } else {
                p.selected = (p.selected + 1).min(p.len().saturating_sub(1));
            }
            if old != p.selected {
                cx.notify();
            }
            return;
        }
        self.wheel_grid(self.active, self.grid, e, cx);
    }
    pub(crate) fn wheel_grid(
        &mut self,
        index: usize,
        grid: (u16, u16),
        e: &ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) {
        if self.focus_route().blocks_pane() {
            return;
        }
        let d = f32::from(e.delta.pixel_delta(px(H_SCROLL)).y);
        if d == 0. || !d.is_finite() {
            return;
        }
        if self.prefs.reduce_motion {
            let lines = (d / H_SCROLL).abs().ceil() as i32 * d.signum() as i32;
            let moving = self.board.scroll.take().is_some();
            let state = self.scroll_rows(index, lines, grid);
            if !state.moved && !moving {
                if state.can_up || state.can_down {
                    self.show_grid_bars(index, cx);
                }
                return;
            }
        } else {
            if self.board.scroll.as_ref().is_none_or(|v| v.index != index) {
                // Do not even schedule the first fractional frame when the
                // requested direction is already blocked.
                let state = self.scroll_rows(index, 0, grid);
                if !can_scroll(state, d) {
                    // Expose a way back even at EOF, without starting a glide.
                    if state.can_up || state.can_down {
                        self.show_grid_bars(index, cx);
                    }
                    return;
                }
                self.board.scroll = Some(Glide::new(index));
            }
            if let Some(g) = self.board.scroll.as_mut() {
                g.target = (g.target + d / H_SCROLL)
                    .clamp(g.applied as f32 - 120., g.applied as f32 + 120.);
            }
        }
        self.show_grid_bars(index, cx);
        cx.notify();
    }
    pub(crate) fn scroll_rows(
        &mut self,
        index: usize,
        lines: i32,
        grid: (u16, u16),
    ) -> ScrollState {
        let state = match self.tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Shell(s)) => {
                let state = s.term.scroll_with_edges(lines);
                if state.moved {
                    self.interaction.link_hover = None;
                    if index == self.active {
                        let top = s.term.viewport_top_row();
                        if !self.reproject_terminal_anchor(top) {
                            self.interaction.selection = None;
                        }
                    }
                }
                state
            }
            Some(Content::Code(ed)) if self.prefs.wrap => {
                let wrap = wrapped::Wrap::new(grid, ed.typography(self.prefs.ty));
                let state = wrap.scroll_view(ed, grid.1.into(), lines);
                if state.moved {
                    crate::folding_ui::clear_hover(&mut self.interaction);
                }
                state
            }
            Some(Content::Code(ed)) => {
                let line_count = ed.doc.line_count();
                let (before_vis, vis_total) = ed.top_visual();
                let last_vis = vis_total.saturating_sub(grid.1.into());
                let clamped_before = before_vis.min(last_vis);
                let next_vis = if lines != 0 {
                    before_vis
                        .saturating_add_signed(-(lines as isize))
                        .min(last_vis)
                } else {
                    clamped_before
                };
                if lines != 0 {
                    ed.top = if ed.folding.state.is_empty() {
                        next_vis
                    } else {
                        ed.folding
                            .state
                            .visual_to_doc(next_vis, line_count)
                            .unwrap_or(0)
                    };
                }
                let moved = lines != 0 && next_vis != before_vis;
                if moved {
                    crate::folding_ui::clear_hover(&mut self.interaction);
                }
                ScrollState {
                    moved,
                    can_up: next_vis > 0,
                    can_down: next_vis < last_vis,
                }
            }
            _ => ScrollState::default(),
        };
        if state.moved {
            self.dismiss_hover_if_unpinned();
        }
        state
    }
    pub(crate) fn glide_offset(&self, index: usize) -> f32 {
        self.board
            .scroll
            .as_ref()
            .filter(|v| v.index == index)
            .map_or(0., |g| {
                ((g.position - g.applied as f32) * f32::from(self.face(index).height))
                    .clamp(-10., 10.)
            })
    }
    pub(crate) fn tick_grid(&mut self, grids: &[(usize, (u16, u16))]) -> bool {
        let Some(mut g) = self.board.scroll.take() else {
            return false;
        };
        if !self.visible().contains(&Some(g.index))
            || self.prompt.is_some()
            || self.picker.is_some()
        {
            return false;
        }
        let elapsed = g.last.elapsed().as_secs_f32();
        g.last = std::time::Instant::now();
        let (delta, again) = g.step(elapsed);
        let state = self.scroll_rows(
            g.index,
            delta,
            grids
                .iter()
                .find(|(i, _)| *i == g.index)
                .map_or(self.grid, |(_, grid)| *grid),
        );
        // The logical rows may hit either edge before the interpolated
        // target. Discard both the pending distance and its pixel remainder.
        let again = again && can_scroll(state, g.target - g.position);
        if again {
            self.board.scroll = Some(g);
        }
        again
    }
}
