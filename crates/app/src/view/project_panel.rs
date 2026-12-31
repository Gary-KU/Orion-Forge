use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineEntrySlot {
    /// Target directory is visible in `project.rows` (or creating at project root at index 0).
    InTree { index: usize, depth: usize },
    /// Target directory is non-empty and not currently present in `project.rows` (collapsed/missing).
    Pinned,
}

fn inline_entry_slot(project: &crate::project::Project, dir: &std::path::Path) -> InlineEntrySlot {
    if dir.as_os_str().is_empty() {
        return InlineEntrySlot::InTree { index: 0, depth: 0 };
    }
    match project
        .tree_index(dir)
        .and_then(|i| project.rows.get(i).map(|r| (i, r.depth)))
    {
        Some((parent_idx, parent_depth)) => InlineEntrySlot::InTree {
            index: parent_idx + 1,
            depth: parent_depth + 1,
        },
        None => InlineEntrySlot::Pinned,
    }
}

/// Returns the target vertical scroll offset (`<= 0.0`, matching GPUI `ScrollHandle::offset().y`)
/// that keeps `target_idx` visible without resetting the list to `y = 0`.
fn inline_entry_scroll_y(
    target_idx: usize,
    row_h: f32,
    viewport_h: f32,
    current_y: f32,
    total_rows: usize,
) -> f32 {
    if total_rows == 0 || row_h <= 0.0 || viewport_h <= 0.0 {
        return 0.0;
    }
    let content_h = row_h * total_rows as f32;
    let max_scroll = (content_h - viewport_h).max(0.0);
    let min_y = -max_scroll;
    let clamped_current = current_y.clamp(min_y, 0.0);
    let item_top = row_h * target_idx as f32;
    let item_bottom = item_top + row_h;
    let view_top = -clamped_current;
    let view_bottom = view_top + viewport_h;
    if item_top >= view_top && item_bottom <= view_bottom {
        return clamped_current;
    }
    let desired_top = item_top - ((viewport_h - row_h) * 0.5).max(0.0);
    (-desired_top).clamp(min_y, 0.0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InlineScrollSession {
    cwd: PathBuf,
    dir: PathBuf,
    is_dir: bool,
    in_tree: bool,
}

thread_local! {
    static INLINE_SCROLL_SESSIONS: std::cell::RefCell<
        std::collections::HashMap<EntityId, InlineScrollSession>
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

struct InlineScrollTarget {
    index: usize,
    total_rows: usize,
    row_h: f32,
}

fn ensure_inline_entry_scrolled(
    entity_id: EntityId,
    handle: &UniformListScrollHandle,
    session: Option<(InlineScrollSession, Option<InlineScrollTarget>)>,
) {
    INLINE_SCROLL_SESSIONS.with(|sessions| {
        let mut sessions = sessions.borrow_mut();
        let Some((next, target)) = session else {
            sessions.remove(&entity_id);
            return;
        };
        if sessions.get(&entity_id) == Some(&next) {
            return;
        }
        sessions.insert(entity_id, next);
        let Some(InlineScrollTarget {
            index: target_idx,
            total_rows,
            row_h,
        }) = target
        else {
            return;
        };
        if total_rows == 0 {
            return;
        }
        let target_idx = target_idx.min(total_rows - 1);
        let Ok(state) = handle.0.try_borrow() else {
            return;
        };
        let viewport_h = f32::from(state.base_handle.bounds().size.height);
        if viewport_h > 0.0 && row_h > 0.0 {
            let current = state.base_handle.offset();
            let current_y = f32::from(current.y);
            let next_y =
                inline_entry_scroll_y(target_idx, row_h, viewport_h, current_y, total_rows);
            if (next_y - current_y).abs() > 0.5 {
                state.base_handle.set_offset(point(current.x, px(next_y)));
            }
            drop(state);
        } else {
            drop(state);
            handle.scroll_to_item(target_idx, ScrollStrategy::Center);
        }
    });
}

fn inline_target_badge(cwd: &std::path::Path, dir: &std::path::Path) -> String {
    let rel = dir.strip_prefix(cwd).unwrap_or(dir);
    let text = rel.to_string_lossy().replace('\\', "/");
    if text.is_empty() || text == "." {
        inline_dir_label(cwd, dir)
    } else {
        text
    }
}

fn is_inline_entry_error(status: &str) -> bool {
    !status.is_empty()
        && !status.starts_with("正在")
        && !status.starts_with("已创建")
        && !status.starts_with("已折叠")
        && !status.starts_with("已取消")
}

fn inline_dir_label(cwd: &std::path::Path, dir: &std::path::Path) -> String {
    let root = cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cwd.to_string_lossy().replace('\\', "/"));
    if dir.as_os_str().is_empty() {
        root
    } else {
        let sub = dir.to_string_lossy().replace('\\', "/");
        if root.is_empty() {
            sub
        } else {
            format!("{root}/{sub}")
        }
    }
}

fn local_dir_action(
    index: usize,
    rel_for_new: PathBuf,
    title: &str,
    is_dir: bool,
    skin: Palette,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let (id, glyph, tip) = if is_dir {
        (
            ("local-dir-new-folder", index),
            "folder-plus",
            format!("在 {title} 中新建文件夹"),
        )
    } else {
        (
            ("local-dir-new-file", index),
            "file-plus",
            format!("在 {title} 中新建文件"),
        )
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(px(R_XS))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(skin.active)))
        .child(crate::icons::icon(
            glyph,
            crate::icons::IconSize::Marker,
            skin.secondary,
        ))
        .tooltip(move |_, cx| {
            cx.new(|_| explorer::Tip {
                text: tip.clone(),
                palette: skin,
            })
            .into()
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |s, _, w, cx| {
            cx.stop_propagation();
            w.focus(&s.focus);
            s.start_new_local_entry(rel_for_new.clone(), is_dir, cx);
        }))
}

impl Workspace {
    fn local_root_action(&self, is_dir: bool, skin: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let (id, glyph, tip) = if is_dir {
            ("local-new-folder", "folder-plus", "在项目根目录新建文件夹")
        } else {
            ("local-new-file", "file-plus", "在项目根目录新建文件")
        };
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(forge_ui::metrics::HIT_COMPACT))
            .rounded(px(R_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(skin.hover)))
            .child(crate::icons::icon(
                glyph,
                crate::icons::IconSize::Small,
                skin.secondary,
            ))
            .tooltip(move |_, cx| {
                cx.new(|_| explorer::Tip {
                    text: tip.into(),
                    palette: skin,
                })
                .into()
            })
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    w.focus(&s.focus);
                    s.start_new_local_entry(PathBuf::new(), is_dir, cx);
                })
            })
    }

    fn render_inline_entry_row(
        &self,
        entry: (&std::path::Path, bool, &str),
        depth: usize,
        metrics: (f32, f32, f32, f32),
        target_badge: Option<String>,
        skin: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (dir, is_dir, value) = entry;
        let (row_h, indent, text_px, zoom) = metrics;
        let has_error = is_inline_entry_error(&self.status);
        let accent = if has_error { skin.error } else { skin.accent };
        let row_bg = if has_error {
            (skin.error << 8) | 0x16
        } else {
            skin.soft
        };
        let glyph = if is_dir { "folder-plus" } else { "file-plus" };
        let placeholder = if is_dir { "新建文件夹" } else { "新建文件" };
        let multi_dir = value.contains('/');
        let dir_label = inline_dir_label(&self.cwd, dir);
        let tip = if has_error {
            format!("{} · Enter 创建 · Esc 取消", self.status)
        } else if multi_dir {
            format!("在 {dir_label} 创建 · 将自动创建多级目录 · Enter 创建 · Esc 取消")
        } else {
            format!("在 {dir_label} 创建 · Enter 创建 · Esc 取消")
        };

        let marked = self.interaction.marked.clone();
        let empty = value.is_empty() && marked.is_empty();
        let text = if empty {
            placeholder.to_owned()
        } else {
            format!("{value}{marked}")
        };
        let focus = self.focus.clone();
        let entity = cx.entity();
        let input_h = (22. * zoom).round().max(18.);
        let input_px = text_px.max(11.);
        let caret_h = (input_px + 2.).min((input_h - 4.).max(8.));

        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: text.len(),
                    font: font(fonts::ui()),
                    color: rgb(if empty { skin.muted } else { skin.primary }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(text.into(), px(input_px), &[run], None);
                let advance = if empty { px(0.) } else { line.width };
                let inset = (advance + px(2.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let caret_top = bounds.top() + (bounds.size.height - px(caret_h)) * 0.5;
                let caret = Bounds::new(
                    point(x + advance, caret_top),
                    size(px(1.5), px(caret_h)),
                );
                let origin = point(if empty { x + px(1.) } else { x }, bounds.top());
                let paint_h = bounds.size.height.max(px(14.));
                let _ = line.paint(origin, paint_h, window, cx);
                window.paint_quad(fill(caret, rgb(accent)));
                entity.update(cx, |s, _| s.interaction.ime = caret);
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .w_full()
        .h_full();

        div()
            .id("project-inline-new")
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(5.))
            .pl(px(10. + indent * depth.min(7) as f32))
            .pr(px(8.))
            .h(px(row_h))
            .text_size(px(text_px))
            .rounded(px(R_SM))
            .bg(rgba(row_bg))
            .when(target_badge.is_some(), |d| {
                d.border_b_1().border_color(rgba(skin.hairline))
            })
            .child(
                div()
                    .w(px(12.))
                    .h(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .child(
                        div()
                            .w(px(2.))
                            .h(px((row_h * 0.48).round().max(10.)))
                            .rounded_full()
                            .bg(rgb(accent)),
                    ),
            )
            .child(crate::icons::icon(
                glyph,
                crate::icons::IconSize::Control,
                accent,
            ))
            .when_some(target_badge, |d, badge| {
                let badge_h = (input_h - 4.).max(14.);
                d.child(
                    div()
                        .flex_none()
                        .max_w(px((116. * zoom).round().max(72.)))
                        .h(px(badge_h))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .rounded(px(R_XS))
                        .bg(rgb(skin.canvas))
                        .border_1()
                        .border_color(rgba(skin.hairline))
                        .text_size(px((text_px - 2.).max(forge_ui::TEXT_CAPTION)))
                        .text_color(rgb(skin.secondary))
                        .child(
                            div()
                                .min_w_0()
                                .line_height(px(badge_h))
                                .truncate()
                                .child(badge),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(input_h))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .bg(rgb(skin.canvas))
                    .border_1()
                    .border_color(rgb(accent))
                    .rounded(px(R_XS))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(field),
                    ),
            )
            .tooltip(move |_, cx| {
                cx.new(|_| explorer::Tip {
                    text: tip.clone(),
                    palette: skin,
                })
                .into()
            })
    }

    fn inline_entry_hint_bar(
        &self,
        dir: &std::path::Path,
        value: &str,
        skin: Palette,
    ) -> Div {
        let has_error = is_inline_entry_error(&self.status);
        let multi_dir = value.contains('/');
        let dir_label = inline_dir_label(&self.cwd, dir);
        let (bg, border, text_color, message) = if has_error {
            (
                rgba((skin.error << 8) | 0x16),
                rgba((skin.error << 8) | 0x44),
                rgb(skin.error),
                self.status.clone(),
            )
        } else if multi_dir {
            (
                rgba(skin.soft),
                rgba((skin.accent << 8) | 0x38),
                rgb(skin.accent),
                "将自动创建多级目录".to_owned(),
            )
        } else {
            (
                rgba((skin.surface << 8) | 0xff),
                rgba(skin.hairline),
                rgb(skin.secondary),
                dir_label,
            )
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .h(px(22.))
            .px(px(10.))
            .bg(bg)
            .border_t_1()
            .border_color(border)
            .text_size(px(11.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(16.))
                    .truncate()
                    .text_color(text_color)
                    .child(message),
            )
            .child(
                div()
                    .flex_none()
                    .line_height(px(16.))
                    .font_family(fonts::ui())
                    .text_size(px(forge_ui::TEXT_CAPTION))
                    .text_color(rgb(skin.muted))
                    .opacity(0.85)
                    .child("Enter 创建 · Esc 取消"),
            )
    }

    pub(super) fn project_panel(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let busy = self.project.tree_busy();
        let root = self
            .cwd
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .px_4()
                    .h(px(34.))
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(root),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(2.))
                            .child(self.local_root_action(false, skin, cx))
                            .child(self.local_root_action(true, skin, cx))
                            .child(if !busy {
                                div()
                                    .id("tree-refresh")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(skin.hover)))
                                    .child(crate::icons::icon(
                                        "refresh",
                                        crate::icons::IconSize::Small,
                                        skin.secondary,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "刷新".into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                                    .map(|button| {
                                        self.panel_button(button, false, cx, |s, _, w, cx| {
                                            w.focus(&s.focus);
                                            if !s.project.tree_busy() {
                                                s.open_project(s.cwd.clone(), cx);
                                            }
                                        })
                                    })
                            } else {
                                div()
                                    .id("tree-refresh")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .rounded(px(R_SM))
                                    .opacity(0.42)
                                    .child(crate::icons::icon(
                                        "refresh",
                                        crate::icons::IconSize::Small,
                                        skin.muted,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "读取中…".into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                            })
                            .child(if self.project.has_expanded() {
                                div()
                                    .id("local-collapse-all")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(skin.hover)))
                                    .child(crate::icons::icon(
                                        "collapse-all",
                                        crate::icons::IconSize::Small,
                                        skin.secondary,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "全部折叠 (Ctrl+Shift+Alt+E)".into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                                    .map(|button| {
                                        self.panel_button(button, false, cx, |s, _, w, cx| {
                                            w.focus(&s.focus);
                                            s.collapse_all_local(cx);
                                        })
                                    })
                            } else {
                                div()
                                    .id("local-collapse-all")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .rounded(px(R_SM))
                                    .opacity(0.42)
                                    .child(crate::icons::icon(
                                        "collapse-all",
                                        crate::icons::IconSize::Small,
                                        skin.muted,
                                    ))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: "全部折叠（无已展开目录 · Ctrl+Shift+Alt+E）"
                                                .into(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                            }),
                    ),
            )
            .child(self.button(31, "全文搜索".into(), "Ctrl+Shift+F", Action::Search, cx));

        let zoom = self.sidebar_zoom();
        let row_h = (26. * zoom).round();
        let line_h = (22. * zoom).round();
        let indent = 12. * zoom;
        let text_px = (13.0 * zoom).round().max(forge_ui::TEXT_CAPTION);
        let badge_px = (18. * zoom).clamp(14., 26.);
        let inline_new = match self.prompt.as_ref() {
            Some(Prompt {
                mode: Mode::NewLocalEntry { dir, is_dir },
                value,
            }) => Some((dir.clone(), *is_dir, value.clone())),
            _ => None,
        };
        let inline_slot = inline_new
            .as_ref()
            .map(|(dir, _, _)| inline_entry_slot(&self.project, dir));
        let in_tree_slot = match inline_slot {
            Some(InlineEntrySlot::InTree { index, depth }) => Some((index, depth)),
            _ => None,
        };
        let pinned_inline = matches!(inline_slot, Some(InlineEntrySlot::Pinned));
        let total_rows = self.project.rows.len() + usize::from(in_tree_slot.is_some());

        ensure_inline_entry_scrolled(
            cx.entity_id(),
            &self.panels.keyboard.tree,
            inline_new.as_ref().map(|(dir, is_dir, _)| {
                (
                    InlineScrollSession {
                        cwd: self.cwd.clone(),
                        dir: dir.clone(),
                        is_dir: *is_dir,
                        in_tree: in_tree_slot.is_some(),
                    },
                    in_tree_slot.map(|(index, _)| InlineScrollTarget {
                        index,
                        total_rows,
                        row_h,
                    }),
                )
            }),
        );

        if pinned_inline && let Some((dir, is_dir, value)) = inline_new.as_ref() {
            panel = panel.child(self.render_inline_entry_row(
                (dir, *is_dir, value),
                0,
                (row_h, indent, text_px, zoom),
                Some(inline_target_badge(&self.cwd, dir)),
                skin,
                cx,
            ));
        }

        if self.project.rows.is_empty() && in_tree_slot.is_none() {
            panel = panel.child(div().flex_1().child(self.header("没有可见文件")));
        } else {
            self.panel_list(self.project.rows.len(), |s, i, _, cx| {
                s.activate_tree(i, cx)
            });
            panel = panel.child(
                uniform_list(
                    "project-rows",
                    total_rows,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let active = s.tabs.get(s.active).and_then(|tab| match &tab.content {
                            Content::Code(ed) => match &ed.origin {
                                Origin::Local(path) => crate::project::local_rel_path(&s.cwd, path),
                                _ => None,
                            },
                            _ => None,
                        });
                        let inline = s.prompt.as_ref().and_then(|prompt| {
                            let Prompt {
                                mode: Mode::NewLocalEntry { dir, is_dir },
                                value,
                            } = prompt
                            else {
                                return None;
                            };
                            match inline_entry_slot(&s.project, dir) {
                                InlineEntrySlot::InTree { index: at, depth } => {
                                    Some((at, depth, dir.clone(), *is_dir, value.clone()))
                                }
                                InlineEntrySlot::Pinned => None,
                            }
                        });
                        let mut items = Vec::new();
                        for list_i in range {
                            if let Some((at, depth, ref dir, is_dir, ref value)) = inline
                                && list_i == at
                            {
                                items.push(s.render_inline_entry_row(
                                    (dir, is_dir, value),
                                    depth,
                                    (row_h, indent, text_px, zoom),
                                    None,
                                    skin,
                                    cx,
                                ));
                                continue;
                            }
                            let i = match &inline {
                                Some((at, _, _, _, _)) if list_i > *at => list_i - 1,
                                _ => list_i,
                            };
                            let Some(row) = s.project.rows.get(i) else {
                                break;
                            };
                            let relative = row.entry.relative.clone();
                            let full_rel = relative.to_string_lossy().replace('\\', "/");
                            let title = relative
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            let current = active
                                .as_deref()
                                .is_some_and(|a| crate::project::local_rel_eq(a, &relative));
                            let tint = if current { skin.accent } else { skin.secondary };
                            let is_dir = row.entry.is_dir;
                            let loading = s.project.loading(&relative);
                            let empty_dir = is_dir
                                && row.expanded
                                && !loading
                                && s.project
                                    .rows
                                    .get(i + 1)
                                    .is_none_or(|next| next.depth <= row.depth)
                                && !inline
                                    .as_ref()
                                    .is_some_and(|(at, ..)| *at == list_i + 1);
                            let tip_base = if loading {
                                format!("{full_rel} · 正在读取…")
                            } else {
                                full_rel
                            };
                            let tip_path = s.cwd.join(&relative).to_string_lossy().into_owned();
                            let tip = crate::platform_atlas::append_hint(
                                tip_base,
                                &tip_path,
                                s.prefs.platform_hints,
                            );
                            let dir_group = is_dir.then(|| SharedString::from(format!("ldir-{i}")));
                            let dir_ctx = is_dir.then(|| (relative.clone(), title.clone()));
                            let file_ctx = (!is_dir).then(|| {
                                let parent = relative
                                    .parent()
                                    .map(std::path::Path::to_path_buf)
                                    .unwrap_or_default();
                                (relative.clone(), parent, title.clone())
                            });
                            let dir_hover = dir_group.clone().map(|group_name| {
                                // Overlay instead of reserving width; invisible
                                // actions paint no click/tooltip handlers.
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .right(px(4.))
                                    .pl(px(4.))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .bg(rgb(skin.hover))
                                    .invisible()
                                    .group_hover(group_name, |d| d.visible())
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                    )
                                    .child(local_dir_action(
                                        i,
                                        relative.clone(),
                                        &title,
                                        false,
                                        skin,
                                        cx,
                                    ))
                                    .child(local_dir_action(
                                        i,
                                        relative.clone(),
                                        &title,
                                        true,
                                        skin,
                                        cx,
                                    ))
                            });
                            items.push(
                                div()
                                    .id(("project-row", i))
                                    .map(|d| s.panel_row(d, i, cx))
                                    .when_some(dir_group, |d, group_name| d.group(group_name))
                                    .when_some(dir_ctx, |d, (rel, name)| {
                                        d.on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                                cx.stop_propagation();
                                                w.focus(&s.focus);
                                                s.open_menu(
                                                    hub::Menu::LocalFolder {
                                                        relative: rel.clone(),
                                                        name: name.clone(),
                                                    },
                                                    e.position,
                                                    cx,
                                                );
                                            }),
                                        )
                                    })
                                    .when_some(file_ctx, |d, (rel, parent, name)| {
                                        d.on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                                cx.stop_propagation();
                                                w.focus(&s.focus);
                                                s.open_menu(
                                                    hub::Menu::LocalFile {
                                                        relative: rel.clone(),
                                                        parent: parent.clone(),
                                                        name: name.clone(),
                                                    },
                                                    e.position,
                                                    cx,
                                                );
                                            }),
                                        )
                                    })
                                    .flex_none()
                                    .relative()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .pl(px(10. + indent * row.depth.min(7) as f32))
                                    .pr(px(8.))
                                    .h(px(row_h))
                                    .text_size(px(text_px))
                                    .rounded(px(R_SM))
                                    .cursor_pointer()
                                    .when(current, |d| {
                                        d.bg(rgba(skin.soft)).text_color(rgb(skin.accent))
                                    })
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                                    .child(
                                        div()
                                            .w(px(12.))
                                            .h(px(12.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_none()
                                            .when(is_dir, |d| {
                                                d.child(s.paint.motion.chevron(
                                                    row.expanded,
                                                    crate::icons::IconSize::Marker,
                                                    tint,
                                                    |b| matches!(b, crate::motion::Branch::Folder(path) if path == &relative),
                                                ))
                                            }),
                                    )
                                    .map(|d| {
                                        if loading {
                                            d.child(crate::icons::icon(
                                                "clock",
                                                crate::icons::IconSize::Control,
                                                tint,
                                            ))
                                        } else if is_dir {
                                            d.child(crate::icons::icon(
                                                "folder",
                                                crate::icons::IconSize::Control,
                                                skin.folder(),
                                            ))
                                        } else if let Some(badge) =
                                            file_icons::badge_for_palette(&title, skin)
                                        {
                                            d.child(file_icons::render_badge(badge, badge_px))
                                        } else {
                                            d.child(crate::icons::icon(
                                                "file",
                                                crate::icons::IconSize::Control,
                                                tint,
                                            ))
                                        }
                                    })
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .line_height(px(line_h))
                                            .truncate()
                                            .child(title),
                                    )
                                    .when(loading, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .line_height(px(line_h))
                                                .text_size(px(11.))
                                                .text_color(rgb(skin.secondary))
                                                .child("读取中…"),
                                        )
                                    })
                                    .when(empty_dir, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .line_height(px(line_h))
                                                .text_size(px(forge_ui::TEXT_CAPTION))
                                                .text_color(rgb(skin.secondary))
                                                .child("空目录"),
                                        )
                                    })
                                    .when_some(dir_hover, |d, actions| d.child(actions))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| explorer::Tip {
                                            text: tip.clone(),
                                            palette: skin,
                                        })
                                        .into()
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        if s.project
                                            .rows
                                            .get(i)
                                            .is_some_and(|r| r.entry.relative == relative)
                                        {
                                            w.focus(&s.focus);
                                            s.activate_tree(i, cx);
                                        }
                                    })),
                            );
                        }
                        items
                    }),
                )
                .track_scroll(self.panels.keyboard.tree.clone())
                .w_full()
                .flex_1()
                .min_h_0(),
            );
        }
        if let Some((dir, _, value)) = inline_new.as_ref() {
            panel = panel.child(self.inline_entry_hint_bar(dir, value, skin));
        }
        if let Some(Content::Code(ed)) = self.tabs.get(self.active).map(|t| &t.content)
            && matches!(ed.origin, Origin::Local(_))
        {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgba(skin.hairline))
                    .pt_1()
                    .pb_2()
                    .child(self.button(32, "转到定义".into(), "F12", Action::Definition, cx))
                    .child(self.button(33, "查找引用".into(), "Shift+F12", Action::References, cx))
                    .child(self.button(34, "断点".into(), "F9", Action::Breakpoint, cx))
                    .child(self.button(35, "调试".into(), "F5", Action::Debug, cx)),
            );
        }
        panel
    }

    pub(super) fn debug_panel(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
        let paused = self.debugger.paused();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .child(self.header(if paused.is_some() {
                "调试   ·   已暂停"
            } else {
                "调试   ·   运行中"
            }));
        if let Some(location) = self.debugger.description() {
            panel = panel.child(
                div()
                    .mx_2()
                    .px_2()
                    .py_1()
                    .rounded(px(R_SM))
                    .bg(rgb(skin.canvas))
                    .text_color(rgb(skin.error))
                    .text_size(px(12.))
                    .child(location),
            );
        }
        if paused.is_some() {
            panel = panel
                .child(self.button(41, "继续".into(), "F5", Action::Debug, cx))
                .child(self.button(42, "单步跳过".into(), "F10", Action::Step, cx));
        }
        panel = panel.child(self.button(43, "停止调试".into(), "Shift+F5", Action::EndDebug, cx));
        if let Some(pause) = paused {
            for (name, items) in [("局部变量", &pause.variables), ("调用栈", &pause.frames)]
            {
                panel = panel.child(self.header(name));
                if items.is_empty() {
                    panel = panel.child(
                        div()
                            .px_4()
                            .text_color(rgb(skin.secondary))
                            .child("暂不可用"),
                    );
                }
                for item in items {
                    panel = panel.child(
                        div()
                            .mx_2()
                            .px_2()
                            .py_1()
                            .rounded(px(R_SM))
                            .bg(rgb(skin.elevated))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .whitespace_normal()
                            .child(item.clone()),
                    );
                }
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{InlineEntrySlot, inline_entry_scroll_y, inline_entry_slot};
    use std::path::Path;

    #[test]
    fn inline_entry_scroll_y_keeps_visible_row_and_centers_offscreen_row() {
        // Already visible: keep current offset unchanged.
        assert_eq!(inline_entry_scroll_y(12, 26.0, 260.0, -260.0, 100), -260.0);
        // Below viewport: center row instead of resetting to y = 0.
        assert_eq!(inline_entry_scroll_y(50, 26.0, 260.0, 0.0, 100), -1183.0);
        // Above viewport: scroll up and clamp to <= 0.
        assert_eq!(inline_entry_scroll_y(2, 26.0, 260.0, -1000.0, 100), 0.0);
        // Near bottom: clamp to -max_scroll.
        assert_eq!(inline_entry_scroll_y(99, 26.0, 260.0, 0.0, 100), -2340.0);
        // Everything fits in viewport: stays at 0.
        assert_eq!(inline_entry_scroll_y(4, 26.0, 400.0, 0.0, 5), 0.0);
        assert_eq!(inline_entry_scroll_y(0, 26.0, 400.0, 0.0, 0), 0.0);
    }

    #[test]
    fn inline_entry_slot_pins_missing_target_directory() {
        let mut project = crate::project::Project::default();
        project.rows.push(crate::project::Row {
            entry: forge_project::tree::Entry {
                relative: std::path::PathBuf::from("src"),
                is_dir: true,
            },
            depth: 1,
            expanded: true,
        });
        assert_eq!(
            inline_entry_slot(&project, Path::new("")),
            InlineEntrySlot::InTree { index: 0, depth: 0 }
        );
        assert_eq!(
            inline_entry_slot(&project, Path::new("src")),
            InlineEntrySlot::InTree { index: 1, depth: 2 }
        );
        assert_eq!(
            inline_entry_slot(&project, Path::new("collapsed/dir")),
            InlineEntrySlot::Pinned
        );
    }
}
