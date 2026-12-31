use super::*;

/// Paint text directly into an enclosing `Window::paint_layer`, avoiding a
/// per-span `paint_layer` allocation for every syntax run in the editor.
fn paint_text_batched(
    cache: &mut shapes::Cache,
    text: &str,
    fg: u32,
    at: Point<Pixels>,
    face: Face,
    clip: Bounds<Pixels>,
    w: &mut Window,
) {
    let text = text.trim_end();
    if text.trim_start().is_empty() {
        return;
    }
    let height = px(f32::from(face.height));
    let font_size = px(f32::from(face.size));
    let color: Hsla = rgb(fg).into();
    let paint_seg = |cache: &mut shapes::Cache, seg: &str, pos: Point<Pixels>, w: &mut Window| {
        if seg.trim().is_empty() {
            return;
        }
        #[cfg(windows)]
        if let Some(table) = cache.ascii(seg, face, w) {
            table.each(seg, |offset, font, id| {
                let glyph_at = pos + offset;
                if glyph_at.x < clip.right() && glyph_at.x + font_size * 2. >= clip.left() {
                    let _ = w.paint_glyph(glyph_at, font, id, font_size, color);
                }
            });
            return;
        }
        cache.with_span(seg, fg, face, w, |line, w| {
            let baseline = (height - line.ascent - line.descent) / 2. + line.ascent;
            for run in &line.runs {
                for g in &run.glyphs {
                    if seg.as_bytes().get(g.index) == Some(&b' ') {
                        continue;
                    }
                    let glyph_at = point(pos.x + g.position.x, pos.y + baseline);
                    if glyph_at.x >= clip.right() || glyph_at.x + font_size * 2. < clip.left() {
                        continue;
                    }
                    if g.is_emoji {
                        let _ = w.paint_emoji(glyph_at, run.font_id, g.id, font_size);
                    } else {
                        let _ = w.paint_glyph(glyph_at, run.font_id, g.id, font_size, color);
                    }
                }
            }
        });
    };
    if text.is_ascii() {
        paint_seg(cache, text, at, w);
    } else {
        grid_runs(text, |col, seg| {
            paint_seg(
                cache,
                seg,
                point(at.x + px(col as f32 * face.cell()), at.y),
                w,
            );
        });
    }
}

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
        _has_title: bool,
        pane_grid_dims: (u16, u16),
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
        let multi_pane = self.visible().iter().flatten().count() > 1;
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
        let (search_matches, current_search_match) = if terminal
            && active
            && self.interaction.term_search.open
            && !self.interaction.term_search.query.is_empty()
        {
            let matches = frame.match_spans_with(
                &self.interaction.term_search.query,
                self.interaction.term_search.case_sensitive,
            );
            let current = self
                .interaction
                .term_search
                .hits
                .get(self.interaction.term_search.current)
                .and_then(|hit| {
                    let Some(Content::Shell(sh)) = self.tabs.get(index).map(|t| &t.content) else {
                        return None;
                    };
                    let (at, last) = sh.term.scroll_position();
                    let display_offset = last.saturating_sub(at) as i32;
                    let row = usize::try_from(hit.raw.checked_add(display_offset)?).ok()?;
                    (row < frame.lines.len()).then_some((row, hit.start_col, hit.end_col))
                });
            (matches, current)
        } else {
            (Vec::new(), None)
        };
        let number_rows = frame.lines.len();
        let number_range = if terminal && self.prefs.terminal_numbers && prefix_width > 0. {
            match self.tabs.get(index).map(|tab| &tab.content) {
                Some(Content::Shell(sh)) if !sh.term.alternate_screen() => {
                    Some(sh.term.line_number_range())
                }
                _ => None,
            }
        } else {
            None
        };
        let code_folding = self.prefs.code_folding;
        let indent_guides = self.prefs.indent_guides;
        let code = (!terminal).then_some(frame);
        let (
            fold_overlay,
            editor_cursor_row,
            editor_doc_cursor_row,
            editor_has_jump,
            peer_minimap_layout,
        ) = match self.tabs.get(index).map(|t| &t.content) {
            Some(Content::Code(ed)) if !terminal => {
                let peer_layout = if !active && minimap.is_none() && minimap_width > 0. {
                    let (top_vis, total) = ed.top_visual();
                    let visible = usize::from(pane_grid_dims.1).max(1);
                    let cursor_line = if ed.folding.state.is_empty() {
                        ed.doc.cursor().0
                    } else {
                        let safe = ed.folding.state.snap_backward(ed.doc.cursor().0);
                        ed.folding.state.doc_to_visual(safe).unwrap_or(0)
                    };
                    let frac_override = if self.prefs.wrap {
                        ed.wrap_minimap_frac(pane_grid_dims, self.prefs.ty)
                    } else {
                        None
                    };
                    Some((total, top_vis, visible, cursor_line, frac_override))
                } else {
                    None
                };
                let cur_row = ed.doc.cursor().0;
                (
                    Some(ed.folding.overlay.borrow().clone()),
                    active.then_some(cur_row),
                    Some(cur_row),
                    ed.visible_mark().is_some(),
                    peer_layout,
                )
            }
            _ => (None, None, None, false, None),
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
        let marked = if self.interaction.term_search.open {
            String::new()
        } else {
            self.interaction.marked.clone()
        };
        let fold_overlay_prepaint = fold_overlay.clone();
        let link_prepaint = link.clone();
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
                    let gutter_hit = if !prompt
                        && let Some(overlay) = &fold_overlay_prepaint
                        && overlay.gutter_cells >= 7
                    {
                        let g_left = f32::from(bounds.left()) + shift + stamp_width;
                        let g_top = f32::from(bounds.top()) + INSET_Y;
                        let g_h =
                            (f32::from(bounds.bottom()) - f32::from(bounds.top()) - INSET_Y * 2.)
                                .max(1.);
                        Some(w.insert_hitbox(
                            box_at(
                                g_left,
                                g_top,
                                INSET_X + overlay.gutter_cells as f32 * cell,
                                g_h,
                            ),
                            HitboxBehavior::Normal,
                        ))
                    } else {
                        None
                    };
                    let link_hit = if !prompt
                        && terminal
                        && w.modifiers().control
                        && let Some(lk) = &link_prepaint
                    {
                        let left = f32::from(bounds.left()) + INSET_X + shift + stamp_width;
                        let top = f32::from(bounds.top()) + INSET_Y + glide;
                        Some(w.insert_hitbox(
                            box_at(
                                left + lk.start as f32 * cell,
                                top + lk.row as f32 * height,
                                lk.end.saturating_sub(lk.start) as f32 * cell,
                                height,
                            ),
                            HitboxBehavior::Normal,
                        ))
                    } else {
                        None
                    };
                    let mut fold_hits = Vec::new();
                    if !prompt
                        && code_folding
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
                    (minimap_hit, gutter_hit, link_hit, fold_hits)
                },
                move |bounds, (minimap_hit, gutter_hit, link_hit, fold_hits), w, cx| {
                    if active && !prompt {
                        w.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    }
                    let left = f32::from(bounds.left()) + INSET_X + shift + stamp_width;
                    let top = f32::from(bounds.top()) + INSET_Y + glide;
                    let clip = w.content_mask().bounds;
                    if active && pane && !multi_pane {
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
                    } else if !terminal
                        && active
                        && let Some((_, cur_row)) = cursor_at
                    {
                        let y = top + height * cur_row as f32;
                        w.paint_quad(fill(
                            box_at(f32::from(bounds.left()), y, 2., height),
                            rgba((skin.accent << 8) | 0xb0),
                        ));
                    }
                    if terminal && active && !search_matches.is_empty() {
                        let light = skin.is_light();
                        for &(row, sc, ec) in &search_matches {
                            let mx = left + sc as f32 * cell;
                            let my = top + height * row as f32;
                            let mw = (ec - sc) as f32 * cell;
                            let is_current = current_search_match == Some((row, sc, ec));
                            if is_current {
                                w.paint_quad(
                                    fill(
                                        box_at(mx, my, mw, height),
                                        rgba((skin.warn << 8) | if light { 0x66 } else { 0x70 }),
                                    )
                                    .corner_radii(px(2.))
                                    .border_widths(px(1.5))
                                    .border_color(rgba((skin.warn << 8) | 0xf0)),
                                );
                            } else {
                                w.paint_quad(fill(
                                    box_at(mx, my, mw, height),
                                    rgba((skin.warn << 8) | if light { 0x26 } else { 0x2c }),
                                ));
                                w.paint_quad(fill(
                                    box_at(mx, my + height - 1., mw, 1.),
                                    rgba((skin.warn << 8) | 0x88),
                                ));
                            }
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
                        let number_ink = skin.suggestion_ink(skin.canvas);
                        let gutter_top = f32::from(bounds.top()) + INSET_Y;
                        let gutter_h =
                            (f32::from(bounds.bottom()) - f32::from(bounds.top()) - INSET_Y * 2.)
                                .max(0.);
                        let gutter_right =
                            (left - stamp_width + prefix_width).min(f32::from(bounds.right()));
                        let gutter_w = (gutter_right - f32::from(bounds.left())).max(0.);
                        if gutter_h > 0. && gutter_w > 0. {
                            let gutter_clip =
                                box_at(f32::from(bounds.left()), gutter_top, gutter_w, gutter_h);
                            let text_clip = clip.intersect(&gutter_clip);
                            w.with_content_mask(Some(ContentMask { bounds: text_clip }), |w| {
                                w.paint_layer(text_clip, |w| {
                                    for i in 0..number_rows {
                                        let row_y = top + height * i as f32;
                                        if row_y + height <= gutter_top
                                            || row_y >= gutter_top + gutter_h
                                        {
                                            continue;
                                        }
                                        let text = format!("{:>digits$}", first + i);
                                        paint_text_batched(
                                            &mut cache,
                                            &text,
                                            number_ink,
                                            point(px(left - stamp_width), px(row_y)),
                                            face,
                                            text_clip,
                                            w,
                                        );
                                    }
                                });
                            });
                        }
                    }
                    if terminal && stamp_width > 0. {
                        let sep_top = f32::from(bounds.top()) + INSET_Y;
                        let sep_h =
                            (f32::from(bounds.bottom()) - f32::from(bounds.top()) - INSET_Y * 2.)
                                .max(0.);
                        if sep_h > 0. {
                            let outer_x = (left - cell * 0.5).floor();
                            w.paint_quad(fill(
                                box_at(outer_x, sep_top, 1., sep_h),
                                rgba(skin.hairline),
                            ));
                            if prefix_width > 0. && stamp_width > prefix_width + cell * 0.5 {
                                let inner_x =
                                    (left - stamp_width + prefix_width - cell * 0.5).floor();
                                w.paint_quad(fill(
                                    box_at(inner_x, sep_top, 1., sep_h),
                                    rgba(skin.hairline),
                                ));
                            }
                        }
                    }
                    if let Some(frame) = code {
                        let guide_color = rgba(skin.indent_guide());
                        let tab_step = fold_overlay.as_ref().map_or(4usize, |o| o.tab_width.max(1));
                        let scroll_left = fold_overlay.as_ref().map_or(0usize, |o| o.scroll_left);
                        let fold_bg = rgba(
                            (skin.info << 8) | if skin.is_light() { 0x16u32 } else { 0x1cu32 },
                        );
                        let chev_sz = f32::from(crate::icons::IconSize::Marker as u8);
                        let pill_h = (height - 4.).max(12.);
                        let gutter_cells = fold_overlay.as_ref().map_or(0usize, |o| o.gutter_cells);
                        let max_code_x = f32::from(bounds.right()) - INSET_X - minimap_width;
                        let inactive_row_bg =
                            (!active).then(|| code::active_row_bg(skin, editor_has_jump));
                        let mut has_pills = false;
                        // Pass 1: single layer for all editor backgrounds, selection overlays,
                        // indent guides, gutter hover highlights, and bracket pair borders.
                        w.paint_layer(bounds, |w| {
                            for (i, line) in frame.lines.iter().enumerate() {
                                let y = top + height * i as f32;
                                let row_meta = fold_overlay.as_ref().and_then(|o| o.rows.get(i));
                                let is_inactive_cursor_row = !active
                                    && row_meta
                                        .is_some_and(|m| Some(m.line) == editor_doc_cursor_row);
                                if code_folding && let Some(meta) = row_meta {
                                    if meta.collapsed && meta.pill_cells.is_some() {
                                        has_pills = true;
                                    }
                                    if meta.collapsed && editor_cursor_row != Some(meta.line) {
                                        let code_x = left + gutter_cells as f32 * cell;
                                        let code_w = (max_code_x - code_x).max(0.);
                                        if code_w > 0. {
                                            w.paint_quad(fill(
                                                box_at(code_x, y, code_w, height),
                                                fold_bg,
                                            ));
                                            if meta.is_last_visual_row {
                                                w.paint_quad(fill(
                                                    box_at(code_x, y + height - 1., code_w, 1.),
                                                    rgba(skin.hairline),
                                                ));
                                            }
                                        }
                                    }
                                }
                                let mut x = left;
                                for run in line {
                                    let run_cols = columns(&run.text, usize::MAX);
                                    let width = run_cols as f32 * cell;
                                    let bg = if is_inactive_cursor_row
                                        && inactive_row_bg == Some(run.bg)
                                    {
                                        skin.canvas
                                    } else {
                                        run.bg
                                    };
                                    if bg != skin.canvas {
                                        w.paint_quad(fill(box_at(x, y, width, height), rgb(bg)));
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
                                    x += width;
                                }
                                if indent_guides
                                    && let Some(meta) = row_meta
                                    && meta.is_first_visual_row
                                    && meta.leading_cols >= tab_step
                                {
                                    let mut guide = 0usize;
                                    while guide < meta.leading_cols {
                                        if guide >= scroll_left {
                                            let gx = left
                                                + (gutter_cells + guide - scroll_left) as f32
                                                    * cell;
                                            if gx < max_code_x {
                                                w.paint_quad(fill(
                                                    box_at(gx, y, 1., height),
                                                    guide_color,
                                                ));
                                            }
                                        }
                                        guide += tab_step;
                                    }
                                }
                                if code_folding
                                    && let Some(meta) = row_meta
                                    && meta.is_first_visual_row
                                    && meta.foldable
                                    && gutter_cells >= 9
                                    && gutter_hovered == Some(Some(i))
                                {
                                    let cx_left = left + 7. * cell;
                                    let slot_w = 2. * cell;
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
                                        .corner_radii(px(forge_ui::R_XS)),
                                    );
                                }
                            }
                            if let Some(overlay) = &fold_overlay {
                                for &(row_idx, col_start, col_w) in &overlay.pair_cells {
                                    let bx = left + col_start as f32 * cell;
                                    let by = top + height * row_idx as f32;
                                    let bw = col_w as f32 * cell;
                                    w.paint_quad(
                                        fill(box_at(bx, by, bw, height), rgba(0))
                                            .border_widths(px(1.))
                                            .border_color(rgba(skin.edge)),
                                    );
                                }
                            }
                        });
                        // Pass 2: single layer for all syntax text runs across the entire viewport.
                        w.paint_layer(bounds, |w| {
                            for (i, line) in frame.lines.iter().enumerate() {
                                let y = top + height * i as f32;
                                let is_inactive_cursor_row = !active
                                    && fold_overlay
                                        .as_ref()
                                        .and_then(|o| o.rows.get(i))
                                        .is_some_and(|m| Some(m.line) == editor_doc_cursor_row);
                                let mut x = left;
                                for (run_idx, run) in line.iter().enumerate() {
                                    let run_cols = columns(&run.text, usize::MAX);
                                    let width = run_cols as f32 * cell;
                                    let bg = if is_inactive_cursor_row
                                        && inactive_row_bg == Some(run.bg)
                                    {
                                        skin.canvas
                                    } else {
                                        run.bg
                                    };
                                    let raw_fg = if is_inactive_cursor_row
                                        && gutter_cells > 0
                                        && run_idx == 0
                                        && run.fg == skin.accent
                                    {
                                        skin.muted
                                    } else {
                                        run.fg
                                    };
                                    let fg = if bg == skin.canvas {
                                        skin.contrast(raw_fg, active)
                                    } else {
                                        raw_fg
                                    };
                                    paint_text_batched(
                                        &mut cache,
                                        &run.text,
                                        fg,
                                        point(px(x), px(y)),
                                        face,
                                        clip,
                                        w,
                                    );
                                    x += width;
                                }
                            }
                        });
                        // Pass 3: fold chevrons and collapsed fold capsules (painted on top of
                        // text so right-edge-clamped capsules cleanly mask long truncated lines).
                        if code_folding && let Some(overlay) = &fold_overlay {
                            if gutter_cells >= 9 {
                                for (i, meta) in overlay.rows.iter().enumerate() {
                                    if !meta.is_first_visual_row || !meta.foldable {
                                        continue;
                                    }
                                    let direct = gutter_hovered == Some(Some(i));
                                    if !(meta.collapsed || gutter_hovered.is_some()) {
                                        continue;
                                    }
                                    let y = top + height * i as f32;
                                    let cx_left = left + 7. * cell;
                                    let slot_w = 2. * cell;
                                    let glyph = if meta.collapsed { "chevron" } else { "down" };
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
                            if has_pills {
                                w.paint_layer(bounds, |w| {
                                    for (i, meta) in overlay.rows.iter().enumerate() {
                                        let Some((ps, pe)) =
                                            meta.collapsed.then_some(meta.pill_cells).flatten()
                                        else {
                                            continue;
                                        };
                                        let y = top + height * i as f32;
                                        let pill_x = left + ps as f32 * cell;
                                        let pill_w = (pe - ps) as f32 * cell;
                                        let pill_y = y + (height - pill_h) * 0.5;
                                        let is_cursor_line = editor_cursor_row == Some(meta.line);
                                        let mask_h = if !is_cursor_line && meta.is_last_visual_row {
                                            (height - 1.).max(0.)
                                        } else {
                                            height
                                        };
                                        // Mask any truncated long-line glyphs beneath a right-edge pill.
                                        w.paint_quad(fill(
                                            box_at(pill_x - 3., y, pill_w + 3., mask_h),
                                            rgb(skin.canvas),
                                        ));
                                        w.paint_quad(fill(
                                            box_at(pill_x - 3., y, pill_w + 3., mask_h),
                                            if is_cursor_line {
                                                rgba(skin.cursor_band())
                                            } else {
                                                fold_bg
                                            },
                                        ));
                                        let hot = pill_hovered == Some(i);
                                        let bg = if hot {
                                            rgba(skin.soft)
                                        } else {
                                            rgba(
                                                (skin.secondary << 8)
                                                    | if skin.is_light() {
                                                        0x1eu32
                                                    } else {
                                                        0x26u32
                                                    },
                                            )
                                        };
                                        let border = if hot { skin.edge } else { skin.hairline };
                                        w.paint_quad(
                                            fill(box_at(pill_x, pill_y, pill_w, pill_h), bg)
                                                .corner_radii(px(forge_ui::R_XS))
                                                .border_widths(px(1.))
                                                .border_color(rgba(border)),
                                        );
                                    }
                                });
                                w.paint_layer(bounds, |w| {
                                    for (i, meta) in overlay.rows.iter().enumerate() {
                                        let Some((ps, pe)) =
                                            meta.collapsed.then_some(meta.pill_cells).flatten()
                                        else {
                                            continue;
                                        };
                                        let y = top + height * i as f32;
                                        let pill_x = left + ps as f32 * cell;
                                        let pill_w = (pe - ps) as f32 * cell;
                                        let pill_cols = pe.saturating_sub(ps);
                                        let hot = pill_hovered == Some(i);
                                        let ink = if hot || editor_cursor_row == Some(meta.line) {
                                            skin.accent
                                        } else {
                                            skin.secondary
                                        };
                                        let label = if meta.hidden_lines > 0 {
                                            let full = format!("··· {}", meta.hidden_lines);
                                            if columns(&full, usize::MAX) < pill_cols {
                                                full
                                            } else {
                                                "···".into()
                                            }
                                        } else {
                                            "···".into()
                                        };
                                        let label_w = columns(&label, usize::MAX) as f32 * cell;
                                        paint_text_batched(
                                            &mut cache,
                                            &label,
                                            ink,
                                            point(px(pill_x + (pill_w - label_w) * 0.5), px(y)),
                                            face,
                                            clip,
                                            w,
                                        );
                                    }
                                });
                            }
                        }
                    }
                    if let Some(hit) = gutter_hit {
                        w.set_cursor_style(CursorStyle::Arrow, &hit);
                    }
                    if let Some(hit) = link_hit {
                        w.set_cursor_style(CursorStyle::PointingHand, &hit);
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
                    } else if minimap_width > 0.
                        && let Some((total, top_vis, visible, cursor_line, frac_override)) =
                            peer_minimap_layout
                    {
                        let right = f32::from(bounds.right()) - INSET_X;
                        let m_left = right - minimap_width;
                        let m_top = f32::from(bounds.top()) + INSET_Y;
                        let m_h =
                            (f32::from(bounds.bottom()) - f32::from(bounds.top()) - INSET_Y * 2.)
                                .max(1.);
                        let layout = minimap::Layout::compute(
                            total,
                            top_vis,
                            visible,
                            cursor_line,
                            m_h,
                            frac_override,
                        );
                        let light = skin.is_light();
                        let slider_base = if light { skin.primary } else { skin.secondary };
                        w.paint_quad(fill(
                            box_at(m_left, m_top, minimap_width, m_h),
                            rgba((skin.canvas << 8) | if light { 0x1e } else { 0x28 }),
                        ));
                        w.paint_quad(fill(
                            box_at(m_left, m_top, 1., m_h),
                            rgba((skin.edge & 0xffff_ff00) | 0x1c),
                        ));
                        w.paint_quad(
                            fill(
                                box_at(
                                    m_left,
                                    m_top + layout.slider_y,
                                    minimap::CODE_W + minimap::PAD_LEFT,
                                    layout.slider_h,
                                ),
                                rgba((slider_base << 8) | if light { 0x10 } else { 0x14 }),
                            )
                            .border_widths(px(1.))
                            .border_color(rgba(skin.hairline)),
                        );
                        if layout.total > layout.visible || frac_override.is_some() {
                            let track_x = right - minimap::SCROLLBAR_W;
                            let thumb_w = minimap::SCROLLBAR_W - 2.;
                            w.paint_quad(
                                fill(
                                    box_at(
                                        track_x + 1.,
                                        m_top + layout.thumb_y,
                                        thumb_w,
                                        layout.thumb_h,
                                    ),
                                    rgba((slider_base << 8) | 0x34),
                                )
                                .corner_radii(px(thumb_w * 0.5)),
                            );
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
                            rgb(if w.modifiers().control {
                                skin.accent
                            } else {
                                skin.secondary
                            }),
                        ));
                    }
                    if active && pane && multi_pane {
                        // Crisp 2 px top focus bar in split mode, sitting 10 px clear
                        // above `INSET_Y` (12 px) so gutter digits are never overlapped.
                        w.paint_quad(fill(
                            box_at(
                                f32::from(bounds.left()),
                                f32::from(bounds.top()),
                                f32::from(bounds.size.width),
                                2.,
                            ),
                            rgb(skin.accent),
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
