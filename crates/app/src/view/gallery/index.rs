use super::preferences::{note, row};
use super::*;
use crate::language::index::Op;
use forge_remote::toolchain::Tool;

/// Strip trailing copyright/vendor tails (e.g. `, Copyright (C) ...`) from a
/// tool version banner so the binary path stays legible in the compact detail row.
fn short_version(version: &str) -> &str {
    version
        .split(',')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(version)
}

fn is_tool_ready(tool: Tool, tool_ok: bool, java_ok: bool) -> bool {
    tool_ok && (tool != Tool::Jdtls || java_ok)
}

fn is_indexing_active(state: &crate::language::index::State) -> bool {
    state.building() || state.busy.is_some_and(|b| b.contains("索引"))
}

fn is_tools_error(status: &str) -> bool {
    if status.starts_with('✓') {
        return false;
    }
    const NEEDLES: &[&str] = &[
        "失败",
        "错误",
        "无法",
        "未能",
        "未找到",
        "未收到",
        "未就绪",
        "未写入",
        "未完成",
        "缺少",
        "缺失",
        "拒绝",
        "禁止",
        "已阻止",
        "已失效",
        "已断开",
        "不支持",
        "不可用",
        "无效",
        "不匹配",
        "不完整",
        "超时",
        "仍为空",
    ];
    if NEEDLES.iter().any(|needle| status.contains(needle)) {
        return true;
    }
    let lower = status.to_ascii_lowercase();
    [
        "error",
        "failed",
        "permission denied",
        "not found",
        "timed out",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn indexing_badge(p: Palette) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(R_XS))
        .bg(rgba(p.soft))
        .border_1()
        .border_color(rgba((p.accent << 8) | 0x55))
        .text_size(px(forge_ui::TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(p.accent))
        .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
        .child("索引中…")
}

impl Workspace {
    pub(crate) fn index_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let desk = self.tool_desk_index().and_then(|i| self.tabs[i].desk());
        let remote = desk.is_some();
        let indexing = desk.is_some_and(|d| is_indexing_active(&d.index));
        let label = self
            .index_label()
            .or_else(|| remote.then(|| "远端开发工具".into()))?;
        let p = self.theme.palette();
        Some(
            div()
                .id("project-index")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .px(px(9.))
                .py(px(2.))
                .cursor_pointer()
                .bg(if indexing {
                    rgba(p.soft)
                } else {
                    rgb(p.hover)
                })
                .text_color(rgb(if indexing { p.accent } else { p.primary }))
                .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                .when(indexing, |d| {
                    d.child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                })
                .child(middle_ellipsis(&label, 25))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.prompt.is_none() && s.picker.is_none() && s.jobs.operation.is_none() {
                        w.focus(&s.focus);
                        if remote {
                            s.open_dev_tools(cx);
                        } else {
                            s.open_appearance(cx);
                            if s.appearance_open() {
                                s.style_choice(Choice::Page(5), cx);
                                s.appearance.search = "代码索引".into();
                            }
                        }
                    }
                    cx.stop_propagation();
                })),
        )
    }

    pub(crate) fn dev_tools_panel(&self, room: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let indexing = self
            .tool_desk_index()
            .and_then(|i| self.tabs[i].desk())
            .is_some_and(|d| is_indexing_active(&d.index));
        let title = div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .flex_none()
            .child(crate::icons::icon(
                "sliders",
                crate::icons::IconSize::Control,
                p.accent,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child("远端开发工具"),
                    )
                    .when(indexing, |d| d.child(indexing_badge(p))),
            )
            .child(
                div()
                    .id("tools-dismiss")
                    .flex_none()
                    .cursor_pointer()
                    .p_2()
                    .text_color(rgb(p.secondary))
                    .hover(move |d| d.text_color(rgb(p.accent)))
                    .child("关闭   Esc")
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.dev_tools_open() {
                            s.prompt_key("escape", cx);
                        }
                    })),
            );
        self.appearance.controls.begin(true);
        let content = self.index_preferences(34., cx);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(10.))
            .shadow_md()
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(p.edge))
            .bg(rgb(p.elevated))
            .text_size(px(12.5))
            .text_color(rgb(p.primary))
            .w(px((room - 24.).clamp(240., 640.)))
            .max_h(px((height - 26.).max(100.)))
            .child(title)
            .child(
                div()
                    .id("tools-body")
                    .track_scroll(&self.appearance.controls.scroll)
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .when(!self.status.is_empty(), |d| {
                let note_color = if is_tools_error(&self.status) {
                    p.error
                } else {
                    p.secondary
                };
                d.child(
                    div()
                        .id("tools-note")
                        .max_h(px(44.))
                        .overflow_y_scroll()
                        .px_2()
                        .text_size(px(11.5))
                        .text_color(rgb(note_color))
                        .child(self.status.clone()),
                )
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_center()
            .occlude()
            .bg(rgba(p.modal_scrim()))
            .child(body)
    }

    pub(super) fn index_preferences(&self, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let Some(desk) = self.tool_desk_index().and_then(|i| self.tabs[i].desk()) else {
            if let Some(local) = self.local_index_label() {
                return group(p)
                    .child(
                        row(h)
                            .child(div().w(px(104.)).flex_none().child("本地代码索引"))
                            .child(note(p, local))
                            .child(self.chip(
                                6105,
                                "跳转定义 · F12",
                                false,
                                Choice::Index(Op::LocalDefinition),
                                cx,
                            )),
                    )
                    .child(row(h).child(note(p, "首次启用需确认项目和程序路径")));
            }
            return group(p).child(
                row(h)
                    .child(div().w(px(104.)).flex_none().child("远端开发工具"))
                    .child(note(p, "连接 SSH 后按 Ctrl+Shift+I")),
            );
        };
        let root = desk.bound_project();
        let state = &desk.index;
        let idle = state.busy.is_none()
            && !self.jobs.tool_change
            && !self.is_publishing()
            && self.jobs.operation.is_none();
        let catalog = if root.is_some() {
            state.for_root(root).and_then(|s| s.catalog.as_ref())
        } else {
            state.catalog.as_ref()
        };
        let check = state.agent.as_ref();
        let granted = root.is_some_and(|r| {
            state
                .for_root(Some(r))
                .is_some_and(|s| s.authorized(&desk.owner()))
        });
        let found = |tool: Tool| catalog.is_some_and(|c| c.report.get(tool).found.is_ok());
        let clang_missing = catalog.is_some_and(|c| c.report.get(Tool::Clangd).found.is_err());
        let clang_bundle = catalog.and_then(|c| c.bundle(Tool::Clangd));
        let clang_hints = catalog.map_or(&[][..], |c| c.report.hints.for_tool(Tool::Clangd));
        let agent_missing = check.is_some_and(|a| a.installed.is_none());
        let agent_ready = check.is_some_and(|a| a.installed.is_some());

        let section_title = |title: &'static str, hint: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .pt_2()
                .pb_1()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.primary))
                        .child(title),
                )
                .when(!hint.is_empty(), |d| d.child(note(p, hint)))
        };

        // One explicit next step. Detailed state remains visible below, so a
        // person can tell what is installed, authorized and still missing.
        let (headline, detail, action): (&str, String, Option<(usize, String, Op)>) = if let Some(
            activity,
        ) =
            state.activity()
        {
            (
                "正在执行远端操作",
                format!("{activity}。完成后会自动刷新；可以等待，关闭面板不会中止传输。"),
                state
                    .building()
                    .then(|| (7001, "取消索引".into(), Op::Cancel)),
            )
        } else if agent_missing && check.is_some_and(|a| a.can_install()) {
            (
                "下一步：为当前账号部署配套代理",
                format!(
                    "检测到可并排安装到 {}。不会替换 ~/.local/bin 旧代理、不改 PATH、不影响其他 Linux 账号；部署后还需重新检查。",
                    check.map_or("/home", |a| a.home.as_str())
                ),
                Some((7003, "部署代理…".into(), Op::InstallAgent)),
            )
        } else if check.is_none() {
            (
                "先检查当前 SSH 账号的环境",
                "只读取账号架构、工具版本和项目元数据；不会安装、启动索引或修改远端文件。".into(),
                Some((7002, "检查环境".into(), Op::Probe)),
            )
        } else if agent_missing {
            (
                "当前账号未部署配套代理",
                "内置代理仅支持非 root Linux x86_64。请确认 SSH 登录目录与权限，或部署后重新检查。"
                    .into(),
                Some((7004, "重新检查".into(), Op::Probe)),
            )
        } else if catalog.is_none() {
            (
                "检查当前项目可用的语言工具",
                "尚未取得工具与项目状态，或上次检查失败。请点击检查环境；此操作不会安装工具或启动索引。"
                    .into(),
                Some((7008, "检查环境".into(), Op::Probe)),
            )
        } else if agent_ready && root.is_none() {
            (
                    "下一步：在 SSH 终端确认具体项目",
                    "在终端 cd 到项目根目录（例如 kernel 或 operation/alps），按 Ctrl+Shift+E 选择该目录。授权工具不会自动读取源码。".into(),
                    None,
                )
        } else if root.is_some() && !granted {
            (
                "下一步：允许本次项目会话查询源码",
                "授权只绑定当前 SSH 会话与项目目录；可随时撤销，安装工具本身不包含源码读取权限。"
                    .into(),
                Some((7005, "允许查询…".into(), Op::Authorize)),
            )
        } else if clang_missing && let Some(first) = clang_hints.first() {
            (
                "下一步：复用工程自带的 clangd（免部署）",
                format!(
                    "检测到工程自带 clangd（与编译工具链同版本，免部署）：{first}。点击确认填入路径后再检查环境即可。"
                ),
                Some((7006, "一键复用 clangd…".into(), Op::Suggest(Tool::Clangd, 0))),
            )
        } else if clang_missing
            && let Some(b) = clang_bundle
            && catalog.is_some_and(|c| !c.report.get(Tool::Clangd).managed.contains(&b.version))
        {
            (
                "下一步：部署 C/C++ 语言服务 clangd",
                format!(
                    "将上传并校验离线包 {}（{:.1} MiB），安装到当前账号的托管目录；不会修改原代理或工程文件。",
                    b.version,
                    b.bytes() as f64 / 1048576.
                ),
                Some((7006, "部署 clangd…".into(), Op::Deploy(Tool::Clangd))),
            )
        } else if clang_missing {
            (
                    "C/C++ 尚未找到可用的 clangd",
                    "未检测到工程 prebuilts/clang；可指定远端路径，或放入离线工具包后重新检查。".into(),
                    Some((7007, "重新检查".into(), Op::Probe)),
                )
        } else if found(Tool::Clangd) {
            (
                "就绪 · clangd 可用，按 F12 跳转定义",
                "未生成 compile_commands.json 也可自动推断常见 AOSP 头文件。".into(),
                None,
            )
        } else {
            (
                "工具已检查，请在下方完成部署",
                "语言工具、项目查询和 Ctags 模块索引是三个独立步骤；按各卡片状态操作即可。".into(),
                Some((7008, "重新检查".into(), Op::Probe)),
            )
        };
        let banner_ready = root.is_some()
            && granted
            && found(Tool::Clangd)
            && idle
            && action.is_none()
            && !state.building();
        let banner = if banner_ready {
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py(px(6.))
                .rounded(px(R_MD))
                .bg(rgba(p.soft))
                .border_1()
                .border_color(rgba((p.ok << 8) | 0x44))
                .child(div().size(px(6.)).rounded_full().bg(rgb(p.ok)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.primary))
                        .child("就绪 · clangd 可用，按 F12 跳转定义（支持免编译库推断）"),
                )
        } else {
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py(px(8.))
                .rounded(px(R_MD))
                .bg(rgba(p.soft))
                .border_1()
                .border_color(rgba(p.edge))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.primary))
                                .child(headline),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(rgb(p.secondary))
                                .child(detail),
                        ),
                )
                .when_some(action.filter(|_| idle), |d, (id, label, op)| {
                    d.child(self.chip(id, &label, true, Choice::Index(op), cx))
                })
                .when(state.building(), |d| {
                    d.child(self.chip(
                        7009,
                        "取消",
                        false,
                        Choice::Index(Op::Cancel),
                        cx,
                    ))
                })
        };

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
            Some(a) if a.arch != "x86_64" => Some(format!("检测到 {}；内置代理仅支持 x86_64", a.arch)),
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
        let mut s_env = group(p).child(section_title("项目与连接", "悬停路径查看完整信息"));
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
        s_env = s_env.child(
            div()
                .border_t_1()
                .border_color(rgba(p.hairline))
                .child(env_row),
        );

        // Daily tools first (clangd -> Ctags -> JDT LS).
        let module_hint = root
            .and(desk.folder.as_ref())
            .and_then(|f| f.path.strip_prefix("./"))
            .filter(|p| crate::language::index::valid_module(p))
            .map(str::to_owned)
            .or_else(|| state.last_module());
        let indexing = is_indexing_active(state);
        let mut s3 = group(p).child(section_title("语言工具", "常用操作优先"));
        for tool in [Tool::Clangd, Tool::Ctags, Tool::Jdtls] {
            let title = match tool {
                Tool::Clangd => "C/C++ · clangd",
                Tool::Jdtls => "Java · JDT LS + JDK",
                Tool::Ctags => "符号索引 · Universal Ctags",
                Tool::Java => unreachable!(),
            };
            let id = 6200 + tool as usize * 100;
            let status = catalog.map(|c| c.report.get(tool));
            let custom = state.paths.entry(tool);
            let java_status = (tool == Tool::Jdtls)
                .then(|| catalog.map(|c| c.report.get(Tool::Java)))
                .flatten();
            let java_ok = java_status.is_some_and(|s| s.found.is_ok());
            let java_custom = state.paths.entry(Tool::Java);
            let tool_found = status.is_some_and(|s| s.found.is_ok());
            let deployed = is_tool_ready(tool, tool_found, java_ok);
            let (state_text, state_color, detail, detail_tip) = match status.map(|s| &s.found) {
                Some(Ok(f)) if deployed => (
                    "已可用",
                    p.ok,
                    format!("{}  ·  {}", f.source.label(), short_version(&f.version)),
                    Some(format!(
                        "{}  ·  {}  ·  {}",
                        f.source.label(),
                        f.version,
                        f.path
                    )),
                ),
                Some(Ok(f)) => (
                    "缺少 JDK",
                    p.warn,
                    format!("{}  ·  {}", f.source.label(), short_version(&f.version)),
                    Some(format!(
                        "{}  ·  {}  ·  {}",
                        f.source.label(),
                        f.version,
                        f.path
                    )),
                ),
                Some(Err(e)) => ("未安装或未找到", p.warn, e.clone(), Some(e.clone())),
                None if !custom.is_empty()
                    || (tool == Tool::Jdtls && !java_custom.is_empty()) =>
                {
                    let detail = if !custom.is_empty() {
                        format!("自定义路径：{custom}")
                    } else {
                        format!("JDK 自定义路径：{java_custom}")
                    };
                    ("等待重新检查", p.secondary, detail.clone(), Some(detail))
                }
                None => (
                    "未检查",
                    p.secondary,
                    "点击「检查环境」后显示版本与来源".into(),
                    None,
                ),
            };
            let mut card = div()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(rgba(p.hairline))
                .child(
                    row(30.)
                        .child(div().size(px(6.)).rounded_full().bg(rgb(state_color)))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.primary))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(state_color))
                                .child(state_text),
                        )
                        .when(tool == Tool::Ctags && indexing, |d| {
                            d.child(indexing_badge(p))
                        }),
                );
            // Keep the semantic-clarity text on separate compact rows.
            let mut detail_el = div()
                .id(("tool-detail", id))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child(detail);
            if let Some(tip) = detail_tip {
                detail_el = detail_el.tooltip(move |_, cx| {
                    cx.new(|_| FindHint {
                        text: tip.clone(),
                        palette: p,
                    })
                    .into()
                });
            }
            let mut actions = row(36.).child(detail_el);
            if idle && root.is_some() {
                actions = actions.child(self.chip(
                    id,
                    if custom.is_empty() {
                        "指定路径…"
                    } else {
                        "更换路径…"
                    },
                    !custom.is_empty(),
                    Choice::Index(Op::Path(tool)),
                    cx,
                ));
            }
            if tool == Tool::Jdtls {
                let java_missing = java_status.is_some_and(|s| s.found.is_err());
                let (java_text, java_tip) = match java_status.map(|s| &s.found) {
                    Some(Ok(f)) => (
                        format!(
                            "JDK：{}  ·  {}  ·  {}",
                            f.source.label(),
                            short_version(&f.version),
                            f.path
                        ),
                        Some(format!(
                            "JDK：{}  ·  {}  ·  {}",
                            f.source.label(),
                            f.version,
                            f.path
                        )),
                    ),
                    Some(Err(e)) => (format!("JDK：{e}"), Some(format!("JDK：{e}"))),
                    None if !java_custom.is_empty() => (
                        format!("JDK：自定义路径 {java_custom}"),
                        Some(format!("JDK：自定义路径 {java_custom}")),
                    ),
                    None => ("JDK：随 JDT LS 一起部署".into(), None),
                };
                let mut java_el = div()
                    .id("tool-detail-java")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(rgb(if java_missing { p.warn } else { p.secondary }))
                    .child(java_text);
                if let Some(tip) = java_tip {
                    java_el = java_el.tooltip(move |_, cx| {
                        cx.new(|_| FindHint {
                            text: tip.clone(),
                            palette: p,
                        })
                        .into()
                    });
                }
                card = card.child(row(32.).child(java_el).when(idle && root.is_some(), |d| {
                    d.child(self.chip(
                        6390,
                        "JDK 路径…",
                        !java_custom.is_empty(),
                        Choice::Index(Op::Path(Tool::Java)),
                        cx,
                    ))
                }));
            }
            if idle
                && root.is_some()
                && !deployed
                && let Some(c) = catalog
            {
                match c.bundle(tool) {
                    Some(b) if !c.report.get(tool).managed.contains(&b.version) => {
                        actions = actions.child(self.chip(
                            id + 1,
                            &format!("部署 {:.1} MiB", b.bytes() as f64 / 1048576.),
                            true,
                            Choice::Index(Op::Deploy(tool)),
                            cx,
                        ));
                    }
                    None if tool == Tool::Clangd
                        && !c.report.hints.for_tool(Tool::Clangd).is_empty() =>
                    {
                        actions = actions.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.accent))
                                .child("免部署 · 工程自带"),
                        );
                    }
                    None => {
                        actions = actions.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.warn))
                                .child("无匹配离线包"),
                        );
                    }
                    _ => {}
                }
                if tool == Tool::Clangd {
                    actions = actions.child(self.chip(
                        id + 30,
                        "导入 zip…",
                        false,
                        Choice::Index(Op::ImportClangdZip),
                        cx,
                    ));
                }
                if tool == Tool::Jdtls {
                    actions = actions.child(self.chip(
                        id + 31,
                        "导入包…",
                        false,
                        Choice::Index(Op::ImportJdtlsKit),
                        cx,
                    ));
                }
            }
            card = card.child(actions);
            if tool == Tool::Clangd
                && !deployed
                && let Some(c) = catalog
                && root.is_some()
                && c.report.hints.for_tool(Tool::Clangd).is_empty()
            {
                let deploy_hint = match c.bundle(Tool::Clangd) {
                    Some(b) => format!(
                        "未检测到工程 prebuilts/clang；可点「部署 {:.1} MiB」安装离线包，或用「指定路径…」接入远端 clangd。",
                        b.bytes() as f64 / 1048576.
                    ),
                    None => {
                        "未检测到工程 prebuilts/clang；点「导入 zip…」选择官方 clangd-linux-*.zip，或用「指定路径…」复用已有 clangd。"
                            .to_owned()
                    }
                };
                card = card.child(
                    div()
                        .px(px(30.))
                        .pb_2()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(rgb(p.secondary))
                        .child(deploy_hint),
                );
            }
            if tool == Tool::Ctags {
                let mut idx_row = row(40.).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child(if !deployed {
                            "完成 Ctags 部署后可按子目录构建模块索引（用于大纲与符号搜索）"
                                .to_owned()
                        } else {
                            module_hint.as_ref().map_or_else(
                                || "按子目录建立，只扫描所选模块".into(),
                                |m| format!("当前模块：{m} · 仅扫描该子目录"),
                            )
                        }),
                );
                if idle && root.is_some() && deployed {
                    idx_row = idx_row.child(self.chip(
                        6101,
                        if module_hint.is_some() {
                            "构建模块索引…"
                        } else {
                            "选择模块并构建…"
                        },
                        false,
                        Choice::Index(Op::Build),
                        cx,
                    ));
                }
                card = card.child(idx_row);
                let saved_modules = state.modules();
                if !saved_modules.is_empty() {
                    let mut chips = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .px(px(30.))
                        .pb_2();
                    let mod_build_ready = idle && root.is_some() && deployed;
                    for (idx, m) in saved_modules.iter().enumerate() {
                        let name = m.clone();
                        let remove_name = m.clone();
                        chips = chips.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .max_w(relative(1.))
                                .min_w_0()
                                .pl_2()
                                .pr_1()
                                .py(px(2.))
                                .rounded(px(R_MD))
                                .bg(rgb(p.hover))
                                .border_1()
                                .border_color(rgba(p.hairline))
                                .font_family(fonts::mono())
                                .text_size(px(11.))
                                .text_color(rgb(if mod_build_ready {
                                    p.primary
                                } else {
                                    p.muted
                                }))
                                .child(
                                    div()
                                        .id(("ctags-mod-build", idx))
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .h(px(32.))
                                        .flex()
                                        .items_center()
                                        .child(name.clone())
                                        .when(mod_build_ready, |d| {
                                            d.cursor_pointer()
                                                .hover(move |d| d.text_color(rgb(p.accent)))
                                                .setting_click(self, cx, move |s, cx| {
                                                    if s.jobs.operation.is_some()
                                                        || s.jobs.tool_change
                                                        || s.is_publishing()
                                                        || s.tool_desk_index()
                                                            .and_then(|i| s.tabs[i].desk())
                                                            .is_some_and(|d| {
                                                                d.index.busy.is_some()
                                                            })
                                                    {
                                                        return;
                                                    }
                                                    if let Some(i) = s.tool_desk_index()
                                                        && let Some(d) = s.tabs[i].desk_mut()
                                                    {
                                                        d.index.record_module(&name);
                                                    }
                                                    s.ask_index(Op::Build, cx);
                                                    if let Some(prompt) = s.prompt.as_mut() {
                                                        prompt.value = name.clone();
                                                    }
                                                    cx.notify();
                                                })
                                        }),
                                )
                                .when(idle, |d| {
                                    d.child(
                                        div()
                                            .id(("ctags-mod-rm", idx))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(32.))
                                            .flex_none()
                                            .rounded(px(R_SM))
                                            .cursor_pointer()
                                            .text_color(rgb(p.muted))
                                            .hover(move |d| {
                                                d.bg(rgba(p.soft)).text_color(rgb(p.primary))
                                            })
                                            .child(crate::icons::icon(
                                                "close",
                                                crate::icons::IconSize::Small,
                                                p.secondary,
                                            ))
                                            .setting_click(self, cx, move |s, cx| {
                                                if s.jobs.operation.is_some()
                                                    || s.jobs.tool_change
                                                    || s.is_publishing()
                                                    || s.tool_desk_index()
                                                        .and_then(|i| s.tabs[i].desk())
                                                        .is_some_and(|d| d.index.busy.is_some())
                                                {
                                                    return;
                                                }
                                                if let Some(i) = s.tool_desk_index()
                                                    && let Some(d) = s.tabs[i].desk_mut()
                                                {
                                                    d.index.forget_module(&remove_name);
                                                }
                                                cx.notify();
                                            }),
                                    )
                                }),
                        );
                    }
                    card = card.child(chips);
                }
                card = card.child(
                    div()
                        .px(px(30.))
                        .pb_2()
                        .text_size(px(11.))
                        .text_color(rgb(p.muted))
                        .child("自动跳过 out / build / prebuilts / node_modules"),
                );
            }
            let show_compdb_helper =
                tool == Tool::Clangd && !catalog.is_some_and(|c| c.report.hints.compile_commands);
            let guidance = match (catalog, root) {
                (Some(c), Some(_)) => match tool {
                    Tool::Clangd if c.report.hints.compile_commands => {
                        "已发现 compile_commands.json，按 F12 跳转".to_owned()
                    }
                    Tool::Clangd => "未找到 compile_commands.json（已启用免编译库推断）".to_owned(),
                    Tool::Jdtls => match c.report.hints.java_project {
                        Some(true) if deployed => "已发现 Java 项目配置，首次 F12 自动启动".into(),
                        Some(true) => "已发现 Java 项目配置，需同时就绪 JDT LS 与 JDK 后启用 F12".into(),
                        Some(false) => "缺 pom.xml / build.gradle（纯 Android.bp 请用 Ctags）".into(),
                        None => "旧代理未报告 Java 项目状态".into(),
                    },
                    Tool::Ctags => "用于 Ctrl+Shift+O 大纲 / Ctrl+T 搜符号".into(),
                    Tool::Java => String::new(),
                },
                _ => String::new(),
            };
            if !guidance.is_empty() || show_compdb_helper {
                card = card.child(
                    div()
                        .px(px(30.))
                        .pb_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .when(!guidance.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(forge_ui::TEXT_CAPTION))
                                    .line_height(px(17.))
                                    .text_color(rgb(p.secondary))
                                    .child(guidance),
                            )
                        })
                        .when(show_compdb_helper, |d| {
                            let active_remote =
                                self.tabs.get(self.active).and_then(Tab::remote_file);
                            let active_is_cpp = active_remote.is_some_and(|f| {
                                forge_remote_agent::index::preferred(&f.path)
                                    == forge_remote_agent::index::Provider::Clangd
                            });
                            let root_is_kernel = root.is_some_and(|r| {
                                crate::language::index::compdb::detect_kernel_dir(
                                    r.physical(),
                                    None,
                                )
                                .is_some()
                            });
                            let active_is_kernel = root.is_some_and(|r| {
                                active_remote.is_some_and(|f| {
                                    crate::language::index::physical_file(r, &f.path)
                                        .as_deref()
                                        .and_then(|phys| {
                                            crate::language::index::compdb::detect_kernel_dir(
                                                r.physical(),
                                                Some(phys),
                                            )
                                        })
                                        .is_some()
                                })
                            });
                            let aosp_copied = self.status.starts_with("✓ 已复制 AOSP")
                                || self.status.starts_with("已复制 AOSP");
                            let kernel_copied = self.status.starts_with("✓ 已复制内核")
                                || self.status.starts_with("已复制内核");
                            let compdb_msg = if self.appearance_open()
                                && !self.appearance.error.is_empty()
                            {
                                self.appearance.error.as_str()
                            } else {
                                self.status.as_str()
                            };
                            let compdb_done = self
                                .status
                                .starts_with("已生成 compile_commands.json")
                                || self
                                    .status
                                    .starts_with("检测到已有 compile_commands.json");
                            let is_no_script = compdb_msg
                                .contains("gen_compile_commands.py")
                                && compdb_msg.contains("没有");
                            let compdb_fail_kind = if compdb_msg.contains("未找到 KERNEL_OBJ")
                                || is_no_script
                            {
                                Some(0u8) // No KERNEL_OBJ / no kernel script -> steer to Ctags
                            } else if compdb_msg.contains("执行失败")
                                || compdb_msg.contains("仍为空")
                                || compdb_msg.contains("未收到 compile_commands.json")
                                || compdb_msg.contains("未找到目标内核目录")
                                || compdb_msg.contains("未能执行自动生成")
                                || compdb_msg.contains("不是内置原生 SSH")
                            {
                                Some(1u8) // Script/SSH issue -> steer to manual kernel cmd
                            } else {
                                None
                            };
                            let compdb_busy = self.jobs.operation.is_some()
                                || state.busy.is_some()
                                || self.jobs.tool_change
                                || self.is_publishing();
                            let primary_btn = |id: &'static str, label: &'static str| {
                                div()
                                    .id(id)
                                    .h(px(26.))
                                    .px(px(10.))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(R_SM))
                                    .bg(rgba(p.soft))
                                    .border_1()
                                    .border_color(rgba((p.accent << 8) | 0x55))
                                    .text_color(rgb(p.accent))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(rgb(p.hover)))
                                    .active(|d| d.opacity(0.78))
                                    .child(label)
                            };
                            let secondary_btn = |id: &'static str, label: &'static str| {
                                div()
                                    .id(id)
                                    .h(px(26.))
                                    .px(px(10.))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(R_SM))
                                    .bg(rgb(p.hover))
                                    .border_1()
                                    .border_color(rgba(p.edge))
                                    .text_color(rgb(p.primary))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .hover(move |d| {
                                        d.bg(rgba(p.soft)).text_color(rgb(p.accent))
                                    })
                                    .active(|d| d.opacity(0.78))
                                    .child(label)
                            };
                            let recheck_btn = || {
                                primary_btn("recheck-after-compdb", "执行完点重新检查")
                                    .setting_click(self, cx, move |s, cx| {
                                        s.appearance.error.clear();
                                        s.ask_index(Op::Probe, cx);
                                        cx.notify();
                                    })
                            };
                            let mut actions_line = div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.))
                                .pt_1();

                            if compdb_busy {
                                let busy_text = if self.jobs.operation.is_some() {
                                    "正在生成编译库，完成后会自动刷新…"
                                } else {
                                    "正在执行远端操作，完成后会自动刷新…"
                                };
                                actions_line = actions_line.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .h(px(26.))
                                        .text_size(px(11.5))
                                        .text_color(rgb(p.accent))
                                        .child(
                                            div()
                                                .size(px(6.))
                                                .rounded_full()
                                                .bg(rgb(p.accent)),
                                        )
                                        .child(busy_text),
                                );
                            } else if compdb_done {
                                actions_line = actions_line
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(p.ok))
                                            .child("✓ 编译库已就绪，按 F12 即可语义跳转"),
                                    )
                                    .when(idle, |d| d.child(recheck_btn()));
                            } else if let Some(kind) = compdb_fail_kind {
                                // Hide the failed generate button and steer straight to the next step.
                                let retry_link = div()
                                    .id("retry-kernel-compdb")
                                    .h(px(26.))
                                    .px(px(6.))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .text_size(px(11.5))
                                    .text_color(rgb(p.secondary))
                                    .cursor_pointer()
                                    .hover(move |d| d.text_color(rgb(p.primary)))
                                    .child("重试")
                                    .setting_click(self, cx, move |s, cx| {
                                        s.appearance.error.clear();
                                        s.generate_compdb_one_click(false, cx);
                                        cx.notify();
                                    });
                                if kind == 0 {
                                    actions_line = actions_line
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(rgb(p.warn))
                                                .child(if is_no_script {
                                                    "非内核目录，无编译库生成脚本"
                                                } else {
                                                    "未找到内核编译产物"
                                                }),
                                        )
                                        .when(found(Tool::Ctags), |d| {
                                            d.child(
                                                primary_btn(
                                                    "fallback-ctags-build",
                                                    "改用 Ctags 索引模块…",
                                                )
                                                .setting_click(self, cx, move |s, cx| {
                                                    s.appearance.error.clear();
                                                    s.ask_index(Op::Build, cx);
                                                    cx.notify();
                                                }),
                                            )
                                        })
                                        .when(!is_no_script, |d| d.child(retry_link));
                                } else {
                                    actions_line = actions_line
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(rgb(p.warn))
                                                .child("自动生成未完成"),
                                        )
                                        .child(
                                            primary_btn(
                                                "fallback-copy-kernel",
                                                "复制内核命令排查",
                                            )
                                            .setting_click(self, cx, move |s, cx| {
                                                let cmd =
                                                    crate::language::index::KERNEL_COMPDB_CMD;
                                                cx.write_to_clipboard(
                                                    ClipboardItem::new_string(cmd.into()),
                                                );
                                                s.appearance.error.clear();
                                                s.status = "✓ 已复制内核命令 · 到终端粘贴执行排查（完成后直接按 F12）".into();
                                                cx.notify();
                                            }),
                                        )
                                        .child(retry_link);
                                }
                            } else if aosp_copied || kernel_copied {
                                // Keep a recopy action visible while guiding the user to the next step.
                                let next_step = if aosp_copied {
                                    "✓ 已复制 · 到 alps/ 终端粘贴执行，跑完再点："
                                } else {
                                    "✓ 已复制 · 到内核目录终端粘贴执行，跑完再点："
                                };
                                let recopy_is_aosp = aosp_copied;
                                actions_line = actions_line
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(p.ok))
                                            .child(next_step),
                                    )
                                    .child(
                                        secondary_btn("recopy-compdb", "再次复制").setting_click(
                                            self,
                                            cx,
                                            move |s, cx| {
                                                let (cmd, status) = if recopy_is_aosp {
                                                    (
                                                        crate::language::index::AOSP_COMPDB_CMD,
                                                        "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）",
                                                    )
                                                } else {
                                                    (
                                                        crate::language::index::KERNEL_COMPDB_CMD,
                                                        "✓ 已复制内核命令 · 到终端粘贴执行（完成后直接按 F12）",
                                                    )
                                                };
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    cmd.into(),
                                                ));
                                                s.appearance.error.clear();
                                                s.status = status.into();
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .when(idle, |d| d.child(recheck_btn()));
                            } else if active_is_cpp && active_is_kernel {
                                // Kernel file: keep kernel actions focused.
                                actions_line = actions_line
                                    .child(
                                        primary_btn("run-kernel-compdb", "一键生成编译库")
                                            .setting_click(self, cx, move |s, cx| {
                                                s.appearance.error.clear();
                                                s.generate_compdb_one_click(false, cx);
                                                cx.notify();
                                            }),
                                    )
                                    .child(
                                        secondary_btn("copy-kernel-compdb", "复制内核命令")
                                            .setting_click(self, cx, move |s, cx| {
                                                let cmd =
                                                    crate::language::index::KERNEL_COMPDB_CMD;
                                                cx.write_to_clipboard(
                                                    ClipboardItem::new_string(cmd.into()),
                                                );
                                                s.appearance.error.clear();
                                                s.status = "✓ 已复制内核命令 · 到终端粘贴执行（完成后直接按 F12）".into();
                                                cx.notify();
                                            }),
                                    )
                                    .child(note(p, "自动探测 out / out_krn 的 KERNEL_OBJ"));
                            } else if active_is_cpp {
                                // AOSP / HAL / Native C/C++ file.
                                actions_line = actions_line
                                    .child(
                                        primary_btn("copy-aosp-compdb", "复制 AOSP 命令")
                                            .setting_click(self, cx, move |s, cx| {
                                                let cmd =
                                                    crate::language::index::AOSP_COMPDB_CMD;
                                                cx.write_to_clipboard(
                                                    ClipboardItem::new_string(cmd.into()),
                                                );
                                                s.appearance.error.clear();
                                                s.status = "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）".into();
                                                cx.notify();
                                            }),
                                    )
                                    .child(note(p, "在 alps/ 粘贴执行，无需全编镜像"));
                            } else {
                                // Connected to remote Linux host/workspace before opening a C/C++ file:
                                // expose AOSP/Kernel compdb copy helpers immediately.
                                actions_line = actions_line
                                    .when(root_is_kernel, |d| {
                                        d.child(
                                            primary_btn("run-kernel-compdb", "一键生成编译库")
                                                .setting_click(self, cx, move |s, cx| {
                                                    s.appearance.error.clear();
                                                    s.generate_compdb_one_click(false, cx);
                                                    cx.notify();
                                                }),
                                        )
                                    })
                                    .child(
                                        if root_is_kernel {
                                            secondary_btn("copy-aosp-compdb", "复制 AOSP 命令")
                                        } else {
                                            primary_btn("copy-aosp-compdb", "复制 AOSP 命令")
                                        }
                                        .setting_click(self, cx, move |s, cx| {
                                            let cmd = crate::language::index::AOSP_COMPDB_CMD;
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                cmd.into(),
                                            ));
                                            s.appearance.error.clear();
                                            s.status = "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）".into();
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        secondary_btn("copy-kernel-compdb", "复制内核命令")
                                            .setting_click(self, cx, move |s, cx| {
                                                let cmd =
                                                    crate::language::index::KERNEL_COMPDB_CMD;
                                                cx.write_to_clipboard(
                                                    ClipboardItem::new_string(cmd.into()),
                                                );
                                                s.appearance.error.clear();
                                                s.status = "✓ 已复制内核命令 · 到终端粘贴执行（完成后直接按 F12）".into();
                                                cx.notify();
                                            }),
                                    )
                                    .child(note(p, "复制后在远端终端粘贴生成 compile_commands.json"));
                            }
                            d.child(actions_line)
                        }),
                );
            }
            if let Some(c) = catalog
                && root.is_some()
            {
                let hints = c.report.hints.for_tool(tool);
                if tool == Tool::Clangd && !hints.is_empty() {
                    let mut panel = div()
                        .mx(px(30.))
                        .mb_2()
                        .px_2()
                        .py(px(6.))
                        .rounded(px(R_MD))
                        .bg(rgb(p.elevated))
                        .border_1()
                        .border_color(rgba(p.edge))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(p.accent)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(p.primary))
                                        .child("工程自带 clangd（与编译工具链同版本，免部署）"),
                                )
                                .when(hints.len() > 1, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(11.))
                                            .text_color(rgb(p.muted))
                                            .child(format!("共 {} 个候选", hints.len())),
                                    )
                                }),
                        );
                    for (n, path) in hints.iter().enumerate() {
                        let tip = path.clone();
                        let mut line = div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_h(px(30.))
                            .child(
                                div()
                                    .id(("tool-hint-path", id + 50 + n))
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .font_family(fonts::mono())
                                    .text_size(px(11.5))
                                    .text_color(rgb(p.secondary))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| FindHint {
                                            text: tip.clone(),
                                            palette: p,
                                        })
                                        .into()
                                    })
                                    .child(path.clone()),
                            );
                        if idle {
                            if n == 0 && !deployed {
                                line = line.child(
                                    div()
                                        .id(("setting", id + 50 + n))
                                        .h(px(28.))
                                        .px(px(10.))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(R_SM))
                                        .bg(rgba(p.soft))
                                        .border_1()
                                        .border_color(rgba((p.accent << 8) | 0x55))
                                        .text_color(rgb(p.accent))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .cursor_pointer()
                                        .hover(move |d| d.bg(rgb(p.hover)))
                                        .active(|d| d.opacity(0.78))
                                        .child("一键复用…")
                                        .setting_click(self, cx, move |s, cx| {
                                            s.style_choice(
                                                Choice::Index(Op::Suggest(tool, n)),
                                                cx,
                                            );
                                        }),
                                );
                            } else {
                                line = line.child(self.chip(
                                    id + 50 + n,
                                    if n == 0 {
                                        "切换复用…"
                                    } else {
                                        "复用此版本…"
                                    },
                                    false,
                                    Choice::Index(Op::Suggest(tool, n)),
                                    cx,
                                ));
                            }
                        }
                        panel = panel.child(line);
                    }
                    card = card.child(panel);
                } else if idle {
                    for (n, path) in hints.iter().enumerate() {
                        card = card.child(
                            row(32.)
                                .child(note(p, format!("AOSP 候选：{path}")))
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
            }
            if let Some(status) = status {
                for (n, version) in status.managed.iter().enumerate() {
                    let mut managed =
                        row(34.).child(note(p, format!("已托管 {}   {version}", tool.name())));
                    if idle {
                        managed = managed.child(self.chip(
                            id + 2 + n,
                            "卸载…",
                            false,
                            Choice::Index(Op::Remove(tool, n)),
                            cx,
                        ));
                    }
                    card = card.child(managed);
                }
            }
            s3 = s3.child(card);
        }

        // Compact 1-line shortcut cheat sheet.
        let footer = div()
            .px_2()
            .pt_1()
            .text_size(px(11.))
            .text_color(rgb(p.muted))
            .child("F12 定义 · Shift+F12 引用 · Alt+F12 预览 · F2 重命名 · Ctrl+Shift+O 大纲 · Ctrl+T 搜符号");
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(banner)
            .child(s3)
            .child(s_env)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{is_tool_ready, is_tools_error, short_version};
    use forge_remote::toolchain::Tool;

    #[test]
    fn short_version_strips_trailing_copyright_tail() {
        assert_eq!(
            short_version("Universal Ctags 5.9.0, Copyright (C) 2015-2022 Universal Ctags Team"),
            "Universal Ctags 5.9.0"
        );
        assert_eq!(
            short_version("clangd version 18.1.3"),
            "clangd version 18.1.3"
        );
        assert_eq!(short_version(", trailing"), ", trailing");
    }

    #[test]
    fn jdtls_readiness_requires_both_jdtls_and_java() {
        assert!(is_tool_ready(Tool::Clangd, true, false));
        assert!(is_tool_ready(Tool::Ctags, true, false));
        assert!(!is_tool_ready(Tool::Jdtls, true, false));
        assert!(!is_tool_ready(Tool::Jdtls, false, true));
        assert!(is_tool_ready(Tool::Jdtls, true, true));
    }

    #[test]
    fn tools_error_classifier_marks_failures_not_copy_or_ready_notes() {
        assert!(is_tools_error("探测失败：Permission denied"));
        assert!(is_tools_error("未找到目标内核目录，请重新确认项目路径"));
        assert!(is_tools_error("gen_compile_commands.py 执行失败"));
        assert!(is_tools_error("SSH connection timed out"));
        assert!(!is_tools_error(
            "✓ 已复制 AOSP 命令 · 到 alps/ 终端粘贴执行（无需全编镜像，完成后直接按 F12）"
        ));
        assert!(!is_tools_error("✓ 已复制内核命令 · 到终端粘贴执行"));
        assert!(!is_tools_error("已生成 compile_commands.json（2.4 MB）"));
        assert!(!is_tools_error("索引已取消"));
    }
}
