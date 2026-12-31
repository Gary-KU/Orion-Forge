use super::*;

pub(super) struct Scene {
    pub(super) body: AnyElement,
    pub(super) second: Vec<AnyElement>,
    pub(super) symbols: input::Symbols,
    pub(super) mosaic: panes::Mosaic,
    pub(super) titles: bool,
    pub(super) active_bounds: Bounds<Pixels>,
    pub(super) code_active: bool,
    pub(super) minimap_width: f32,
    pub(super) label: String,
}
impl Workspace {
    pub(super) fn pane_scene(
        &mut self,
        area: (f32, f32, f32),
        motion: (f32, bool),
        skin: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Scene {
        let (rail, room, height) = area;
        let (slide, animating) = motion;
        let root = self
            .split
            .as_ref()
            .filter(|t| !self.layout.maximized && t.valid(self.active, self.tabs.len()));
        let mut mosaic = panes::Mosaic::new(root, self.active, room, height);
        let grouped = self.paint.tab_names.groups.group(self.active).is_some();
        let titles =
            mosaic.reserve_titles(grouped || (self.layout.maximized && self.split.is_some()));
        let slide = if root.is_some() && !self.paint.motion.sliding_split {
            0.
        } else {
            slide
        };
        if root.is_none() {
            self.layout.split_faces = [None, None];
            self.layout.split_zoom_manual = [false, false];
        } else {
            let mut next = [None; 2];
            let mut narrowest = [f32::INFINITY; 2];
            for &(i, b) in &mosaic.panes {
                let w = f32::from(b.size.width);
                if w >= room * 0.85 {
                    continue;
                }
                let editor = matches!(self.tabs.get(i).map(|t| &t.content), Some(Content::Code(_)));
                let role = usize::from(editor);
                if !self.layout.split_zoom_manual[role] && w < narrowest[role] {
                    narrowest[role] = w;
                    next[role] = Some(fonts::fit_split(
                        fonts::pane(&self.prefs.ty, editor),
                        w,
                        editor,
                    ));
                }
            }
            self.layout.split_faces = next;
        }
        let face = self.face(self.active);
        let active_bounds = mosaic
            .panes
            .iter()
            .find(|(i, _)| *i == self.active)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| box_at(0., 0., room.max(0.), height.max(0.)));
        let (mut grid, stamp_width, prefix_width) =
            self.serial_grid(self.active, Panes::extent(active_bounds.size, face));
        let code_active = matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Code(_))
        );
        let (minimap_cols, minimap_width) =
            Panes::minimap_columns(grid.0, face, code_active, self.minimap.hidden);
        grid.0 -= minimap_cols;
        let minimap_pane_h = (f32::from(active_bounds.size.height) - INSET_Y * 2.).max(1.);
        if self.grid != grid {
            self.clear_terminal_selection();
            self.grid = grid;
            self.layout.reveal_layout = true;
        }
        let grids: Vec<_> = mosaic
            .panes
            .iter()
            .map(|&(i, b)| {
                let f = self.face(i);
                let mut g = self.serial_grid(i, Panes::extent(b.size, f)).0;
                let is_code =
                    matches!(self.tabs.get(i).map(|t| &t.content), Some(Content::Code(_)));
                let (mc, _) = Panes::minimap_columns(g.0, f, is_code, self.minimap.hidden);
                g.0 -= mc;
                (i, g)
            })
            .collect();
        if std::mem::take(&mut self.layout.reveal_layout) {
            for &(index, dims) in &grids {
                if let Some(Tab {
                    content: Content::Code(e),
                    ..
                }) = self.tabs.get_mut(index)
                {
                    e.reveal(dims, &self.prefs);
                }
            }
        }
        // A single request per workspace frame, also when scroll and chrome overlap.
        if self.tick_grid(&grids) || animating {
            window.request_animation_frame();
        }
        self.schedule_syntax(cx);
        let mut label = "就绪".to_string();
        let code_grid = self.grid;
        let code_ty = self.prefs.ty;
        let mut minimap = None;
        let frame = match self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            Some(Content::Shell(s)) => {
                s.term.resize(self.grid.0, self.grid.1);
                if let Some(error) = s.term.take_io_error() {
                    self.status = error;
                }
                #[cfg(windows)]
                if s.pull_frame() {
                    self.interaction.link_hover = None;
                }
                #[cfg(not(windows))]
                if s.term.changed() {
                    s.term.update_frame(Rc::make_mut(&mut s.frame));
                }
                label = if s.frame.exited {
                    "进程已退出".into()
                } else if s.term.serial_reconnecting() {
                    "串口重连中".into()
                } else {
                    format!("{} × {}     UTF-8", self.grid.0, self.grid.1)
                };
                s.frame.clone()
            }
            Some(Content::Code(ed)) => {
                ed.doc.set_default_crlf(self.prefs.crlf);
                let (r, c) = ed.doc.cursor();
                label = format!(
                    "UTF-8    {}     行 {}   列 {}    /    {} 行",
                    if ed.doc.uses_crlf() { "CRLF" } else { "LF" },
                    r + 1,
                    c + 1,
                    ed.doc.line_count()
                );
                if let Some(tree) = ed.colors.at(ed.doc.stamp().0) {
                    label.push_str(if tree.is_incremental() {
                        "    Tree-sitter · 增量"
                    } else {
                        "    Tree-sitter"
                    });
                }
                if let Some((page, n)) = ed.doc.page() {
                    let f8 = self.keys.hint("F8");
                    let err_hint = if f8 == "未设置" {
                        String::new()
                    } else {
                        format!("    {f8} 错误")
                    };
                    label = format!(
                        "{} {}/{}  ·  Ctrl PgUp / PgDn    F4 追踪    Ctrl F 查找{err_hint}",
                        if ed.log.following() {
                            "追踪中"
                        } else if ed.log.paused() {
                            "追踪已暂停"
                        } else {
                            "只读块"
                        },
                        page + 1,
                        n
                    );
                }
                ed.sync_folds();
                if minimap_width > 0. {
                    let frac_override = if self.prefs.wrap {
                        ed.wrap_minimap_frac(code_grid, code_ty)
                    } else {
                        None
                    };
                    minimap = Some(Rc::new(ed.minimap_image(
                        &self.minimap.cache,
                        code_grid,
                        minimap_pane_h,
                        self.theme,
                        code_ty,
                        frac_override,
                    )));
                } else {
                    self.minimap.cache.clear();
                }
                Rc::new(ed.frame_with_options(
                    self.grid,
                    self.debugger.lines(ed),
                    skin,
                    &self.prefs,
                ))
            }
            Some(Content::Graph(repo)) => {
                label = format!("Git Graph    ·    {}    ·    只读", repo.caption());
                Rc::new(Frame::default())
            }
            None => Rc::new(Frame::default()),
        };
        let (col, row) = frame.cursor.unwrap_or_default();
        self.origin = text_origin(active_bounds, rail, slide + stamp_width);
        self.origin.y += px(self.glide_offset(self.active));
        if self.prompt.is_none() && !self.interaction.term_search.open {
            self.interaction.ime = box_at(
                f32::from(self.origin.x) + col as f32 * face.cell(),
                f32::from(self.origin.y) + row as f32 * f32::from(face.height),
                face.cell(),
                f32::from(face.height),
            );
        }
        let mut symbols = input::Symbols::new(window);
        let mark = symbols.track(self, self.active, self.origin, self.grid);
        let screen = self.surface(
            frame,
            self.active,
            slide,
            stamp_width,
            prefix_width,
            mark,
            minimap,
            minimap_width,
            titles,
            self.grid,
            cx,
        );
        let active = self.active;
        let second: Vec<_> = mosaic
            .panes
            .iter()
            .copied()
            .filter(|(i, _)| *i != active)
            .map(|(index, bounds)| {
                if let Content::Graph(repo) = &self.tabs[index].content {
                    return pane_at(bounds)
                        .child(self.git_preview(repo, index, cx))
                        .into_any_element();
                }
                let peer_face = self.face(index);
                let (mut peer_grid, stamp_width, prefix_width) =
                    self.serial_grid(index, Panes::extent(bounds.size, peer_face));
                let peer_code = matches!(self.tabs[index].content, Content::Code(_));
                let (peer_map_cols, peer_minimap_width) =
                    Panes::minimap_columns(peer_grid.0, peer_face, peer_code, self.minimap.hidden);
                peer_grid.0 -= peer_map_cols;
                let frame = match &mut self.tabs[index].content {
                    Content::Graph(_) => unreachable!(),
                    Content::Shell(s) => {
                        s.term.resize(peer_grid.0, peer_grid.1);
                        #[cfg(windows)]
                        {
                            if let Some(error) = s.term.take_io_error() {
                                self.status = error;
                            }
                            s.pull_frame();
                        }
                        #[cfg(not(windows))]
                        if s.term.changed() {
                            s.term.update_frame(Rc::make_mut(&mut s.frame));
                        }
                        s.frame.clone()
                    }
                    Content::Code(ed) => {
                        ed.sync_folds();
                        Rc::new(ed.frame_with_options(
                            peer_grid,
                            self.debugger.lines(ed),
                            skin,
                            &self.prefs,
                        ))
                    }
                };
                let mut origin = text_origin(bounds, rail, stamp_width);
                origin.y += px(self.glide_offset(index));
                let mark = symbols.track(self, index, origin, peer_grid);
                pane_at(bounds)
                    .on_drop(self.upload_drop(index, cx))
                    .when_else(mark.is_some(), |d| d.cursor_pointer(), |d| d.cursor_text())
                    .child(self.surface(
                        frame,
                        index,
                        0.,
                        stamp_width,
                        prefix_width,
                        mark,
                        None,
                        peer_minimap_width,
                        titles,
                        peer_grid,
                        cx,
                    ))
                    .children(self.grid_bars(index, peer_grid, peer_minimap_width, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e, w, cx| {
                            if s.visible().contains(&Some(index))
                                && s.prompt.is_none()
                                && s.picker.is_none()
                            {
                                let prev_reveal = s.layout.reveal_layout;
                                s.select(index);
                                // The next render has not yet installed the new active origin.
                                s.origin = origin;
                                s.grid = peer_grid;
                                let toggled_fold = s.click_grid_fold_only(e);
                                if toggled_fold {
                                    s.layout.reveal_layout = prev_reveal;
                                    cx.stop_propagation();
                                    cx.notify();
                                } else {
                                    s.click_grid(e, w, cx);
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e, w, cx| {
                            if s.visible().contains(&Some(index))
                                && s.prompt.is_none()
                                && s.picker.is_none()
                            {
                                s.select(index);
                                s.origin = origin;
                                s.grid = peer_grid;
                                s.context_grid(e, w, cx)
                            }
                        }),
                    )
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::end_edit_drag))
                    .on_scroll_wheel(cx.listener(move |s, e, _, cx| {
                        if s.visible().contains(&Some(index))
                            && s.prompt.is_none()
                            && s.picker.is_none()
                        {
                            s.wheel_grid(index, peer_grid, e, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let body = pane_at(active_bounds)
            .id("active-pane")
            .on_drop(self.upload_drop(active, cx))
            .when(!self.tabs.is_empty(), |d| {
                d.when_else(mark.is_some(), |d| d.cursor_pointer(), |d| d.cursor_text())
            })
            .child(screen)
            .children(self.grid_bars(active, self.grid, minimap_width, cx))
            .children(self.drag_capture_layer(cx))
            .when(
                self.tabs.is_empty()
                    && (self.prompt.is_none() || self.appearance_open())
                    && self.picker.is_none(),
                |d| d.child(self.home(room, height, cx)),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click_grid))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::context_grid))
            .on_mouse_move(cx.listener(Self::drag))
            .when(self.interaction.link_hover.is_some(), |d| {
                d.on_modifiers_changed(cx.listener(|_, _: &ModifiersChangedEvent, _, cx| {
                    cx.notify();
                }))
            })
            .on_hover(cx.listener(|s, hovered: &bool, _, cx| {
                if !*hovered
                    && (s.interaction.gutter_hover.is_some()
                        || s.interaction.pill_hover.is_some()
                        || s.interaction.link_hover.is_some())
                {
                    crate::folding_ui::clear_hover(&mut s.interaction);
                    s.interaction.link_hover = None;
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_edit_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_edit_drag))
            .when(self.picker.is_none() && self.prompt.is_none(), |d| {
                d.on_scroll_wheel(cx.listener(Self::wheel))
            });
        let body = if let Some(Content::Graph(repo)) = self.tabs.get(active).map(|t| &t.content) {
            pane_at(active_bounds)
                .child(self.git_panel(repo, active_bounds.size, cx))
                .into_any_element()
        } else {
            body.into_any_element()
        };
        Scene {
            body,
            second,
            symbols,
            mosaic,
            titles,
            active_bounds,
            code_active,
            minimap_width,
            label,
        }
    }
}
