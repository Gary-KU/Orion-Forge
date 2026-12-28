//! A disk change is a notification, never permission to discard an editor.
//! All filesystem work stays off the window thread. A reload is bound to one
//! editor incarnation and revision, even if a tab is closed and reopened.
use super::*;
use std::{fs, io::Read, path::Path, rc::Weak, time::SystemTime};

const STALE: &str = "文档已变化，重新加载已取消，当前内容已保留";
const UNAVAILABLE: &str = "文件已移动、删除或不可读取，当前内容已保留";

#[derive(Clone)]
pub(super) struct Target {
    id: Weak<()>,
    path: PathBuf,
    revision: u64,
    dirty: bool,
}

fn local_path(e: &Editor) -> Option<&Path> {
    if !matches!(e.origin, Origin::Local(_)) || e.doc.page().is_some() {
        return None;
    }
    // Use the same canonical path as Document::save, not the tab's display
    // name, a re-targeted alias, or a remote file's syntax path.
    let path = e.doc.draft_local_path()?;
    layout::ordinary(path).ok()?;
    Some(path)
}

impl Target {
    fn capture(e: &Editor) -> Option<Self> {
        Some(Self {
            id: Rc::downgrade(&e.read_id),
            path: local_path(e)?.to_owned(),
            revision: e.doc.stamp().0,
            dirty: e.doc.dirty(),
        })
    }

    fn matches(&self, e: &Editor) -> bool {
        self.id.ptr_eq(&Rc::downgrade(&e.read_id))
            && self.revision == e.doc.stamp().0
            && self.dirty == e.doc.dirty()
            && local_path(e) == Some(self.path.as_path())
    }

    fn confirmation(&self) -> Option<Prompt> {
        self.dirty.then(|| Prompt {
            value: self.path.display().to_string(),
            mode: Mode::ReloadLocal(Box::new(self.clone())),
        })
    }

    fn replace(&self, e: &mut Editor, mut doc: Document) -> Result<(), &'static str> {
        if !self.matches(e)
            || doc.draft_local_path() != Some(self.path.as_path())
            || doc.page().is_some()
        {
            return Err(STALE);
        }
        let (line, col) = e.doc.cursor();
        doc.set_cursor(line, col);
        // New documents restart their revision counters. Invalidate stale
        // syntax, language, log and draft replies before exposing revision 0.
        e.read_id = Rc::new(());
        e.doc = doc;
        e.folding.clear();
        e.log = Default::default();
        e.colors = Default::default();
        e.wrap_start = 0;
        e.wrap_column = 0;
        Ok(())
    }
}

#[derive(PartialEq, Eq)]
struct Disk {
    len: u64,
    modified: SystemTime,
}

type PendingStat = (Weak<()>, Task<Result<Disk, String>>);

impl Disk {
    fn inspect(path: &Path) -> Result<Self, String> {
        backdrop::local(Path::new(layout::ordinary(path)?))
            .map_err(|_| "仅支持从本机磁盘重新加载，当前内容已保留")?;
        layout::check_existing(path).map_err(|_| UNAVAILABLE)?;
        let metadata = fs::metadata(path).map_err(|_| UNAVAILABLE)?;
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified().map_err(|_| UNAVAILABLE)?,
        })
    }
}

fn changed(path: &Path, baseline: &str) -> Result<bool, String> {
    let len = baseline.len() as u64;
    if Disk::inspect(path)?.len != len {
        return Ok(true);
    }
    let mut bytes = Vec::with_capacity(baseline.len());
    fs::File::open(path)
        .and_then(|file| file.take(len + 1).read_to_end(&mut bytes))
        .map_err(|_| UNAVAILABLE)?;
    Ok(bytes != baseline.as_bytes())
}

fn load(path: &Path) -> Result<Document, String> {
    let before = Disk::inspect(path)?;
    if before.len > forge_editor::pages::EDIT_LIMIT {
        return Err("文件已超出编辑上限，请用分页视图打开。原内容已保留".into());
    }
    let doc = Document::open(path).map_err(|_| "无法重新读取 UTF-8 文本，当前内容已保留")?;
    if doc.draft_local_path() != Some(path)
        || doc.page().is_some()
        || doc.byte_len() as u64 != before.len
        || Disk::inspect(path)? != before
    {
        return Err("读取期间文件发生变化，已保留当前内容，请重试".into());
    }
    Ok(doc)
}

impl Workspace {
    fn reload_editor(&self) -> Option<&Editor> {
        match &self.tabs.get(self.active)?.content {
            Content::Code(e) => Some(e),
            Content::Shell(_) | Content::Graph(_) => None,
        }
    }

    pub(super) fn can_reload(&self) -> bool {
        self.reload_editor().and_then(local_path).is_some()
    }

    pub(super) fn reload_key(&self) -> &'static str {
        if self.keys.translate_for("r", true, false, true) == Some(("r", true, false)) {
            "Ctrl+Shift+R"
        } else {
            ""
        }
    }

    pub(super) fn local_change_notice(&self) -> String {
        let action = match self.reload_key() {
            "" => "文件 → 从磁盘重新加载",
            _ => "Ctrl+Shift+R 从磁盘重新加载",
        };
        if self.reload_editor().is_some_and(|ed| ed.doc.dirty()) {
            format!("磁盘文件已变化，未覆盖 · {action} · 文件 → 另存副本")
        } else {
            format!("磁盘文件已变化 · {action}")
        }
    }

    pub(super) fn request_reload(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.reload_editor().and_then(Target::capture) else {
            self.status = "仅支持重新加载完整的本地文本文件".into();
            return;
        };
        if let Some(prompt) = target.confirmation() {
            self.prompt = Some(prompt);
        } else {
            self.reload_local(target, cx);
        }
    }

    pub(super) fn reload_local(&mut self, target: Target, cx: &mut Context<Self>) {
        if !self.reload_editor().is_some_and(|e| target.matches(e)) {
            self.status = STALE.into();
            return;
        }
        let ticket = self.ticket("正在从磁盘重新加载…");
        let path = target.path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load(&path) })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                let Some(Tab {
                    content: Content::Code(e),
                    ..
                }) = s.tabs.get_mut(s.active)
                else {
                    return;
                };
                s.status = match result {
                    Err(error) => error,
                    Ok(_) if s.prompt.is_some() || !s.interaction.marked.is_empty() => STALE.into(),
                    Ok(doc) => match target.replace(e, doc) {
                        Err(error) => error.into(),
                        Ok(()) => {
                            s.interaction.edit_drag = None;
                            s.layout.reveal_layout = true;
                            "已从磁盘重新加载".into()
                        }
                    },
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn observe_local_changes(window: &mut Window, cx: &mut Context<Self>) {
        // Small documents have a shared baseline snapshot, including BOM and
        // original line endings. For larger ones only compare stat data across
        // deactivation/activation. Never read a complete large file on focus.
        let mut away: Option<PendingStat> = None;
        let mut checking: Option<Task<()>> = None;
        cx.observe_window_activation(window, move |s, window, cx| {
            drop(checking.take());
            let previous = away.take();
            let Some(e) = s.reload_editor() else { return };
            let Some(target) = Target::capture(e) else {
                return;
            };
            let snapshot = e.doc.draft_snapshot();
            if !window.is_window_active() {
                if snapshot.is_none() {
                    let path = target.path;
                    let task = cx
                        .background_executor()
                        .spawn(async move { Disk::inspect(&path) });
                    away = Some((target.id, task));
                }
                return;
            }
            if s.prompt.is_some()
                || s.jobs.operation.is_some()
                || s.picker.is_some()
                || s.welcome.is_some()
            {
                return;
            }
            let previous = previous
                .filter(|(id, _)| id.ptr_eq(&target.id))
                .map(|(_, task)| task);
            let path = target.path.clone();
            let status = s.status.clone();
            checking = Some(cx.spawn(async move |this, cx| {
                let check = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(snapshot) = snapshot {
                            let (_, baseline) = snapshot().local.ok_or(UNAVAILABLE)?;
                            changed(&path, &baseline)
                        } else {
                            let before = match previous {
                                Some(task) => Some(task.await?),
                                None => None,
                            };
                            let current = Disk::inspect(&path)?;
                            Ok(before.is_some_and(|old| old != current))
                        }
                    })
                    .await;
                if matches!(check, Ok(false)) {
                    return;
                }
                let _ = this.update(cx, |s, cx| {
                    if s.status == status
                        && s.prompt.is_none()
                        && s.jobs.operation.is_none()
                        && s.picker.is_none()
                        && s.welcome.is_none()
                        && s.reload_editor().is_some_and(|e| target.matches(e))
                    {
                        s.status = check.err().unwrap_or_else(|| s.local_change_notice());
                        cx.notify();
                    }
                });
            }));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn open(path: &Path) -> Box<Editor> {
        let tab = Tab::local_document(path.into(), Document::open(path).unwrap());
        let Content::Code(e) = tab.content else {
            unreachable!()
        };
        e
    }

    #[test]
    fn compare_saved_bytes_not_the_edited_buffer_and_require_explicit_consent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.c");
        let original = "\u{feff}one\r\ntwo\n";
        fs::write(&path, original).unwrap();
        let mut e = open(&path);
        assert!(Target::capture(&e).unwrap().confirmation().is_none());
        e.doc.insert("local");
        let (_, baseline) = e.doc.draft_snapshot().unwrap()().local.unwrap();
        assert_eq!(baseline, original);
        assert!(!changed(&path, &baseline).unwrap());
        let updated = "\u{feff}two\r\none\n";
        fs::write(&path, updated).unwrap();
        assert!(changed(&path, &baseline).unwrap());
        assert!(e.doc.save().is_err());
        let target = Target::capture(&e).unwrap();
        let prompt = target.confirmation().unwrap();
        assert!(!prompt.editable());
        drop(prompt); // Escape
        assert_eq!(e.doc.line(0), "localone");
        assert!(e.doc.dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), updated);
        let Mode::ReloadLocal(approved) = target.confirmation().unwrap().mode else {
            unreachable!()
        };
        approved
            .replace(&mut e, load(&approved.path).unwrap())
            .unwrap();
        assert!(!e.doc.dirty());
        assert_eq!(e.doc.line(0), "two");
        assert!(!approved.matches(&e));
        assert_eq!(fs::read_to_string(&path).unwrap(), updated);
    }

    #[test]
    fn edit_save_or_reopen_invalidates_background_results() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.rs");
        fs::write(&path, "base").unwrap();
        let mut e = open(&path);
        let pending = Target::capture(&e).unwrap();
        let old = load(&pending.path).unwrap();
        assert!(!pending.matches(&open(&path)));
        e.doc.insert("new ");
        assert!(pending.replace(&mut e, old).is_err());
        assert_eq!(e.doc.line(0), "new base");
        let pending = Target::capture(&e).unwrap();
        e.doc.save().unwrap();
        assert!(!pending.matches(&e));
        assert_eq!(fs::read_to_string(&path).unwrap(), "new base");
    }

    #[test]
    fn invalid_missing_and_paged_replacements_leave_dirty_buffer_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.c");
        fs::write(&path, "base").unwrap();
        let mut e = open(&path);
        e.doc.insert("draft ");
        let pending = Target::capture(&e).unwrap();
        fs::write(&path, [0xff]).unwrap();
        assert!(load(&pending.path).is_err());
        fs::File::create(&path)
            .unwrap()
            .set_len(forge_editor::pages::EDIT_LIMIT + 1)
            .unwrap();
        assert!(load(&pending.path).is_err());
        assert!(Target::capture(&open(&path)).is_none());
        fs::remove_file(&path).unwrap();
        assert!(load(&pending.path).is_err());
        assert!(e.doc.dirty());
        assert_eq!(e.doc.line(0), "draft base");
        e.origin = Origin::Remote {
            file: RemoteFile {
                host: "build".into(),
                path: "main.c".into(),
            },
            original: "base".into(),
            owner: Weak::new(),
        };
        assert!(Target::capture(&e).is_none());
    }
}
