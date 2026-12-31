//! A prompt is untrusted data. A user-set scope grants directory listing
//! within one confirmed subtree. A saved root must be rebound before reuse.
use super::*;
use forge_remote::browser::validate_directory;
use std::time::Duration;

pub(crate) struct Scope {
    physical: String,
    pub(super) binding: Option<forge_remote::browser::ProjectRoot>,
    relative: String,
    pub enabled: bool,
}

impl Scope {
    pub(crate) fn root(&self) -> &str {
        &self.relative
    }
    pub(super) fn new(physical: String, relative: String) -> Self {
        Self {
            physical,
            binding: None,
            relative,
            enabled: false,
        }
    }
    pub(super) fn bound(root: forge_remote::browser::ProjectRoot) -> Self {
        Self {
            physical: root.physical().to_owned(),
            relative: root.path().to_owned(),
            enabled: false,
            binding: Some(root),
        }
    }
    pub(super) fn resolve_file(&self, reported: &str) -> Option<String> {
        if !reported.contains(':') {
            return self.resolve_ft(reported);
        }
        let (dir, leaf) = reported.rsplit_once('/')?;
        let parent = self.resolve_ft(dir)?;
        let path = format!("{parent}/{leaf}");
        if let Some(binding) = &self.binding {
            return binding.contains(&path).then_some(path);
        }
        forge_remote::browser::validate_hint_file(&path).ok()?;
        Some(path)
    }
    fn resolve(&self, reported: &str) -> Option<String> {
        self.enabled.then(|| self.resolve_ft(reported)).flatten()
    }
    pub(crate) fn resolve_ft(&self, reported: &str) -> Option<String> {
        if self.relative == "." {
            return None;
        }
        let tail = reported.strip_prefix(&self.physical)?;
        if !tail.is_empty() && !tail.starts_with('/') {
            return None;
        }
        let path = format!("{}{tail}", self.relative);
        if let Some(binding) = &self.binding {
            return binding.contains(&path).then_some(path);
        }
        validate_directory(&path).ok()?;
        Some(path)
    }
}

impl Workspace {
    pub(super) fn reported(&self) -> Option<String> {
        let Content::Shell(s) = &self.tabs.get(self.desk_index()?)?.content else {
            return None;
        };
        if s.frame.exited || s.term.exited() {
            return None;
        }
        s.term.working_directory()
    }
    fn current_scope_mut(&mut self) -> Option<&mut Scope> {
        let idx = self.desk_index()?;
        self.tabs.get_mut(idx)?.desk_mut()?.scope.as_mut()
    }
    pub(crate) fn ask_follow(&mut self) {
        let Some(d) = self.desk() else {
            return;
        };
        let Some(scope) = d.scope.as_ref() else {
            return;
        };
        if scope.enabled {
            if let Some(scope) = self.current_scope_mut() {
                scope.enabled = false;
            }
            self.status = "已停止跟随目录".into();
        } else {
            self.prompt = Some(Prompt {
                mode: Mode::ConfirmFollow,
                value: format!("{}   {}", d.host, scope.physical),
            });
        }
    }
    pub(crate) fn enable_follow(&mut self) {
        if let Some(scope) = self.current_scope_mut() {
            scope.enabled = true;
            self.status = "已启用项目内目录跟随".into();
        }
    }
    pub(crate) fn disable_all_follow(&mut self) {
        for t in &mut self.tabs {
            if let Some(d) = t.desk_mut()
                && let Some(scope) = d.scope.as_mut()
            {
                scope.enabled = false;
            }
        }
    }
    fn follow_visible(&self) -> bool {
        !self.panels.sidebar_hidden
            && self.panels.section == Section::Remote
            && self.welcome.is_none()
            && self.picker.is_none()
            && self.prompt.is_none()
            && self.desk_index() == Some(self.active)
    }
    fn follow_target(&mut self) -> Option<String> {
        if !self.follow_visible() {
            return None;
        }
        let d = self.desk()?;
        let scope = d.scope.as_ref().filter(|s| s.enabled)?;
        // A fragmented OSC report can temporarily withhold its value.
        // No hint means no read. Only a complete path can start I/O.
        let path = scope.resolve(&self.reported()?);
        match path {
            Some(path) if d.folder.as_ref().is_some_and(|f| f.path == path) => None,
            None => {
                self.current_scope_mut()?.enabled = false;
                self.status = "终端目录超出项目范围或提示已失效，已停止跟随".into();
                None
            }
            p => p,
        }
    }
    pub(crate) fn schedule_follow(&mut self, cx: &mut Context<Self>) {
        if self.jobs.operation.is_some() || self.follow_target().is_none() {
            return;
        }
        // Coalesce a burst of prompts. Ordinary navigation cancels this
        // generation before the worker can initiate a read.
        let ticket = self.ticket("正在同步目录…");
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(180)).await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                s.status.clear();
                cx.notify();
                let Some(path) = s.follow_target() else {
                    return;
                };
                let Some(d) = s.desk() else {
                    return;
                };
                let host = d.host.clone();
                let id = d.owner();
                let target = path.clone();
                let root = d.scope.as_ref().and_then(|s| s.binding.clone());
                s.file_request(
                    Request::Read,
                    "正在同步目录…",
                    move |channel| {
                        let entries = match root {
                            Some(root) => channel.project_list(&root, &target)?,
                            None => channel.list_connected(&host, &target)?,
                        };
                        Ok(Folder::new(target, entries))
                    },
                    move |s, result| {
                        s.status.clear();
                        if s.follow_target().as_ref() != Some(&path) {
                            return;
                        }
                        let Some(d) = s.tabs.get_mut(s.active).and_then(Tab::desk_mut) else {
                            return;
                        };
                        if !d.owner().ptr_eq(&id) {
                            return;
                        }
                        match result {
                            Ok(folder) => d.install_folder(Some(folder)),
                            Err(e) => {
                                if let Some(scope) = d.scope.as_mut() {
                                    scope.enabled = false;
                                }
                                s.status = format!("已停止跟随。{e}");
                            }
                        }
                    },
                    cx,
                );
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Scope;
    #[test]
    fn opt_in_and_exact_subtree_are_both_required() {
        let mut scope = Scope::new("/home/test/project".into(), "./project".into());
        assert_eq!(scope.resolve("/home/test/project"), None);
        assert_eq!(
            scope.resolve_file("/home/test/project/a.c:2").as_deref(),
            Some("./project/a.c:2")
        );
        assert!(scope.resolve("/home/test/project/a.c:2").is_none());
        for name in ["../a:b", "a::b", "a/../x:y", "x:y/main.c", "x:..", "x:a\\b"] {
            assert!(
                scope
                    .resolve_file(&format!("/home/test/project/{name}"))
                    .is_none()
            );
        }

        scope.enabled = true;
        assert_eq!(
            scope.resolve("/home/test/project").as_deref(),
            Some("./project")
        );
        assert_eq!(
            scope.resolve("/home/test/project/文 件").as_deref(),
            Some("./project/文 件")
        );
        for path in [
            "/home/test",
            "/home/test/project2",
            "/home/test/project/../other",
            "/home/test/project/x//y",
            "/home/test/project/./t",
            "/home/test/project/*",
        ] {
            assert!(scope.resolve(path).is_none());
        }
    }
}
