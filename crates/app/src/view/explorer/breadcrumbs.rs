use super::*;

const CHEVRON_W: f32 = 14.;

pub(super) type Crumb = (String, String);

pub(super) fn seg_width(label: &str) -> f32 {
    let cols = unicode_width::UnicodeWidthStr::width(label) as f32;
    cols * 7.2 + 8.
}

/// Split ancestors into `(hidden_prefix, visible_tail)` so the breadcrumb bar
/// stays on one crisp line. The current (last) folder is always kept visible;
/// when the full path overflows `budget_px`, leading/middle ancestors fold into
/// the clickable `…` dropdown while preserving the nearest parents that fit.
pub(super) fn fold_crumbs(
    ancestors: Vec<Crumb>,
    root_label: &str,
    budget_px: f32,
) -> (Vec<Crumb>, Vec<Crumb>) {
    if ancestors.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let root_w = seg_width(root_label);
    let full_w: f32 = root_w
        + ancestors
            .iter()
            .map(|(l, _)| CHEVRON_W + seg_width(l))
            .sum::<f32>();
    if full_w <= budget_px {
        return (Vec::new(), ancestors);
    }
    let ellipsis_w = 22. + CHEVRON_W;
    let mut used = ellipsis_w;
    let mut split = ancestors.len();
    for (idx, (label, _)) in ancestors.iter().enumerate().rev() {
        let w = seg_width(label) + if idx + 1 == ancestors.len() { 0. } else { CHEVRON_W };
        if idx + 1 == ancestors.len() || used + w <= budget_px {
            used += w;
            split = idx;
        } else {
            break;
        }
    }
    let mut hidden = ancestors;
    let visible = hidden.split_off(split);
    (hidden, visible)
}

impl Workspace {
    pub(super) fn explorer_breadcrumbs(
        &self,
        d: &crate::bridge::Desk,
        folder: &Rc<crate::bridge::Folder>,
        display: &str,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let path = folder.path.as_str();
        let mut ancestors: Vec<Crumb> = Vec::new();
        let root_label = if path.starts_with('/') { "/" } else { "~" };
        if path.starts_with('/') {
            let mut current = String::new();
            for part in path.split('/').skip(1).filter(|p| !p.is_empty()) {
                current.push('/');
                current.push_str(part);
                ancestors.push((part.to_owned(), current.clone()));
            }
        } else if path != "." {
            let trimmed = path.strip_prefix("./").unwrap_or(path);
            let mut current = String::from(".");
            for part in trimmed.split('/').filter(|p| !p.is_empty()) {
                current.push('/');
                current.push_str(part);
                ancestors.push((part.to_owned(), current.clone()));
            }
        }
        let inner_w = (self.rail_width() - ICONS - 36.).max(140.);
        let (hidden_crumbs, visible_crumbs) = fold_crumbs(ancestors, root_label, inner_w);
        let has_hidden = !hidden_crumbs.is_empty();
        let menu_open = self.interaction.crumb_menu && has_hidden;
        let scope_root = d.scope.as_ref().map(|s| s.root().to_owned());
        let host = d.host.clone();
        let tip_path = crate::platform_atlas::append_hint(
            display.to_owned(),
            display,
            self.prefs.platform_hints,
        );
        let mut crumb_row = div()
            .id("remote-path")
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .h(px(26.))
            .px(px(6.))
            .gap(px(1.))
            .rounded(px(R_SM))
            .bg(rgba((p.elevated << 8) | 0x90))
            .border_1()
            .border_color(rgba(p.edge))
            .overflow_hidden()
            .font_family(fonts::mono())
            .text_size(px(12.))
            .text_color(rgb(p.secondary))
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    text: tip_path.clone(),
                    palette: p,
                })
                .into()
            });
        if visible_crumbs.is_empty() {
            crumb_row = crumb_row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.primary))
                    .child(display.to_owned()),
            );
        } else {
            if has_hidden {
                crumb_row = crumb_row
                    .child(
                        div()
                            .id("remote-crumb-more")
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(22.))
                            .h(px(20.))
                            .rounded(px(forge_ui::R_XS))
                            .cursor_pointer()
                            .when(menu_open, |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                            .when(!menu_open, |d| {
                                d.hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                    .active(move |d| d.bg(rgb(p.active)))
                            })
                            .child(icon(
                                "more",
                                crate::icons::IconSize::Small,
                                if menu_open { p.accent } else { p.secondary },
                            ))
                            .tooltip(move |_, cx| {
                                cx.new(|_| Tip {
                                    text: "展开上级目录".into(),
                                    palette: p,
                                })
                                .into()
                            })
                            .map(|button| {
                                self.panel_button(button, false, cx, |s, _, w, cx| {
                                    w.focus(&s.focus);
                                    s.interaction.crumb_menu = !s.interaction.crumb_menu;
                                    cx.notify();
                                })
                            }),
                    )
                    .child(icon("chevron", crate::icons::IconSize::Marker, p.muted));
            } else {
                let root_target = if path.starts_with('/') { "/" } else { "." };
                let root_within = scope_root.as_ref().is_some_and(|root| root == root_target);
                let listing = folder.clone();
                let root_host = host.clone();
                crumb_row = crumb_row
                    .child(
                        div()
                            .id("remote-crumb-root")
                            .flex_none()
                            .px(px(3.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .rounded(px(forge_ui::R_XS))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                            .active(move |d| d.bg(rgb(p.active)))
                            .child(root_label)
                            .map(|button| {
                                self.panel_button(button, false, cx, move |s, _, w, cx| {
                                    let Some(d) = s.desk() else { return };
                                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                        return;
                                    }
                                    s.interaction.crumb_menu = false;
                                    w.focus(&s.focus);
                                    s.prompt = None;
                                    if root_within {
                                        s.open_directory(root_host.clone(), root_target.into(), cx);
                                    } else {
                                        s.authorize_project_ancestor(
                                            root_host.clone(),
                                            root_target.into(),
                                            cx,
                                        );
                                    }
                                })
                            }),
                    )
                    .child(icon("chevron", crate::icons::IconSize::Marker, p.muted));
            }
            let last_idx = visible_crumbs.len() - 1;
            for (i, (label, target)) in visible_crumbs.into_iter().enumerate() {
                let current = target == path || i == last_idx;
                let within = scope_root.as_ref().is_some_and(|root| {
                    target == *root
                        || target
                            .strip_prefix(root)
                            .is_some_and(|tail| tail.starts_with('/'))
                });
                let listing = folder.clone();
                let host = host.clone();
                let target_click = target.clone();
                if i > 0 {
                    crumb_row =
                        crumb_row.child(icon("chevron", crate::icons::IconSize::Marker, p.muted));
                }
                crumb_row = crumb_row.child(
                    div()
                        .id(("remote-crumb", i))
                        .px(px(3.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .rounded(px(forge_ui::R_XS))
                        .when(current, |d| {
                            d.min_w_0()
                                .flex_shrink()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.primary))
                        })
                        .when(!current, |d| {
                            d.flex_none()
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                .active(move |d| d.bg(rgb(p.active)))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .line_height(px(16.))
                                .truncate()
                                .child(label),
                        )
                        .when(!current, |d| {
                            d.map(|button| {
                                self.panel_button(button, false, cx, move |s, _, w, cx| {
                                    let Some(d) = s.desk() else { return };
                                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                        return;
                                    }
                                    s.interaction.crumb_menu = false;
                                    w.focus(&s.focus);
                                    s.prompt = None;
                                    if within {
                                        s.open_directory(host.clone(), target_click.clone(), cx);
                                    } else {
                                        s.authorize_project_ancestor(
                                            host.clone(),
                                            target_click.clone(),
                                            cx,
                                        );
                                    }
                                })
                            })
                        }),
                );
            }
        }
        let mut crumb_wrap = div()
            .relative()
            .flex_none()
            .min_w_0()
            .mx_3()
            .mb(px(4.))
            .child(crumb_row);
        if menu_open {
            let mut dropdown = div()
                .id("remote-crumb-menu")
                .absolute()
                .top(px(30.))
                .left_0()
                .right_0()
                .occlude()
                .flex()
                .flex_col()
                .py_1()
                .max_h(px(220.))
                .overflow_y_scroll()
                .rounded(px(R_LG))
                .bg(rgb(p.elevated))
                .border_1()
                .border_color(rgba(p.edge))
                .shadow_md()
                .font_family(fonts::mono())
                .text_size(px(12.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                );
            // Include root entry at the top of the expanded ancestor list.
            let root_target = if path.starts_with('/') { "/" } else { "." };
            let mut entries = vec![(root_label.to_owned(), root_target.to_owned())];
            entries.extend(hidden_crumbs);
            for (idx, (label, target)) in entries.into_iter().enumerate() {
                let within = scope_root.as_ref().is_some_and(|root| {
                    target == *root
                        || target
                            .strip_prefix(root)
                            .is_some_and(|tail| tail.starts_with('/'))
                });
                let listing = folder.clone();
                let host = host.clone();
                let target_click = target.clone();
                let indent = (idx.min(5) as f32) * 8.;
                dropdown = dropdown.child(
                    div()
                        .id(("remote-crumb-hidden", idx))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .h(px(26.))
                        .mx_1()
                        .pl(px(8. + indent))
                        .pr_2()
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .text_color(rgb(p.secondary))
                        .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                        .active(move |d| d.bg(rgb(p.active)))
                        .child(icon("folder", crate::icons::IconSize::Small, p.muted))
                        .child(div().min_w_0().flex_1().truncate().child(label))
                        .map(|button| {
                            self.panel_button(button, false, cx, move |s, _, w, cx| {
                                let Some(d) = s.desk() else { return };
                                if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                    return;
                                }
                                s.interaction.crumb_menu = false;
                                w.focus(&s.focus);
                                s.prompt = None;
                                if within {
                                    s.open_directory(host.clone(), target_click.clone(), cx);
                                } else {
                                    s.authorize_project_ancestor(
                                        host.clone(),
                                        target_click.clone(),
                                        cx,
                                    );
                                }
                            })
                        }),
                );
            }
            let dismiss_backdrop = anchored()
                .snap_to_window()
                .position(point(px(0.), px(0.)))
                .child(
                    div()
                        .id("remote-crumb-backdrop")
                        .w(px(16384.))
                        .h(px(16384.))
                        .occlude()
                        .on_any_mouse_down(cx.listener(|s, _, _, cx| {
                            s.interaction.crumb_menu = false;
                            cx.stop_propagation();
                            cx.notify();
                        })),
                );
            crumb_wrap = crumb_wrap
                .child(deferred(dismiss_backdrop).with_priority(1))
                .child(deferred(dropdown).with_priority(2));
        }
        crumb_wrap
    }
}
