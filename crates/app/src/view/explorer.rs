//! A directory is installed only after the SFTP worker has validated it.
//! Each visible row captures the same immutable listing and a row index.
use super::*;
use crate::icons::icon;

impl Workspace {
    pub(super) fn explorer(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let Some(d) = self.desk() else { return div() };
        let in_shell = self.desk_index() == Some(self.active);
        let peer = self.peer_index();
        let mut panel = div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .h(px(43.))
                    .px_4()
                    .gap_2()
                    .items_center()
                    .child(icon("server", 16., p.accent))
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
            )
            .child(
                self.button(
                    93,
                    if d.folder.is_some() {
                        "切换目录"
                    } else {
                        "打开远程项目"
                    }
                    .into(),
                    "Ctrl+Shift+E",
                    Action::OpenRemote,
                    cx,
                ),
            )
            .child(self.button(
                98,
                "远端开发工具".into(),
                "Ctrl+Shift+I",
                Action::DevTools,
                cx,
            ));
        if let Some(peer) = peer {
            panel = panel
                .child(
                    self.button(
                        94,
                        if in_shell {
                            "返回代码"
                        } else {
                            "返回终端"
                        }
                        .into(),
                        "Ctrl+Shift+J",
                        Action::SwitchPeer,
                        cx,
                    ),
                )
                .child(
                    self.button(
                        95,
                        if self.visible().contains(&Some(peer)) {
                            "合并视图"
                        } else {
                            "终端与代码并排"
                        }
                        .into(),
                        "",
                        Action::PairPeer,
                        cx,
                    ),
                );
        }
        let Some(folder) = d.folder.clone() else {
            return panel.child(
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
        if let Some(scope) = &d.scope {
            panel = panel.child(
                self.button(
                    98,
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
        let path = folder.path.clone();
        let display = path
            .strip_prefix('.')
            .map_or_else(|| path.clone(), |p| format!("~{p}"));
        let count = folder.entries.len();
        let mut controls = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(34.))
            .px_3()
            .mt_2()
            .border_t_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(format!("文件   {count}")),
            );
        let at_root = d.scope.as_ref().is_some_and(|s| s.root() == path);
        let parent = path
            .rsplit_once('/')
            .and_then(|(dir, _)| (!dir.is_empty()).then(|| dir.to_owned()))
            .filter(|dir| !(at_root && dir == "."));
        for (label, dir, authorize_up) in [
            ("上级", parent, at_root),
            ("刷新", Some(path.clone()), false),
        ] {
            let Some(dir) = dir else { continue };
            let listing = folder.clone();
            controls = controls.child(
                div()
                    .id(label)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .min_w(px(32.))
                    .h(px(32.))
                    .px_2()
                    .rounded(px(R_SM))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(rgb(p.secondary))
                    .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(d) = s.desk() else {
                            return;
                        };
                        if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                            return;
                        }
                        let host = d.host.clone();
                        w.focus(&s.focus);
                        s.prompt = None;
                        if authorize_up {
                            s.authorize_parent_directory(host, dir.clone(), cx);
                        } else {
                            s.open_directory(host, dir.clone(), cx);
                        }
                    })),
            );
        }
        let mut ancestors: Vec<(String, String)> = Vec::new();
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
        let scope_root = d.scope.as_ref().map(|s| s.root().to_owned());
        let host = d.host.clone();
        let mut crumb_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .w_full()
            .whitespace_normal()
            .line_height(px(18.))
            .font_family(fonts::mono())
            .text_size(px(12.))
            .text_color(rgb(p.secondary));
        if ancestors.is_empty() {
            crumb_row = crumb_row.child(display);
        } else {
            crumb_row = crumb_row.child(if path.starts_with('/') { "/" } else { "~" });
            for (i, (label, target)) in ancestors.into_iter().enumerate() {
                let current = target == path;
                let within = scope_root.as_ref().is_some_and(|root| {
                    target == *root
                        || target
                            .strip_prefix(root)
                            .is_some_and(|tail| tail.starts_with('/'))
                });
                let listing = folder.clone();
                let host = host.clone();
                let target_click = target.clone();
                crumb_row = crumb_row.child(
                    div()
                        .id(("remote-crumb", i))
                        .px(px(2.))
                        .rounded(px(3.))
                        .when(current, |d| d.text_color(rgb(p.primary)))
                        .when(!current, |d| {
                            d.cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                        })
                        .child(format!("{label}/"))
                        .when(!current, |d| {
                            d.on_click(cx.listener(move |s, _, w, cx| {
                                let Some(d) = s.desk() else { return };
                                if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                    return;
                                }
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
                            }))
                        }),
                );
            }
        }
        panel = panel.child(controls).child(
            div()
                .id("remote-path")
                .flex_none()
                .mx_3()
                .mb_2()
                .max_h(px(49.))
                .overflow_y_scroll()
                .child(crumb_row),
        );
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
            // Keep the viewport when replacing an immutable listing. Row
            // clicks still carry the exact snapshot to reject stale indices.
            let key = ElementId::NamedInteger(
                format!("remote-entries:{}", folder.path).into(),
                d.owner().as_ptr() as usize as u64,
            );
            panel = panel.child(
                uniform_list(
                    key,
                    count,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let active = s.tabs.get(s.active).and_then(Tab::remote_file);
                        range
                            .map(|idx| {
                                let item = &folder.entries[idx];
                                let current = active.is_some_and(|a| {
                                    a.path.rsplit_once('/')
                                        == Some((folder.path.as_str(), item.name.as_str()))
                                });
                                let listing = folder.clone();
                                div()
                                    .id(("remote-entry", idx))
                                    .w_full()
                                    .h(px(32.))
                                    .px(px(15.))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .when(current, |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .child(icon(
                                        if item.is_dir { "folder" } else { "file" },
                                        16.,
                                        if current { p.accent } else { p.secondary },
                                    ))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(item.name.clone()),
                                    )
                                    .when(item.is_dir, |d| d.child(icon("right", 16., p.muted)))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        w.focus(&s.focus);
                                        s.prompt = None;
                                        s.open_entry_as(&listing, idx, w.modifiers().shift, cx);
                                    }))
                            })
                            .collect()
                    }),
                )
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
                .child(self.button(97, "文件传输".into(), "SFTP", Action::RemoteParent, cx)),
        )
    }
}
