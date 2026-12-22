use super::preferences::{note, row};
use super::*;
use crate::language::index::Op;
use forge_remote::toolchain::Tool;

impl Workspace {
    pub(crate) fn index_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let label = self.index_label()?;
        let p = self.theme.palette();
        Some(
            div()
                .id("project-index")
                .flex_none()
                .rounded_full()
                .px(px(9.))
                .py(px(2.))
                .cursor_pointer()
                .bg(rgb(p.hover))
                .text_color(rgb(p.primary))
                .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                .child(middle_ellipsis(&label, 25))
                .on_click(cx.listener(|s, _, w, cx| {
                    if s.prompt.is_none() && s.picker.is_none() && s.operation.is_none() {
                        w.focus(&s.focus);
                        s.open_appearance(cx);
                        if s.appearance_open() {
                            s.style_choice(Choice::Page(5), cx);
                            s.appearance.search = "代码索引".into();
                        }
                    }
                    cx.stop_propagation();
                })),
        )
    }

    pub(super) fn index_preferences(&self, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let label = |name: &'static str| div().w(px(118.)).flex_none().child(name);
        let Some((desk, root)) = self.desk().and_then(|d| Some((d, d.bound_project()?))) else {
            if let Some(local) = self.local_index_label() {
                return group(p)
                    .child(
                        row(h)
                            .child(label("本地代码索引"))
                            .child(note(p, local))
                            .child(self.chip(
                                6105,
                                "跳转定义 · F12",
                                false,
                                Choice::Index(Op::LocalDefinition),
                                cx,
                            )),
                    )
                    .child(row(h).child(note(
                        p,
                        "从当前文件查询。首次启用外部语言服务时仍需确认项目与程序路径。",
                    )));
            }
            return group(p).child(
                row(h).child(label("远端代码索引")).child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child(
                            "在 SSH 标签按 Ctrl+Shift+E 确认项目后，探测 clangd、ctags 和 jdtls",
                        ),
                ),
            );
        };
        let state = desk.index.for_root(Some(root));
        let catalog = state.and_then(|s| s.catalog.as_ref());
        let status = desk
            .index
            .busy
            .map(str::to_owned)
            .unwrap_or_else(|| match catalog {
                Some(c) => format!("已连接 · Linux {} · {}", c.report.arch, root.host()),
                None => format!("待探测 · {}", root.host()),
            });
        let mut first = row(h)
            .child(label("远端代码索引"))
            .child(note(p, "F12 定义    Ctrl+Shift+O 大纲    Ctrl+T 符号"));
        if desk.index.building() {
            first = first.child(self.chip(6100, "取消索引", false, Choice::Index(Op::Cancel), cx));
        } else if desk.index.busy.is_none() {
            first = first.child(self.chip(
                6101,
                "构建 / 重建模块",
                false,
                Choice::Index(Op::Build),
                cx,
            ));
        }
        let mut agent = row(h)
            .child(label("forge-remote-agent"))
            .child(note(p, status));
        if desk.index.busy.is_none() {
            agent = agent.child(self.chip(6102, "探测工具", false, Choice::Index(Op::Probe), cx));
        }
        let granted = state.is_some_and(|s| s.authorized(&desk.owner()));
        let mut access = row(h).child(label("会话授权")).child(note(
            p,
            if granted {
                "已允许查询 · 切换主机或重新绑定后失效"
            } else {
                "首次查询需确认，仅当前 SSH 项目会话有效"
            },
        ));
        if desk.index.busy.is_none() {
            access = access.child(self.chip(
                6103,
                if granted {
                    "撤销查询"
                } else {
                    "启用查询"
                },
                granted,
                Choice::Index(if granted { Op::Revoke } else { Op::Authorize }),
                cx,
            ));
        }
        let mut group = group(p).child(first).child(access).child(agent);
        if let Some(c) = catalog
            && !c.report.hints.compile_commands
        {
            group = group.child(row(h).child(label("clangd · 缺配置")).child(note(
                p,
                "请在项目根生成 compile_commands.json，或先建模块索引使用 ctags。",
            )));
        }
        for tool in Tool::ALL {
            let id = 6200 + tool as usize * 100;
            let status = catalog.map(|c| c.report.get(tool));
            let custom = state.map(|s| s.paths.entry(tool)).unwrap_or_default();
            let detail = match status.map(|s| &s.found) {
                Some(Ok(f)) => format!("{} · {} · {}", f.source.label(), f.version, f.path),
                Some(Err(e)) => e.clone(),
                None if !custom.is_empty() => custom.to_owned(),
                None if matches!(tool, Tool::Jdtls | Tool::Java) => {
                    "外置 · 仅在服务器上使用".to_owned()
                }
                None => "自动查找 · 未探测".to_owned(),
            };
            let mut line = row(h).child(label(tool.label())).child(note(p, detail));
            if desk.index.busy.is_none() {
                line = line.child(self.chip(
                    id,
                    "路径",
                    !custom.is_empty(),
                    Choice::Index(Op::Path(tool)),
                    cx,
                ));
                if catalog.and_then(|c| c.bundle(tool)).is_some() {
                    line = line.child(self.chip(
                        id + 1,
                        "一键部署",
                        true,
                        Choice::Index(Op::Deploy(tool)),
                        cx,
                    ));
                }
            }
            group = group.child(line);
            if let Some(c) = catalog
                && desk.index.busy.is_none()
            {
                for (n, path) in c.report.hints.for_tool(tool).iter().enumerate() {
                    group = group.child(
                        row(h)
                            .child(label("AOSP 候选"))
                            .child(note(p, path.to_owned()))
                            .child(self.chip(
                                id + 50 + n,
                                "填入路径",
                                false,
                                Choice::Index(Op::Suggest(tool, n)),
                                cx,
                            )),
                    );
                }
            }
            if matches!(tool, Tool::Clangd | Tool::Ctags)
                && let Some(status) = status
            {
                for (n, version) in status.managed.iter().enumerate() {
                    let mut managed = row(h)
                        .child(label("托管版本"))
                        .child(note(p, format!("{}   {version}", tool.name())));
                    if desk.index.busy.is_none() {
                        managed = managed.child(self.chip(
                            id + 2 + n,
                            "卸载",
                            false,
                            Choice::Index(Op::Remove(tool, n)),
                            cx,
                        ));
                    }
                    group = group.child(managed);
                }
            }
        }
        group.child(
            row(h).child(
                div()
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child("仅当前项目会话 · 确认后立即执行，关闭设置不撤销部署与索引操作"),
            ),
        )
    }
}
