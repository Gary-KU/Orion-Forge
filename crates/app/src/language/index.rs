//! Desktop side of the opt-in Linux project index. A task holds one verified
//! project and one SSH owner. No path or host comes from the displayed label.
use super::*;
use crate::picker::{Choices, Picker};
use forge_remote::{
    browser::ProjectRoot,
    toolchain::{Paths, Report, Tool},
};
use forge_remote_agent::{
    index::{self as rpc, Action as Query, Client, Matches, Provider, ResultSet},
    install::{self, Bundle},
};
use std::sync::Mutex;
mod run;

#[derive(Clone, Copy)]
pub(crate) enum Op {
    Probe,
    Path(Tool),
    Deploy(Tool),
    Remove(Tool, usize),
    Build,
    Cancel,
    Definition,
    Fuzzy,
    Outline,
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
    client: Arc<Mutex<Client>>,
    pub paths: Paths,
    pub catalog: Option<Catalog>,
    module: String,
    source: Option<Provider>,
    pub busy: Option<&'static str>,
    cancel: Option<Arc<AtomicBool>>,
}
impl State {
    pub fn for_root(&self, project: Option<&ProjectRoot>) -> Option<&Self> {
        project
            .filter(|p| self.project.as_ref() == Some(p))
            .map(|_| self)
    }
    pub fn label(&self, project: Option<&ProjectRoot>) -> Option<&'static str> {
        let s = self.for_root(project)?;
        s.busy.or(s.source.map(Provider::label))
    }
    pub fn building(&self) -> bool {
        self.cancel.is_some()
    }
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
    root: ProjectRoot,
    origin: Option<Place>,
}
impl Binding {
    fn locate(&self, s: &Workspace) -> Option<usize> {
        s.tabs.iter().position(|tab| {
            matches!(&tab.content,Content::Shell(sh) if !sh.term.exited())
                && tab.desk().is_some_and(|d| {
                    self.owner.ptr_eq(&d.owner()) && d.bound_project() == Some(&self.root)
                })
        })
    }
    fn valid(&self, s: &Workspace) -> bool {
        self.locate(s).is_some_and(|i| Some(i) == s.desk_index())
            && self
                .origin
                .as_ref()
                .is_none_or(|p| s.tabs.get(s.active).is_some_and(|t| p.matches(t)))
    }
}
pub(crate) struct Request {
    binding: Binding,
    op: Op,
    file: String,
    symbol: String,
    package: Option<Bundle>,
    version: String,
}
impl Request {
    pub fn changes_tools(&self) -> bool {
        matches!(self.op, Op::Deploy(_) | Op::Remove(..))
    }
    pub fn settings(&self) -> bool {
        !matches!(self.op, Op::Definition | Op::Outline | Op::Fuzzy)
    }
    pub fn editable(&self) -> bool {
        matches!(self.op, Op::Build | Op::Fuzzy | Op::Path(_))
    }
    pub fn labels(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self.op {
            Op::Build => (
                "folder",
                "构建或重建此模块的索引？",
                "相对目录，例如 drivers/gpu/drm",
                "开始索引",
            ),
            Op::Probe => ("code", "检查远端开发工具？", "", "探测"),
            Op::Path(t) => ("code", t.label(), "远程绝对路径，留空自动查找", "设置路径"),
            Op::Deploy(_) => ("code", "部署此离线包到当前账号？", "", "确认部署"),
            Op::Remove(..) => ("code", "移除此托管版本？", "", "确认卸载"),
            Op::Definition => ("code", "查询远程定义？", "", "本次允许"),
            Op::Fuzzy => ("code", "搜索当前项目的符号", "键入部分符号名", "查找"),
            Op::Outline => ("code", "从模块索引读取文件大纲？", "", "读取"),
            Op::Cancel => unreachable!(),
        }
    }
    pub fn target(&self) -> String {
        format!(
            "{}   ·   {}",
            self.binding.root.host(),
            self.binding.root.physical()
        )
    }
    pub fn note(&self) -> &'static str {
        match self.op {
            Op::Build => {
                "仅索引所填子目录。读取可见源码，使用远端私有快照，替换该模块旧索引。Ctrl+U 清空。"
            }
            Op::Path(_) => {
                "仅用于当前 SSH 项目会话。JAVA_HOME 填 JDK 目录，其余填可信可执行文件。Ctrl+U 清空。"
            }
            Op::Probe => {
                "通过 SSH 检查版本，可运行自定义和 AOSP 预置工具。仅用于可信工程。本机只检查随身包。"
            }
            Op::Deploy(_) => {
                "核验 SHA-256 后通过 SFTP 上传并执行版本自检。请确认来源可信并点击部署。"
            }
            Op::Remove(..) => "仅删除下方受管版本。系统与工程自带工具不受影响。",
            Op::Definition if rpc::preferred(&self.file) != Provider::Ctags => {
                "本次通过 SSH 发送当前全文（含未保存修改）与光标。可运行工程工具、读取头文件或项目元数据。仅限可信工程。失败时查询 ctags。"
            }
            _ => "只查询远端现有 ctags 索引，最多 100 项。无索引时请到「远程与集成」选择模块。",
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

// Cursor columns count Unicode scalar values. Bound work even on minified code.
fn symbol_at(chars: impl Iterator<Item = char>, column: usize, dts: bool) -> Option<String> {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$') || (dts && c == '-');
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

impl Workspace {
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

    pub(crate) fn ask_index(&mut self, op: Op) {
        if matches!(op, Op::Cancel) {
            if let Some(cancel) = self.desk().and_then(|d| d.index.cancel.as_ref()) {
                cancel.store(true, Ordering::Release);
                self.index_status("正在取消索引…".into(), false);
            }
            return;
        }
        match self.index_prompt(op) {
            Ok(prompt) => self.prompt = Some(prompt),
            Err(error) => self.index_status(error.into(), true),
        }
    }

    fn index_prompt(&self, op: Op) -> Result<Prompt, &'static str> {
        const PROJECT: &str = "请在原 SSH 标签按 Ctrl+Shift+E 确认具体项目目录，再使用远端工具";
        let owner = self.live_intel_owner().ok_or(PROJECT)?;
        let desk = self.desk().ok_or(PROJECT)?;
        let root = desk.bound_project().ok_or(PROJECT)?;
        let state = desk.index.for_root(Some(root));
        if self.is_publishing() || self.tool_change || desk.index.busy.is_some() {
            return Err("请先等待当前远端操作结束");
        }
        let catalog = state.and_then(|s| s.catalog.as_ref());
        let mut request = Request {
            op,
            binding: Binding {
                owner,
                root: root.clone(),
                origin: None,
            },
            file: String::new(),
            symbol: String::new(),
            version: String::new(),
            package: None,
        };
        let value=match op{
            Op::Probe=>"forge-remote-agent    ·    clangd    ·    Universal Ctags    ·    jdtls    ·    JDK".into(),
            Op::Path(t)=>state.map(|s|s.paths.entry(t).to_owned()).unwrap_or_default(),
            Op::Deploy(t)=>{
                let b=catalog.and_then(|c|c.bundle(t)).ok_or("请先探测匹配的工具包")?;
                request.package=Some(b.clone());
                format!("Linux {}   ~/.local/share/forgeterm/tools/{}/{}/\nSHA-256  {}",b.arch,b.name,b.version,b.sha256())
            }
            Op::Remove(t,i)=>{
                let v=catalog.and_then(|c|c.report.get(t).managed.get(i)).ok_or("请先更新托管版本列表")?;
                request.version=v.clone();
                format!("~/.local/share/forgeterm/tools/{}/{v}/",t.name())
            }
            Op::Build=>{
                let selected=desk.folder.as_ref().and_then(|f|relative(root,&f.path)).filter(|p|rpc::valid_module(p));
                selected.or_else(||state.map(|s|s.module.as_str())).unwrap_or_default().to_owned()
            }
            Op::Definition|Op::Outline|Op::Fuzzy=>{
                let Content::Code(editor)=&self.tabs[self.active].content else{return Err(PROJECT);};
                let file=editor.origin.remote().ok_or(PROJECT)?;
                request.binding.origin=Some(Place::at(editor));
                request.file=relative(root,&file.path).ok_or(PROJECT)?.to_owned();
                if matches!(op,Op::Fuzzy){String::new()}
                else if matches!(op,Op::Outline){request.file.clone()}
                else {
                    let (row,col)=editor.doc.cursor();
                    let dts=file.path.ends_with(".dts")||file.path.ends_with(".dtsi");
                    request.symbol=symbol_at(editor.doc.line_chars_from(row,col.saturating_sub(257)),col.min(257),dts).ok_or("请将光标放在符号名称上")?;
                    format!("{}    ·    {}:{}    ·    {}",request.symbol,request.file,row+1,rpc::preferred(&request.file).label())
                }
            }
            Op::Cancel=>unreachable!(),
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
        if !key.valid(self) {
            self.status = "会话或文档已变化，已忽略旧结果".into();
            return;
        }
        let file = RemoteFile {
            host: key.root.host().into(),
            path: format!("{}/{}", key.root.path(), hit.path),
        };
        if self.project_for(&file).as_ref() != Some(&key.root) {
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
    use super::symbol_at;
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
