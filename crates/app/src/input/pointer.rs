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
            let last = wrap.last_page(&ed.doc, self.grid.1 as usize).max(1.);
            wrap.seek(ed, frac * last);
        } else {
            let max_top = ed.doc.line_count().saturating_sub(self.grid.1 as usize);
            ed.top = (frac * max_top as f64).round() as usize;
        }
        self.interaction.selection = None;
        self.interaction.link_hover = None;
        cx.notify();
        true
    }
    pub fn click_grid(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus);
        self.interaction.edit_drag = None;
        if self.focus_route().blocks_pane() || self.hub_open() {
            return;
        }
        if self.in_minimap(e.position) {
            if e.click_count == 3 {
                self.toggle_minimap(cx);
                cx.stop_propagation();
                return;
            }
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
        if let Some(t) = self.tabs.get_mut(self.active) {
            match &mut t.content {
                Content::Graph(_) => return,
                Content::Code(ed) => {
                    self.interaction.selection = None;
                    let unit = Unit::at(
                        e.click_count,
                        x < gutter(self.prefs.ty.numbers, self.grid.0) as f32,
                    );
                    let pos = ed.hit(y, x, &self.prefs, self.grid, unit == Unit::Word);
                    self.interaction.edit_drag =
                        Some(EditDrag::start(&mut ed.doc, pos, unit, e.modifiers.shift));
                }
                Content::Shell(s) => {
                    if let Some(prefix) = s.prompt_text() {
                        s.recall.dismissed = Some(prefix);
                        s.recall.engaged = false;
                        s.recall.pick = 0;
                    }
                    if e.click_count == 2 {
                        self.interaction.terminal_drag = false;
                        self.interaction.selection = s.frame.word_bounds(y, x.floor() as usize);
                        if self.prefs.auto_copy
                            && self.interaction.selection.is_some_and(|(a, b)| a != b)
                        {
                            self.copy(cx);
                        }
                    } else if e.click_count >= 3 {
                        self.interaction.terminal_drag = false;
                        self.interaction.selection = s.frame.line_bounds(y);
                        if self.prefs.auto_copy
                            && self.interaction.selection.is_some_and(|(a, b)| a != b)
                        {
                            self.copy(cx);
                        }
                    } else {
                        let pos = (y, x.round() as usize);
                        self.interaction.terminal_drag = true;
                        self.interaction.selection = Some((pos, pos));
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
            let (row, col) = self.coordinates(e.position);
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
        let (y, x) = self.coordinates(e.position);
        if let Some(drag) = &mut self.interaction.edit_drag
            && let Some(Tab {
                content: Content::Code(ed),
                ..
            }) = self.tabs.get_mut(self.active)
        {
            let pos = ed.hit(y, x, &self.prefs, self.grid, drag.word());
            if drag.update(&mut ed.doc, pos) {
                ed.reveal(self.grid, &self.prefs);
                cx.notify();
            }
        } else if self.interaction.terminal_drag
            && let Some((a, b)) = self.interaction.selection
        {
            // Slightly generous forward rounding prevents dropping the trailing
            // letter (e.g. `n` in `operation`) when dragging right to copy.
            let col = if y > a.0 || (y == a.0 && x >= a.1 as f32) {
                (x + 0.65).floor() as usize
            } else {
                x.round() as usize
            };
            let end = (y, col);
            if end != b {
                self.interaction.selection = Some((a, end));
                cx.notify();
            }
        }
    }
    pub(super) fn toggle_line_numbers(&mut self, cx: &mut Context<Self>) {
        let message = match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Code(_)) => {
                self.prefs.ty.numbers = !self.prefs.ty.numbers;
                if self.prefs.ty.numbers {
                    "已显示编辑器行号"
                } else {
                    "已隐藏编辑器行号"
                }
            }
            Some(Content::Shell(_)) => {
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
            let g = self.board.scroll.as_mut().unwrap();
            g.target =
                (g.target + d / H_SCROLL).clamp(g.applied as f32 - 120., g.applied as f32 + 120.);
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
        match self.tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Shell(s)) => {
                let state = s.term.scroll_with_edges(lines);
                if state.moved {
                    self.interaction.link_hover = None;
                    if index == self.active {
                        self.interaction.selection = None;
                    }
                }
                state
            }
            Some(Content::Code(ed)) if self.prefs.wrap => {
                let wrap = wrapped::Wrap::new(grid, ed.typography(self.prefs.ty));
                wrap.scroll_view(ed, grid.1.into(), lines)
            }
            Some(Content::Code(ed)) => {
                let before = ed.top;
                let last = ed.doc.line_count().saturating_sub(grid.1.into());
                if lines != 0 {
                    ed.top = before.saturating_add_signed(-(lines as isize)).min(last);
                }
                ScrollState {
                    moved: ed.top != before,
                    can_up: ed.top > 0,
                    can_down: ed.top < last,
                }
            }
            _ => ScrollState::default(),
        }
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
