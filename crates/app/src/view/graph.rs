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
        .h(px(32.))
        .min_w(px(32.))
        .rounded(px(R_MD))
        .px(px(9.))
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
        .bg(rgb(p.active))
}

fn status_color(kind: char, p: Palette) -> u32 {
    match kind {
        'A' | '?' => p.ok,
        'M' | 'R' => p.warn,
        'D' | 'U' => p.error,
        _ => p.info,
    }
}

fn change(
    row: &Change,
    i: usize,
    sha: Option<&str>,
    repo: &Rc<Repo>,
    p: Palette,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    let tag = row.status;
    let path = row.path.clone();
    let title = match &row.old_path {
        Some(old) => format!("{old} → {path}"),
        None => path.clone(),
    };
    let repo = repo.clone();
    let action = Op::Patch(sha.map(str::to_owned), path);
    div()
        .id((
            if sha.is_some() {
                "git-changed"
            } else {
                "git-worktree"
            },
            i,
        ))
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(34.))
        .w_full()
        .px(px(7.))
        .rounded(px(R_SM))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(p.hover)))
        .child(
            label(tag.to_string(), status_color(tag, p))
                .w(px(14.))
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(label(title, p.primary).flex_1().text_size(px(12.)))
        .when_some(row.added, |d, n| {
            d.child(label(format!("+{n}"), p.ok).flex_none())
        })
        .when_some(row.deleted, |d, n| {
            d.child(label(format!("−{n}"), p.error).flex_none())
        })
        .on_click(cx.listener(move |s, _, w, cx| {
            w.focus(&s.focus);
            s.git_op(&repo, action.clone(), cx)
        }))
}

impl Workspace {
    pub(crate) fn git_side(&self, list: Div, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut list = list.px(px(8.)).gap_1().text_size(px(13.));
        let Some(repo) = self.panels.git_drawer.as_ref() else {
            return list
                .child(
                    div()
                        .p_2()
                        .text_color(rgb(p.secondary))
                        .child(self.git_hint()),
                )
                .child(
                    div()
                        .id("git-connect")
                        .flex()
                        .items_center()
                        .px_2()
                        .h(px(36.))
                        .bg(rgb(p.active))
                        .rounded(px(R_MD))
                        .cursor_pointer()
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
                            p: Palette,
                            repo: &Rc<Repo>,
                            op: Op,
                            cx: &Context<Self>| {
            let repo = repo.clone();
            self.panel_button(
                control_base(id, text.to_owned(), p),
                false,
                cx,
                move |s, _, w, cx| {
                    cx.stop_propagation();
                    w.focus(&s.focus);
                    s.git_op(&repo, op.clone(), cx)
                },
            )
        };
        let m = repo.model.borrow();
        let (status_label, status_action) = m.status_action(self.active_git().is_some());
        let branch = m
            .status
            .as_ref()
            .map_or("正在读取分支…", |v| v.branch.as_str());
        list = list
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(36.))
                    .gap_1()
                    .pl_1()
                    .child(icon("git", crate::icons::IconSize::Control, p.accent))
                    .child(
                        label(
                            if m.status_error.is_some() {
                                "读取失败"
                            } else {
                                branch
                            }
                            .to_owned(),
                            p.primary,
                        )
                        .flex_1(),
                    )
                    .child(side_control(
                        "git-side-refresh",
                        status_label,
                        p,
                        repo,
                        status_action,
                        cx,
                    )),
            )
            .child(label(repo.caption(), p.secondary).text_size(px(11.)).px_1())
            .child(
                side_control("git-card", "打开 Git Graph", p, repo, Op::Open, cx)
                    .my_2()
                    .flex_none()
                    .bg(rgba(p.soft))
                    .h(px(42.))
                    .rounded(px(R_LG)),
            );
        if m.blocked {
            list = list.child({
                let (title, op) = if m.inspecting() {
                    ("正在核对… 取消", Op::CancelInspect)
                } else {
                    ("核对此仓库", Op::InspectLink)
                };
                side_control("git-side-check", title, p, repo, op, cx)
                    .flex_none()
                    .bg(rgb(p.active))
            });
        } else if repo.remote() {
            list = list.child(side_control(
                "git-untracked",
                if m.tracked_only {
                    "已跟踪文件 · 加载未跟踪"
                } else {
                    "含未跟踪 · 仅看已跟踪"
                },
                p,
                repo,
                Op::IncludeUntracked,
                cx,
            ));
        }
        if let Some(e) = &m.status_error {
            return list.child(div().text_color(rgb(p.warn)).p_2().child(e.clone()));
        }
        if let Some(status) = &m.status {
            list = list.child(
                label(format!("可见更改    {}", status.files.len()), p.secondary)
                    .px_1()
                    .py_1()
                    .text_size(px(12.)),
            );
            if status.files.is_empty() {
                return list.child(
                    div()
                        .px_1()
                        .text_color(rgb(p.secondary))
                        .child("无可显示的变更。已过滤隐藏和受限路径。"),
                );
            }
            // Avoid constructing thousands of elements for a large Android tree.
            let repo = repo.clone();
            let visible = status.files.len().min(12);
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
            list = list.child(
                uniform_list(
                    "git-worktree-list",
                    status.files.len(),
                    cx.processor(move |s, range: Range<usize>, _, cx| {
                        let m = repo.model.borrow();
                        range
                            .filter_map(|i| {
                                Some(s.panel_row(
                                    change(m.status.as_ref()?.files.get(i)?, i, None, &repo, p, cx),
                                    i,
                                    cx,
                                ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .track_scroll(self.panels.keyboard.git.clone())
                .h(px(visible as f32 * 34.))
                .flex_none(),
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
                    .child(lanes::graph_row(row, m.layout.columns(), false, false, p))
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
        let compact = w < 600.;
        let mut bar = div()
            .id("git-toolbar")
            .overflow_x_scroll()
            .h(px(40.))
            .flex_none()
            .px_1()
            .flex()
            .items_center()
            .gap_1()
            .bg(rgb(p.surface))
            .child(
                control(
                    "git-branch",
                    if m.current_branch {
                        "当前分支"
                    } else {
                        "全部引用"
                    },
                    p,
                    g,
                    Op::Branch,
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
                    m.path.clone().unwrap_or_else(|| "路径".into()),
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
                })),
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
        if self.has_git_link(g) {
            bar = bar
                .child(control("git-unlink", "撤销外置授权", p, g, Op::RevokeLink, cx).flex_none());
        }
        panel = panel
            .child(bar.child(control("git-refresh", "刷新", p, g, Op::Refresh, cx).flex_none()));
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
            .h(px(32.))
            .px_2()
            .flex_none()
            .items_center()
            .justify_between()
            .text_size(px(12.))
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
