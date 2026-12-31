use super::*;

impl Workspace {
    pub(super) fn index_env_card(&self, ctx: &PanelCtx<'_>, cx: &Context<Self>) -> Div {
        let p = ctx.p;
        let desk = ctx.desk;
        let root = ctx.root;
        let catalog = ctx.catalog;
        let check = ctx.check;
        let granted = ctx.granted;
        let idle = ctx.idle;

        // 1. Account and side-by-side agent (action pinned inline with status).
        let summary = check
            .map(|a| format!("{}  ·  Linux {}", desk.host, a.arch))
            .or_else(|| catalog.map(|c| format!("{}  ·  Linux {}", desk.host, c.report.arch)))
            .unwrap_or_else(|| format!("{}  ·  待检查", desk.host));
        let agent_state = match check {
            Some(a) if a.installed.is_some() => ("已部署", p.ok),
            Some(a) if a.can_install() => ("未部署 · 可并排安装", p.warn),
            Some(a) if a.arch != "x86_64" => ("当前架构不支持内置代理", p.error),
            Some(_) => ("暂不可部署", p.error),
            None if catalog.is_some() => ("使用独立安装的代理", p.ok),
            None => ("尚未检查", p.secondary),
        };
        let agent_short_tip = match check {
            Some(a) if let Some(hash) = &a.installed => Some(format!(
                "账号 {} · {}/.local/share/forgeterm/agents/{hash}",
                a.home,
                a.home.trim_end_matches('/')
            )),
            Some(a) if a.can_install() => Some(format!("账号 {} 可并排安装代理，互不影响", a.home)),
            Some(a) if a.arch != "x86_64" => {
                Some(format!("检测到 {}；内置代理仅支持 x86_64", a.arch))
            }
            Some(a) => Some(format!("账号 {} 不满足并排安装条件", a.home)),
            None => None,
        };
        let mut env_row = row(34.)
            .child(div().size(px(6.)).rounded_full().bg(rgb(agent_state.1)))
            .child(
                div()
                    .id("agent-status-detail")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.5))
                    .text_color(rgb(p.secondary))
                    .child(format!("{summary}  ·  {}", agent_state.0))
                    .when_some(agent_short_tip, |d, tip| {
                        d.tooltip(move |_, cx| {
                            cx.new(|_| FindHint {
                                text: tip.clone(),
                                palette: p,
                            })
                            .into()
                        })
                    }),
            );
        if idle {
            env_row = env_row.child(self.chip(
                6102,
                if check.is_some() || catalog.is_some() {
                    "重新检查"
                } else {
                    "检查环境"
                },
                false,
                Choice::Index(Op::Probe),
                cx,
            ));
        }

        // Combined compact Project & Environment card (placed below daily tools).
        let mut s_env = group(p).child(section_title(p, "项目与连接", "悬停路径查看完整信息"));
        if let Some(root) = root {
            let root_path = root.physical().to_owned();
            let root_tip = root_path.clone();
            let mut line = row(34.)
                .child(div().size(px(6.)).rounded_full().bg(rgb(if granted {
                    p.ok
                } else {
                    p.secondary
                })))
                .child(
                    div()
                        .id("project-grant-path")
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_family(fonts::mono())
                        .text_size(px(11.5))
                        .text_color(rgb(p.primary))
                        .child(root_path)
                        .tooltip(move |_, cx| {
                            cx.new(|_| FindHint {
                                text: root_tip.clone(),
                                palette: p,
                            })
                            .into()
                        }),
                );
            if idle {
                line = line.child(self.chip(
                    6103,
                    if granted {
                        "撤销查询"
                    } else {
                        "允许查询…"
                    },
                    granted,
                    Choice::Index(if granted { Op::Revoke } else { Op::Authorize }),
                    cx,
                ));
            }
            s_env = s_env.child(line);
        } else {
            s_env = s_env.child(row(34.).child(preferences::description(
                p,
                format!(
                    "在 SSH 终端 cd 到项目根后按 {} 绑定",
                    self.keys.hint("Ctrl+Shift+E")
                ),
            )));
        }
        s_env.child(
            div()
                .border_t_1()
                .border_color(rgba(p.hairline))
                .child(env_row),
        )
    }
}
