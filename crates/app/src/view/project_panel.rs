use super::*;

impl Workspace {
    pub(super) fn project_panel(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.theme.palette();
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
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(root),
                    )
                    .child(
                        div()
                            .id("tree-refresh")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(32.))
                            .cursor_pointer()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(rgb(skin.secondary))
                            .hover(|s| s.text_color(rgb(skin.primary)))
                            .child(if self.project.tree_busy() {
                                "读取中"
                            } else {
                                "刷新"
                            })
                            .map(|button| {
                                self.panel_button(button, false, cx, |s, _, w, cx| {
                                    w.focus(&s.focus);
                                    if !s.project.tree_busy() {
                                        s.open_project(s.cwd.clone(), cx);
                                    }
                                })
                            }),
                    ),
            )
            .child(self.button(31, "全文搜索".into(), "Ctrl ⇧ F", Action::Search, cx));

        if self.project.rows.is_empty() {
            panel = panel.child(div().flex_1().child(self.header("没有可见文件")));
        } else {
            self.panel_list(self.project.rows.len(), |s, i, _, cx| {
                s.activate_tree(i, cx)
            });
            panel = panel.child(
                uniform_list(
                    "project-rows",
                    self.project.rows.len(),
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let active = s.tabs.get(s.active).and_then(|tab| match &tab.content {
                            Content::Code(ed) => match &ed.origin {
                                Origin::Local(path) => path.strip_prefix(&s.cwd).ok(),
                                _ => None,
                            },
                            _ => None,
                        });
                        let mut items = Vec::new();
                        for i in range {
                            let Some(row) = s.project.rows.get(i) else {
                                break;
                            };
                            let relative = row.entry.relative.clone();
                            let title = relative
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            let current = active == Some(relative.as_path());
                            let tint = if current { skin.accent } else { skin.secondary };
                            let glyph = if s.project.loading(&relative) {
                                crate::icons::icon("clock", crate::icons::IconSize::Control, tint)
                            } else if row.entry.is_dir {
                                s.paint.motion.chevron(row.expanded, crate::icons::IconSize::Control, tint, |b|
                                    matches!(b, crate::motion::Branch::Folder(path) if path == &relative))
                            } else {
                                crate::icons::icon("file", crate::icons::IconSize::Control, tint)
                            };
                            items.push(
                                div()
                                    .id(("project-row", i)).map(|d|s.panel_row(d,i,cx))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .pl(px(14. + 12. * row.depth.min(7) as f32))
                                    .pr_2()
                                    .h(px(32.))
                                    .cursor_pointer()
                                    .when(current, |d| {
                                        d.bg(rgba(skin.soft)).text_color(rgb(skin.accent))
                                    })
                                    .hover(|d| d.bg(rgb(skin.hover)))
                                    .child(glyph)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(title),
                                    )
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
                .track_scroll(self.panels.keyboard.tree.clone()).w_full()
                .flex_1()
                .min_h_0(),
            );
        }
        if matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Code(_))
        ) {
            panel = panel
                .child(self.button(32, "转到定义".into(), "F12", Action::Definition, cx))
                .child(self.button(33, "查找引用".into(), "⇧ F12", Action::References, cx))
                .child(self.button(34, "断点".into(), "F9", Action::Breakpoint, cx))
                .child(self.button(35, "调试".into(), "F5", Action::Debug, cx));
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
                    .rounded_md()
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
        panel = panel.child(self.button(43, "停止调试".into(), "⇧ F5", Action::EndDebug, cx));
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
                            .rounded_md()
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
