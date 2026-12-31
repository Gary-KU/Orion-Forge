use super::*;

impl Workspace {
    pub(super) fn index_banner(&self, ctx: &PanelCtx<'_>, cx: &Context<Self>) -> Div {
        let p = ctx.p;
        let root = ctx.root;
        let state = ctx.state;
        let catalog = ctx.catalog;
        let check = ctx.check;
        let granted = ctx.granted;
        let idle = ctx.idle;
        let clang_missing = catalog.is_some_and(|c| c.report.get(Tool::Clangd).found.is_err());
        let clang_bundle = catalog.and_then(|c| c.bundle(Tool::Clangd));
        let clang_hints = catalog.map_or(&[][..], |c| c.report.hints.for_tool(Tool::Clangd));
        let agent_missing = check.is_some_and(|a| a.installed.is_none());
        let agent_ready = check.is_some_and(|a| a.installed.is_some());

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
                "在终端 cd 到项目根目录（例如 kernel 或 operation/alps），按 Ctrl+Shift+E 选择该目录。授权工具不会自动读取源码。"
                    .into(),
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
                "未检测到工程 prebuilts/clang；可指定远端路径，或放入离线工具包后重新检查。"
                    .into(),
                Some((7007, "重新检查".into(), Op::Probe)),
            )
        } else if ctx.found(Tool::Clangd) {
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
            && ctx.found(Tool::Clangd)
            && idle
            && action.is_none()
            && !state.building();
        if banner_ready {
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
                    d.child(self.chip(7009, "取消", false, Choice::Index(Op::Cancel), cx))
                })
        }
    }
}
