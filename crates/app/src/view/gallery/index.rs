use super::preferences::{note, row};
use super::*;
use crate::language::index::Op;
use forge_remote::toolchain::Tool;

impl Workspace {
    pub(super) fn index_preferences(&self, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let label = |name: &'static str| div().w(px(132.)).flex_none().child(name);
        let Some((desk, root)) = self.desk().and_then(|d| Some((d, d.bound_project()?))) else {
            return group(p).child(row(p, h, false).child(label("远端代码索引")).child(note(
                p,
                "在 SSH 标签按 Ctrl+Shift+E 确认项目后，探测 clangd、ctags 和 jdtls",
            )));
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
        let mut first = row(p, h, false)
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
        let mut agent = row(p, h, true)
            .child(label("forge-remote-agent"))
            .child(note(p, status));
        if desk.index.busy.is_none() {
            agent = agent.child(self.chip(6102, "探测工具", false, Choice::Index(Op::Probe), cx));
        }
        let mut group = group(p).child(first).child(agent);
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
            let mut line = row(p, h, true)
                .child(label(tool.label()))
                .child(note(p, detail));
            if desk.index.busy.is_none() {
                line = line.child(self.chip(
                    id,
                    "路径",
                    !custom.is_empty(),
                    Choice::Index(Op::Path(tool)),
                    cx,
                ));
                if status.is_some_and(|s| s.found.is_err())
                    && catalog.and_then(|c| c.bundle(tool)).is_some()
                {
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
            if matches!(tool, Tool::Clangd | Tool::Ctags)
                && let Some(status) = status
            {
                for (n, version) in status.managed.iter().enumerate() {
                    let mut managed = row(p, h, true)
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
        group.child(row(p, h, true).child(note(
            p,
            "仅当前项目会话 · 确认后立即执行，关闭设置不撤销部署与索引操作",
        )))
    }
}
