//! Three-tier explorer reveal for the active editor tab.
//!
//! 1. **Same host/mode & within current root**: lazily expand ancestor folders
//!    and scroll the file row into view without changing root or disabling `follow-cd`.
//! 2. **Outside current root (same host/mode)**: keep the current folder context
//!    by default; only switch root (and disable `follow-cd` for remote) when
//!    explicitly requested (`Menu::Tab` -> "在文件栏中定位") or when
//!    `prefs.auto_reveal == 2` ("跨目录切根").
//! 3. **Cross-host / mismatched session**: leave the explorer untouched.

use super::*;
use crate::bridge::Folder;
use crate::project::Project;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Return ancestor directory paths strictly between `root` and `file_path`,
/// ordered top-down. Returns `None` if `file_path` is not inside `root`.
pub(crate) fn remote_ancestors(root: &str, file_path: &str) -> Option<Vec<String>> {
    let root_norm = normalize_remote_path(root)?;
    let file_norm = normalize_remote_path(file_path)?;
    let rel = if root_norm == "/" {
        file_norm.strip_prefix('/')?
    } else {
        file_norm
            .strip_prefix(root_norm.as_str())?
            .strip_prefix('/')?
    };
    if rel.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    // Drop the filename itself; only keep ancestor directories.
    parts.pop()?;
    let mut current = root_norm;
    let mut ancestors = Vec::with_capacity(parts.len());
    for part in parts {
        if current == "/" {
            current.push_str(part);
        } else {
            current.push('/');
            current.push_str(part);
        }
        ancestors.push(current.clone());
    }
    Some(ancestors)
}

/// Parent directory of a POSIX remote path.
pub(crate) fn remote_parent(file_path: &str) -> Option<String> {
    let norm = normalize_remote_path(file_path)?;
    if norm == "/" {
        return None;
    }
    match norm.rfind('/') {
        Some(0) => Some("/".to_owned()),
        Some(idx) => Some(norm[..idx].to_owned()),
        None => None,
    }
}

fn normalize_remote_path(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = if trimmed == "/" {
        "/".to_owned()
    } else {
        trimmed.trim_end_matches('/').to_owned()
    };
    if out.is_empty() {
        out.push('/');
    }
    Some(out)
}

fn strip_local_prefix(root: &Path, file_path: &Path) -> Option<PathBuf> {
    let root_key = layout::local_key(root);
    let file_key = layout::local_key(file_path);
    let rel_key = file_key.strip_prefix(&root_key).ok()?;
    let rel_len = rel_key.components().count();
    let file_components: Vec<_> = file_path.components().collect();
    if file_components.len() < rel_len {
        return None;
    }
    let mut out = PathBuf::new();
    for component in &file_components[file_components.len() - rel_len..] {
        out.push(component.as_os_str());
    }
    Some(out)
}

fn local_rel_eq(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .replace('/', "\\")
            .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn local_tree_index(project: &Project, rel: &Path) -> Option<usize> {
    project.tree_index(rel).or_else(|| {
        project
            .rows
            .iter()
            .position(|r| local_rel_eq(&r.entry.relative, rel))
    })
}

fn remote_reveal_still_valid(
    s: &Workspace,
    editor_id: &std::rc::Weak<()>,
    host: &str,
    target_file: &str,
    expected_active: bool,
) -> bool {
    let matches_target = |tab: &Tab| match &tab.content {
        Content::Code(ed) => {
            editor_id.ptr_eq(&Rc::downgrade(&ed.read_id))
                && matches!(
                    &ed.origin,
                    Origin::Remote { file, .. } | Origin::Log { file, .. }
                        if file.host == host && file.path == target_file
                )
        }
        _ => false,
    };
    if expected_active {
        s.tabs.get(s.active).is_some_and(matches_target)
    } else {
        s.tabs.iter().any(matches_target)
    }
}

fn local_reveal_still_valid(
    s: &Workspace,
    editor_id: &std::rc::Weak<()>,
    target_file: &Path,
    expected_active: bool,
) -> bool {
    let target_key = layout::local_key(target_file);
    let matches_target = |tab: &Tab| match &tab.content {
        Content::Code(ed) => {
            editor_id.ptr_eq(&Rc::downgrade(&ed.read_id))
                && matches!(
                    &ed.origin,
                    Origin::Local(path) if layout::local_key(path) == target_key
                )
        }
        _ => false,
    };
    if expected_active {
        s.tabs.get(s.active).is_some_and(matches_target)
    } else {
        s.tabs.iter().any(matches_target)
    }
}

/// Return relative ancestor directories strictly between `root` and `file_path`,
/// ordered top-down. Returns `None` if `file_path` is not inside `root`.
pub(crate) fn local_ancestors(root: &Path, file_path: &Path) -> Option<Vec<PathBuf>> {
    let rel = strip_local_prefix(root, file_path)?;
    let parent = rel.parent()?;
    let mut current = PathBuf::new();
    let mut ancestors = Vec::new();
    for component in parent.components() {
        current.push(component);
        ancestors.push(current.clone());
    }
    Some(ancestors)
}

impl Workspace {
    /// Respect `self.prefs.auto_reveal` (0 = off, 1 = within root, 2 = switch root)
    /// without popping open a hidden sidebar or interrupting the user with status text.
    pub(crate) fn reveal_active_file_if_enabled(&mut self, cx: &mut Context<Self>) {
        if self.panels.sidebar_hidden {
            return;
        }
        match self.prefs.auto_reveal {
            1 => self.reveal_tab_in_explorer(self.active, false, false, cx),
            2 => self.reveal_tab_in_explorer(self.active, true, false, cx),
            _ => {}
        }
    }

    pub(crate) fn reveal_tab_in_explorer(
        &mut self,
        index: usize,
        allow_switch_root: bool,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.tabs.get(index).and_then(|t| match &t.content {
            Content::Code(ed) => {
                let editor_id = Rc::downgrade(&ed.read_id);
                match &ed.origin {
                    Origin::Remote { file, .. } | Origin::Log { file, .. } => Some((
                        editor_id,
                        Some(file.host.clone()),
                        file.path.clone(),
                        PathBuf::new(),
                    )),
                    Origin::Local(path) => Some((editor_id, None, String::new(), path.clone())),
                }
            }
            _ => None,
        }) else {
            return;
        };
        let expected_active = index == self.active;

        match target {
            (editor_id, Some(host), path, _) => {
                self.reveal_remote_file_in_explorer(
                    host,
                    path,
                    editor_id,
                    expected_active,
                    allow_switch_root,
                    explicit,
                    cx,
                );
            }
            (editor_id, None, _, path) => {
                self.reveal_local_file_in_explorer(
                    path,
                    editor_id,
                    expected_active,
                    allow_switch_root,
                    explicit,
                    cx,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn reveal_remote_file_in_explorer(
        &mut self,
        host: String,
        file_path: String,
        editor_id: std::rc::Weak<()>,
        expected_active: bool,
        allow_switch_root: bool,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.desk_index() else {
            if explicit {
                self.status = format!("未找到主机 {host} 的远程文件栏");
            }
            return;
        };
        let Some(desk) = self.tabs.get(shell).and_then(Tab::desk) else {
            return;
        };
        if desk.host != host {
            if explicit {
                self.status = format!("当前远程文件栏属于 {}，未切换至 {host}", desk.host);
            }
            return;
        }
        let owner = desk.owner();
        let binding = desk.bound_project().cloned();
        let current_root = desk.folder.as_ref().map(|f| f.path.clone());

        if let Some(root) = current_root
            && let Some(ancestors) = remote_ancestors(&root, &file_path)
        {
            if explicit {
                self.reveal_section(Section::Remote);
            }
            self.expand_remote_chain(
                host,
                owner,
                binding,
                ancestors,
                file_path,
                editor_id,
                expected_active,
                cx,
            );
            return;
        }

        if !allow_switch_root {
            if explicit {
                self.status = "当前文件不在左侧根目录内，可右键标签定位或开启「跨目录切根」".into();
            }
            return;
        }

        let Some(parent) = remote_parent(&file_path) else {
            return;
        };
        if explicit {
            self.reveal_section(Section::Remote);
        }
        self.open_directory_guarded(
            host.clone(),
            parent.clone(),
            Some((editor_id.clone(), file_path.clone(), expected_active)),
            cx,
        );
        let Some(op_ticket) = self.jobs.operation.as_ref().map(Arc::downgrade) else {
            return;
        };
        let wait_owner = owner;
        let wait_host = host;
        let wait_parent = normalize_remote_path(&parent).unwrap_or(parent);
        let target_file = file_path;
        cx.spawn(async move |this, cx| {
            for _ in 0..120 {
                Timer::after(std::time::Duration::from_millis(50)).await;
                let done = this.update(cx, |s, cx| {
                    if !remote_reveal_still_valid(
                        s,
                        &editor_id,
                        &wait_host,
                        &target_file,
                        expected_active,
                    ) {
                        return true;
                    }
                    let Some(shell) = s.desk_index() else {
                        return true;
                    };
                    let Some(desk) = s.tabs.get(shell).and_then(Tab::desk) else {
                        return true;
                    };
                    if !wait_owner.ptr_eq(&desk.owner()) || desk.host != wait_host {
                        return true;
                    }
                    let root_matches = desk
                        .folder
                        .as_ref()
                        .and_then(|f| normalize_remote_path(&f.path))
                        .is_some_and(|p| p == wait_parent);
                    if root_matches {
                        s.scroll_to_remote_path(&target_file, cx);
                        return true;
                    }
                    op_ticket.upgrade().is_none()
                });
                if !matches!(done, Ok(false)) {
                    break;
                }
            }
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn expand_remote_chain(
        &mut self,
        host: String,
        owner: std::rc::Weak<()>,
        binding: Option<forge_remote::browser::ProjectRoot>,
        mut remaining: Vec<String>,
        target_file: String,
        editor_id: std::rc::Weak<()>,
        expected_active: bool,
        cx: &mut Context<Self>,
    ) {
        if !remote_reveal_still_valid(self, &editor_id, &host, &target_file, expected_active) {
            return;
        }
        let Some(shell) = self.desk_index() else {
            return;
        };
        let Some(desk) = self.tabs.get_mut(shell).and_then(Tab::desk_mut) else {
            return;
        };
        if !owner.ptr_eq(&desk.owner()) || desk.host != host {
            return;
        }
        while !remaining.is_empty() {
            let dir = remaining.remove(0);
            let (_, ticket) = desk.expand_tree_branch(&dir);
            if let Some(ticket) = ticket {
                let target = dir.clone();
                let destination = host.clone();
                let scope = binding.clone();
                let waiting = Arc::downgrade(&ticket);
                let response = self
                    .jobs
                    .file_worker
                    .submit(Some(waiting.clone()), move |session| {
                        let entries = match scope {
                            Some(scope) => session.project_list(&scope, &target)?,
                            None => session.list(&destination, &target)?,
                        };
                        Ok(Folder::new(target, entries))
                    });
                let response = match response {
                    Ok(rx) => rx,
                    Err(_) => {
                        let _ = desk.finish_tree_branch(&dir, &ticket, Err("读取中断".into()));
                        cx.notify();
                        return;
                    }
                };
                drop(ticket);
                cx.spawn(async move |this, cx| {
                    let result = response
                        .recv()
                        .await
                        .unwrap_or_else(|_| Err("目录读取已中断".into()));
                    let Some(ticket) = waiting.upgrade() else {
                        return;
                    };
                    let _ = this.update(cx, |s, cx| {
                        let Some(desk) = s.tabs.iter_mut().filter_map(Tab::desk_mut).find(|d| {
                            owner.ptr_eq(&d.owner())
                                && d.host == host
                                && d.bound_project() == binding.as_ref()
                        }) else {
                            return;
                        };
                        let branch_err = desk.finish_tree_branch(&dir, &ticket, result);
                        if branch_err.is_none()
                            && remote_reveal_still_valid(
                                s,
                                &editor_id,
                                &host,
                                &target_file,
                                expected_active,
                            )
                        {
                            s.expand_remote_chain(
                                host,
                                owner,
                                binding,
                                remaining,
                                target_file,
                                editor_id,
                                expected_active,
                                cx,
                            );
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
                return;
            }
        }
        self.scroll_to_remote_path(&target_file, cx);
    }

    fn scroll_to_remote_path(&mut self, target_file: &str, cx: &mut Context<Self>) {
        let Some(target_norm) = normalize_remote_path(target_file) else {
            return;
        };
        let row_idx = self
            .desk()
            .and_then(|d| d.tree_rows())
            .and_then(|rows| {
                rows.iter().position(|r| {
                    normalize_remote_path(&r.path()).is_some_and(|p| p == target_norm)
                })
            });
        if let Some(idx) = row_idx {
            self.panels
                .keyboard
                .remote
                .scroll_to_item(idx, ScrollStrategy::Center);
            cx.notify();
        }
    }

    fn reveal_local_file_in_explorer(
        &mut self,
        path: PathBuf,
        editor_id: std::rc::Weak<()>,
        expected_active: bool,
        allow_switch_root: bool,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        if self.project.has_tree
            && let Some(ancestors) = local_ancestors(&self.cwd, &path)
        {
            if explicit {
                self.project.show_tree = true;
                self.reveal_section(Section::Project);
            }
            self.expand_local_chain(self.cwd.clone(), ancestors, path, cx);
            return;
        }
        if !allow_switch_root {
            if explicit {
                self.status = "当前文件不在左侧根目录内，可右键标签定位或开启「跨目录切根」".into();
            }
            return;
        }
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            return;
        };
        if explicit {
            self.project.show_tree = true;
            self.reveal_section(Section::Project);
        }
        self.open_project(parent.clone(), cx);
        if !self.project.tree_busy() {
            return;
        }
        let target_file = path;
        cx.spawn(async move |this, cx| {
            for _ in 0..120 {
                Timer::after(std::time::Duration::from_millis(50)).await;
                let done = this.update(cx, |s, cx| {
                    if !local_reveal_still_valid(s, &editor_id, &target_file, expected_active) {
                        return true;
                    }
                    if layout::local_key(&s.cwd) == layout::local_key(&parent)
                        && s.project.has_tree
                    {
                        if let Some(rel) = strip_local_prefix(&parent, &target_file)
                            && let Some(idx) = local_tree_index(&s.project, &rel)
                        {
                            s.panels
                                .keyboard
                                .tree
                                .scroll_to_item(idx, ScrollStrategy::Center);
                            cx.notify();
                        }
                        return true;
                    }
                    !s.project.tree_busy()
                });
                if !matches!(done, Ok(false)) {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{local_ancestors, remote_ancestors, remote_parent};
    use std::path::{Path, PathBuf};

    #[test]
    fn remote_ancestors_handles_root_trailing_slashes_and_boundary_checks() {
        assert_eq!(
            remote_ancestors(
                "/mnt/alps/vendor/mediatek",
                "/mnt/alps/vendor/mediatek/power/main/service.cpp"
            ),
            Some(vec![
                "/mnt/alps/vendor/mediatek/power".to_owned(),
                "/mnt/alps/vendor/mediatek/power/main".to_owned(),
            ])
        );
        assert_eq!(
            remote_ancestors("/mnt/alps/", "/mnt/alps/Android.bp"),
            Some(vec![])
        );
        assert_eq!(
            remote_ancestors("/", "/etc/fstab"),
            Some(vec!["/etc".to_owned()])
        );
        // Must reject sibling directory with matching prefix.
        assert_eq!(
            remote_ancestors("/vendor/mediatek", "/vendor/mediatek2/foo.c"),
            None
        );
        assert_eq!(remote_ancestors("/vendor/mediatek", "/vendor/mediatek"), None);
    }

    #[test]
    fn remote_parent_extracts_posix_parent() {
        assert_eq!(remote_parent("/a/b/c.cpp"), Some("/a/b".to_owned()));
        assert_eq!(remote_parent("/foo.c"), Some("/".to_owned()));
        assert_eq!(remote_parent("/"), None);
        assert_eq!(remote_parent("   "), None);
    }

    #[test]
    fn local_ancestors_returns_relative_dirs_top_down() {
        let root = Path::new("C:/repo/proj");
        assert_eq!(
            local_ancestors(root, Path::new("C:/repo/proj/src/ui/mod.rs")),
            Some(vec![PathBuf::from("src"), PathBuf::from("src/ui")])
        );
        assert_eq!(
            local_ancestors(root, Path::new("C:/repo/proj/Cargo.toml")),
            Some(vec![])
        );
        assert_eq!(local_ancestors(root, Path::new("C:/other/a.rs")), None);
    }

    #[cfg(windows)]
    #[test]
    fn local_ancestors_normalizes_case_slashes_and_verbatim_prefix() {
        assert_eq!(
            local_ancestors(
                Path::new("C:/repo/proj"),
                Path::new(r"\\?\c:\REPO\proj\src\ui\mod.rs")
            ),
            Some(vec![PathBuf::from("src"), PathBuf::from(r"src\ui")])
        );
        assert_eq!(
            local_ancestors(
                Path::new("C:/repo/proj"),
                Path::new(r"c:\repo\proj2\mod.rs")
            ),
            None
        );
    }
}
