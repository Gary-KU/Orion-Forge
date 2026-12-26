//! A directory is installed only after the SFTP worker has validated it.
//! Each visible row captures the same immutable listing and a row index.
use super::*;
use crate::{
    bridge::{GUIDE_LEVELS, TreeRow},
    icons::icon,
};
use std::time::Duration;

pub(crate) struct Tip {
    pub(crate) text: String,
    pub(crate) palette: Palette,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(R_SM))
            .bg(rgb(self.palette.elevated))
            .border_1()
            .border_color(rgba(self.palette.edge))
            .font_family(fonts::mono())
            .text_size(px(11.5))
            .text_color(rgb(self.palette.primary))
            .child(self.text.clone())
    }
}

fn seg_width(label: &str) -> f32 {
    let chars = label.chars().count() as f32;
    chars * 7.2 + 18.
}

/// Split ancestors into `(hidden_prefix, visible_tail)` so the breadcrumb bar
/// stays on one crisp line. The current (last) folder is always kept visible;
/// when the full path overflows `budget_px`, leading/middle ancestors fold into
/// the clickable `…` dropdown while preserving the nearest parents that fit.
type Crumb = (String, String);

fn fold_crumbs(
    ancestors: Vec<Crumb>,
    root_label: &str,
    budget_px: f32,
) -> (Vec<Crumb>, Vec<Crumb>) {
    if ancestors.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let root_w = seg_width(root_label);
    let full_w: f32 = root_w + ancestors.iter().map(|(l, _)| seg_width(l)).sum::<f32>();
    if full_w <= budget_px {
        return (Vec::new(), ancestors);
    }
    let ellipsis_w = 34.;
    let mut used = ellipsis_w;
    let mut split = ancestors.len();
    for (idx, (label, _)) in ancestors.iter().enumerate().rev() {
        let w = seg_width(label);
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

fn icon_btn(
    id: &'static str,
    glyph: &'static str,
    glyph_color: u32,
    tip: &'static str,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(26.))
        .h(px(26.))
        .rounded(px(R_SM))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(p.hover)))
        .child(icon(glyph, crate::icons::IconSize::Small, glyph_color))
        .tooltip(move |_, cx| {
            cx.new(|_| Tip {
                text: tip.into(),
                palette: p,
            })
            .into()
        })
}

const TREE_ROW: f32 = 22.;
const TREE_INDENT: f32 = 13.;
const TREE_PAD: f32 = 10.;

fn tree_guides(row: &TreeRow, p: Palette) -> Div {
    let depth = row.depth.min(GUIDE_LEVELS);
    let mut guides = div().absolute().top_0().left_0().w_full().h_full();
    for column in 0..depth {
        let elbow = column + 1 == depth;
        if elbow || row.rails & (1 << column) != 0 {
            let x = TREE_PAD + 5. + column as f32 * TREE_INDENT;
            guides = guides.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(x))
                    .w(px(1.))
                    .h(px(if elbow && row.last {
                        TREE_ROW / 2.
                    } else {
                        TREE_ROW
                    }))
                    .bg(rgb(p.muted))
                    .opacity(0.50),
            );
            if elbow {
                guides = guides.child(
                    div()
                        .absolute()
                        .top(px(TREE_ROW / 2.))
                        .left(px(x))
                        .h(px(1.))
                        .w(px(TREE_INDENT - 4.))
                        .bg(rgb(p.muted))
                        .opacity(0.58),
                );
            }
        }
    }
    guides
}

impl Workspace {
    pub(super) fn explorer(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let Some(d) = self.desk() else { return div() };
        let in_shell = self.desk_index() == Some(self.active);
        let peer = self.peer_index();
        let mut panel = div().flex().flex_col().min_h_0().flex_1().child(
            div()
                .flex_none()
                .flex()
                .h(px(43.))
                .px_4()
                .gap_2()
                .items_center()
                .child(icon("server", crate::icons::IconSize::Control, p.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .font_family(fonts::mono())
                        .text_size(px(13.))
                        .child(d.host.clone()),
                ),
        );
        // Group 1: View switching (highest frequency).
        if peer.is_some() {
            panel = panel.child(
                self.button(
                    94,
                    if in_shell {
                        "返回代码"
                    } else {
                        "切到终端"
                    }
                    .into(),
                    "Ctrl+Shift+J",
                    Action::SwitchPeer,
                    cx,
                ),
            );
        }
        let Some(folder) = d.folder.clone() else {
            return panel
                .child(
                    div()
                        .flex_none()
                        .mt_1()
                        .pt_1()
                        .border_t_1()
                        .border_color(rgba(p.hairline))
                        .child(self.button(
                            93,
                            "打开远程项目".into(),
                            "Ctrl+Shift+E",
                            Action::OpenRemote,
                            cx,
                        ))
                        .child(self.button(
                            98,
                            "远端开发工具".into(),
                            "Ctrl+Shift+I",
                            Action::DevTools,
                            cx,
                        )),
                )
                .child(
                    div()
                        .mx_4()
                        .mt_3()
                        .pt_3()
                        .border_t_1()
                        .border_color(rgba(p.hairline))
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .text_color(rgb(p.secondary))
                        .child(format!(
                            "打开一个远程目录后，点击文件即可编辑。使用 {} 在代码和当前终端之间切换。",
                            self.keys.hint("Ctrl+Shift+J")
                        )),
                );
        };
        // Group 2: Directory navigation (kept right next to the file list).
        let mut nav_group = div()
            .flex_none()
            .when(peer.is_some(), |d| {
                d.mt_1().pt_1().border_t_1().border_color(rgba(p.hairline))
            })
            .child(self.button(
                93,
                "切换目录".into(),
                "Ctrl+Shift+E",
                Action::OpenRemote,
                cx,
            ));
        if let Some(scope) = &d.scope {
            nav_group = nav_group.child(
                self.button(
                    99,
                    if scope.enabled {
                        "停止跟随 cd"
                    } else {
                        "跟随 cd"
                    }
                    .into(),
                    if scope.enabled { "已启用" } else { "" },
                    Action::Follow,
                    cx,
                ),
            );
        }
        panel = panel.child(nav_group);
        let path = folder.path.clone();
        let display = path
            .strip_prefix('.')
            .map_or_else(|| path.clone(), |p| format!("~{p}"));
        let count = folder.entries.len();
        let copied = self.interaction.copied_path.as_deref() == Some(display.as_str());
        let mut controls = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(34.))
            .px_3()
            .mt_2()
            .border_t_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.secondary))
                            .child("文件"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(p.muted))
                            .child(format!("{count}")),
                    ),
            );
        // Copy full remote path with brief check feedback.
        let copy_value = display.clone();
        controls = controls.child(
            icon_btn(
                "remote-copy-path",
                if copied { "check" } else { "copy" },
                if copied { p.ok } else { p.secondary },
                if copied {
                    "已复制路径"
                } else {
                    "复制当前路径"
                },
                p,
            )
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, _, cx| {
                    let value = copy_value.clone();
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    s.interaction.copied_path = Some(value.clone());
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        Timer::after(Duration::from_millis(1500)).await;
                        let _ = this.update(cx, |s, cx| {
                            if s.interaction.copied_path.as_deref() == Some(value.as_str()) {
                                s.interaction.copied_path = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                })
            }),
        );
        // Quick-add current directory to the Ctags module index (when inside a valid module).
        let indexable = d
            .bound_project()
            .and_then(|root| {
                let rel = path
                    .strip_prefix(root.path())
                    .and_then(|tail| tail.strip_prefix('/'))?;
                crate::language::index::valid_module(rel).then_some(())
            })
            .is_some();
        if indexable {
            controls = controls.child(
                icon_btn(
                    "remote-index-dir",
                    "stack",
                    p.secondary,
                    "索引此目录 (Ctags)",
                    p,
                )
                .map(|button| {
                    self.panel_button(button, false, cx, |s, _, w, cx| {
                        s.interaction.crumb_menu = false;
                        w.focus(&s.focus);
                        s.ask_index(crate::language::index::Op::Build, cx);
                        cx.notify();
                    })
                }),
            );
        }
        // Edit / jump to any directory directly.
        controls = controls.child(
            icon_btn("remote-edit-path", "pencil", p.secondary, "输入路径跳转", p).map(|button| {
                self.panel_button(button, false, cx, |s, _, w, cx| {
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    s.remote_prompt(cx);
                    cx.notify();
                })
            }),
        );
        let at_root = d.scope.as_ref().is_some_and(|s| s.root() == path);
        let parent = path
            .rsplit_once('/')
            .and_then(|(dir, _)| (!dir.is_empty()).then(|| dir.to_owned()))
            .filter(|dir| !(at_root && dir == "."));
        for (id, glyph, tip, dir, authorize_up) in [
            ("remote-up", "up", "返回上级目录", parent, at_root),
            (
                "remote-refresh",
                "refresh",
                "刷新目录",
                Some(path.clone()),
                false,
            ),
        ] {
            let Some(dir) = dir else { continue };
            let listing = folder.clone();
            controls = controls.child(icon_btn(id, glyph, p.secondary, tip, p).map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    let Some(d) = s.desk() else {
                        return;
                    };
                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                        return;
                    }
                    let host = d.host.clone();
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    s.prompt = None;
                    if authorize_up {
                        s.authorize_parent_directory(host, dir.clone(), cx);
                    } else {
                        s.open_directory(host, dir.clone(), cx);
                    }
                })
            }));
        }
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
            let trimmed = path.strip_prefix("./").unwrap_or(&path);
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
        let tip_path = display.clone();
        let mut crumb_row = div()
            .id("remote-path")
            .flex_none()
            .flex()
            .items_center()
            .h(px(28.))
            .mx_3()
            .mb_2()
            .px(px(6.))
            .gap(px(1.))
            .rounded(px(R_SM))
            .bg(rgba((p.elevated << 8) | 0x90))
            .border_1()
            .border_color(rgba(p.hairline))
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
                    .child(display),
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
                            .rounded(px(3.))
                            .cursor_pointer()
                            .when(menu_open, |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                            .when(!menu_open, |d| {
                                d.hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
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
                            .rounded(px(3.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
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
                        .rounded(px(3.))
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
                        })
                        .child(div().min_w_0().truncate().child(label))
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
        panel = panel.child(controls).child(crumb_row);
        if menu_open {
            let mut dropdown = div()
                .id("remote-crumb-menu")
                .flex_none()
                .flex()
                .flex_col()
                .mx_3()
                .mb_2()
                .py_1()
                .max_h(px(220.))
                .overflow_y_scroll()
                .rounded(px(R_SM))
                .bg(rgb(p.elevated))
                .border_1()
                .border_color(rgba(p.edge))
                .font_family(fonts::mono())
                .text_size(px(12.));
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
                        .items_center()
                        .gap(px(6.))
                        .h(px(26.))
                        .pl(px(8. + indent))
                        .pr_2()
                        .cursor_pointer()
                        .text_color(rgb(p.secondary))
                        .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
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
            panel = panel.child(dropdown);
        }
        if count == 0 {
            panel = panel.child(
                div()
                    .flex_1()
                    .px_4()
                    .py_2()
                    .text_color(rgb(p.secondary))
                    .child("没有可见文件"),
            );
        } else {
            let rows = d.tree_rows().expect("directory already selected");
            let visible = rows.len();
            let key = ElementId::NamedInteger(
                format!("remote-entries:{}", folder.path).into(),
                d.owner().as_ptr() as usize as u64,
            );
            let keyboard = rows.clone();
            self.panel_list(visible, move |s, i, w, cx| {
                s.open_tree_row(&keyboard, i, w.modifiers().shift, false, cx)
            });
            let owner_host = d.host.clone();
            panel = panel.child(
                uniform_list(
                    key,
                    visible,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let active = s.tabs.get(s.active).and_then(Tab::remote_file);
                        range
                            .map(|idx| {
                                let row = &rows[idx];
                                let item = row.entry();
                                let path = row.path();
                                let tip = if row.loading {
                                    format!("{path} · 正在读取…")
                                } else {
                                    path.clone()
                                };
                                let group =
                                    row.folder.group_label(row.index).filter(|_| !item.is_dir);
                                let current =
                                    active.is_some_and(|a| a.host == owner_host && a.path == path);
                                let snapshot = rows.clone();
                                let is_dir = item.is_dir;
                                div()
                                    .id(ElementId::Name(path.into()))
                                    .map(|d| s.panel_row(d, idx, cx))
                                    .relative()
                                    .w_full()
                                    .h(px(TREE_ROW))
                                    .pl(px(
                                        TREE_PAD + TREE_INDENT * row.depth.min(GUIDE_LEVELS) as f32
                                    ))
                                    .pr(px(8.))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .cursor_pointer()
                                    .rounded(px(R_SM))
                                    .when(current, |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .child(tree_guides(row, p))
                                    .child(div().w(px(12.)).flex_none().when(is_dir, |d| {
                                        d.child(icon(
                                            if row.expanded { "down" } else { "chevron" },
                                            crate::icons::IconSize::Small,
                                            p.secondary,
                                        ))
                                    }))
                                    .map(|d| {
                                        if is_dir {
                                            d.child(icon(
                                                "folder",
                                                crate::icons::IconSize::Control,
                                                p.folder(),
                                            ))
                                        } else if let Some(badge) =
                                            file_icons::badge_for_name(&item.name)
                                        {
                                            d.child(file_icons::render_badge(badge, 18.))
                                        } else {
                                            d.child(icon(
                                                "file",
                                                crate::icons::IconSize::Control,
                                                p.secondary,
                                            ))
                                        }
                                    })
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .child(item.name.clone()),
                                    )
                                    .when_some(
                                        if row.loading {
                                            Some("读取中…".into())
                                        } else if row.empty {
                                            Some("空目录".into())
                                        } else {
                                            group
                                        },
                                        |d, label| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .max_w(px(54.))
                                                    .truncate()
                                                    .text_size(px(10.))
                                                    .text_color(rgb(p.secondary))
                                                    .child(label),
                                            )
                                        },
                                    )
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| Tip {
                                            text: tip.clone(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                    .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                                        let count = click.click_count();
                                        let new_tab = count == 2;
                                        if count > 2 || (is_dir && new_tab) {
                                            return;
                                        }
                                        if !is_dir {
                                            w.focus(&s.focus);
                                        }
                                        s.prompt = None;
                                        s.open_tree_row(
                                            &snapshot,
                                            idx,
                                            w.modifiers().shift,
                                            new_tab,
                                            cx,
                                        );
                                    }))
                            })
                            .collect()
                    }),
                )
                .track_scroll(self.panels.keyboard.remote.clone())
                .w_full()
                .flex_1()
                .min_h_0(),
            );
        }
        let intel = self
            .tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .is_some_and(|f| forge_remote_agent::intel::supported(&f.path));
        panel.child(
            div()
                .flex_none()
                .py_2()
                .when(intel, |d| {
                    d.child(self.button(
                        101,
                        "远程定义".into(),
                        "Ctrl F12",
                        Action::RemoteIntel(true),
                        cx,
                    ))
                    .child(self.button(
                        102,
                        "远程补全".into(),
                        "Ctrl Alt Space",
                        Action::RemoteIntel(false),
                        cx,
                    ))
                })
                .border_t_1()
                .border_color(rgba(p.hairline))
                .child(self.button(
                    96,
                    "远程搜索".into(),
                    "Ctrl+Shift+F",
                    Action::RemoteSearch,
                    cx,
                ))
                .child(self.button(97, "文件传输".into(), "SFTP", Action::RemoteParent, cx))
                .child(self.button(
                    98,
                    "远端开发工具".into(),
                    "Ctrl+Shift+I",
                    Action::DevTools,
                    cx,
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sample(parts: &[&str]) -> Vec<Crumb> {
        let mut cur = String::new();
        parts
            .iter()
            .map(|p| {
                cur.push('/');
                cur.push_str(p);
                ((*p).to_owned(), cur.clone())
            })
            .collect()
    }

    #[test]
    fn short_path_keeps_every_segment_visible() {
        let items = sample(&["mnt", "proj", "src"]);
        let (hidden, visible) = fold_crumbs(items.clone(), "/", 260.);
        assert!(hidden.is_empty());
        assert_eq!(visible, items);
    }

    #[test]
    fn deep_path_folds_leading_ancestors_and_keeps_current_folder() {
        let items = sample(&[
            "mnt",
            "vd2_hdd30t_raid5",
            "guhuanfa",
            "X1015_NEW",
            "operation",
            "alps",
            "kernel",
            "build",
            "abi",
        ]);
        let (hidden, visible) = fold_crumbs(items.clone(), "/", 220.);
        assert!(!hidden.is_empty());
        assert_eq!(visible.last().unwrap().0, "abi");
        assert_eq!(hidden.len() + visible.len(), items.len());
        assert!(visible.len() >= 2);
    }

    #[test]
    fn huge_single_folder_still_stays_visible() {
        let items = sample(&["mnt", "very_long_directory_name_exceeding_sidebar_width"]);
        let (hidden, visible) = fold_crumbs(items, "/", 140.);
        assert_eq!(hidden.len(), 1);
        assert_eq!(visible.len(), 1);
        assert_eq!(
            visible[0].0,
            "very_long_directory_name_exceeding_sidebar_width"
        );
    }
}
