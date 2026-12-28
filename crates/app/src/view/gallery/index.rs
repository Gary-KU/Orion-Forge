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

impl Workspace {
    pub(crate) fn index_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let remote = self.tool_desk_index().is_some();
        let label = self
            .index_label()
            .or_else(|| remote.then(|| "远端开发工具".into()))?;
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
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child("远端开发工具"),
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
        let content = self.index_preferences(42., cx);
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .shadow_md()
            .rounded(px(R_XL))
            .border_1()
            .border_color(rgba(p.edge))
            .bg(rgb(p.elevated))
            .text_size(px(13.))
            .text_color(rgb(p.primary))
            .w(px((room - 22.).clamp(240., 760.)))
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
                d.child(
                    div()
                        .id("tools-note")
                        .max_h(px(68.))
                        .overflow_y_scroll()
                        .px_2()
                        .text_color(rgb(p.secondary))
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
            .bg(rgba((p.canvas << 8) | 0x80))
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
        let idle = state.busy.is_none() && !self.jobs.tool_change;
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

        let section_title = |step: &'static str, title: &'static str, hint: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .pt_3()
                .pb_1()
                .child(
                    div()
                        .size(px(21.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgba(p.soft))
                        .text_color(rgb(p.accent))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(step.to_owned()),
                )
                .child(
                    div()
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
        } else if clang_missing && let Some(b) = clang_bundle {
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
                    "clangd 已可用，按需跳转定义",
                    "打开 C/C++ 文件，将光标放在符号上按 F12（声明可用右键菜单或 Shift+F12 查引用）。语义跳转还需要 compile_commands.json：项目根或当前文件所属子工程目录（如 kernel-5.10）均可；没有编译库时请使用下方 Ctags 模块索引。".into(),
                    None,
                )
        } else {
            (
                "工具已检查，请在下方完成部署",
                "语言工具、项目查询和 Ctags 模块索引是三个独立步骤；按各卡片状态操作即可。".into(),
                Some((7008, "重新检查".into(), Op::Probe)),
            )
        };
        let banner = group(p)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .bg(rgba(p.soft))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(p.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("推荐下一步"),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.primary))
                            .child(headline),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(rgb(p.secondary))
                            .child(detail),
                    ),
            )
            .when((idle && action.is_some()) || state.building(), |d| {
                d.child(
                    row(h)
                        .justify_end()
                        .when_some(action.filter(|_| idle), |d, (id, label, op)| {
                            d.child(self.chip(id, &label, true, Choice::Index(op), cx))
                        })
                        .when(state.building(), |d| {
                            d.child(self.chip(
                                7009,
                                "取消当前操作",
                                false,
                                Choice::Index(Op::Cancel),
                                cx,
                            ))
                        }),
                )
            });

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
        let agent_detail = match check {
            Some(a) if let Some(hash) = &a.installed => format!(
                "当前账号 {} · 已校验 {}/.local/share/forgeterm/agents/{hash}",
                a.home,
                a.home.trim_end_matches('/')
            ),
            Some(a) if a.can_install() => format!(
                "当前 Linux 账号 {} 尚无配套代理；点击上方「部署代理…」安装，其他账号互不影响",
                a.home
            ),
            Some(a) if a.arch != "x86_64" => format!("检测到 {}；内置代理仅支持 x86_64", a.arch),
            Some(a) => format!(
                "账号 {} 当前不满足并排安装条件，请检查登录目录、写入权限或暂存目录",
                a.home
            ),
            None if catalog.is_some() => "正在使用已单独安装并与当前桌面兼容的代理".into(),
            None => "先检查环境，只读取版本和目录，不安装任何工具".into(),
        };
        let s1 = group(p)
            .child(section_title("1", "账号与环境检查", "工具管理通道"))
            .child(row(32.).child(note(p, summary)))
            .child(
                row(40.)
                    .child(div().size(px(8.)).rounded_full().bg(rgb(agent_state.1)))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.primary))
                            .child(agent_state.0),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .child(agent_detail),
                    )
                    .when(idle, |d| {
                        d.child(self.chip(
                            6102,
                            if check.is_some() || catalog.is_some() {
                                "重新检查环境"
                            } else {
                                "检查环境"
                            },
                            false,
                            Choice::Index(Op::Probe),
                            cx,
                        ))
                    }),
            );

        // 2. Authorized project and permission.
        let mut s2 = group(p).child(section_title("2", "项目与查询权限", "授权与安装分离"));
        if let Some(root) = root {
            let mut line = row(h)
                .child(div().size(px(8.)).rounded_full().bg(rgb(if granted {
                    p.ok
                } else {
                    p.secondary
                })))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(fonts::mono())
                        .text_size(px(12.))
                        .text_color(rgb(p.primary))
                        .child(root.physical().to_owned()),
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
            s2 = s2
                .child(line)
                .child(row(34.).child(preferences::description(
                    p,
                    if granted {
                        "已允许当前 SSH 会话查询此项目；切换主机、会话或重新绑定后自动失效"
                    } else {
                        "尚未允许查询源码；安装工具不会自动获得源码读取权限"
                    },
                )));
        } else {
            s2 = s2.child(row(38.).child(preferences::description(
                p,
                format!(
                    "尚未绑定项目。请在原 SSH 终端进入项目目录，按 {} 确认目录后再授权查询。",
                    self.keys.hint("Ctrl+Shift+E")
                ),
            )));
        }

        // 3. Language tools & index: all three tools live inside one cohesive
        // card, and Ctags module indexing sits right next to Ctags itself.
        let module_hint = root
            .and(desk.folder.as_ref())
            .and_then(|f| f.path.strip_prefix("./"))
            .filter(|p| crate::language::index::valid_module(p))
            .map(str::to_owned)
            .or_else(|| state.last_module());
        let mut s3 = group(p).child(section_title("3", "语言工具与索引", "各自独立安装"));
        for tool in [Tool::Clangd, Tool::Jdtls, Tool::Ctags] {
            let title = match tool {
                Tool::Clangd => "C/C++ · clangd",
                Tool::Jdtls => "Java · JDT LS + JDK",
                Tool::Ctags => "符号索引 · Universal Ctags",
                Tool::Java => unreachable!(),
            };
            let id = 6200 + tool as usize * 100;
            let status = catalog.map(|c| c.report.get(tool));
            let custom = state.paths.entry(tool);
            let deployed = status.is_some_and(|s| s.found.is_ok());
            let (state_text, state_color, detail, detail_tip) = match status.map(|s| &s.found) {
                Some(Ok(f)) => (
                    "已可用",
                    p.ok,
                    format!(
                        "{}  ·  {}  ·  {}",
                        f.source.label(),
                        short_version(&f.version),
                        f.path
                    ),
                    Some(format!(
                        "{}  ·  {}  ·  {}",
                        f.source.label(),
                        f.version,
                        f.path
                    )),
                ),
                Some(Err(e)) => ("未安装或未找到", p.warn, e.clone(), Some(e.clone())),
                None if !custom.is_empty() => (
                    "等待重新检查",
                    p.secondary,
                    format!("自定义路径：{custom}"),
                    Some(format!("自定义路径：{custom}")),
                ),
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
                    row(34.)
                        .child(div().size(px(8.)).rounded_full().bg(rgb(state_color)))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.primary))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(state_color))
                                .child(state_text),
                        ),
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
                let java = catalog.map(|c| c.report.get(Tool::Java));
                let java_custom = state.paths.entry(Tool::Java);
                let (java_text, java_tip) = match java.map(|s| &s.found) {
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
                    .text_color(rgb(p.secondary))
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
                                .text_color(rgb(p.primary))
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
                                        .cursor_pointer()
                                        .hover(move |d| d.text_color(rgb(p.accent)))
                                        .child(name.clone())
                                        .setting_click(self, cx, move |s, cx| {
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
                                        }),
                                )
                                .child(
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
                                            if let Some(i) = s.tool_desk_index()
                                                && let Some(d) = s.tabs[i].desk_mut()
                                            {
                                                d.index.forget_module(&remove_name);
                                            }
                                            cx.notify();
                                        }),
                                ),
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
                        .child("自动跳过：out、build、prebuilts、node_modules（也可在左侧文件栏浏览到目标目录直接点索引图标）"),
                );
            }
            if let Some(c) = catalog
                && root.is_some()
            {
                let guidance = match tool {
                    Tool::Clangd if c.report.hints.compile_commands => {
                        "已在授权项目根发现 compile_commands.json，可按 F12 验证语义跳转".to_owned()
                    }
                    Tool::Clangd => {
                        "F12 语义跳转需要 compile_commands.json：放在授权项目根或当前文件所属子目录（如 kernel-5.10）均可，查询时会自动向上查找。没有编译库时可用下方 Ctags 搜索符号/大纲".to_owned()
                    }
                    Tool::Jdtls => match c.report.hints.java_project {
                        Some(true) => "已发现 Java 项目配置；首次 F12 会启动语言服务并自动查询".into(),
                        Some(false) => "缺 pom.xml、build.gradle 或 .classpath；纯 Android.bp 项目请用 Ctags".into(),
                        None => "旧代理未报告 Java 项目配置状态，请更新配套代理".into(),
                    },
                    Tool::Ctags => "用于 Ctrl+Shift+O 大纲和 Ctrl+T 搜索符号；不负责 F12 语义定义".into(),
                    Tool::Java => String::new(),
                };
                if !guidance.is_empty() {
                    card = card.child(
                        div()
                            .px(px(30.))
                            .pb_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(17.))
                                    .text_color(rgb(p.secondary))
                                    .child(guidance),
                            )
                            .when(
                                tool == Tool::Clangd && !c.report.hints.compile_commands,
                                |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_2()
                                            .pt_1()
                                            .child(
                                                div()
                                                    .id("run-kernel-compdb")
                                                    .h(px(32.))
                                                    .px(px(12.))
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
                                                    .child("一键生成编译库")
                                                    .setting_click(self, cx, move |s, cx| {
                                                        s.generate_compdb_one_click(false, cx);
                                                        cx.notify();
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("copy-kernel-compdb")
                                                    .h(px(32.))
                                                    .px(px(12.))
                                                    .flex()
                                                    .flex_none()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(R_SM))
                                                    .bg(rgb(p.hover))
                                                    .border_1()
                                                    .border_color(rgba(p.edge))
                                                    .text_color(rgb(p.primary))
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .cursor_pointer()
                                                    .hover(move |d| {
                                                        d.bg(rgba(p.soft)).text_color(rgb(p.accent))
                                                    })
                                                    .active(|d| d.opacity(0.78))
                                                    .child("复制内核命令")
                                                    .setting_click(self, cx, move |s, cx| {
                                                        let cmd = crate::language::index::KERNEL_COMPDB_CMD;
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(cmd.into()),
                                                        );
                                                        s.status = "已复制内核命令：若生成为 2 字节 []，会自动查找 ../out/KERNEL_OBJ 重跑".into();
                                                        cx.notify();
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("copy-aosp-compdb")
                                                    .h(px(32.))
                                                    .px(px(12.))
                                                    .flex()
                                                    .flex_none()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(R_SM))
                                                    .bg(rgb(p.hover))
                                                    .border_1()
                                                    .border_color(rgba(p.edge))
                                                    .text_color(rgb(p.primary))
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .cursor_pointer()
                                                    .hover(move |d| {
                                                        d.bg(rgba(p.soft)).text_color(rgb(p.accent))
                                                    })
                                                    .active(|d| d.opacity(0.78))
                                                    .child("复制 AOSP 命令")
                                                    .setting_click(self, cx, move |s, cx| {
                                                        let cmd = crate::language::index::AOSP_COMPDB_CMD;
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(cmd.into()),
                                                        );
                                                        s.status = "已复制 AOSP 编译库命令（请在 alps/ 根目录粘贴执行，无需全编镜像）".into();
                                                        cx.notify();
                                                    }),
                                            )
                                            .child(note(p, "内核自动探测 KERNEL_OBJ；AOSP 在 alps/ 执行即可")),
                                    )
                                },
                            ),
                    );
                }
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

        // Pure shortcut cheat sheet & safety reminder (no mixed action buttons).
        let footer = group(p)
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(11.5))
                    .line_height(px(18.))
                    .text_color(rgb(p.secondary))
                    .child("语义跳转（C/C++ · Java）：F12 定义 · Shift+F12 引用 · Alt+F12 预览 · F2 重命名"),
            )
            .child(
                div()
                    .px_3()
                    .pb_2()
                    .text_size(px(11.5))
                    .line_height(px(18.))
                    .text_color(rgb(p.secondary))
                    .child("符号索引（Ctags）：Ctrl+Shift+O 大纲 · Ctrl+T 搜索符号"),
            )
            .child(
                div()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgba(p.hairline))
                    .text_size(px(11.))
                    .line_height(px(17.))
                    .text_color(rgb(p.muted))
                    .child("每一步都需单独确认：检查环境不安装，部署代理/工具不授权源码，允许查询不修改远端项目。关闭面板不会中止正在进行的传输或索引。"),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(banner)
            .child(s1)
            .child(s2)
            .child(s3)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::short_version;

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
}
