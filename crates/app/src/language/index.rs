//! Desktop side of the opt-in Linux project index. A task holds one verified
//! project and one SSH owner. No path or host comes from the displayed label.
use super::*;
use crate::{
    picker::{Choices, Picker},
    view::{R_SM, middle_ellipsis},
};
use forge_remote::{
    bootstrap,
    browser::ProjectRoot,
    toolchain::{Paths, Report, Tool},
};
use forge_remote_agent::{
    index::{self as rpc, Action as Query, Client, Matches, Provider, ResultSet},
    install::{self, Bundle},
};
use std::sync::{Mutex, atomic::AtomicU64};
pub(crate) mod agentless;
pub(crate) mod compdb;
mod run;

pub(crate) const KERNEL_COMPDB_CMD: &str = r#"if [ ! -f scripts/clang-tools/gen_compile_commands.py ]; then echo "Please cd into kernel directory first (e.g. cd kernel-5.10)"; else python3 scripts/clang-tools/gen_compile_commands.py -o compile_commands.json && if [ "$(wc -c < compile_commands.json)" -le 10 ]; then OBJ=$(find ../out out -maxdepth 6 -type d -name KERNEL_OBJ 2>/dev/null | head -n 1); if [ -z "$OBJ" ]; then CFG=$(find build ../out out -maxdepth 4 -type f -name .config 2>/dev/null | head -n 1); [ -n "$CFG" ] && OBJ=$(dirname "$CFG"); fi; if [ -n "$OBJ" ]; then echo "Found out-of-tree: $OBJ"; python3 scripts/clang-tools/gen_compile_commands.py -d "$OBJ" -o compile_commands.json; else echo "WARN: compile_commands.json is empty ([]). Rerun with: -d <OBJ_DIR> -o compile_commands.json"; fi; fi; ls -lh compile_commands.json; fi"#;

#[derive(Clone, Copy)]
pub(crate) enum Op {
    LocalDefinition,
    Authorize,
    Revoke,
    Probe,
    InstallAgent,
    Path(Tool),
    Suggest(Tool, usize),
    Deploy(Tool),
    Remove(Tool, usize),
    Build,
    Cancel,
    Definition,
    Declaration,
    References,
    Preview,
    Rename,
    ApplyRename,
    Fuzzy,
    Outline,
}
impl Op {
    fn account(self) -> bool {
        matches!(
            self,
            Self::Probe | Self::InstallAgent | Self::Deploy(_) | Self::Remove(..)
        )
    }
    fn lookup(self) -> bool {
        matches!(
            self,
            Self::Definition
                | Self::Outline
                | Self::Fuzzy
                | Self::Declaration
                | Self::References
                | Self::Preview
                | Self::Rename
                | Self::ApplyRename
        )
    }
    fn immediate(self, authorized: bool, value: &str) -> bool {
        authorized
            && self.lookup()
            && !matches!(self, Self::Rename | Self::ApplyRename)
            && (!matches!(self, Self::Fuzzy) || !value.trim().is_empty())
    }
}

pub(crate) struct Catalog {
    pub report: Box<Report>,
    bundles: Vec<Bundle>,
}
impl Catalog {
    pub fn bundle(&self, t: Tool) -> Option<&Bundle> {
        self.bundles.iter().find(|b| b.name == t.name())
    }
}

#[derive(Default)]
pub(crate) struct State {
    project: Option<ProjectRoot>,
    // Replacing a binding, even with the same path, invalidates all its
    // in-flight requests and its in-memory read permission.
    generation: Rc<()>,
    grant: Option<Weak<()>>,
    client: Arc<Mutex<Client>>,
    pub paths: Paths,
    pub catalog: Option<Catalog>,
    pub agent: Option<bootstrap::Check>,
    transfer: Option<(Arc<AtomicU64>, u64)>,
    suggested_tools: usize,
    pub(crate) offer_after_open: bool,
    module: String,
    modules: Vec<String>,
    source: Option<Provider>,
    pub busy: Option<&'static str>,
    cancel: Option<Arc<AtomicBool>>,
}
impl State {
    pub fn revoke(&mut self) {
        self.grant = None;
    }
    pub fn authorized(&self, owner: &Weak<()>) -> bool {
        owner.strong_count() != 0 && self.grant.as_ref().is_some_and(|id| id.ptr_eq(owner))
    }
    pub(crate) fn binding_id(&self) -> Weak<()> {
        Rc::downgrade(&self.generation)
    }
    fn current(&self, generation: &Weak<()>) -> bool {
        generation.ptr_eq(&Rc::downgrade(&self.generation))
    }
    pub fn for_root(&self, project: Option<&ProjectRoot>) -> Option<&Self> {
        project
            .filter(|p| self.project.as_ref() == Some(p))
            .map(|_| self)
    }
    pub fn label(&self, project: Option<&ProjectRoot>) -> Option<&'static str> {
        let s = self.for_root(project)?;
        s.busy.or(s.source.map(Provider::label))
    }
    pub fn activity(&self) -> Option<String> {
        let label = self.busy?;
        let Some((counter, total)) = &self.transfer else {
            return Some(label.to_owned());
        };
        let n = counter.load(Ordering::Relaxed);
        Some(if n == u64::MAX {
            "正在校验本地包…".into()
        } else if n >= *total {
            "已传输 · 正在远端校验并发布…".into()
        } else {
            format!(
                "上传 {}% · {:.1} / {:.1} MiB",
                n * 100 / total,
                n as f64 / 1048576.,
                *total as f64 / 1048576.
            )
        })
    }
    pub fn building(&self) -> bool {
        self.cancel.is_some()
    }
    pub(crate) fn last_module(&self) -> Option<String> {
        (!self.module.is_empty()).then(|| self.module.clone())
    }
    pub(crate) fn record_module(&mut self, module: &str) {
        if module.is_empty() {
            return;
        }
        self.modules.retain(|m| m != module);
        self.modules.insert(0, module.to_owned());
        self.modules.truncate(12);
    }
    pub(crate) fn forget_module(&mut self, module: &str) {
        self.modules.retain(|m| m != module);
        if self.module == module {
            self.module.clear();
        }
    }
    pub(crate) fn modules(&self) -> &[String] {
        &self.modules
    }
}

pub(crate) fn valid_module(path: &str) -> bool {
    rpc::valid_module(path)
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Release);
        }
    }
}

struct Binding {
    owner: Weak<()>,
    generation: Weak<()>,
    host: String,
    // None permits account management only, never a query rooted at HOME.
    root: Option<ProjectRoot>,
    origin: Option<Place>,
}
impl Binding {
    fn locate(&self, s: &Workspace) -> Option<usize> {
        s.tabs.iter().position(|tab| {
            matches!(&tab.content,Content::Shell(sh) if !sh.term.exited())
                && tab.desk().is_some_and(|d| {
                    self.owner.ptr_eq(&d.owner())
                        && d.host == self.host
                        && d.bound_project() == self.root.as_ref()
                        && d.index.current(&self.generation)
                })
        })
    }
    fn valid(&self, s: &Workspace) -> bool {
        self.locate(s)
            .is_some_and(|i| Some(i) == s.tool_desk_index())
            && self
                .origin
                .as_ref()
                .is_none_or(|p| s.tabs.get(s.active).is_some_and(|t| p.matches(t)))
    }
}
pub(crate) struct Request {
    pub(crate) approval: Approval,
    binding: Binding,
    return_settings: bool,
    return_tools: bool,
    agent: Option<bootstrap::Check>,
    op: Op,
    authorized: bool,
    file: String,
    symbol: String,
    package: Option<Bundle>,
    version: String,
    rename: Option<rpc::RenamePlan>,
}
impl Request {
    pub(crate) fn installs_agent(&self) -> bool {
        matches!(self.op, Op::InstallAgent)
    }
    pub fn changes_tools(&self) -> bool {
        matches!(self.op, Op::InstallAgent | Op::Deploy(_) | Op::Remove(..))
    }
    pub fn requires_click(&self) -> bool {
        self.changes_tools() || matches!(self.op, Op::ApplyRename)
    }
    pub fn tools(&self) -> bool {
        self.return_tools && !self.op.lookup()
    }
    pub fn settings(&self) -> bool {
        self.return_settings && !self.op.lookup()
    }
    pub fn editable(&self) -> bool {
        matches!(self.op, Op::Build | Op::Fuzzy | Op::Path(_) | Op::Rename)
    }
    pub fn labels(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self.op {
            Op::Build => ("folder", "构建模块索引？", "如 drivers/gpu/drm", "开始索引"),
            Op::Probe => ("code", "检查远端开发工具？", "", "探测"),
            Op::InstallAgent => ("server", "为当前账号部署配套代理？", "", "确认部署"),
            Op::Path(t) => ("code", t.label(), "远端绝对路径，留空自动查找", "设置路径"),
            Op::Deploy(_) => ("code", "部署此离线包到当前账号？", "", "确认部署"),
            Op::Remove(..) => ("code", "移除此托管版本？", "", "确认卸载"),
            Op::Authorize => ("code", "允许当前 SSH 项目会话查询代码？", "", "允许查询"),
            Op::Definition => ("code", "允许本次项目会话查询定义？", "", "允许并跳转"),
            Op::Declaration => ("code", "允许本次项目会话查询声明？", "", "允许并跳转"),
            Op::References => ("link", "允许本次项目会话查找引用？", "", "允许并查找"),
            Op::Preview => ("code", "允许本次项目会话预览定义？", "", "允许并预览"),
            Op::Rename if !self.authorized => (
                "code",
                "允许本次项目会话查询重命名？",
                "新标识符",
                "允许并预览",
            ),
            Op::Rename => ("code", "重命名符号", "新标识符", "预览修改"),
            Op::ApplyRename => ("code", "确认单文件重命名？", "", "应用到编辑器"),
            Op::Fuzzy if self.authorized => ("code", "搜索项目符号", "输入部分符号名", "查找"),
            Op::Fuzzy => (
                "code",
                "允许本次项目会话查询符号？",
                "输入部分符号名",
                "允许并查找",
            ),
            Op::Outline => ("code", "允许本次项目会话查询大纲？", "", "允许并查看"),
            Op::LocalDefinition | Op::Cancel | Op::Revoke | Op::Suggest(..) => unreachable!(),
        }
    }
    pub fn target(&self) -> String {
        let root = self.binding.root.as_ref();
        if self.op.account() {
            let login = self
                .agent
                .as_ref()
                .map(|c| c.home.as_str())
                .or_else(|| root.map(ProjectRoot::login))
                .unwrap_or("当前登录账号");
            return format!("SSH   {}   ·   {}", self.binding.host, login);
        }
        let Some(root) = root else {
            return self.binding.host.clone();
        };
        if matches!(self.op, Op::Rename | Op::ApplyRename) {
            return format!(
                "{}   ·   {}/{}   ·   {}",
                self.binding.host,
                root.physical(),
                self.file,
                self.symbol
            );
        }
        format!("{}   ·   {}", self.binding.host, root.physical())
    }
    pub fn note(&self) -> &'static str {
        match self.op {
            Op::Build => "读取子目录源码并替换该模块旧索引",
            Op::Path(_) => "本次会话可执行该工具，请核实路径",
            Op::Probe => "检查版本，未确认的候选工具不运行",
            Op::InstallAgent => "在私有目录并排安装，不改原代理、PATH 或项目授权。完成后复查。",
            Op::Deploy(_) => "校验、安装并复查远端工具，请核实来源",
            Op::Remove(..) => "仅删除下方托管版本",
            Op::ApplyRename => "仅修改当前缓冲区，可撤销。保存仍需单独确认",
            Op::Rename if self.authorized => "仅接受当前文件修改，先预览后应用",
            Op::Authorize
            | Op::Definition
            | Op::Outline
            | Op::Fuzzy
            | Op::Declaration
            | Op::References
            | Op::Preview
            | Op::Rename
                if !self.authorized =>
            {
                "仅限可信项目。可发送未保存全文，Java 可能导入构建脚本"
            }
            _ => "查询远端索引，最多 100 项",
        }
    }
}

pub(crate) struct Symbols {
    binding: Binding,
    pub hits: Matches,
}
impl Symbols {
    pub fn title(&self) -> String {
        format!(
            "{}   ·   {} 项   {}",
            self.hits.source.label(),
            self.hits.items.len(),
            self.hits.note
        )
    }
    pub fn label(&self, n: usize) -> (String, String) {
        let hit = &self.hits.items[n];
        if self.hits.source != Provider::Ctags && !hit.signature.is_empty() {
            return (
                format!("{}    {}:{}", hit.signature, hit.path, hit.line),
                self.hits.source.label().into(),
            );
        }
        (
            format!(
                "{}  {}:{}    {}",
                hit.name, hit.path, hit.line, hit.signature
            ),
            self.hits.source.label().into(),
        )
    }
}

fn relative<'a>(root: &ProjectRoot, path: &'a str) -> Option<&'a str> {
    if !root.contains(path) {
        return None;
    }
    path.strip_prefix(root.path())?.strip_prefix('/')
}

fn device_tree(path: &str) -> bool {
    path.ends_with(".dts") || path.ends_with(".dtsi")
}

fn symbol_char(c: char, dts: bool) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$') || (dts && c == '-')
}

// Cursor columns count Unicode scalar values. Bound work even on minified code.
fn symbol_at(chars: impl Iterator<Item = char>, column: usize, dts: bool) -> Option<String> {
    let word = |c| symbol_char(c, dts);
    let chars: Vec<_> = chars.take(514).collect();
    if column > chars.len() {
        return None;
    }
    let mut a = column;
    while a > 0 && word(chars[a - 1]) {
        a -= 1;
    }
    let mut b = column;
    while b < chars.len() && word(chars[b]) {
        b += 1;
    }
    let s: String = chars[a..b].iter().collect();
    (!s.is_empty() && s.len() <= 256).then_some(s)
}

fn rename_preview(text: &str, plan: &rpc::RenamePlan) -> String {
    use std::fmt::Write;
    let mut value = format!("{} → {} · {} 处", plan.old, plan.new, plan.offsets.len());
    let mut last = 0;
    let mut line = 1;
    for &pos in &plan.offsets {
        let prefix = &text[last..pos];
        line += prefix.bytes().filter(|&b| b == b'\n').count();
        last = pos;
        let before = &text[..pos];
        let prefix = before
            .char_indices()
            .rev()
            .take(40)
            .take_while(|(_, c)| *c != '\n')
            .last()
            .map_or(pos, |(i, _)| i);
        let left = &text[prefix..pos];
        let right: String = text[pos + plan.old.len()..]
            .chars()
            .take(55)
            .take_while(|&c| c != '\n')
            .collect();
        let _ = write!(
            value,
            "\n{line}   {}[{} → {}]{}",
            left.trim_start(),
            plan.old,
            plan.new,
            right.trim_end()
        );
    }
    value
}

fn query_position(ed: &Editor) -> (usize, usize) {
    // Double-click places the active cursor just after the selected identifier.
    // Use its first scalar instead, since LSP positions are half-open.
    let dts = ed
        .origin
        .remote()
        .is_some_and(|file| device_tree(&file.path));
    if let Some(((row, start), (end_row, end))) = ed.doc.selection()
        && row == end_row
        && end - start <= 256
        && ed
            .doc
            .line_chars_from(row, start)
            .take(end - start)
            .all(|ch| symbol_char(ch, dts))
    {
        return (row, start);
    }
    ed.doc.cursor()
}

impl Workspace {
    // Cached diagnostics only. Never probe SSH or start a language server as
    // a side effect of displaying the context menu.
    pub(crate) fn semantic_unavailable(&self) -> Option<&'static str> {
        let tab = self.tabs.get(self.active)?;
        let file = tab.remote_file()?;
        let Content::Code(editor) = &tab.content else {
            return None;
        };
        if editor.doc.syntax_input().is_none() {
            return Some("文档过大");
        }
        let provider = rpc::preferred(&file.path);
        if !rpc::supports_navigation(&file.path) {
            return Some("需 C/C++ 或 Java");
        }
        let Some(desk) = self.desk() else {
            return Some("需重连 SSH");
        };
        let Some(root) = desk.bound_project().filter(|p| p.contains(&file.path)) else {
            return Some("需绑定项目");
        };
        let report = &desk.index.for_root(Some(root))?.catalog.as_ref()?.report;
        match provider {
            Provider::Clangd if report.get(Tool::Clangd).found.is_err() => Some("缺 clangd"),
            Provider::Jdtls if report.get(Tool::Java).found.is_err() => Some("缺 JDK"),
            Provider::Jdtls if report.get(Tool::Jdtls).found.is_err() => Some("缺 jdtls"),
            Provider::Jdtls if report.hints.java_project == Some(false) => Some("缺 Java 项目配置"),
            _ => None,
        }
    }

    pub(crate) fn local_index_label(&self) -> Option<String> {
        let Content::Code(e) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let Origin::Local(path) = &e.origin else {
            return None;
        };
        let root = self.navigation.root.as_ref()?;
        if !path.starts_with(root) {
            return None;
        }
        if css_path(path) {
            return Some("CSS · 本地".into());
        }
        let language = workspace::language(path)?;
        let provider = match language {
            "c" | "cpp" => "clangd",
            "rust" => "rust-analyzer",
            _ => "TypeScript",
        };
        let granted = self
            .navigation
            .access
            .as_ref()
            .is_some_and(|a| &a.root == root && a.language == language);
        Some(format!(
            "{provider} · {}",
            if granted { "已授权" } else { "本地" }
        ))
    }

    pub(crate) fn index_label(&self) -> Option<String> {
        let Some(desk) = self.desk() else {
            return self.local_index_label();
        };
        let owner = self.live_intel_owner()?;
        let root = desk.bound_project()?;
        if self.tabs[self.active]
            .remote_file()
            .is_some_and(|file| !root.contains(&file.path))
        {
            return None;
        }
        if let Some(busy) = desk.index.busy {
            return Some(format!("{busy}…"));
        }
        let Some(state) = desk
            .index
            .for_root(Some(root))
            .filter(|s| s.authorized(&owner))
        else {
            return Some("○ 启用索引".into());
        };
        let provider = self.tabs[self.active]
            .remote_file()
            .map(|file| rpc::preferred(&file.path));
        let source = state
            .source
            .filter(|s| *s == Provider::Ctags || provider.is_none_or(|p| p == *s));
        if let Some(Provider::Ctags) = source {
            let module = state
                .module
                .rsplit('/')
                .next()
                .filter(|m| !m.is_empty())
                .unwrap_or("已查询");
            return Some(format!("ctags · {module}"));
        }
        if let Some(p) = source {
            return Some(format!("{} · 就绪", p.label()));
        }
        if let Some(c) = &state.catalog {
            let found = |tool| c.report.get(tool).found.is_ok();
            match provider {
                Some(Provider::Clangd) if found(Tool::Clangd) => {
                    return Some("clangd · 已探测".into());
                }
                Some(Provider::Jdtls) if c.report.hints.java_project == Some(false) => {
                    return Some("Java · 缺项目配置".into());
                }
                Some(Provider::Jdtls) if found(Tool::Jdtls) && found(Tool::Java) => {
                    return Some("jdtls · 已探测".into());
                }
                _ => {}
            }
        }
        Some("索引 · 已授权".into())
    }

    fn index_status(&mut self, message: String, error: bool) {
        self.status = message.clone();
        if self.appearance_open() {
            if error {
                self.appearance.error = message;
            } else {
                self.appearance.notice = message;
            }
        }
    }

    pub(crate) fn dev_tools_open(&self) -> bool {
        matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::DevTools))
    }

    pub(crate) fn release_agent_offer(&mut self) {
        if let Some(i) = self.tool_desk_index()
            && let Some(desk) = self.tabs[i].desk_mut()
            && desk
                .index
                .agent
                .as_ref()
                .is_some_and(bootstrap::Check::can_install)
        {
            desk.index.agent = None;
            self.status = "已关闭代理部署通道，可重新检查环境".into();
        }
    }

    pub(crate) fn open_dev_tools(&mut self, cx: &mut Context<Self>) {
        if self.tool_desk_index().is_some()
            && self.operation.is_none()
            && self.picker.is_none()
            && self.prompt.is_none()
        {
            self.status.clear();
            self.ask(Mode::DevTools);
        } else {
            self.status = "请切换到已连接的 SSH 标签，完成当前操作后再试".into();
        }
        cx.notify();
    }

    pub(super) fn current_symbol(&self) -> Option<String> {
        let Content::Code(editor) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        let file = editor.origin.remote()?;
        let (row, col) = query_position(editor);
        let dts = device_tree(&file.path);
        symbol_at(
            editor.doc.line_chars_from(row, col.saturating_sub(257)),
            col.min(257),
            dts,
        )
    }

    pub(super) fn set_jump_hint(
        &mut self,
        message: impl Into<String>,
        symbol: Option<String>,
        show_compile_cmd: bool,
        show_dev_tools: bool,
    ) {
        let raw = message.into();
        let legacy_agent = compdb::is_legacy_compdb_error(&raw);
        let no_agent = raw.contains("索引代理不可用") || raw.contains("尚未部署配套工具代理");
        let (auth_root, file_path) = match self.tabs.get(self.active).and_then(Tab::remote_file) {
            Some(file) => (
                self.project_for(file).map(|p| p.physical().to_owned()),
                Some(file.path.clone()),
            ),
            None => (None, None),
        };
        let kernel_sub = auth_root
            .as_deref()
            .zip(file_path.as_deref())
            .and_then(|(root, file)| compdb::detect_kernel_dir(root, Some(file)))
            .filter(|k| auth_root.as_deref() != Some(k.as_str()));
        let ctags_module = auth_root
            .as_deref()
            .zip(file_path.as_deref())
            .and_then(|(root, file)| compdb::detect_module_dir(root, file));
        let display_message = if no_agent {
            "当前主机未部署代理（无需服务器权限）：点「无代理直找定义」可直接用自带 rg/grep 跳过 extern 直跳 .c 定义，零上传零写入。".into()
        } else if legacy_agent {
            if let Some(k) = &kernel_sub {
                let name = k.rsplit('/').next().unwrap_or("kernel");
                format!(
                    "远端代理版本较旧，不会自动查找 {name}/compile_commands.json。可一键同步/生成编译库（已有则秒同步），或先索引当前模块。"
                )
            } else {
                "远端代理版本较旧，请一键同步/生成编译库或升级配套代理。".into()
            }
        } else {
            raw
        };
        self.jump_hint = Some(JumpHint {
            message: display_message,
            symbol,
            show_compile_cmd: !no_agent && (show_compile_cmd || legacy_agent),
            show_dev_tools,
            legacy_agent,
            ctags_module,
        });
    }

    pub(crate) fn jump_hint_banner(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let hint = self.jump_hint.as_ref()?;
        if self.prompt.is_some() || self.picker.is_some() {
            return None;
        }
        let p = self.theme.palette();
        let top = f32::from(active_bounds.origin.y) + 12.;
        let pane_right_gap = (room - f32::from(active_bounds.right())).max(0.);
        let inset = if minimap_width > 0. {
            minimap_width + 16.
        } else {
            16.
        };
        let right = pane_right_gap + inset;
        let max_w = (f32::from(active_bounds.size.width) - inset - 16.).clamp(220., 380.);
        let mut actions = div().flex().items_center().flex_wrap().gap(px(6.)).pt_1();
        if let Some(sym) = hint.symbol.clone().filter(|s| agentless::valid_symbol(s)) {
            let primary = !hint.show_compile_cmd && hint.message.contains("无代理直找定义");
            actions = actions.child(
                div()
                    .id("jump-hint-agentless")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(if primary { rgba(p.soft) } else { rgb(p.hover) })
                    .text_color(rgb(if primary { p.accent } else { p.primary }))
                    .text_size(px(11.5))
                    .when(primary, |d| d.font_weight(FontWeight::MEDIUM))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                    .child("无代理直找定义")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.jump_hint = None;
                        w.focus(&s.focus);
                        s.agentless_definition(sym.clone(), cx);
                        cx.notify();
                    })),
            );
        }
        if hint.show_compile_cmd {
            let sync = hint.legacy_agent;
            let primary_label = if sync {
                "一键同步/生成编译库"
            } else {
                "一键生成编译库"
            };
            actions = actions.child(
                div()
                    .id("jump-hint-compile-run")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(rgba(p.soft))
                    .text_color(rgb(p.accent))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(primary_label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.jump_hint = None;
                        w.focus(&s.focus);
                        s.generate_compdb_one_click(true, sync, cx);
                        cx.notify();
                    })),
            );
        }
        if let Some(module) = hint.ctags_module.clone() {
            let primary = !hint.show_compile_cmd;
            actions = actions.child(
                div()
                    .id("jump-hint-ctags-module")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(if primary { rgba(p.soft) } else { rgb(p.hover) })
                    .text_color(rgb(if primary { p.accent } else { p.primary }))
                    .text_size(px(11.5))
                    .when(primary, |d| d.font_weight(FontWeight::MEDIUM))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                    .child("快速索引此模块")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.jump_hint = None;
                        w.focus(&s.focus);
                        s.quick_ctags_module(module.clone(), cx);
                        cx.notify();
                    })),
            );
        }
        if let Some(sym) = hint.symbol.clone() {
            let label = format!("搜索「{}」", middle_ellipsis(&sym, 14));
            actions = actions.child(
                div()
                    .id("jump-hint-search")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(rgb(p.hover))
                    .text_color(rgb(p.primary))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.jump_hint = None;
                        w.focus(&s.focus);
                        s.directory_search_prefill(sym.clone());
                        cx.notify();
                    })),
            );
        }
        if hint.show_dev_tools {
            actions = actions.child(
                div()
                    .id("jump-hint-devtools")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .bg(rgb(p.hover))
                    .text_color(rgb(p.secondary))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .hover(move |d| d.text_color(rgb(p.primary)))
                    .child("远端开发工具")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.jump_hint = None;
                        s.open_dev_tools(cx);
                    })),
            );
        }
        if hint.show_compile_cmd {
            actions = actions.child(
                div()
                    .id("jump-hint-compile-cmd")
                    .px_2()
                    .py(px(3.))
                    .rounded(px(R_SM))
                    .text_color(rgb(p.muted))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .hover(move |d| d.text_color(rgb(p.primary)))
                    .child("复制命令")
                    .on_click(cx.listener(|s, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(KERNEL_COMPDB_CMD.into()));
                        s.status =
                            "已复制自动探测命令：若产出 [] 会自动查找 ../out/KERNEL_OBJ 重跑"
                                .into();
                        s.jump_hint = None;
                        cx.notify();
                    })),
            );
        }
        Some(
            div()
                .id("jump-hint-banner")
                .absolute()
                .top(px(top))
                .right(px(right))
                .max_w(px(max_w))
                .px_3()
                .py_2()
                .rounded(px(R_SM))
                .bg(rgb(p.elevated))
                .border_1()
                .border_color(rgba(p.edge))
                .shadow_md()
                .occlude()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(rgb(p.primary))
                                .child(hint.message.clone()),
                        )
                        .child(
                            div()
                                .id("jump-hint-close")
                                .flex_none()
                                .px_1()
                                .rounded(px(3.))
                                .cursor_pointer()
                                .text_color(rgb(p.muted))
                                .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                .child(crate::icons::icon("close", crate::icons::IconSize::Marker, p.muted))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.jump_hint = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(actions),
        )
    }

    pub(crate) fn ask_index(&mut self, op: Op, cx: &mut Context<Self>) {
        if matches!(op, Op::LocalDefinition) {
            if self.local_index_label().is_some() {
                self.close_settings(cx);
                self.language(Some(Feature::Definition), cx);
            }
            return;
        }
        if matches!(op, Op::Revoke) {
            if let Some(i) = self.tool_desk_index()
                && let Some(d) = self.tabs[i].desk_mut()
            {
                d.index.revoke();
                self.index_status("已撤销本次索引授权".into(), false);
            }
            return;
        }
        if matches!(op, Op::Cancel) {
            if let Some(cancel) = self
                .tool_desk_index()
                .and_then(|i| self.tabs[i].desk())
                .and_then(|d| d.index.cancel.as_ref())
            {
                cancel.store(true, Ordering::Release);
                self.index_status("正在取消索引…".into(), false);
            }
            return;
        }
        match self.index_prompt(op) {
            Ok(Prompt {
                mode: Mode::Index(req),
                value,
            }) if req.op.immediate(req.authorized, &value)
                || (req.tools() && matches!(op, Op::Probe)) =>
            {
                self.run_index(*req, value, cx);
            }
            Ok(prompt) => self.prompt = Some(prompt),
            Err(error) => {
                self.index_status(error.into(), true);
                if matches!(op, Op::Definition) {
                    let sym = self.current_symbol();
                    let need_db = error.contains("compile_commands");
                    self.set_jump_hint(error, sym, need_db, true);
                }
            }
        }
    }

    fn index_prompt(&self, op: Op) -> Result<Prompt, &'static str> {
        const PROJECT: &str = "请在原 SSH 标签按 Ctrl+Shift+E 确认具体项目目录，再查询代码";
        let i = self.tool_desk_index().ok_or(PROJECT)?;
        let Content::Shell(sh) = &self.tabs[i].content else {
            return Err(PROJECT);
        };
        if sh.term.exited() {
            return Err("SSH 会话已结束，请重新连接");
        }
        let desk = self.tabs[i].desk().ok_or(PROJECT)?;
        let owner = desk.owner();
        let root = desk.bound_project();
        if root.is_none() && !op.account() {
            return Err(PROJECT);
        }
        let state = (desk.index.project.as_ref() == root).then_some(&desk.index);
        if self.is_publishing() || self.tool_change || desk.index.busy.is_some() {
            return Err("请先等待当前远端操作结束");
        }
        let catalog = state.and_then(|s| s.catalog.as_ref());
        let mut request = Request {
            approval: Approval::new(),
            op,
            return_settings: self.appearance_open(),
            return_tools: self.dev_tools_open(),
            agent: state.and_then(|s| s.agent.clone()).filter(|_| op.account()),
            authorized: state.is_some_and(|s| s.authorized(&owner)),
            binding: Binding {
                owner,
                generation: Rc::downgrade(&desk.index.generation),
                host: desk.host.clone(),
                root: root.cloned(),
                origin: None,
            },
            file: String::new(),
            symbol: String::new(),
            version: String::new(),
            package: None,
            rename: None,
        };
        let value = match op {
            Op::Authorize => "F12 定义    Ctrl+Shift+O 大纲    Ctrl+T 符号".into(),
            Op::Probe => "forge-remote-agent · clangd · Universal Ctags · JDT LS + JDK".into(),
            Op::InstallAgent => {
                let check = request
                    .agent
                    .as_ref()
                    .filter(|c| c.can_install() && c.for_host(&desk.host))
                    .ok_or("请重新检查代理状态")?;
                let hash = bootstrap::digest().ok_or("本机未内置 Linux 代理")?;
                format!(
                    "Linux {}   ·   forge-remote-agent\n{}/.local/share/forgeterm/agents/{hash}\nSHA-256  {hash}",
                    check.arch, check.home
                )
            }
            Op::Path(t) => state
                .map(|s| s.paths.entry(t).to_owned())
                .unwrap_or_default(),
            Op::Suggest(t, n) => {
                let relative = catalog
                    .and_then(|c| c.report.hints.for_tool(t).get(n))
                    .ok_or("请重新探测项目预置工具")?;
                request.op = Op::Path(t);
                format!("{}/{relative}", root.ok_or(PROJECT)?.physical())
            }
            Op::Deploy(t) => {
                let b = catalog
                    .and_then(|c| c.bundle(t))
                    .ok_or("请先探测匹配的工具包")?;
                if catalog.is_some_and(|c| c.report.get(t).managed.contains(&b.version)) {
                    return Err("该版本已托管，不会覆盖");
                }
                request.package = Some(b.clone());
                format!(
                    "Linux {}   ·   {:.1} MiB   ·   ~/.local/share/forgeterm/tools/{}/{}/\n{}  {}",
                    b.arch,
                    b.bytes() as f64 / 1048576.,
                    b.name,
                    b.version,
                    if matches!(t, Tool::Jdtls) {
                        "整包 SHA-256"
                    } else {
                        "程序 SHA-256"
                    },
                    b.sha256()
                )
            }
            Op::Remove(t, i) => {
                let v = catalog
                    .and_then(|c| c.report.get(t).managed.get(i))
                    .ok_or("请先更新托管版本列表")?;
                request.version = v.clone();
                format!("~/.local/share/forgeterm/tools/{}/{v}/", t.name())
            }
            Op::Build => {
                let selected = desk
                    .folder
                    .as_ref()
                    .and_then(|f| relative(root?, &f.path))
                    .filter(|p| rpc::valid_module(p));
                selected
                    .or_else(|| state.map(|s| s.module.as_str()))
                    .unwrap_or_default()
                    .to_owned()
            }
            Op::Definition
            | Op::Outline
            | Op::Fuzzy
            | Op::Declaration
            | Op::References
            | Op::Preview
            | Op::Rename => {
                let Content::Code(editor) = &self.tabs[self.active].content else {
                    return Err(PROJECT);
                };
                let file = editor.origin.remote().ok_or(PROJECT)?;
                request.binding.origin = Some(Place::at(editor));
                request.file = relative(root.ok_or(PROJECT)?, &file.path)
                    .ok_or(PROJECT)?
                    .to_owned();
                if matches!(op, Op::Outline) {
                    request.file.clone()
                } else {
                    let (row, col) = query_position(editor);
                    let dts = device_tree(&file.path);
                    let symbol = symbol_at(
                        editor.doc.line_chars_from(row, col.saturating_sub(257)),
                        col.min(257),
                        dts,
                    );
                    if matches!(op, Op::Fuzzy) {
                        symbol.unwrap_or_default()
                    } else {
                        request.symbol = symbol.ok_or("请将光标放在符号名称上")?;
                        if !matches!(op, Op::Definition) && !rpc::supports_navigation(&request.file)
                        {
                            return Err(
                                "此文件仅支持 ctags 定义与大纲，语义查询需要 C/C++ 或 Java",
                            );
                        }
                        if matches!(op, Op::Rename) {
                            return Ok(Prompt {
                                mode: Mode::Index(Box::new(request)),
                                value: String::new(),
                            });
                        }
                        format!(
                            "{}    ·    {}:{}    ·    {}",
                            request.symbol,
                            request.file,
                            row + 1,
                            rpc::preferred(&request.file).label()
                        )
                    }
                }
            }
            Op::Cancel | Op::Revoke | Op::LocalDefinition | Op::ApplyRename => unreachable!(),
        };
        Ok(Prompt {
            mode: Mode::Index(Box::new(request)),
            value,
        })
    }

    pub(crate) fn pick_symbol(&mut self, results: Symbols, n: usize, cx: &mut Context<Self>) {
        let Some(hit) = results.hits.items.get(n) else {
            return;
        };
        let key = results.binding;
        if !key.valid(self) || !self.desk().is_some_and(|d| d.index.authorized(&key.owner)) {
            self.status = "会话或文档已变化，已忽略旧结果".into();
            return;
        }
        let Some(root) = &key.root else { return };
        let file = RemoteFile {
            host: root.host().into(),
            path: format!("{}/{}", root.path(), hit.path),
        };
        if self.project_for(&file).as_ref() != Some(root) {
            self.status = "跳转目标超出已确认项目".into();
            return;
        }
        let location = Some((hit.line as usize - 1, String::new()));
        if let Some(i) = self
            .tabs
            .iter()
            .position(|tab| tab.remote_file() == Some(&file))
        {
            if i == self.active {
                self.remember_location();
            }
            if self.activate_remote(i, Some(key.owner)) {
                self.reveal_remote_match(location);
            }
        } else {
            self.read_remote(file, location, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Op, State, Tool, symbol_at};
    use crate::bridge;
    use std::rc::Rc;
    #[test]
    fn grants_are_ssh_owner_and_binding_specific() {
        let first = bridge::Desk::new("same-host".into());
        let second = bridge::Desk::new("same-host".into());
        let mut state = State::default();
        let generation = Rc::downgrade(&state.generation);
        let owner = first.owner();
        assert!(!state.authorized(&owner));
        state.grant = Some(owner.clone());
        assert!(state.current(&generation) && state.authorized(&owner));
        assert!(!state.authorized(&second.owner()));
        state.revoke();
        assert!(!state.authorized(&owner));
        state.grant = Some(owner.clone());
        // Rebinding even the same directory drops the previous generation.
        state = State::default();
        assert!(!state.current(&generation));
        assert!(!state.authorized(&owner));
        state.grant = Some(owner.clone());
        drop(first);
        assert!(!state.authorized(&owner));
        assert!(!state.authorized(&bridge::Desk::new("same-host".into()).owner()));
    }

    #[test]
    fn grants_skip_lookup_confirmation_only_and_preserve_empty_query_input() {
        for op in [
            Op::Definition,
            Op::Outline,
            Op::Fuzzy,
            Op::Preview,
            Op::References,
            Op::Declaration,
        ] {
            assert!(!op.immediate(false, "drm"));
            assert!(op.immediate(true, "drm"));
        }
        assert!(!Op::Fuzzy.immediate(true, " "));
        for op in [
            Op::Probe,
            Op::Path(Tool::Java),
            Op::Suggest(Tool::Clangd, 0),
            Op::Build,
            Op::Rename,
            Op::ApplyRename,
            Op::Deploy(Tool::Clangd),
            Op::Remove(Tool::Ctags, 0),
        ] {
            assert!(!op.immediate(true, "drm"));
        }
    }

    #[test]
    fn selection_start_is_a_symbol_position_only_for_a_single_identifier() {
        use super::{Content, RemoteFile, Tab, query_position};
        for (ext, col) in [("c", 7), ("cpp", 7), ("java", 7), ("dts", 0), ("dtsi", 0)] {
            let file = RemoteFile {
                host: "fixture".into(),
                path: format!("./demo.{ext}"),
            };
            let tab = Tab::from_remote(file, "foo-bar".into()).unwrap();
            let Content::Code(mut ed) = tab.content else {
                panic!()
            };
            ed.doc.select_all();
            assert_eq!(query_position(&ed), (0, col));
            ed.doc.select_word(0, 5);
            assert_eq!(query_position(&ed), (0, 4));
        }
    }

    #[test]
    fn symbol_uses_scalar_columns_and_does_not_splice_operators() {
        assert_eq!(
            symbol_at("a->启动_usb();".chars(), 5, false).unwrap(),
            "启动_usb"
        );
        assert_eq!(
            symbol_at("rockchip-drm".chars(), 12, true).unwrap(),
            "rockchip-drm"
        );
        assert_eq!(symbol_at("x-y".chars(), 2, false).unwrap(), "y");
        assert_eq!(symbol_at("  ".chars(), 1, false), None);
        assert_eq!(symbol_at("a".repeat(600).chars(), 257, false), None);
    }
}
