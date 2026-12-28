use super::*;

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn surface(
        &self,
        frame: Rc<Frame>,
        index: usize,
        shift: f32,
        stamp_width: f32,
        prefix_width: f32,
        symbol: Option<input::SymbolMark>,
        minimap: Option<Rc<minimap::DrawnMinimap>>,
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let skin = self.theme.palette();
        let active = index == self.active;
        let face = self.face(index);
        let cell = face.cell();
        let height = f32::from(face.height);
        let cursor = if matches!(
            self.tabs.get(index).map(|t| &t.content),
            Some(Content::Code(_))
        ) {
            0
        } else {
            self.prefs.cursor
        };
        let pane = !self.tabs.is_empty();
        let focus = self.focus.clone();
        let entity = cx.entity();
        let link = if active && self.prompt.is_none() {
            self.interaction.link_hover.clone()
        } else {
            None
        };
        let selection = self
            .interaction
            .selection
            .filter(|_| active)
            .map(|(a, b)| (a.min(b), a.max(b)));
        let shapes = self.paint.shapes.clone();
        let glide = self.glide_offset(index);
        let terminal = matches!(
            self.tabs.get(index).map(|t| &t.content),
            Some(Content::Shell(_))
        );
        let pane_grid = terminal.then(|| {
            let slot = self
                .visible()
                .iter()
                .position(|x| *x == Some(index))
                .unwrap_or(0);
            grid::Pane {
                slot,
                frame: &frame,
                selection,
                selection_style: self.prefs.selection,
                theme: self.theme,
                face,
                active,
                stamp: stamp_width,
                prefix: prefix_width,
                shift,
                glide,
            }
        });
        let minimap_rect = self.minimap.rect.clone();
        let minimap_layout = self.minimap.layout.clone();
        let minimap_cache = self.minimap.cache.clone();
        let minimap_hover = active && self.minimap.hover;
        let minimap_drag = active && self.minimap.drag;
        let has_minimap = minimap.is_some();
        let layer = div().size_full().relative();
        #[cfg(not(windows))]
        let layer = layer.children(pane_grid.map_or_else(Vec::new, |p| {
            self.paint.grid_batches.borrow_mut().bands(p, &shapes, cx)
        }));
        #[cfg(windows)]
        let draw = pane_grid.map(|p| self.paint.grid_batches.borrow_mut().draw(p));
        #[cfg(windows)]
        let timing = frame.timing;
        // The paint callback needs only these two terminal fields. Release
        // the snapshot now so the next render can update it in place.
        let (cursor_at, exited) = (frame.cursor, frame.exited);
        let smart_matches = if terminal
            && active
            && let Some((a, b)) = selection
            && a.0 == b.0
            && a.1 != b.1
        {
            let needle = frame.selected_text(a, b);
            let trimmed = needle.trim();
            if trimmed.chars().count() >= 2 && trimmed.len() <= 64 && !trimmed.contains('\n') {
                frame
                    .match_spans(trimmed)
                    .into_iter()
                    .filter(|&(row, sc, ec)| !(row == a.0 && sc >= a.1 && ec <= b.1))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let search_matches = if terminal
            && active
            && self.interaction.term_search.open
            && !self.interaction.term_search.query.is_empty()
        {
            frame.match_spans_with(
                &self.interaction.term_search.query,
                self.interaction.term_search.case_sensitive,
            )
        } else {
            Vec::new()
        };
        let number_rows = frame.lines.len();
        let number_range = if terminal && self.prefs.terminal_numbers && prefix_width > 0. {
            match self.tabs.get(index).map(|tab| &tab.content) {
                Some(Content::Shell(sh)) => Some(sh.term.line_number_range()),
                _ => None,
            }
        } else {
            None
        };
        let code = (!terminal).then_some(frame);
        let (fold_overlay, editor_cursor_row) = match self.tabs.get(index).map(|t| &t.content) {
            Some(Content::Code(ed)) if !terminal => (
                Some(ed.folding.overlay.borrow().clone()),
                Some(ed.doc.cursor().0),
            ),
            _ => (None, None),
        };
        let gutter_hovered = self
            .interaction
            .gutter_hover
            .filter(|&(t, _)| t == index)
            .map(|(_, row)| row);
        let pill_hovered = self
            .interaction
            .pill_hover
            .filter(|&(t, _)| t == index)
            .map(|(_, row)| row);
        let marked = self.interaction.marked.clone();
        let fold_overlay_prepaint = fold_overlay.clone();
        let prompt = self.prompt.is_some() || self.picker.is_some() || self.drawer_focused();
        layer.child(
            canvas(
                move |bounds, w, _| {
                    let minimap_hit = has_minimap.then(|| {
                        let right = f32::from(bounds.right()) - INSET_X;
                        let m_left = right - minimap_width;
                        let m_top = f32::from(bounds.top()) + INSET_Y;
                        let m_h =
                            (f32::from(bounds.bottom()) - f32::from(bounds.top()) - INSET_Y * 2.)
                                .max(1.);
                        w.insert_hitbox(
                            box_at(m_left, m_top, minimap_width, m_h),
                            HitboxBehavior::Normal,
                        )
                    });
                    let mut fold_hits = Vec::new();
                    if !prompt
                        && let Some(overlay) = &fold_overlay_prepaint
                    {
                        let left = f32::from(bounds.left()) + INSET_X + shift + stamp_width;
                        let top = f32::from(bounds.top()) + INSET_Y + glide;
                        for (i, meta) in overlay.rows.iter().enumerate() {
                            let y = top + height * i as f32;
                            if overlay.gutter_cells >= 9
                                && meta.is_first_visual_row
                                && meta.foldable
                            {
                                fold_hits.push(w.insert_hitbox(
                                    box_at(left + 7. * cell, y, 2. * cell, height),
                                    HitboxBehavior::Normal,
                                ));
                            }
                            if meta.collapsed
                                && let Some((ps, pe)) = meta.pill_cells
                            {
                                fold_hits.push(w.insert_hitbox(
                                    box_at(
                                        left + ps as f32 * cell,
                                        y,
                                        (pe - ps) as f32 * cell,
                                        height,
                                    ),
                                    HitboxBehavior::Normal,
                                ));
                            }
                        }
                    }
                    (minimap_hit, fold_hits)
                },
                move |bounds, (minimap_hit, fold_hits), w, cx| {
                    if active && !prompt {
                        w.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    }
                    let left = f32::from(bounds.left()) + INSET_X + shift + stamp_width;
                    let top = f32::from(bounds.top()) + INSET_Y + glide;
                    if active && pane {
                        w.paint_quad(fill(
                            box_at(f32::from(bounds.left()), top, 1.5, 22.),
                            rgb(skin.accent),
                        ));
                    }
                    if terminal
                        && active
                        && !exited
                        && let Some((_, cur_row)) = cursor_at
                    {
                        let y = top + height * cur_row as f32;
                        let band = rgba(skin.cursor_band());
                        w.paint_quad(fill(
                            box_at(
                                f32::from(bounds.left()),
                                y,
                                f32::from(bounds.size.width),
                                height,
                            ),
                            band,
                        ));
                        w.paint_quad(fill(
                            box_at(f32::from(bounds.left()), y, 2., height),
                            rgba((skin.accent << 8) | 0xb0),
                        ));
                    }
                    if terminal && active && !search_matches.is_empty() {
                        for &(row, sc, ec) in &search_matches {
                            let mx = left + sc as f32 * cell;
                            let my = top + height * row as f32;
                            let mw = (ec - sc) as f32 * cell;
                            w.paint_quad(fill(
                                box_at(mx, my, mw, height),
                                rgba((skin.warn << 8) | 0x44),
                            ));
                            w.paint_quad(fill(
                                box_at(mx, my + height - 1.5, mw, 1.5),
                                rgba((skin.warn << 8) | 0xcc),
                            ));
                        }
                    }
                    if terminal && active && !smart_matches.is_empty() {
                        let (fill_alpha, line_alpha) = skin.smart_match_alpha();
                        for &(row, sc, ec) in &smart_matches {
                            let mx = left + sc as f32 * cell;
                            let my = top + height * row as f32;
                            let mw = (ec - sc) as f32 * cell;
                            w.paint_quad(fill(
                                box_at(mx, my, mw, height),
                                rgba((skin.accent << 8) | fill_alpha),
                            ));
                            w.paint_quad(fill(
                                box_at(mx, my + height - 1., mw, 1.),
                                rgba((skin.accent << 8) | line_alpha),
                            ));
                        }
                    }
                    let mut cache = shapes.borrow_mut();
                    cache.begin(w.scale_factor());
                    #[cfg(windows)]
                    if let Some(draw) = draw {
                        crate::timing::paint(timing);
                        draw.paint(bounds, &mut cache, w, cx);
                    }
                    if let Some((first, _)) = number_range {
                        let cols = (prefix_width / cell).round() as usize;
                        let digits = cols.saturating_sub(1);
                        for i in 0..number_rows {
                            let text = format!("{:>digits$}", first + i);
                            cache.paint_text(
                                &text,
                                skin.secondary,
                                point(px(left - stamp_width), px(top + height * i as f32)),
                                face,
                                w,
                                cx,
                            );
                        }
                    }
                    if let Some(frame) = code {
                        let guide_color = rgba(skin.indent_guide());
                        let tab_step = fold_overlay
                            .as_ref()
                            .map_or(4usize, |o| o.tab_width.max(1));
                        let scroll_left = fold_overlay.as_ref().map_or(0usize, |o| o.scroll_left);
                        let fold_bg = rgba(
                            (skin.info << 8)
                                | if skin.is_light() { 0x16u32 } else { 0x1cu32 },
                        );
                        let chev_sz = (cell * 1.6).clamp(10., 14.);
                        let pill_h = (height - 4.).max(12.);
                        let explicit_gutter =
                            fold_overlay.as_ref().map(|o| o.gutter_cells);
                        for (i, line) in frame.lines.iter().enumerate() {
                            let y = top + height * i as f32;
                            let row_meta = fold_overlay.as_ref().and_then(|o| o.rows.get(i));
                            let gutter_cells = explicit_gutter.unwrap_or(0);
                            if let Some(meta) = row_meta
                                && meta.collapsed
                                && editor_cursor_row != Some(meta.line)
                            {
                                let code_x = left + gutter_cells as f32 * cell;
                                let code_w = (f32::from(bounds.right()) - INSET_X - minimap_width - code_x)
                                    .max(0.);
                                if code_w > 0. {
                                    w.paint_quad(fill(box_at(code_x, y, code_w, height), fold_bg));
                                    if meta.is_last_visual_row {
                                        w.paint_quad(fill(
                                            box_at(code_x, y + height - 1., code_w, 1.),
                                            rgba(skin.hairline),
                                        ));
                                    }
                                }
                            }
                            if stamp_width > 0.
                                && let Some(Some(ms)) = frame.serial_timestamps.get(i)
                            {
                                cache.paint_text(
                                    &forge_terminal::local_serial_timestamp(*ms),
                                    skin.secondary,
                                    point(px(left - stamp_width), px(y)),
                                    face,
                                    w,
                                    cx,
                                );
                            }
                            let mut x = left;
                            for run in line {
                                let run_cols = columns(&run.text, usize::MAX);
                                let width = run_cols as f32 * cell;
                                if run.bg != skin.canvas {
                                    w.paint_quad(fill(box_at(x, y, width, height), rgb(run.bg)));
                                }
                                if let Some((a, b)) = selection
                                    && i >= a.0
                                    && i <= b.0
                                {
                                    let start = if i == a.0 {
                                        (left + a.1 as f32 * cell).max(x)
                                    } else {
                                        x
                                    };
                                    let end = if i == b.0 {
                                        (left + b.1 as f32 * cell).min(x + width)
                                    } else {
                                        x + width
                                    };
                                    if end > start {
                                        w.paint_quad(fill(
                                            box_at(start, y, end - start, height),
                                            rgba(skin.selection_overlay()),
                                        ));
                                    }
                                }
                                cache.paint_text(
                                    run.text.trim_end(),
                                    if run.bg == skin.canvas {
                                        skin.contrast(run.fg, active)
                                    } else {
                                        run.fg
                                    },
                                    point(px(x), px(y)),
                                    face,
                                    w,
                                    cx,
                                );
                                x += width;
                            }
                            if let Some(meta) = row_meta
                                && meta.leading_cols > tab_step
                            {
                                let max_x = f32::from(bounds.right()) - INSET_X - minimap_width;
                                let mut guide = tab_step;
                                while guide < meta.leading_cols {
                                    if guide >= scroll_left {
                                        let gx =
                                            left + (gutter_cells + guide - scroll_left) as f32 * cell;
                                        if gx < max_x {
                                            w.paint_quad(fill(box_at(gx, y, 1., height), guide_color));
                                        }
                                    }
                                    guide += tab_step;
                                }
                            }
                            if let Some(meta) = row_meta
                                && meta.is_first_visual_row
                                && meta.foldable
                                && gutter_cells >= 9
                            {
                                let direct = gutter_hovered == Some(Some(i));
                                let show = meta.collapsed || gutter_hovered.is_some();
                                if show {
                                    let cx_left = left + 7. * cell;
                                    let slot_w = 2. * cell;
                                    if direct {
                                        w.paint_quad(
                                            fill(
                                                box_at(
                                                    cx_left,
                                                    y + (height - chev_sz - 2.).max(0.) * 0.5,
                                                    slot_w,
                                                    (chev_sz + 2.).min(height),
                                                ),
                                                rgba(skin.soft),
                                            )
                                            .corner_radii(px(3.)),
                                        );
                                    }
                                    let glyph = if meta.collapsed {
                                        "chevron"
                                    } else {
                                        "down"
                                    };
                                    let tint = if direct {
                                        rgb(skin.accent)
                                    } else if meta.collapsed {
                                        if editor_cursor_row == Some(meta.line) {
                                            rgb(skin.accent)
                                        } else {
                                            rgb(skin.secondary)
                                        }
                                    } else {
                                        rgb(skin.muted)
                                    };
                                    let origin = point(
                                        px(cx_left + (slot_w - chev_sz) * 0.5),
                                        px(y + (height - chev_sz) * 0.5),
                                    );
                                    let _ = w.paint_svg(
                                        Bounds::new(origin, size(px(chev_sz), px(chev_sz))),
                                        glyph.into(),
                                        Default::default(),
                                        tint.into(),
                                        cx,
                                    );
                                }
                            }
                            if let Some(meta) = row_meta
                                && meta.collapsed
                                && let Some((ps, pe)) = meta.pill_cells
                            {
                                let pill_x = left + ps as f32 * cell;
                                let pill_w = (pe - ps) as f32 * cell;
                                let pill_y = y + (height - pill_h) * 0.5;
                                let hot = pill_hovered == Some(i);
                                let bg = if hot {
                                    rgba(skin.soft)
                                } else {
                                    rgba(
                                        (skin.secondary << 8)
                                            | if skin.is_light() { 0x1eu32 } else { 0x26u32 },
                                    )
                                };
                                let border = if hot { skin.edge } else { skin.hairline };
                                w.paint_quad(
                                    fill(box_at(pill_x, pill_y, pill_w, pill_h), bg)
                                        .corner_radii(px(4.))
                                        .border_widths(px(1.))
                                        .border_color(rgba(border)),
                                );
                                let ink = if hot || editor_cursor_row == Some(meta.line) {
                                    skin.accent
                                } else {
                                    skin.secondary
                                };
                                cache.paint_text(
                                    "···",
                                    ink,
                                    point(px(pill_x + (pill_w - 3. * cell) * 0.5), px(y)),
                                    face,
                                    w,
                                    cx,
                                );
                            }
                        }
                    }
                    for hit in fold_hits {
                        w.set_cursor_style(CursorStyle::PointingHand, &hit);
                    }
                    for old in minimap_cache.take_dropped() {
                        let _ = w.drop_image(old);
                    }
                    if active && !has_minimap {
                        minimap_rect.set(None);
                        minimap_layout.set(None);
                    }
                    if let Some(mini) = minimap {
                        let right = f32::from(bounds.right()) - INSET_X;
                        let m_left = right - minimap_width;
                        let m_top = f32::from(bounds.top()) + INSET_Y;
                        let m_h = mini.layout.pane_height;
                        if active {
                            minimap_rect.set(Some([m_left, m_top, minimap_width, m_h]));
                            minimap_layout.set(Some(mini.layout));
                        }
                        minimap::paint(
                            &mini,
                            right,
                            m_top,
                            minimap_width,
                            skin,
                            minimap_hover,
                            minimap_drag,
                            active,
                            w,
                        );
                        if let Some(hit) = minimap_hit {
                            w.set_cursor_style(CursorStyle::Arrow, &hit);
                        }
                    }
                    if let Some(mark) = symbol {
                        let x = left + mark.start as f32 * cell;
                        let y = top + (mark.row + 1) as f32 * height - 2.;
                        w.paint_quad(fill(
                            box_at(x, y, (mark.end - mark.start) as f32 * cell, 1.),
                            rgba((skin.accent << 8) | 0xb0),
                        ));
                    }
                    if let Some(link) = &link {
                        let x = left + link.start as f32 * cell;
                        let y = top + (link.row + 1) as f32 * height - 2.;
                        w.paint_quad(fill(
                            box_at(x, y, (link.end - link.start) as f32 * cell, 1.),
                            rgb(skin.secondary),
                        ));
                    }
                    if let Some((x, y)) = cursor_at
                        && active
                        && !prompt
                        && !exited
                    {
                        let x = left + x as f32 * cell;
                        let y = top + y as f32 * height;
                        match cursor {
                            1 => w.paint_quad(fill(
                                box_at(x, y + 1., cell, height - 2.),
                                rgba((skin.accent << 8) | 0x99),
                            )),
                            2 => w.paint_quad(fill(
                                box_at(x, y + height - 3., cell, 2.),
                                rgb(skin.accent),
                            )),
                            _ => w.paint_quad(fill(
                                box_at(x, y + 2., 2., height - 3.),
                                rgb(skin.accent),
                            )),
                        }
                        if !prompt && !marked.is_empty() {
                            cache.paint_text(
                                &marked,
                                skin.accent,
                                point(px(x + 2.), px(y)),
                                face,
                                w,
                                cx,
                            );
                        }
                    }
                },
            )
            .size_full(),
        )
    }
}
