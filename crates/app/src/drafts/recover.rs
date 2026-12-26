//! Recovery never starts SSH. Remote drafts wait for a matching, explicitly
//! opened remote file, or can be exported to a new local path.
use super::*;

const CONFLICT: &str = "原文件、基准或编辑状态已变化，只能另存独立副本";

pub(super) struct Pending {
    slot: store::Slot,
    body: Body,
    wait_for_open: bool,
    conflict: bool,
}
impl From<(store::Slot, Body)> for Pending {
    fn from((slot, body): (store::Slot, Body)) -> Self {
        Self {
            slot,
            body,
            wait_for_open: false,
            conflict: false,
        }
    }
}

impl Body {
    pub(super) fn index(&self, tabs: &[Tab]) -> Option<usize> {
        match &self.id {
            Identity::Local(path) => {
                let key = layout::local_key(path);
                tabs.iter()
                    .position(|t| t.local_key().as_ref() == Some(&key))
            }
            Identity::Remote(file) => tabs.iter().position(|tab| {
                let Content::Code(e) = &tab.content else {
                    return false;
                };
                let Origin::Remote {
                    file: opened,
                    owner,
                    ..
                } = &e.origin
                else {
                    return false;
                };
                if opened != file {
                    return false;
                }
                if !file.path.starts_with('/') {
                    return true;
                }
                // A stale tab may outlive its SSH session or a revoked grant.
                // Match the owning desk's current binding without any I/O.
                tabs.iter().any(|tab| {
                    let Content::Shell(sh) = &tab.content else {
                        return false;
                    };
                    let Some(desk) = &sh.desk else { return false };
                    desk.host == file.host
                        && desk.owner().ptr_eq(owner)
                        && !sh.term.exited()
                        && desk.scope.as_ref().is_some_and(|scope| {
                            scope.root() != file.path
                                && scope.resolve_ft(&file.path).as_deref()
                                    == Some(file.path.as_str())
                        })
                })
            }),
        }
    }

    pub(super) fn restore(&self, doc: &mut Document) -> Result<(), String> {
        // layout::local_key is deliberately case-folded for tab navigation.
        // Recovery also checks the canonical target retained by Document.
        match (&self.id, doc.draft_local_path()) {
            (Identity::Local(expected), Some(actual))
                if layout::ordinary(actual)? == layout::ordinary(expected)? => {}
            (Identity::Remote(_), None) => {}
            _ => return Err(CONFLICT.into()),
        }
        if doc.dirty() || digest(doc.export_text()?.as_bytes()) != self.base {
            return Err(CONFLICT.into());
        }
        doc.restore_draft(&self.text)?;
        doc.set_cursor(self.cursor.0, self.cursor.1);
        Ok(())
    }

    pub(super) fn local_source(&self) -> Result<Option<Document>, String> {
        let Identity::Local(path) = &self.id else {
            return Ok(None);
        };
        layout::check_existing(path)?;
        if path.metadata().map_err(|_| CONFLICT)?.len() > LIMIT as u64 {
            return Err(CONFLICT.into());
        }
        let doc = Document::open(path)?;
        if digest(doc.export_text()?.as_bytes()) != self.base {
            return Err(CONFLICT.into());
        }
        Ok(Some(doc))
    }

    pub(super) fn write_copy(&self, path: &std::path::Path) -> Result<(), String> {
        layout::inspect(path, true, true)?;
        Document::from_remote(&self.text)?
            .copy_snapshot()?
            .write_new(path)
    }
}

impl Workspace {
    fn restore_pending(
        &mut self,
        entry: &Pending,
        source: Option<Document>,
    ) -> Result<usize, String> {
        let body = &entry.body;
        if let Some(index) = body.index(&self.tabs) {
            let Content::Code(e) = &mut self.tabs[index].content else {
                return Err(CONFLICT.into());
            };
            if self
                .drafts
                .slots
                .contains_key(&(Rc::as_ptr(&e.read_id) as usize))
            {
                return Err(CONFLICT.into());
            }
            body.restore(&mut e.doc)?;
            return Ok(index);
        }
        let (Identity::Local(path), Some(mut doc)) = (&body.id, source) else {
            return Err(CONFLICT.into());
        };
        body.restore(&mut doc)?;
        let index = self.tabs.len();
        self.tabs.push(Tab::local_document(path.clone(), doc));
        Ok(index)
    }

    pub(super) fn offer_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.prompt.is_some()
            || self.picker.is_some()
            || self.jobs.operation.is_some()
            || self.layout.restoring
            || self.welcome.is_some()
        {
            return false;
        }
        let Some(index) = self
            .drafts
            .pending
            .iter()
            .position(|p| !p.wait_for_open || p.body.index(&self.tabs).is_some())
        else {
            return false;
        };
        let mut entry = self.drafts.pending.remove(index);
        let open = entry.body.index(&self.tabs);
        let waiting = matches!(entry.body.id, Identity::Remote(_)) && open.is_none();
        let target = match &entry.body.id {
            Identity::Local(path) => path.display().to_string(),
            Identity::Remote(file) => file.label(),
        };
        let detail = if entry.conflict || open.is_some_and(|i| self.tabs[i].dirty()) {
            entry.conflict = true;
            "原文件有变化或无法核对。可另存为新文件，原文和已打开的修改保持不变。"
        } else if waiting {
            "不会自动连接服务器。可在手动打开同一远程文件后再次提示，或另存独立副本。"
        } else {
            "恢复前会核对原文。恢复只修改编辑器中的草稿，保存前不会写入原文件。"
        };
        let mut answers = vec![PromptButton::cancel("下次启动提醒")];
        if !entry.conflict {
            answers.push(PromptButton::new(if waiting {
                "打开原文件时提醒"
            } else {
                "恢复到编辑器"
            }));
        }
        let copy = answers.len();
        answers.push(PromptButton::new("另存独立副本…"));
        answers.push(PromptButton::new("丢弃…"));
        let handle = window.window_handle();
        let request = window.prompt(
            PromptLevel::Warning,
            "发现上次未保存的草稿",
            Some(&format!("{target}\n\n{detail}")),
            &answers,
            cx,
        );
        self.drafts.asking = true;
        cx.spawn(async move |this, cx| {
            let action = request.await.unwrap_or(0);
            let mut message = None;
            if action == copy + 1 {
                let confirmed = match cx.update_window(handle, |_, w, cx| {
                    w.prompt(
                        PromptLevel::Warning,
                        "丢弃这份暂存草稿？",
                        Some(&target),
                        &[PromptButton::cancel("保留"), PromptButton::new("确认丢弃")],
                        cx,
                    )
                }) {
                    Ok(rx) => rx.await.ok() == Some(1),
                    Err(_) => false,
                };
                if confirmed {
                    message = Some(
                        match cx
                            .background_executor()
                            .spawn(async move { entry.slot.clear() })
                            .await
                        {
                            Ok(()) => "已丢弃暂存草稿，未更改原文件".to_owned(),
                            Err(error) => error,
                        },
                    );
                }
            } else if action == copy {
                if let Ok(chosen) = this.update(cx, |s, cx| cx.prompt_for_new_path(&s.cwd, None))
                    && let Ok(Ok(Some(path))) = chosen.await
                {
                    let saved = cx
                        .background_executor()
                        .spawn(async move {
                            entry.body.write_copy(&path)?;
                            entry.slot.clear()
                        })
                        .await;
                    message = Some(match saved {
                        Ok(()) => "已恢复为独立副本，未更改原文件".to_owned(),
                        Err(error) => format!("暂存仍保留。{error}"),
                    });
                }
            } else if action == 1 && !entry.conflict {
                if waiting {
                    entry.wait_for_open = true;
                    let _ = this.update(cx, |s, _| s.drafts.pending.push(entry));
                } else {
                    let (mut pending, loaded) = cx
                        .background_executor()
                        .spawn(async move {
                            let loaded = entry.body.local_source();
                            (entry, loaded)
                        })
                        .await;
                    let _ = this.update(cx, |s, _| {
                        match loaded.and_then(|doc| s.restore_pending(&pending, doc)) {
                            Ok(index) => {
                                let Content::Code(e) = &s.tabs[index].content else {
                                    unreachable!()
                                };
                                let stamp = Stamp::new(e);
                                s.drafts.slots.insert(stamp.key(), pending.slot);
                                s.drafts.stamps.push(stamp);
                                s.select(index);
                                s.status = "已恢复草稿，原文件未更改".into();
                            }
                            Err(_) => {
                                pending.conflict = true;
                                s.drafts.pending.push(pending);
                                s.status = CONFLICT.into();
                            }
                        }
                    });
                }
            }
            let _ = this.update(cx, |s, cx| {
                s.drafts.asking = false;
                if let Some(message) = message {
                    s.status = message;
                }
                cx.notify();
            });
        })
        .detach();
        true
    }
}
