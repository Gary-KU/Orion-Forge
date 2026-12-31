//! Git Graph uses the same GPUI text system, palette and focus as other tabs.
use super::*;
use crate::{
    git::{Model, Op, Repo},
    icons::icon,
};
use forge_remote_agent::git::{Change, Commit};
use std::ops::Range;

mod list;
mod patch;

fn label(text: impl Into<SharedString>, ink: u32) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_color(rgb(ink))
        .child(text.into())
}

fn control(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    p: Palette,
    repo: &Rc<Repo>,
    op: Op,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    let repo = repo.clone();
    control_base(id, text, p).on_click(cx.listener(move |s, _, w, cx| {
        cx.stop_propagation();
        w.focus(&s.focus);
        s.git_op(&repo, op.clone(), cx)
    }))
}

fn control_enabled(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    p: Palette,
    repo: &Rc<Repo>,
    op: Op,
    enabled: bool,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    if enabled {
        control(id, text, p, repo, op, cx)
    } else {
        control_disabled(id, text, p)
    }
}

fn control_disabled(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(forge_ui::metrics::HIT_COMPACT))
        .min_w(px(forge_ui::metrics::HIT_COMPACT))
        .rounded(px(R_SM))
        .px(px(forge_ui::SPACE_2))
        .text_size(px(forge_ui::TEXT_META))
        .opacity(0.45)
        .child(label(text, p.muted))
}

fn control_base(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(forge_ui::metrics::HIT_COMPACT))
        .min_w(px(forge_ui::metrics::HIT_COMPACT))
        .rounded(px(R_SM))
        .px(px(forge_ui::SPACE_2))
        .text_size(px(forge_ui::TEXT_META))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(p.hover)))
        .child(label(text, p.primary))
}

fn inspect_control(
    id: &'static str,
    m: &Model,
    p: Palette,
    repo: &Rc<Repo>,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    let (title, action) = if m.inspecting() {
        ("正在核对… 取消", Op::CancelInspect)
    } else {
        ("核对此仓库", Op::InspectLink)
    };
    control(id, title, p, repo, action, cx)
        .flex_none()
        .bg(rgba(p.soft))
        .border_1()
        .border_color(rgba((p.accent << 8) | 0x44))
}

fn status_color(kind: char, p: Palette) -> u32 {
    match kind {
        'A' | '?' => p.ok,
        'M' | 'R' => p.warn,
        'D' | 'U' => p.error,
        _ => p.info,
    }
}

fn split_leaf(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once('/') {
        Some((dir, file)) if !file.is_empty() => (file, (!dir.is_empty()).then_some(dir)),
        _ => (path, None),
    }
}

fn format_change_path(
    path: &str,
    old_path: Option<&str>,
    dir_chars: usize,
) -> (String, Option<String>, String) {
    let dir_budget = dir_chars.max(12);
    match old_path {
        Some(old) => {
            let (new_file, new_dir) = split_leaf(path);
            let (old_file, old_dir) = split_leaf(old);
            let full = format!("{old} → {path}");
            if old_file == new_file {
                let half = (dir_budget.saturating_sub(3) / 2).max(10);
                let dir = format!(
                    "{} → {}",
                    middle_ellipsis(old_dir.unwrap_or("."), half),
                    middle_ellipsis(new_dir.unwrap_or("."), half)
                );
                (new_file.to_owned(), Some(dir), full)
            } else {
                (
                    format!("{old_file} → {new_file}"),
                    new_dir.map(|d| middle_ellipsis(d, dir_budget)),
                    full,
                )
            }
        }
        None => {
            let (file, dir) = split_leaf(path);
            (
                file.to_owned(),
                dir.map(|d| middle_ellipsis(d, dir_budget)),
                path.to_owned(),
            )
        }
    }
}

fn change(
    row: &Change,
    i: usize,
    sha: Option<&str>,
    repo: &Rc<Repo>,
    (dir_chars, row_w): (usize, f32),
    p: Palette,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    let tag = row.status;
    let path = row.path.clone();
    let (file_name, dir_hint, full_tip) =
        format_change_path(&path, row.old_path.as_deref(), dir_chars);
    let repo = repo.clone();
    let ctx_repo = repo.clone();
    let ctx_sha = sha.map(str::to_owned);
    let ctx_path = path.clone();
    let ctx_name = split_leaf(&path).0.to_owned();
    let ctx_deleted = tag == 'D';
    let action = Op::Patch(sha.map(str::to_owned), path);
    let added = row.added.filter(|&n| n > 0);
    let deleted = row.deleted.filter(|&n| n > 0);
    let stats_w =
        if added.is_some() { 38. } else { 0. } + if deleted.is_some() { 34. } else { 0. };
    let name_w = (row_w - 14. - 14. - 12. - stats_w).max(110.);
    let name_chars = ((name_w / 7.2) as usize).max(16);
    let shown_name = middle_ellipsis(&file_name, name_chars);
    let name_col = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(rgb(p.primary))
                .text_size(px(forge_ui::TEXT_META))
                .line_height(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .child(shown_name),
        )
        .when_some(dir_hint, |d, dir| {
            d.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(rgb(p.secondary))
                    .font_family(fonts::mono())
                    .text_size(px(forge_ui::TEXT_CAPTION))
                    .line_height(px(14.))
                    .child(dir),
            )
        });
    div()
        .id((
            if sha.is_some() {
                "git-changed"
            } else {
                "git-worktree"
            },
            i,
        ))
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(36.))
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .px(px(7.))
        .rounded(px(R_SM))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(p.hover)))
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .flex()
                .justify_center()
                .text_size(px(forge_ui::TEXT_META))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(status_color(tag, p)))
                .child(tag.to_string()),
        )
        .child(name_col)
        .when_some(added, |d, n| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .min_w(px(32.))
                    .font_family(fonts::mono())
                    .text_size(px(forge_ui::TEXT_CAPTION))
                    .text_color(rgb(p.ok))
                    .child(format!("+{n}")),
            )
        })
        .when_some(deleted, |d, n| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .min_w(px(28.))
                    .font_family(fonts::mono())
                    .text_size(px(forge_ui::TEXT_CAPTION))
                    .text_color(rgb(p.error))
                    .child(format!("−{n}")),
            )
        })
        .tooltip(move |_, cx| {
            cx.new(|_| explorer::Tip {
                text: full_tip.clone(),
                palette: p,
            })
            .into()
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                w.focus(&s.focus);
                s.open_menu(
                    hub::Menu::GitFile {
                        repo: ctx_repo.clone(),
                        sha: ctx_sha.clone(),
                        path: ctx_path.clone(),
                        name: ctx_name.clone(),
                        deleted: ctx_deleted,
                    },
                    e.position,
                    cx,
                );
            }),
        )
        .on_click(cx.listener(move |s, _, w, cx| {
            w.focus(&s.focus);
            s.git_op(&repo, action.clone(), cx)
        }))
}

impl Workspace {
    pub(crate) fn git_side(&self, list: Div, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let side_w = (self.rail_width() - ICONS - forge_ui::SPACE_2 * 2.).max(184.);
        let mut list = list
            .w_full()
            .min_w_0()
            .px(px(forge_ui::SPACE_2))
            .gap(px(forge_ui::SPACE_1))
            .text_size(px(forge_ui::TEXT_META));
        let Some(repo) = self.panels.git_drawer.as_ref() else {
            return list
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(forge_ui::SPACE_1))
                        .py(px(forge_ui::SPACE_2))
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(p.secondary))
                        .child(self.git_hint()),
                )
                .child(
                    div()
                        .id("git-connect")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .h(px(28.))
                        .px(px(forge_ui::SPACE_2))
                        .bg(rgba(p.soft))
                        .border_1()
                        .border_color(rgba((p.accent << 8) | 0x44))
                        .rounded(px(R_SM))
                        .text_size(px(forge_ui::TEXT_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.primary))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .child("读取当前项目")
                        .map(|button| {
                            self.panel_button(button, false, cx, |s, _, _, cx| {
                                if s.desk().is_some() {
                                    s.open_current_git(cx);
                                } else {
                                    s.show_git_drawer(cx);
                                }
                                cx.notify()
                            })
                        }),
                );
        };
        let side_control = |id: &'static str,
                            text: &str,
                            ink: u32,
                            p: Palette,
                            repo: &Rc<Repo>,
                            op: Op,
                            enabled: bool,
                            cx: &Context<Self>| {
            if !enabled {
                return control_disabled(id, text.to_owned(), p).overflow_hidden();
            }
            let repo = repo.clone();
            let base = div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .h(px(forge_ui::metrics::HIT_COMPACT))
                .min_w(px(forge_ui::metrics::HIT_COMPACT))
                .overflow_hidden()
                .rounded(px(R_SM))
                .px(px(forge_ui::SPACE_2))
                .text_size(px(forge_ui::TEXT_META))
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(p.hover)))
                .child(label(text.to_owned(), ink));
            self.panel_button(base, false, cx, move |s, _, w, cx| {
                cx.stop_propagation();
                w.focus(&s.focus);
                s.git_op(&repo, op.clone(), cx)
            })
        };
        let m = repo.model.borrow();
        let busy = m.busy();
        let (status_label, status_action) = m.status_action(self.active_git().is_some());
        let branch_label = if m.status_error.is_some() {
            "读取失败"
        } else {
            match m.status.as_ref().map(|v| v.branch.trim()) {
                None => "正在读取分支…",
                Some("") => "HEAD",
                Some(b) => b,
            }
        };
        let branch_tip = branch_label.to_owned();
        let caption = repo.caption();
        let show_caption = !caption.trim().is_empty();
        let mut header = div()
            .w_full()
            .min_w_0()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pb(px(forge_ui::SPACE_2))
            .border_b_1()
            .border_color(rgba(p.edge))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .gap(px(6.))
                    .pl(px(forge_ui::SPACE_1))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("git", crate::icons::IconSize::Control, p.accent)),
                    )
                    .child(
                        div()
                            .id("git-side-branch")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .child(
                                label(branch_label.to_owned(), p.primary)
                                    .w_full()
                                    .text_size(px(forge_ui::TEXT_META))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .tooltip(move |_, cx| {
                                cx.new(|_| explorer::Tip {
                                    text: branch_tip.clone(),
                                    palette: p,
                                })
                                .into()
                            }),
                    )
                    .child(
                        side_control(
                            "git-side-refresh",
                            status_label,
                            p.secondary,
                            p,
                            repo,
                            status_action,
                            !busy,
                            cx,
                        )
                        .flex_none()
                        .text_size(px(forge_ui::TEXT_CAPTION)),
                    ),
            );
        if show_caption {
            let caption_tip = caption.clone();
            header = header.child(
                div()
                    .id("git-side-caption")
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .px(px(forge_ui::SPACE_1))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(fonts::mono())
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .text_color(rgb(p.secondary))
                            .child(middle_ellipsis(&caption, ((side_w / 6.8) as usize).max(16))),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| explorer::Tip {
                            text: caption_tip.clone(),
                            palette: p,
                        })
                        .into()
                    }),
            );
        }
        let mut actions = div()
            .w_full()
            .min_w_0()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(forge_ui::SPACE_1))
            .py(px(forge_ui::SPACE_2))
            .border_b_1()
            .border_color(rgba(p.edge))
            .child(
                side_control(
                    "git-card",
                    "打开 Git Graph",
                    p.primary,
                    p,
                    repo,
                    Op::Open,
                    !busy,
                    cx,
                )
                .flex_none()
                .w_full()
                .h(px(28.))
                .rounded(px(R_SM))
                .bg(rgba(p.soft))
                .border_1()
                .border_color(rgba((p.accent << 8) | 0x44))
                .font_weight(FontWeight::MEDIUM),
            );
        if m.blocked {
            actions = actions.child({
                let (title, op) = if m.inspecting() {
                    ("正在核对… 取消", Op::CancelInspect)
                } else {
                    ("核对此仓库", Op::InspectLink)
                };
                side_control("git-side-check", title, p.primary, p, repo, op, true, cx)
                    .flex_none()
                    .w_full()
                    .h(px(28.))
                    .rounded(px(R_SM))
                    .bg(rgba(p.soft))
                    .border_1()
                    .border_color(rgba((p.accent << 8) | 0x44))
            });
        } else if repo.remote() {
            actions = actions.child(
                side_control(
                    "git-untracked",
                    if m.tracked_only {
                        "已跟踪文件 · 加载未跟踪"
                    } else {
                        "含未跟踪 · 仅看已跟踪"
                    },
                    p.secondary,
                    p,
                    repo,
                    Op::IncludeUntracked,
                    !busy,
                    cx,
                )
                .flex_none()
                .w_full()
                .h(px(28.))
                .rounded(px(R_SM))
                .bg(rgb(p.surface))
                .border_1()
                .border_color(rgba(p.edge)),
            );
        }
        list = list.child(header).child(actions);
        if let Some(e) = &m.status_error {
            return list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(forge_ui::SPACE_1))
                    .py(px(forge_ui::SPACE_2))
                    .text_size(px(forge_ui::TEXT_META))
                    .text_color(rgb(p.warn))
                    .child(e.clone()),
            );
        }
        if let Some(status) = &m.status {
            list = list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(forge_ui::SPACE_1))
                    .px(px(forge_ui::SPACE_1))
                    .pt(px(forge_ui::SPACE_2))
                    .pb(px(forge_ui::SPACE_1))
                    .child(
                        label("可见更改", p.secondary)
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(forge_ui::R_XS))
                            .bg(rgba(p.soft))
                            .font_family(fonts::mono())
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .text_color(rgb(p.secondary))
                            .child(status.files.len().to_string()),
                    ),
            );
            if status.files.is_empty() {
                return list.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(forge_ui::SPACE_1))
                        .py(px(forge_ui::SPACE_2))
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(p.secondary))
                        .child("无可显示的变更。已过滤隐藏和受限路径。"),
                );
            }
            // Avoid constructing thousands of elements for a large Android tree.
            // Fill the sidebar viewport so only the virtualized list scrolls (no nested dual scroll).
            let repo = repo.clone();
            let dir_chars = (((side_w - 72.).max(96.)) / 6.5) as usize;
            let dir_chars = dir_chars.clamp(16, 40);
            let target = repo.clone();
            self.panel_list(status.files.len(), move |s, i, _, cx| {
                let path = target
                    .model
                    .borrow()
                    .status
                    .as_ref()
                    .and_then(|v| v.files.get(i))
                    .map(|f| f.path.clone());
                if let Some(path) = path {
                    s.git_op(&target, Op::Patch(None, path), cx);
                }
            });
            list = list.h_full().min_h_0().overflow_hidden().child(
                uniform_list(
                    "git-worktree-list",
                    status.files.len(),
                    cx.processor(move |s, range: Range<usize>, _, cx| {
                        let m = repo.model.borrow();
                        range
                            .filter_map(|i| {
                                Some(s.panel_row(
                                    change(
                                        m.status.as_ref()?.files.get(i)?,
                                        i,
                                        None,
                                        &repo,
                                        (dir_chars, side_w),
                                        p,
                                        cx,
                                    ),
                                    i,
                                    cx,
                                ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .track_scroll(self.panels.keyboard.git.clone())
                .flex_1()
                .min_h_0(),
            );
        }
        list
    }

    pub(crate) fn git_preview(
        &self,
        repo: &Rc<Repo>,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.theme.palette();
        let m = repo.model.borrow();
        let mut d = div()
            .id(("git-peer", index))
            .size_full()
            .overflow_hidden()
            .bg(rgb(p.canvas))
            .text_size(px(13.))
            .text_color(rgb(p.secondary))
            .p_3()
            .cursor_pointer()
            .child(label(format!("Git Graph    ·    {}", repo.caption()), p.primary).mb_3());
        for (c, row) in m.rows.iter().take(32) {
            d = d.child(
                div()
                    .flex()
                    .h(px(36.))
                    .items_center()
                    .child(lanes::graph_row(
                        row,
                        m.layout.columns(),
                        false,
                        false,
                        None,
                        p,
                    ))
                    .child(label(c.subject.clone(), p.secondary)),
            );
        }
        d.on_click(cx.listener(move |s, _, w, cx| {
            if s.visible().contains(&Some(index)) {
                w.focus(&s.focus);
                s.select(index);
                cx.notify();
            }
        }))
    }

    pub(crate) fn git_panel(
        &self,
        g: &Rc<Repo>,
        size: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let m = g.model.borrow();
        let w = f32::from(size.width);
        let h = f32::from(size.height);
        let mut panel = div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(rgb(p.canvas))
            .text_color(rgb(p.primary))
            .text_size(px(13.));
        if m.revoked {
            return panel.child(div().p_4().child(m.error.clone().unwrap_or_default()));
        }
        if let Some(patch) = &m.patch {
            return panel.child(self.git_patch(g, patch, cx));
        }
        let busy = m.busy();
        let compact = w < 600.;
        let mut bar = div()
            .id("git-toolbar")
            .overflow_x_scroll()
            .h(px(36.))
            .flex_none()
            .px(px(forge_ui::SPACE_2))
            .flex()
            .items_center()
            .gap(px(forge_ui::SPACE_1))
            .bg(rgb(p.surface))
            .border_b_1()
            .border_color(rgba(p.edge))
            .child(
                control_enabled(
                    "git-branch",
                    if m.current_branch {
                        "当前分支"
                    } else {
                        "全部引用"
                    },
                    p,
                    g,
                    Op::Branch,
                    !busy,
                    cx,
                )
                .flex_none()
                .bg(rgb(p.active)),
            )
            .child(
                control(
                    "git-search",
                    if m.search.is_empty() {
                        if compact {
                            "搜索"
                        } else {
                            "搜索提交   Ctrl+F"
                        }
                        .to_owned()
                    } else {
                        m.search.clone()
                    },
                    p,
                    g,
                    Op::Filter(false),
                    cx,
                )
                .min_w(px(if compact { 52. } else { 122. }))
                .flex_1()
                .justify_start()
                .bg(rgb(p.canvas)),
            )
            .child(
                control(
                    "git-path",
                    m.path
                        .as_deref()
                        .map_or_else(|| "路径".into(), |path| middle_ellipsis(path, 24)),
                    p,
                    g,
                    Op::Filter(true),
                    cx,
                )
                .flex_none()
                .max_w(px((w * 0.24).max(64.)))
                .bg(rgb(if m.path.is_some() {
                    p.active
                } else {
                    p.surface
                }))
                .when_some(m.path.clone(), |d, full| {
                    d.tooltip(move |_, cx| {
                        cx.new(|_| explorer::Tip {
                            text: full.clone(),
                            palette: p,
                        })
                        .into()
                    })
                }),
            );
        if m.path.is_some() {
            bar = bar.child(control("git-clear", "×", p, g, Op::Path(None), cx).flex_none());
        } else if let Some(path) = &m.file {
            bar = bar.child(
                control(
                    "git-file",
                    "当前文件",
                    p,
                    g,
                    Op::Path(Some(path.clone())),
                    cx,
                )
                .flex_none(),
            );
        }
        if g.has_link() && self.has_git_link(g) {
            bar = bar
                .child(control("git-unlink", "撤销外置授权", p, g, Op::RevokeLink, cx).flex_none());
        }
        panel = panel.child(bar.child(
            control_enabled("git-refresh", "刷新", p, g, Op::Refresh, !busy, cx).flex_none(),
        ));
        if m.blocked {
            panel = panel.child(div().flex().p_2().child(inspect_control(
                "git-check",
                &m,
                p,
                g,
                cx,
            )));
        }
        if let Some(err) = m.problem() {
            panel = panel.child(div().p_2().text_color(rgb(p.warn)).child(err.to_owned()))
        }
        if let Some(msg) = m.empty_message() {
            panel = panel.child(label(msg, p.secondary).p_3().flex_none());
        } else if !m.rows.is_empty() {
            panel = panel.child(self.git_rows(g, &m, w, cx));
        }
        let mut footer = div()
            .flex()
            .h(px(28.))
            .px(px(forge_ui::SPACE_2))
            .flex_none()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(rgba(p.edge))
            .text_size(px(forge_ui::TEXT_META))
            .child(label(m.footer(), p.secondary));
        if let Some((title, action)) = m.page_action() {
            footer = footer.child(control("git-more", title, p, g, action, cx))
        }
        panel = panel.child(footer);
        if let Some(detail) = &m.detail {
            panel = panel.child(self.git_detail(g, detail, w, (h * 0.34).clamp(84., 320.), cx));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::format_change_path;

    #[test]
    fn change_paths_highlight_filename_and_elide_deep_directories() {
        let (name, dir, tip) = format_change_path("Makefile", None, 24);
        assert_eq!(name, "Makefile");
        assert_eq!(dir, None);
        assert_eq!(tip, "Makefile");

        let deep = "drivers/gpu/drm/mediatek/hdmi/mtk_hdmi_phy.c";
        let (name, dir, tip) = format_change_path(deep, None, 20);
        assert_eq!(name, "mtk_hdmi_phy.c");
        assert_eq!(tip, deep);
        let dir = dir.expect("deep path should show directory hint");
        assert!(dir.contains('…'));
        assert!(dir.starts_with("drivers/"));
        assert!(dir.ends_with("hdmi"));

        let (name, dir, tip) = format_change_path(
            "drivers/gpu/drm/new_phy.c",
            Some("drivers/gpu/drm/old_phy.c"),
            24,
        );
        assert_eq!(name, "old_phy.c → new_phy.c");
        assert_eq!(dir.as_deref(), Some("drivers/gpu/drm"));
        assert_eq!(tip, "drivers/gpu/drm/old_phy.c → drivers/gpu/drm/new_phy.c");
    }
}
