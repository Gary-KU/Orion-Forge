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
    index_error::{ErrorCode, IndexError},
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

pub(crate) const KERNEL_COMPDB_CMD: &str = r#"if [ ! -f scripts/clang-tools/gen_compile_commands.py ]; then echo "Please cd into kernel directory first (e.g. cd kernel-5.10)"; else python3 scripts/clang-tools/gen_compile_commands.py -o compile_commands.json && if [ "$(wc -c < compile_commands.json)" -le 10 ]; then OBJ=$(find ../out ../out_krn out out_krn -maxdepth 6 -type d -name KERNEL_OBJ 2>/dev/null | head -n 1); if [ -z "$OBJ" ]; then CFG=$(find build ../out ../out_krn out out_krn -maxdepth 4 -type f -name .config 2>/dev/null | head -n 1); [ -n "$CFG" ] && OBJ=$(dirname "$CFG"); fi; if [ -n "$OBJ" ]; then echo "Found out-of-tree: $OBJ"; python3 scripts/clang-tools/gen_compile_commands.py -d "$OBJ" -o compile_commands.json; else echo "WARN: compile_commands.json is empty ([]). Rerun with: -d <OBJ_DIR> -o compile_commands.json"; fi; fi; ls -lh compile_commands.json; fi"#;
pub(crate) const AOSP_COMPDB_CMD: &str =
    "source build/envsetup.sh && lunch && SOONG_GEN_COMPDB=1 m nothing";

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
    ImportClangdZip,
    ImportJdtlsKit,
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
    retry_definition: Option<String>,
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
            Op::LocalDefinition
            | Op::Cancel
            | Op::Revoke
            | Op::Suggest(..)
            | Op::ImportClangdZip
            | Op::ImportJdtlsKit => unreachable!(),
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
            Op::ImportClangdZip => "本机校验并导入官方 clangd-linux-*.zip 离线包",
            Op::ImportJdtlsKit => "本机校验并缓存官方 jdt-language-server-*.tar.gz 离线包",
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
    definition: bool,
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

pub(crate) fn physical_file(root: &ProjectRoot, path: &str) -> Option<String> {
    relative(root, path).map(|file| format!("{}/{file}", root.physical()))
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

mod navigation;
mod requests;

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
