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
        let marked = self.interaction.marked.clone();
        let prompt = self.prompt.is_some() || self.picker.is_some() || self.drawer_focused();
        layer.child(
            canvas(
                move |bounds, w, _| {
                    has_minimap.then(|| {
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
                    })
                },
                move |bounds, minimap_hit, w, cx| {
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
                        let tab_step = 4usize;
                        for (i, line) in frame.lines.iter().enumerate() {
                            let y = top + height * i as f32;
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
                            let mut leading_spaces = 0usize;
                            let mut gutter_cells = 0usize;
                            let mut counting_indent = true;
                            for (ri, run) in line.iter().enumerate() {
                                let width = columns(&run.text, usize::MAX) as f32 * cell;
                                if ri == 0 && !run.text.is_empty() {
                                    // Skip gutter line-number / breakpoint run.
                                    gutter_cells = columns(&run.text, usize::MAX);
                                } else if ri == 1 && run.text == "▎" {
                                    gutter_cells += 1;
                                } else if counting_indent {
                                    for ch in run.text.chars() {
                                        if ch == ' ' {
                                            leading_spaces += 1;
                                        } else if ch == '\t' {
                                            leading_spaces +=
                                                tab_step - (leading_spaces % tab_step);
                                        } else {
                                            counting_indent = false;
                                            break;
                                        }
                                    }
                                }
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
                            if gutter_cells > 0 && leading_spaces > tab_step {
                                let mut guide = tab_step;
                                while guide < leading_spaces {
                                    let gx = left + (gutter_cells + guide) as f32 * cell;
                                    w.paint_quad(fill(box_at(gx, y, 1., height), guide_color));
                                    guide += tab_step;
                                }
                            }
                        }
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
