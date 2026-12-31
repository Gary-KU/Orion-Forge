//! Prompt copy, target resolution, and multi-line paste preview formatting.
use super::*;

pub(super) fn paste_preview(text: &str) -> String {
    const MAX_LINES: usize = 40;
    let cleaned = text.replace("\r\n", "\n").replace('\r', "\n");
    if cleaned.split('\n').nth(8).is_none() {
        return board::preview(text);
    }
    let notice = if text.chars().any(forge_terminal::forbidden_paste_char) {
        "已阻止不安全控制符"
    } else {
        "请核对发送内容"
    };
    let mut lines = cleaned.split('\n');
    let mut snippet = Vec::new();
    for (i, line) in lines.by_ref().take(MAX_LINES).enumerate() {
        let mut chars = line.chars();
        let part: String = chars
            .by_ref()
            .take(120)
            .flat_map(char::escape_debug)
            .collect();
        snippet.push(format!(
            "{:02}   {}{}",
            i + 1,
            part,
            if chars.next().is_some() { "…" } else { "" }
        ));
    }
    let more = lines.count();
    let count = snippet.len() + more;
    if more > 0 {
        snippet.push(format!("… 还有 {more} 行"));
    }
    format!(
        "{} 字节 · {} 行 · {notice}\n{}",
        text.len(),
        count,
        snippet.join("\n")
    )
}

pub(super) struct PromptMeta<'a> {
    pub(super) glyph: &'static str,
    pub(super) label: &'static str,
    pub(super) hint: &'static str,
    pub(super) submit: &'static str,
    pub(super) discard_name: Option<&'a str>,
    pub(super) unsafe_paste: bool,
    pub(super) note: Option<&'a str>,
    pub(super) target: Option<String>,
}

impl Workspace {
    pub(super) fn prompt_meta<'a>(&'a self, p: &'a Prompt) -> PromptMeta<'a> {
        let (glyph, label, hint, submit) = match &p.mode {
            Mode::Restore(_) => ("layout", "合并已保存的本地布局？保留当前标签", "", "合并"),
            Mode::Keys
            | Mode::Appearance
            | Mode::Hub
            | Mode::Switch(_)
            | Mode::Quick(_)
            | Mode::SerialLog(_)
            | Mode::SerialTools(_)
            | Mode::Publish(_) => {
                unreachable!("custom review panel")
            }
            Mode::Replace(_) => (
                "upload",
                "原位保存并保留备份",
                "输入大写 SAVE 后确认",
                "保存原文件",
            ),
            Mode::Intel(_) => ("code", "发送当前全文、路径和光标到远端？", "", "本次允许"),
            Mode::Index(req) => req.labels(),
            Mode::DevTools => unreachable!("handled by dev_tools_panel"),
            Mode::GitLink(_) => ("git", "允许 Git Graph 读取这个仓库？", "", "本次只读"),
            Mode::Upload(..) => ("upload", "上传到私有目录？若目标存在将停止", "", "上传"),
            Mode::DropUpload(offer) if offer.authorizing() => {
                ("upload", "允许写入挂载项目？", "", "仅本次上传")
            }
            Mode::DropUpload(_)
                if p.value.starts_with('/')
                    && self.desk().is_some_and(|d| {
                        d.scope.as_ref().is_some_and(|scope| {
                            scope.root().starts_with('/') && scope.resolve_ft(&p.value).is_some()
                        })
                    }) =>
            {
                (
                    "upload",
                    "挂载项目 · 核对后需单独授权",
                    "远程路径，含文件名",
                    "核对路径",
                )
            }
            Mode::DropUpload(_) => ("upload", "确认 SFTP 上传", "远程路径，含文件名", "确认上传"),
            Mode::Mkdir(_) => ("folder", "新建远程目录", "仅输入一级目录名", "新建"),
            Mode::NewRemoteEntry { is_dir: true, .. } => (
                "folder-plus",
                "新建远程文件夹",
                "名称或路径，如 a/b/new_dir",
                "创建",
            ),
            Mode::NewRemoteEntry { is_dir: false, .. } => (
                "file-plus",
                "新建远程文件",
                "文件名或路径，如 a/b/helper.cpp",
                "创建",
            ),
            Mode::NewLocalEntry { is_dir: true, .. } => (
                "folder-plus",
                "新建文件夹",
                "名称或路径，如 a/b/new_dir",
                "创建",
            ),
            Mode::NewLocalEntry { is_dir: false, .. } => (
                "file-plus",
                "新建文件",
                "文件名或路径，如 a/b/helper.cpp",
                "创建",
            ),
            Mode::AgentSearch(_) => ("search", "远程搜索", "输入搜索内容", "搜索"),
            Mode::AddSftp => (
                "star",
                "收藏 SFTP",
                "名称 | user@host:port | 可选分组",
                "收藏",
            ),
            Mode::FilterProfiles => (
                "search",
                "筛选收藏会话",
                "名称、分组、主机或协议",
                "保留筛选",
            ),
            Mode::DeleteProfile => ("trash", "移除本地收藏？", "", "确认移除"),
            Mode::ConfirmFollow => ("link", "跟随 SSH 目录变化？", "", "启用跟随"),
            Mode::RemoteDirectory { .. } => (
                "folder",
                "核对远程项目",
                "~ 或 ~/projects/demo",
                "核对并打开",
            ),
            Mode::Browse => ("folder", "浏览 SFTP", "user@host:port", "浏览"),
            Mode::Connect(_) => unreachable!("handled by session_dialog"),
            Mode::Sftp => ("transfer", "连接 SFTP", "user@host:port", "连接"),
            Mode::GitFilter(true) => ("folder", "提交路径", "项目内相对路径，留空清除", "筛选"),
            Mode::GitFilter(false) => ("search", "搜索提交", "标题、作者或 SHA，留空清除", "搜索"),
            Mode::Search => ("search", "全文搜索", "输入关键词，留空列出文件", "搜索"),
            Mode::Hex { .. } => ("code", "发送原始字节", "41 42 0D", "发送"),
            Mode::SerialBaud { .. } => (
                "plug",
                "切换串口波特率",
                "例如 921600 / 1000000 / 1500000",
                "切换",
            ),
            Mode::EnableFt(_) => ("terminal", "仅在可信 Bash 的空提示符下启用", "", "发送命令"),
            Mode::ConfirmFtProject(req) if req.for_git() => {
                ("git", "信任并记住当前 SSH 项目？", "", "打开 Git Graph")
            }
            Mode::ConfirmFtProject(_) => ("folder", "信任并记住这个远程项目？", "", "授权并打开"),
            Mode::Paste(_) if p.raw_paste() => {
                ("terminal", "换行可能立即执行命令", "", "按原文发送")
            }
            Mode::Paste(_) => ("terminal", "确认粘贴到当前终端？", "", "括号粘贴"),
            Mode::Discard(_) => ("file", "放弃未保存修改并关闭？", "", "放弃并关闭"),
            Mode::ReloadLocal(_) => ("file", "从磁盘重新加载？", "", "放弃修改并重载"),
        };
        let discard_name = if let Mode::Discard(id) = &p.mode {
            self.tabs.iter().find_map(|tab| {
                matches!(&tab.content, Content::Code(editor)
                    if id.ptr_eq(&std::rc::Rc::downgrade(&editor.read_id)))
                .then_some(tab.name.as_str())
            })
        } else {
            None
        };
        let unsafe_paste = matches!(p.mode, Mode::Paste(_))
            && p.value.chars().any(forge_terminal::forbidden_paste_char);
        let note = match &p.mode {
            Mode::Discard(_) => {
                Some("此操作将永久丢弃未保存修改并关闭文件，请按 Ctrl+Enter 或点击确认")
            }
            Mode::DeleteProfile => Some("移除后需重新添加该收藏，请按 Ctrl+Enter 或点击确认"),
            Mode::ReloadLocal(_) => Some("将丢弃未保存的修改和撤销记录"),
            Mode::DropUpload(offer) => Some(offer.note()),
            Mode::GitLink(_) => {
                Some("请核对 .git 链接指向的目录。文件浏览、搜索、索引均不会获得额外权限。")
            }
            Mode::ConfirmFtProject(req) if req.for_git() => {
                Some("允许读取以下项目文件和 Git 历史，不包含父目录或外置 Git 目录。")
            }
            Mode::ConfirmFtProject(_) => Some("仅读取此主机上的指定项目目录"),
            Mode::EnableFt(_) => Some("仅本次会话生效，不改启动文件"),
            Mode::Paste(_) if unsafe_paste => {
                Some("检测到隐藏或危险控制符，已禁止发送，请按 Esc 取消")
            }
            Mode::Paste(_) if p.raw_paste() => Some("未启用括号粘贴，原文可能逐行执行"),
            Mode::Paste(_) => Some("换行转为 LF，程序仍可能执行命令"),
            Mode::Replace(_) => Some(
                "仅限可信私有项目，复核后原子替换 · 区分大小写，输入不符将关闭且不写入",
            ),
            Mode::Intel(req) => Some(req.consent()),
            Mode::Index(req) => Some(req.note()),
            Mode::AgentSearch(_) => {
                Some("仅搜索当前目录 · 最多 100 项、32 MiB，建议在模块目录中搜索")
            }
            Mode::ConfirmFollow => Some("仅跟随下方目录及子目录，越界停止"),
            Mode::RemoteDirectory { reported: true, .. } => {
                Some("记住项目读取权限，登录目录仅浏览")
            }
            Mode::RemoteDirectory { .. } => Some("支持绝对路径，先核对软链接目标"),
            Mode::Browse => Some("需要已知主机与公钥"),
            Mode::AddSftp => Some("分组最多三级，用 / 分隔"),
            Mode::FilterProfiles => Some("空格分隔条件 · Ctrl+U 清空"),
            Mode::Hex { .. } => Some("发送原始字节，不转换换行"),
            Mode::SerialBaud { .. } => {
                Some("支持常用（921600 MTK · 1000000 · 1500000 RK）及任意 50 – 12000000 波特率")
            }
            Mode::NewRemoteEntry { is_dir: true, .. }
            | Mode::NewLocalEntry { is_dir: true, .. } => {
                if p.value.contains('/') {
                    Some("将自动创建多级父目录")
                } else {
                    Some("支持多级路径，如 drivers/panel/new_panel")
                }
            }
            Mode::NewRemoteEntry { is_dir: false, .. }
            | Mode::NewLocalEntry { is_dir: false, .. } => {
                if p.value.contains('/') {
                    Some("将自动创建多级父目录，不覆盖已有文件")
                } else {
                    Some("支持多级路径，如 src/helper.cpp")
                }
            }
            _ => None,
        };
        let target = match &p.mode {
            Mode::Discard(_) => discard_name.map(|name| format!("文件   {name}")),
            Mode::Hex { .. } => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::SerialBaud { port, current, .. } => {
                Some(format!("串口   {port}  ·  当前 {current}"))
            }
            Mode::DropUpload(offer) => Some(offer.summary(&p.value)),
            Mode::ConfirmFtProject(req) => Some(format!("SFTP    {}", req.host())),
            Mode::Paste(_) | Mode::EnableFt(_) => self
                .tabs
                .get(self.active)
                .map(|t| format!("发送到   {}", t.name)),
            Mode::Replace(review) => Some(review.file.label()),
            Mode::GitLink(req) => Some(format!("SSH    {}", req.target())),
            Mode::Index(req) => Some(req.target()),
            Mode::RemoteDirectory { host, .. } => Some(format!("SFTP    {host}")),
            Mode::AgentSearch(origin) => origin
                .target()
                .map(|(host, dir)| format!("目标   {host}   ·   {dir}")),
            Mode::Mkdir(panel) => match &panel.items {
                picker::Choices::Files { host, dir, .. } => {
                    Some(format!("目标   {host}   ·   {dir}"))
                }
                _ => None,
            },
            Mode::NewRemoteEntry { host, dir, .. } => {
                let dir_label = if dir.is_empty() { "~" } else { dir.as_str() };
                Some(format!("目标   {host}:{dir_label}"))
            }
            Mode::NewLocalEntry { dir, .. } => {
                let rel = dir.strip_prefix(&self.cwd).unwrap_or(dir.as_path());
                let label = if rel.as_os_str().is_empty() || rel == std::path::Path::new(".") {
                    let root = self
                        .cwd
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if root.is_empty() {
                        ".".to_owned()
                    } else {
                        root
                    }
                } else {
                    rel.display().to_string().replace('\\', "/")
                };
                Some(format!("目标   {label}"))
            }
            _ => None,
        };
        PromptMeta {
            glyph,
            label,
            hint,
            submit,
            discard_name,
            unsafe_paste,
            note,
            target,
        }
    }
}
