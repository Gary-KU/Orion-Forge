use super::*;
use crate::icons::icon;
use crate::motion::{GROUP_HEADER, SessionGroup};

// Distinct from HostDrag and ExternalPaths: a favorite cannot reorder an
// OpenSSH alias, connect a session, or initiate a file transfer on drop.
#[derive(Clone)]
struct FavoriteDrag {
    profile: Profile,
    colors: theme::Palette,
}

impl Render for FavoriteDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(30.))
            .max_w(px(210.))
            .rounded(px(crate::view::R_SM))
            .bg(rgb(p.active))
            .border_1()
            .border_color(rgba(p.edge))
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .child(icon("grip", crate::icons::IconSize::Small, p.accent))
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(self.profile.name.clone()),
            )
    }
}

fn clipped(value: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(value)
}

fn draft_group<'a>(prompt: &'a Prompt, saved: &'a Tree) -> Option<&'a str> {
    prompt
        .value
        .split('|')
        .nth(2)
        .map(str::trim)
        .or(saved.target.as_deref())
}

impl Workspace {
    pub(crate) fn profile_matches(&self) -> String {
        format!(
            "侧栏显示 {} / {} 个收藏会话",
            self.saved.matches,
            self.saved.items.len()
        )
    }

    pub(crate) fn profile_group_choices(&self, prompt: &Prompt, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let head = div()
            .flex()
            .items_center()
            .gap_2()
            .text_color(rgb(p.secondary))
            .child("分组")
            .child(clipped(
                draft_group(prompt, &self.saved)
                    .unwrap_or("未分组")
                    .to_owned(),
            ));
        let count = 1 + self.saved.paths.len();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(head)
            .when(count > 1, |d| {
                d.child(
                    uniform_list(
                        "favorite-groups",
                        count,
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            let mut rows = Vec::new();
                            for i in range {
                                let target =
                                    i.checked_sub(1).and_then(|n| s.saved.paths.get(n)).cloned();
                                let active = s
                                    .prompt
                                    .as_ref()
                                    .and_then(|form| draft_group(form, &s.saved))
                                    == target.as_deref();
                                rows.push(
                                    div()
                                        .id(("saved-path", i))
                                        .flex()
                                        .items_center()
                                        .px_2()
                                        .gap_2()
                                        .h(px(26.))
                                        .rounded(px(forge_ui::R_XS))
                                        .cursor_pointer()
                                        .hover(move |d| d.bg(rgb(p.hover)))
                                        .child(icon(
                                            if active { "check" } else { "folder" },
                                            crate::icons::IconSize::Small,
                                            if active { p.accent } else { p.secondary },
                                        ))
                                        .child(clipped(
                                            target.clone().unwrap_or_else(|| "未分组".into()),
                                        ))
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            if let Some(form) = &mut s.prompt
                                                && matches!(form.mode, Mode::AddSftp)
                                            {
                                                // A direct choice replaces only the optional third field.
                                                if let Some((at, _)) =
                                                    form.value.match_indices('|').nth(1)
                                                {
                                                    form.value.truncate(at);
                                                }
                                                s.saved.target.clone_from(&target);
                                                w.focus(&s.focus);
                                                cx.notify();
                                            }
                                        })),
                                );
                            }
                            rows
                        }),
                    )
                    .h(px(count.min(3) as f32 * 26.))
                    .w_full(),
                )
            })
    }

    pub(crate) fn profile_rows(
        &self,
        mut side: Div,
        top: &mut f32,
        h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let tree = &self.saved;
        let filtering = self.drawer_query().is_some()
            && !matches!(
                self.prompt.as_ref().map(|p| &p.mode),
                Some(Mode::FilterProfiles)
            );
        if filtering && tree.matches == 0 {
            return side;
        }
        let folded = tree.folded && !filtering;
        // The drag listener belongs to the whole drawer even when its
        // favorite rows have scrolled out of view.
        side = side.on_drag_move::<FavoriteDrag>(cx.listener(
            |s, e: &DragMoveEvent<FavoriteDrag>, _, cx| s.host_edge_scroll(e.event.position, cx),
        ));
        let show_filter = !folded && !filtering && !tree.query.is_empty();
        let n = if folded { 0 } else { tree.rows.len() };
        let group = SessionGroup::layout(
            self.paint.motion.session_viewport(),
            top,
            h,
            n,
            show_filter,
            2,
        );
        if group.offscreen {
            return side.child(div().flex_none().h(px(group.height)));
        }
        let mut header = div()
            .h(px(GROUP_HEADER))
            .pt(px(7.))
            .pl(px(13.))
            .pr(px(12.))
            .flex()
            .flex_none()
            .items_center()
            .child(
                div()
                    .id("favorite-fold")
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap_1()
                    .h(px(forge_ui::metrics::HIT_CONTROL))
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .when(!filtering, |d| {
                        d.cursor_pointer()
                            .hover(move |d| d.text_color(rgb(p.primary)))
                            .child(self.paint.motion.chevron(
                                !folded,
                                crate::icons::IconSize::Control,
                                p.secondary,
                                |b| matches!(b, crate::motion::Branch::Favorites),
                            ))
                    })
                    .child(if tree.failed {
                        "收藏读取失败"
                    } else {
                        "收藏会话"
                    })
                    .child(
                        div()
                            .font_family(fonts::mono())
                            .ml_1()
                            .child(tree.matches.to_string()),
                    )
                    .map(|button| {
                        self.panel_button(button, false, cx, move |s, _, _, cx| {
                            if filtering {
                                return;
                            }
                            if s.saved.failed {
                                s.load_profiles(cx);
                            } else {
                                s.saved.folded = !s.saved.folded;
                                s.paint
                                    .motion
                                    .disclose(crate::motion::Branch::Favorites, !s.saved.folded);
                            }
                            cx.notify();
                        })
                    }),
            );
        for (i, glyph) in ["plus", "search"].into_iter().enumerate() {
            if filtering && glyph == "search" {
                continue;
            }
            header = header.child(
                div()
                    .id(("favorite-action", i))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(forge_ui::metrics::HIT_CONTROL))
                    .flex_none()
                    .rounded(px(crate::view::R_SM))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon(glyph, crate::icons::IconSize::Control, p.secondary))
                    .map(|button| {
                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                            if s.prompt.is_some() || s.picker.is_some() {
                                return;
                            }
                            w.focus(&s.focus);
                            s.saved.folded = false;
                            if i == 0 {
                                s.act(Action::AddSsh, cx);
                            } else {
                                s.dismiss();
                                s.prompt = Some(Prompt {
                                    mode: Mode::FilterProfiles,
                                    value: s.saved.applied.clone(),
                                });
                            }
                            cx.notify();
                        })
                    }),
            );
        }
        side = side.child(header);
        if folded {
            return side;
        }
        if show_filter {
            side = side.child(
                div()
                    .id("saved-filter")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(h))
                    .mx(px(10.))
                    .px_2()
                    .rounded(px(crate::view::R_SM))
                    .cursor_pointer()
                    .bg(rgba(p.soft))
                    .child(icon("search", crate::icons::IconSize::Small, p.accent))
                    .child(clipped(tree.query.clone()))
                    .child(icon("close", crate::icons::IconSize::Small, p.secondary))
                    .map(|button| {
                        self.panel_button(button, false, cx, |s, _, _, cx| {
                            if let Some(Prompt {
                                mode: Mode::FilterProfiles,
                                value,
                            }) = &mut s.prompt
                            {
                                value.clear();
                            } else {
                                s.saved.set_filter(String::new());
                            }
                            cx.notify();
                        })
                    }),
            );
        }
        let std::ops::Range { start, end } = group.rows;
        let gap = |count| div().flex_none().h(px(h * count as f32));
        if start > 0 {
            side = side.child(gap(start));
        }
        for i in start..end {
            let row = div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(h))
                .mx(px(9.))
                .pr_1()
                .gap_1()
                .rounded(px(crate::view::R_SM))
                .hover(move |d| d.bg(rgb(p.hover)));
            side = side.child(match &tree.rows[i] {
                Row::Group {
                    path,
                    count,
                    closed,
                } => {
                    let name = if path.is_empty() {
                        "未分组"
                    } else {
                        path.rsplit('/').next().unwrap_or(path)
                    };
                    let depth = path.matches('/').count() as f32;
                    let target = (!path.is_empty()).then(|| path.clone());
                    let over = target.clone();
                    let destination = target.clone();
                    let key = path.clone();
                    let opening = *closed;
                    row.id(("favorite-group", i))
                        .pl(px(10. + 12. * depth))
                        .drag_over::<FavoriteDrag>(move |d, drag, _, _| {
                            if drag.profile.group == over {
                                d
                            } else {
                                d.bg(rgba(p.soft)).text_color(rgb(p.accent))
                            }
                        })
                        .on_drop(cx.listener(move |s, drag: &FavoriteDrag, _, cx| {
                            s.move_profile(&drag.profile, destination.as_deref(), cx);
                            cx.stop_propagation();
                        }))
                        .child(
                            div()
                                .id(("saved-folder", i))
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .child(self.paint.motion.chevron(!*closed, crate::icons::IconSize::Control, p.secondary, |b|
                                    matches!(b, crate::motion::Branch::Group(current) if current == path)))
                                .child(icon("folder", crate::icons::IconSize::Control, p.secondary))
                                .child(clipped(name.to_owned()))
                                .child(
                                    div()
                                        .text_size(px(forge_ui::TEXT_CAPTION))
                                        .text_color(rgb(p.secondary))
                                        .child(count.to_string()),
                                )
                                .map(|button| self.panel_button(button,false,cx,move |s, _, _, cx| {
                                    s.saved.toggle(&key);
                                    s.paint.motion.disclose(crate::motion::Branch::Group(key.clone()), opening);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id(("saved-new", i))
                                .size(px(forge_ui::metrics::HIT_CONTROL))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(forge_ui::R_XS))
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.active)))
                                .child(icon("plus", crate::icons::IconSize::Control, p.secondary))
                                .map(|button| self.panel_button(button,false,cx,move |s, _, w, cx| {
                                    if s.prompt.is_some() || s.picker.is_some() {
                                        return;
                                    }
                                    w.focus(&s.focus);
                                    s.dismiss();
                                    s.new_ssh_favorite(target.clone(), cx);
                                    cx.notify();
                                })),
                        )
                }
                Row::Item(index) => {
                    let item = tree.items[*index].clone();
                    let edit = item.clone();
                    let remove_name = item.name.clone();
                    let depth = item
                        .group
                        .as_deref()
                        .map_or(0, |path| path.matches('/').count());
                    row.id(("favorite-item", i))
                        .pl(px(8. + 12. * depth as f32))
                        .pr_1()
                        .gap_1()
                        .group("favorite-item")
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|_, _, _, cx| cx.stop_propagation()),
                        )
                        .when(!tree.moving, |row| {
                            row.on_drag(
                                FavoriteDrag { profile: item.clone(), colors: p },
                                |drag, _, _, cx| cx.new(|_| drag.clone()),
                            )
                        })
                        .child(
                            div()
                                .id(("favorite-grip", i))
                                .flex_none()
                                .w(px(24.))
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_move()
                                .opacity(0.)
                                .group_hover("favorite-item", |s| s.opacity(1.))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(icon("grip", crate::icons::IconSize::Control, p.muted)),
                        )
                        .child(
                            div()
                                .id(("favorite-row", i))
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .child(icon(
                                    if item.sftp { "transfer" } else { "server" },
                                    crate::icons::IconSize::Control,
                                    p.secondary,
                                ))
                                .child(clipped(item.name.clone()))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(forge_ui::TEXT_CAPTION))
                                        .text_color(rgb(p.secondary))
                                        .child(if item.sftp { "SFTP" } else { "SSH" }),
                                )
                                .map(|button| {
                                    self.panel_button(
                                        button,
                                        false,
                                        cx,
                                        move |s, e: &ClickEvent, w, cx| {
                                            if s.prompt.is_some()
                                                || s.picker.is_some()
                                                || s.jobs.operation.is_some()
                                                || s.session_saving()
                                                || !s.hub.accept_connection_click(
                                                    e,
                                                    std::time::Instant::now(),
                                                )
                                            {
                                                return;
                                            }
                                            w.focus(&s.focus);
                                            s.dismiss();
                                            s.connect_profile(&item, cx);
                                            cx.notify();
                                        },
                                    )
                                }),
                        )
                        .when(!edit.sftp && !tree.moving, |d| {
                            d.child(
                                div()
                                    .id(("favorite-edit", i))
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(forge_ui::R_XS))
                                    .cursor_pointer()
                                    .opacity(0.)
                                    .group_hover("favorite-item", |s| s.opacity(1.))
                                    .hover(move |d| d.bg(rgb(p.active)))
                                    .child(icon("pencil", crate::icons::IconSize::Small, p.secondary))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| crate::view::FindHint {
                                            text: "编辑收藏".into(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                    .map(|button| {
                                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                                            w.focus(&s.focus);
                                            s.edit_ssh_favorite(edit.clone(), cx);
                                            cx.stop_propagation();
                                        })
                                    }),
                            )
                        })
                        .when(!tree.moving, |d| {
                            d.child(
                                div()
                                    .id(("favorite-delete", i))
                                    .size(px(forge_ui::metrics::HIT_COMPACT))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(forge_ui::R_XS))
                                    .cursor_pointer()
                                    .opacity(0.)
                                    .group_hover("favorite-item", |s| s.opacity(1.))
                                    .hover(move |d| d.bg(rgb(p.active)))
                                    .child(icon("trash", crate::icons::IconSize::Small, p.error))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| crate::view::FindHint {
                                            text: "移除收藏".into(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                    .map(|button| {
                                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                                            if s.prompt.is_some() || s.picker.is_some() {
                                                return;
                                            }
                                            w.focus(&s.focus);
                                            s.dismiss();
                                            s.prompt = Some(Prompt {
                                                mode: Mode::DeleteProfile,
                                                value: remove_name.clone(),
                                            });
                                            cx.stop_propagation();
                                            cx.notify();
                                        })
                                    }),
                            )
                        })
                }
            });
        }
        side.when(end < n, |d| d.child(gap(n - end)))
    }
}
