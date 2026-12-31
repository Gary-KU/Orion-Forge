use super::*;
use forge_project::tree::{self, Entry};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod hits;
pub(crate) use hits::{LocalPosition, SearchHit};

const MAX_ROWS: usize = 4096;

fn validate_local_entry_name(name: &str) -> Result<&str, String> {
    if name.is_empty() || name.trim().is_empty() {
        return Err("名称不能为空".into());
    }
    if name.len() > 4096 {
        return Err("路径过长（最多 4096 字节）".into());
    }
    if name.contains('\\') {
        return Err("路径请使用正斜杠 / 分隔，不能包含反斜杠".into());
    }
    if name.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}'
                    | '\u{200e}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            )
    }) {
        return Err("名称包含不允许的控制字符".into());
    }
    if name.starts_with('/') || name.ends_with('/') {
        return Err("路径不能以斜杠 / 开头或结尾".into());
    }
    for seg in name.split('/') {
        if seg.is_empty() {
            return Err("路径不能包含连续斜杠 //".into());
        }
        if seg.len() > 255 {
            return Err("名称过长（单段最多 255 字节）".into());
        }
        if matches!(seg, "." | "..") {
            return Err("路径段不能为 . 或 ..".into());
        }
        if seg.contains([':', '*', '?', '"', '<', '>', '|']) {
            return Err("名称不能包含非法字符 < > : \" | ? *".into());
        }
        if seg.ends_with(['.', ' ']) {
            return Err("名称不能以空格或句点结尾".into());
        }
        let stem = seg
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                n.chars().count() == 1
                    && n.starts_with([
                        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
                    ])
            })
        });
        if reserved {
            return Err("名称为系统保留设备名，请更换其他名称".into());
        }
    }
    Ok(name)
}

fn resolve_local_entry_target(root: &Path, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = validate_local_entry_name(name)?;
    if dir.is_absolute()
        || !dir
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err("目标目录不在当前项目内".into());
    }
    let mut target = if dir.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(dir)
    };
    for seg in name.split('/') {
        target.push(seg);
    }
    if !target.starts_with(root) {
        return Err("目标路径超出当前项目目录".into());
    }
    Ok(target)
}

fn create_local_entry_on_disk(
    root: &Path,
    dir: &Path,
    name: &str,
    is_dir: bool,
) -> Result<PathBuf, String> {
    let target = resolve_local_entry_target(root, dir, name)?;
    let canon_root =
        std::fs::canonicalize(root).map_err(|e| format!("无法访问项目根目录 · {e}"))?;
    let parent = target.parent().ok_or_else(|| "目标目录无效".to_owned())?;
    let rel_parent = parent
        .strip_prefix(root)
        .map_err(|_| "目标路径超出当前项目目录".to_owned())?;

    // Check every existing ancestor before creating missing intermediate directories so
    // symlinks/junctions pointing outside `root` can never be traversed by `create_dir_all`.
    let mut cursor = root.to_path_buf();
    let mut canon_cursor = canon_root.clone();
    for comp in rel_parent.components() {
        let std::path::Component::Normal(seg) = comp else {
            return Err("目标路径超出当前项目目录".into());
        };
        cursor.push(seg);
        match std::fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let canon_seg = std::fs::canonicalize(&cursor)
                        .map_err(|e| format!("无法访问目标目录 · {e}"))?;
                    if !canon_seg.starts_with(&canon_root) {
                        return Err("目标路径超出当前项目目录".into());
                    }
                    if !canon_seg.is_dir() {
                        return Err("父路径不是目录，无法创建".into());
                    }
                    canon_cursor = canon_seg;
                } else if meta.is_dir() {
                    let canon_seg = std::fs::canonicalize(&cursor)
                        .map_err(|e| format!("无法访问目标目录 · {e}"))?;
                    if !canon_seg.starts_with(&canon_root) {
                        return Err("目标路径超出当前项目目录".into());
                    }
                    canon_cursor = canon_seg;
                } else {
                    return Err("父路径已存在同名文件，无法创建目录".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !canon_cursor.starts_with(&canon_root) {
                    return Err("目标路径超出当前项目目录".into());
                }
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建上级目录失败 · {e}"))?;
                break;
            }
            Err(e) => return Err(format!("无法访问目标目录 · {e}")),
        }
    }

    let canon_parent =
        std::fs::canonicalize(parent).map_err(|e| format!("目标目录不存在或无法访问 · {e}"))?;
    if !canon_parent.starts_with(&canon_root) {
        return Err("目标路径超出当前项目目录".into());
    }
    let result = if is_dir {
        std::fs::create_dir(&target)
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map(|_| ())
    };
    result.map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => "已存在同名文件或目录，未覆盖".to_owned(),
        _ => format!("创建失败 · {e}"),
    })?;
    Ok(target)
}

pub struct Row {
    pub entry: Entry,
    pub depth: usize,
    pub expanded: bool,
}

struct Loading {
    relative: PathBuf,
    cancel: Arc<AtomicBool>,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[cfg(windows)]
fn local_rel_key(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().replace('/', "\\").to_lowercase())
}

#[cfg(not(windows))]
fn local_rel_key(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// Strip `root` from `path` using `crate::layout::local_key` so Windows case
/// and verbatim `\\?\` prefixes match consistently.
pub(crate) fn local_rel_path(root: &Path, path: &Path) -> Option<PathBuf> {
    let root_key = crate::layout::local_key(root);
    let path_key = crate::layout::local_key(path);
    let rel = path_key.strip_prefix(&root_key).ok()?;
    (!rel.as_os_str().is_empty()).then(|| rel.to_path_buf())
}

pub(crate) fn local_rel_eq(a: &Path, b: &Path) -> bool {
    local_rel_key(a) == local_rel_key(b)
}

fn is_app_install_dir(path: &Path, exe_dir: Option<&Path>) -> bool {
    exe_dir.is_some_and(|dir| crate::layout::local_key(path) == crate::layout::local_key(dir))
}

#[derive(Default)]
pub struct Project {
    pub hits: Vec<Arc<SearchHit>>,
    /// A full-text search finished (possibly with zero hits) and has not been
    /// cleared, so the panel can say "no matches" instead of showing nothing.
    pub searched: bool,
    pub rows: Vec<Row>,
    pub has_tree: bool,
    pub show_tree: bool,
    loading: Option<Loading>,
    cancel: Arc<AtomicBool>,
}

impl Project {
    pub fn tree_busy(&self) -> bool {
        self.loading.is_some()
    }

    pub fn loading(&self, relative: &Path) -> bool {
        self.loading
            .as_ref()
            .is_some_and(|l| l.relative == relative)
    }

    fn finish_loading(&mut self, token: &Arc<AtomicBool>) -> bool {
        // A stale callback must not clear the next job, even for the same directory.
        if self
            .loading
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(&job.cancel, token))
        {
            self.loading = None;
            return true;
        }
        false
    }

    pub fn tree_index(&self, relative: &Path) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| r.entry.relative == relative)
            .or_else(|| {
                #[cfg(windows)]
                {
                    let key = local_rel_key(relative);
                    self.rows
                        .iter()
                        .position(|r| local_rel_key(&r.entry.relative) == key)
                }
                #[cfg(not(windows))]
                None
            })
    }

    pub fn replace_root(&mut self, entries: Vec<Entry>) -> Result<(), String> {
        if entries.len() > MAX_ROWS {
            return Err("文件树已达 4096 项，请先折叠其他目录".into());
        }
        self.has_tree = true;
        self.show_tree = true;
        self.rows = entries
            .into_iter()
            .map(|entry| Row {
                entry,
                depth: 0,
                expanded: false,
            })
            .collect();
        Ok(())
    }

    fn insert(&mut self, relative: &Path, entries: Vec<Entry>) -> Result<(), String> {
        if self.rows.len() + entries.len() > MAX_ROWS {
            return Err("文件树已达 4096 项，请先折叠其他目录".into());
        }
        let (start, depth) = if relative.as_os_str().is_empty() {
            self.has_tree = true;
            self.show_tree = true;
            (0, 0)
        } else {
            let index = self.tree_index(relative).ok_or("目录已关闭")?;
            let parent = &mut self.rows[index];
            if !parent.entry.is_dir || parent.expanded {
                return Err("目录状态已变化".into());
            }
            parent.expanded = true;
            (index + 1, parent.depth + 1)
        };
        self.rows.splice(
            start..start,
            entries.into_iter().map(|entry| Row {
                entry,
                depth,
                expanded: false,
            }),
        );
        Ok(())
    }

    pub fn has_expanded(&self) -> bool {
        self.rows.iter().any(|row| row.expanded)
    }

    pub fn collapse_all(&mut self) -> bool {
        if !self.has_expanded() {
            return false;
        }
        self.rows.retain(|row| row.depth == 0);
        for row in &mut self.rows {
            row.expanded = false;
        }
        true
    }

    fn collapse(&mut self, index: usize) {
        self.rows[index].expanded = false;
        let depth = self.rows[index].depth;
        let start = index + 1;
        let count = self.rows[start..]
            .iter()
            .take_while(|row| row.depth > depth)
            .count();
        self.rows.drain(start..start + count);
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Workspace {
    pub fn open_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load_tree(path, PathBuf::new(), cx);
    }

    pub(crate) fn collapse_all_local(&mut self, cx: &mut Context<Self>) {
        let had_loading = self.project.loading.take().is_some();
        if self.project.collapse_all() {
            self.panels
                .keyboard
                .tree
                .scroll_to_item(0, ScrollStrategy::Top);
            self.status = "已折叠全部目录".into();
        } else if had_loading {
            self.status = "已取消目录读取".into();
        } else {
            self.status = "当前没有已展开的目录".into();
        }
        cx.notify();
    }

    pub fn activate_tree(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.project.rows.get(index) else {
            return;
        };
        let relative = row.entry.relative.clone();
        let (dir, expanded) = (row.entry.is_dir, row.expanded);
        self.prompt = None;
        self.dismiss();
        self.status.clear();
        let cancel = self.project.loading(&relative);
        self.project.loading = None;
        if !dir {
            self.open_checked(self.cwd.join(relative), None, Some(self.cwd.clone()), cx);
        } else if expanded {
            self.project.collapse(index);
            self.paint
                .motion
                .disclose(crate::motion::Branch::Folder(relative), false);
        } else if !cancel {
            self.load_tree(self.cwd.clone(), relative, cx);
        }
        cx.notify();
    }

    pub(crate) fn start_new_local_entry(
        &mut self,
        dir: PathBuf,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        self.status.clear();
        if !dir.as_os_str().is_empty()
            && let Some(index) = self.project.tree_index(&dir)
            && self.project.rows[index].entry.is_dir
            && !self.project.rows[index].expanded
            && !self.project.loading(&dir)
        {
            self.load_tree(self.cwd.clone(), dir.clone(), cx);
        }
        self.prompt = Some(Prompt {
            mode: Mode::NewLocalEntry { dir, is_dir },
            value: String::new(),
        });
        cx.notify();
    }

    pub(crate) fn create_local_entry(
        &mut self,
        dir: PathBuf,
        name: String,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        let valid_name = match validate_local_entry_name(&name) {
            Ok(valid) => valid.to_owned(),
            Err(err) => {
                self.status = err;
                self.prompt = Some(Prompt {
                    mode: Mode::NewLocalEntry { dir, is_dir },
                    value: name,
                });
                cx.notify();
                return;
            }
        };
        if let Err(err) = resolve_local_entry_target(&self.cwd, &dir, &valid_name) {
            self.status = err;
            cx.notify();
            return;
        }
        let root = self.cwd.clone();
        self.status = if is_dir {
            "正在新建本地文件夹…".into()
        } else {
            "正在新建本地文件…".into()
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (base, rel, entry_name) = (root.clone(), dir.clone(), valid_name.clone());
            let created = cx
                .background_executor()
                .spawn(async move { create_local_entry_on_disk(&base, &rel, &entry_name, is_dir) })
                .await;
            let _ = this.update(cx, |s, cx| {
                match created {
                    Ok(target) => {
                        let done_status = if is_dir {
                            format!("已创建本地文件夹 {valid_name}")
                        } else {
                            format!("已创建本地文件 {valid_name}")
                        };
                        s.status = done_status.clone();
                        if s.cwd == root {
                            if !dir.as_os_str().is_empty()
                                && let Some(index) = s.project.tree_index(&dir)
                                && s.project.rows[index].expanded
                            {
                                s.project.collapse(index);
                            }
                            s.load_tree_and_open(
                                root,
                                dir,
                                (!is_dir).then_some(target),
                                Some(done_status),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        s.status = err;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn expand_local_chain(
        &mut self,
        root: PathBuf,
        mut remaining: Vec<PathBuf>,
        target_file: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if crate::layout::local_key(&self.cwd) != crate::layout::local_key(&root)
            || !self.project.has_tree
        {
            return;
        }
        while !remaining.is_empty() {
            let rel = remaining.remove(0);
            let Some(idx) = self.project.tree_index(&rel) else {
                return;
            };
            if self.project.rows[idx].expanded {
                continue;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            self.project.loading = Some(Loading {
                relative: rel.clone(),
                cancel: cancel.clone(),
            });
            let (base, dir, token) = (root.clone(), rel.clone(), cancel.clone());
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { tree::list(&base, &dir, &token) })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    if !s.project.finish_loading(&cancel)
                        || crate::layout::local_key(&s.cwd) != crate::layout::local_key(&root)
                    {
                        return;
                    }
                    match result {
                        Ok(entries) => match s.project.insert(&rel, entries) {
                            Ok(()) => {
                                s.expand_local_chain(root, remaining, target_file, cx);
                            }
                            Err(err) => {
                                if !matches!(err.as_str(), "目录已关闭" | "目录状态已变化")
                                    && s.jobs.operation.is_none()
                                {
                                    s.status = err;
                                }
                            }
                        },
                        Err(err) => {
                            if s.jobs.operation.is_none() {
                                s.status = err;
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        if let Some(rel) = local_rel_path(&root, &target_file)
            && let Some(idx) = self.project.tree_index(&rel)
        {
            self.panels
                .keyboard
                .tree
                .scroll_to_item(idx, ScrollStrategy::Center);
            cx.notify();
        }
    }

    fn load_tree(&mut self, root: PathBuf, relative: PathBuf, cx: &mut Context<Self>) {
        self.load_tree_and_open(root, relative, None, None, cx);
    }

    fn load_tree_and_open(
        &mut self,
        root: PathBuf,
        relative: PathBuf,
        open_after: Option<PathBuf>,
        done_status: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let refresh_same_root = relative.as_os_str().is_empty()
            && self.project.has_tree
            && crate::layout::local_key(&self.cwd) == crate::layout::local_key(&root);
        let ticket = (relative.as_os_str().is_empty() && !refresh_same_root)
            .then(|| self.ticket("正在打开项目…"));
        let cancel = Arc::new(AtomicBool::new(false));
        self.project.loading = Some(Loading {
            relative: relative.clone(),
            cancel: cancel.clone(),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (base, dir, token) = (root.clone(), relative.clone(), cancel.clone());
            let result = cx
                .background_executor()
                .spawn(async move { tree::list(&base, &dir, &token) })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !s.project.finish_loading(&cancel) {
                    return;
                }
                cx.notify();
                if let Some(ticket) = ticket {
                    if ticket.upgrade().is_none() {
                        return;
                    }
                    s.jobs.operation = None;
                    // Commit a new root only after validation succeeds. The previous
                    // project and open tabs remain usable on a failed directory read.
                    if result.is_ok() {
                        let exe_dir = std::env::current_exe()
                            .ok()
                            .and_then(|p| p.parent().map(Path::to_path_buf));
                        s.jobs.language_worker = Default::default();
                        s.navigation.set_root(root.clone());
                        if !is_app_install_dir(&root, exe_dir.as_deref()) {
                            s.recents.project(&root);
                        }
                        s.cwd = root.clone();
                        s.project = Project::default();
                        s.reveal_section(Section::Project);
                    }
                } else if refresh_same_root
                    && crate::layout::local_key(&s.cwd) != crate::layout::local_key(&root)
                {
                    return;
                }
                let status = match result {
                    Ok(entries) => {
                        let empty = entries.is_empty();
                        let count = entries.len();
                        let inserted = if refresh_same_root {
                            s.project.replace_root(entries)
                        } else {
                            s.project.insert(&relative, entries)
                        };
                        match inserted {
                            Err(e) => done_status.unwrap_or(e),
                            Ok(()) => {
                                if refresh_same_root {
                                    s.reveal_section(Section::Project);
                                } else if !relative.as_os_str().is_empty()
                                    && s.panels.section == Section::Project
                                {
                                    s.paint
                                        .motion
                                        .disclose(crate::motion::Branch::Folder(relative), true);
                                }
                                if let Some(msg) = done_status {
                                    msg
                                } else if empty {
                                    "没有可见文件".into()
                                } else if refresh_same_root {
                                    format!("已刷新项目目录  ·  {count} 项")
                                } else {
                                    String::new()
                                }
                            }
                        }
                    }
                    Err(e) => e,
                };
                // An expansion may finish while a different command owns the footer.
                if s.jobs.operation.is_none() {
                    s.status = status;
                }
                if let Some(target) = open_after
                    && s.cwd == root
                {
                    s.open_checked(target, None, Some(s.cwd.clone()), cx);
                }
            });
        })
        .detach();
    }

    pub fn search(&mut self, query: String, cx: &mut Context<Self>) {
        self.project.cancel.store(true, Ordering::Release);
        self.project.cancel = Arc::default();
        self.project.hits.clear();
        self.project.searched = false;
        self.reveal_section(Section::Project);
        self.project.show_tree = false;
        let cancel = self.project.cancel.clone();
        let root = self.cwd.clone();
        self.status = "正在扫描项目…".into();
        cx.spawn(async move |this, cx| {
            let token = cancel.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    forge_project::search(&root, &query, &token).map(|hits| {
                        hits.into_iter()
                            .map(|hit| Arc::new(SearchHit::new(hit, &root, &query)))
                            .collect::<Vec<_>>()
                    })
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                match found {
                    Ok(hits) => {
                        s.status = format!("{} 项结果，最多显示 100 项", hits.len());
                        s.project.hits = hits;
                        s.project.searched = true;
                    }
                    Err(err) => s.status = err,
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Workspace {
    pub fn move_page(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        let Some((page, count)) = e.doc.page() else {
            if matches!(key, "home" | "end") {
                if key == "home" {
                    e.doc.set_cursor(0, 0);
                } else {
                    e.doc.set_cursor(usize::MAX, usize::MAX);
                }
                e.reveal(self.grid, &self.prefs);
            }
            return;
        };
        let next = match key {
            "home" => 0,
            "end" => count - 1,
            "pageup" => page.saturating_sub(1),
            _ => (page + 1).min(count - 1),
        };
        self.page_log(if key == "end" { u64::MAX } else { next }, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Entry, Loading, MAX_ROWS, Project, SearchHit, create_local_entry_on_disk,
        is_app_install_dir, local_rel_eq, local_rel_path, resolve_local_entry_target,
        validate_local_entry_name,
    };
    use std::{
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            relative: name.into(),
            is_dir,
        }
    }

    #[test]
    fn collapse_removes_descendants_only_and_rejects_late_children() {
        let mut p = Project::default();
        p.insert(Path::new(""), vec![entry("a", true), entry("b", true)])
            .unwrap();
        p.insert(Path::new("a"), vec![entry("a/c", true)]).unwrap();
        p.insert(Path::new("a/c"), vec![entry("a/c/f", false)])
            .unwrap();
        p.insert(Path::new("b"), vec![entry("b/file", false)])
            .unwrap();
        assert_eq!(p.tree_index(Path::new("a/c/f")), Some(2));
        assert!(p.insert(Path::new("a"), vec![]).is_err());
        p.collapse(0);
        assert!(p.insert(Path::new("a/c"), vec![]).is_err());
        assert_eq!(p.tree_index(Path::new("b/file")), Some(2));
        assert!(!p.rows[0].expanded);
        assert!(p.rows[1].expanded);
        assert!(p.has_expanded());
        assert!(p.collapse_all());
        assert_eq!(p.rows.len(), 2);
        assert!(!p.has_expanded());
        assert!(!p.collapse_all());
    }

    #[test]
    fn stale_root_response_cannot_clear_a_new_request_for_the_same_path() {
        let mut p = Project::default();
        let old = Arc::new(AtomicBool::new(false));
        let new = Arc::new(AtomicBool::new(false));
        for cancel in [old.clone(), new.clone()] {
            p.loading = Some(Loading {
                relative: Default::default(),
                cancel,
            });
        }
        assert!(old.load(Ordering::Acquire));
        assert!(!p.finish_loading(&old));
        assert!(p.tree_busy());
        assert!(p.finish_loading(&new));
        assert!(!p.tree_busy());
    }

    #[test]
    fn overflow_keeps_parent_collapsed_and_replacing_project_cancels_jobs() {
        let mut p = Project::default();
        p.insert(Path::new(""), vec![entry("a", true)]).unwrap();
        let entries = (0..MAX_ROWS).map(|_| entry("a/file", false)).collect();
        assert!(p.insert(Path::new("a"), entries).is_err());
        assert_eq!(p.rows.len(), 1);
        assert!(!p.rows[0].expanded);
        let search = p.cancel.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        p.loading = Some(Loading {
            relative: "a".into(),
            cancel: cancel.clone(),
        });
        drop(p);
        assert!(cancel.load(Ordering::Acquire));
        assert!(search.load(Ordering::Acquire));
    }

    #[test]
    fn local_entry_name_rejects_invalid_and_reserved_inputs() {
        for bad in [
            "",
            "   ",
            ".",
            "..",
            "/",
            "/src/main.rs",
            "src/main.rs/",
            "src//main.rs",
            "src/./main.rs",
            "src/../main.rs",
            "a\\b",
            "src\\utils\\helper.rs",
            "foo\0",
            "foo\nbar",
            "src/foo\0/bar",
            "a:b",
            "C:/repo/a.rs",
            "foo.",
            "foo ",
            "src/bar./a.rs",
            "src/bar /a.rs",
            "src/ /a.rs",
            "CON",
            "con",
            "PRN",
            "AUX",
            "NUL",
            "nul.txt",
            "COM1",
            "COM9",
            "LPT1",
            "LPT2.log",
            "src/CON/file.rs",
            "src/aux.rs",
            "src/com1.txt",
            "src/lpt9",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "src/a<b/c.rs",
            "a\u{202e}b",
        ] {
            assert!(validate_local_entry_name(bad).is_err(), "{bad:?}");
        }
        for good in [
            "main.rs",
            "README.md",
            "新文件.txt",
            "sub_dir",
            "a.b.c",
            "src/utils/helper.rs",
            "a/b/c",
            ".github/workflows/ci.yml",
            "src/console.rs",
            "src/com10.rs",
        ] {
            assert_eq!(validate_local_entry_name(good).unwrap(), good);
        }
        let long_seg = "a".repeat(256);
        assert!(validate_local_entry_name(&long_seg).is_err());
    }

    #[test]
    fn local_entry_creation_is_atomic_and_confined_to_project_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let dir_path = create_local_entry_on_disk(root, Path::new(""), "src", true).unwrap();
        assert_eq!(dir_path, root.join("src"));
        assert!(dir_path.is_dir());

        let file_path =
            create_local_entry_on_disk(root, Path::new("src"), "main.rs", false).unwrap();
        assert_eq!(file_path, root.join("src").join("main.rs"));
        assert!(file_path.is_file());

        let nested_file =
            create_local_entry_on_disk(root, Path::new("src"), "utils/deep/helper.rs", false)
                .unwrap();
        assert_eq!(
            nested_file,
            root.join("src").join("utils").join("deep").join("helper.rs")
        );
        assert!(nested_file.is_file());

        let nested_dir =
            create_local_entry_on_disk(root, Path::new(""), "a/b/c", true).unwrap();
        assert_eq!(nested_dir, root.join("a").join("b").join("c"));
        assert!(nested_dir.is_dir());

        std::fs::write(&file_path, b"keep").unwrap();
        let dup_file =
            create_local_entry_on_disk(root, Path::new("src"), "main.rs", false).unwrap_err();
        assert!(
            dup_file.contains("已存在同名文件或目录，未覆盖"),
            "{dup_file}"
        );
        assert_eq!(std::fs::read(&file_path).unwrap(), b"keep");

        std::fs::write(&nested_file, b"nested-keep").unwrap();
        let dup_nested =
            create_local_entry_on_disk(root, Path::new("src"), "utils/deep/helper.rs", false)
                .unwrap_err();
        assert!(
            dup_nested.contains("已存在同名文件或目录，未覆盖"),
            "{dup_nested}"
        );
        assert_eq!(std::fs::read(&nested_file).unwrap(), b"nested-keep");

        let dup_dir = create_local_entry_on_disk(root, Path::new(""), "src", true).unwrap_err();
        assert!(
            dup_dir.contains("已存在同名文件或目录，未覆盖"),
            "{dup_dir}"
        );

        let file_as_parent =
            create_local_entry_on_disk(root, Path::new("src"), "main.rs/child.rs", false)
                .unwrap_err();
        assert!(file_as_parent.contains("父路径已存在同名文件"), "{file_as_parent}");

        assert!(resolve_local_entry_target(root, Path::new(".."), "escape.txt").is_err());
        assert!(resolve_local_entry_target(root, root, "abs.txt").is_err());
        assert!(resolve_local_entry_target(root, Path::new(""), "../escape.txt").is_err());
        assert!(resolve_local_entry_target(root, Path::new("src"), "a/../escape.txt").is_err());
    }

    #[test]
    fn replace_root_preserves_hits_and_guards_overflow() {
        let mut p = Project::default();
        p.insert(Path::new(""), vec![entry("a", true)]).unwrap();
        p.insert(Path::new("a"), vec![entry("a/old.rs", false)])
            .unwrap();
        let hit = Arc::new(SearchHit::new(
            forge_project::Hit {
                path: PathBuf::from("C:/repo/src/main.rs"),
                row: 0,
                preview: "fn main() {}".into(),
                matched: None,
            },
            Path::new("C:/repo"),
            "main",
        ));
        p.hits.push(hit.clone());

        p.replace_root(vec![entry("new.rs", false)]).unwrap();
        assert!(p.has_tree);
        assert!(p.show_tree);
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].entry.relative, Path::new("new.rs"));
        assert!(!p.rows[0].expanded);
        assert_eq!(p.hits.len(), 1);
        assert!(Arc::ptr_eq(&p.hits[0], &hit));

        let too_many = (0..=MAX_ROWS).map(|_| entry("f", false)).collect();
        assert!(p.replace_root(too_many).is_err());
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].entry.relative, Path::new("new.rs"));
        assert_eq!(p.hits.len(), 1);
    }

    #[test]
    fn local_rel_path_normalizes_root_and_case() {
        #[cfg(windows)]
        {
            let root = Path::new(r"\\?\C:\Users\Demo\Repo");
            let file = Path::new(r"c:/users/demo/repo/Src/Main.rs");
            let rel = local_rel_path(root, file).unwrap();
            assert!(local_rel_eq(&rel, Path::new(r"src\Main.rs")));
            assert!(local_rel_path(root, root).is_none());
            assert!(local_rel_path(root, Path::new(r"C:\Users\Demo\Repo2\a.rs")).is_none());

            let mut p = Project::default();
            p.insert(Path::new(""), vec![entry(r"Src\Main.rs", false)])
                .unwrap();
            assert_eq!(p.tree_index(&rel), Some(0));
        }
        #[cfg(not(windows))]
        {
            let root = Path::new("/tmp/repo");
            let file = Path::new("/tmp/repo/src/main.rs");
            let rel = local_rel_path(root, file).unwrap();
            assert!(local_rel_eq(&rel, Path::new("src/main.rs")));
            assert!(local_rel_path(root, root).is_none());
        }
    }

    #[test]
    fn is_app_install_dir_matches_exe_dir_and_rejects_others() {
        let default_project = Project::default();
        assert!(!default_project.has_tree);
        assert!(!default_project.show_tree);

        assert!(!is_app_install_dir(Path::new("/opt/forgeterm"), None));
        assert!(is_app_install_dir(
            Path::new("/opt/forgeterm"),
            Some(Path::new("/opt/forgeterm"))
        ));
        assert!(!is_app_install_dir(
            Path::new("/home/user/repo"),
            Some(Path::new("/opt/forgeterm"))
        ));
        #[cfg(windows)]
        {
            assert!(is_app_install_dir(
                Path::new(r"\\?\D:\App\ForgeTerm"),
                Some(Path::new(r"d:/app/forgeterm/"))
            ));
            assert!(!is_app_install_dir(
                Path::new(r"D:\App\ForgeTerm\docs"),
                Some(Path::new(r"D:\App\ForgeTerm"))
            ));
            assert!(!is_app_install_dir(
                Path::new(r"D:\App\ForgeTerm2"),
                Some(Path::new(r"D:\App\ForgeTerm"))
            ));
        }
    }
}
