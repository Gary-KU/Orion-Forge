//! Keyboard navigation stays local to the active graph. Cursor movement in
//! a file list does not submit requests or switch the underlying commit.
use super::*;

fn position(key: &str, pos: usize, len: usize, page: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(
        match key {
            "home" => 0,
            "end" => last,
            "up" => pos.saturating_sub(1),
            "down" => pos.saturating_add(1),
            "pageup" => pos.saturating_sub(page),
            "pagedown" => pos.saturating_add(page),
            _ => return None,
        }
        .min(last),
    )
}

fn rows(handle: &UniformListScrollHandle) -> usize {
    let state = handle.0.borrow();
    let height = state
        .last_item_size
        .map_or(1., |s| f32::from(s.item.height).max(1.));
    ((f32::from(state.base_handle.bounds().size.height) / height) as usize)
        .saturating_sub(1)
        .max(1)
}

fn scroll(handle: &ScrollHandle, k: &str) -> bool {
    let mut offset = handle.offset();
    let limit = handle.max_offset();
    let page = (handle.bounds().size.height - px(24.)).max(px(24.));
    match k {
        "up" => offset.y += px(24.),
        "down" => offset.y -= px(24.),
        "left" => offset.x += px(48.),
        "right" => offset.x -= px(48.),
        "home" => offset.y = px(0.),
        "end" => offset.y = -limit.height,
        "pageup" => offset.y += page,
        "pagedown" => offset.y -= page,
        _ => return false,
    }
    offset.x = offset.x.clamp(-limit.width.max(px(0.)), px(0.));
    offset.y = offset.y.clamp(-limit.height.max(px(0.)), px(0.));
    handle.set_offset(offset);
    true
}

impl Model {
    fn change_action(&self, i: usize) -> Option<Op> {
        let detail = self.detail.as_ref()?;
        let sha = self.selected.as_ref()?;
        if sha != &detail.commit.sha {
            return None;
        }
        Some(Op::Patch(
            Some(sha.clone()),
            detail.files.get(i)?.path.clone(),
        ))
    }

    fn focus_file(&mut self, i: usize) {
        self.file_cursor = Some(i);
        self.file_scroll.scroll_to_item(i, ScrollStrategy::Center);
    }
}

impl Workspace {
    pub(crate) fn git_key(
        &mut self,
        k: &str,
        m: Modifiers,
        held: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(repo) = self.active_git() else {
            return false;
        };
        if m.platform {
            return false;
        }
        let mut model = repo.model.borrow_mut();
        if model.revoked {
            return false;
        }
        if m.alt {
            if !m.control
                && !m.shift
                && k == "left"
                && (model.patch.is_some() || model.jobs[DIFF].0.is_some())
            {
                drop(model);
                self.git_op(&repo, Op::Back, cx);
                return true;
            }
            return false;
        }
        if held
            && !m.control
            && matches!(k, "tab" | "escape" | "enter" | "b" | "p" | "x" | "m" | "f5")
        {
            return true;
        }
        let op = match (k, m.control, m.shift) {
            ("f", true, false) => Op::Filter(false),
            ("f5", false, false) => Op::Refresh,
            ("escape", false, false) if model.patch.is_some() || model.jobs[DIFF].0.is_some() => {
                Op::Back
            }
            ("f7", false, shift) if model.patch.is_some() => Op::Hunk(!shift),
            (_, false, false) if model.patch.is_some() => {
                let Some(patch) = &model.patch else {
                    return false;
                };
                if !scroll(&patch.scroll.0.borrow().base_handle, k) {
                    return false;
                }
                self.show_git_bars(&patch.scroll, cx);
                return true;
            }
            _ if model.patch.is_some() => return false,
            ("b", false, false) => Op::Branch,
            ("p", false, false) => Op::Filter(true),
            ("x", false, false) if model.path.is_some() => Op::Path(None),
            ("x", false, false) if model.file.is_some() => Op::Path(model.file.clone()),
            ("m", false, false) => {
                let Some((_, action)) = model.page_action() else {
                    return true;
                };
                action
            }
            ("c", true, false) => {
                let Some(sha) = &model.selected else {
                    return true;
                };
                Op::Copy(sha.clone())
            }
            ("enter", true, false) if model.terminal.is_some() => {
                if held {
                    return true;
                }
                let Some(sha) = &model.selected else {
                    return true;
                };
                // The action switches to a live terminal. Never let a held
                // Enter execute the command that was just prefilled.
                self.panels.guard_repeat = true;
                Op::Fill(sha.clone())
            }
            ("up" | "down" | "pageup" | "pagedown", false, true) if model.detail.is_some() => {
                return scroll(&model.info_scroll, k);
            }
            ("escape", false, false) if model.file_cursor.is_some() => {
                model.file_cursor = None;
                return true;
            }
            ("tab", false, _) | ("enter", false, false) => {
                if model.jobs[DIFF].0.is_some() {
                    return true;
                }
                if let Some(i) = model.file_cursor {
                    if k == "tab" {
                        model.file_cursor = None;
                        return true;
                    }
                    let Some(op) = model.change_action(i) else {
                        return true;
                    };
                    op
                } else {
                    if model.detail.as_ref().is_some_and(|d| !d.files.is_empty()) {
                        model.focus_file(0);
                    }
                    return true;
                }
            }
            ("up" | "down" | "home" | "end" | "pageup" | "pagedown", false, false) => {
                if let Some(i) = model.file_cursor {
                    if model.jobs[DIFF].0.is_none()
                        && let Some(detail) = &model.detail
                        && let Some(target) =
                            position(k, i, detail.files.len(), rows(&model.file_scroll))
                    {
                        model.focus_file(target);
                    }
                    return true;
                }
                let pos = model
                    .rows
                    .iter()
                    .position(|r| Some(&r.0.sha) == model.selected.as_ref())
                    .unwrap_or_default();
                let Some(target) = position(k, pos, model.rows.len(), rows(&model.scroll)) else {
                    return true;
                };
                model.scroll.scroll_to_item(target, ScrollStrategy::Center);
                self.show_git_bars(&model.scroll, cx);
                let sha = &model.rows[target].0.sha;
                if model.selected.as_ref() == Some(sha) {
                    return true;
                }
                Op::Select(sha.clone())
            }
            _ => return false,
        };
        drop(model);
        self.git_op(&repo, op, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Commit, Detail, Model, Op, position};
    #[test]
    fn stale_detail_cannot_open_a_different_commit() {
        let sha = "1".repeat(40);
        let mut model = Model {
            selected: Some(sha.clone()),
            detail: Some(Detail {
                commit: Commit {
                    sha: sha.clone(),
                    parents: vec![],
                    refs: vec![],
                    subject: String::new(),
                    author: String::new(),
                    time: 0,
                },
                files: vec![forge_remote_agent::git::Change {
                    status: 'M',
                    path: "src/main.rs".into(),
                    old_path: None,
                    added: None,
                    deleted: None,
                }],
                message: String::new(),
            }),
            ..Default::default()
        };
        model.focus_file(0);
        assert!(
            matches!(model.change_action(0),Some(Op::Patch(Some(s),p)) if s==sha && p=="src/main.rs")
        );
        assert!(model.change_action(1).is_none());
        model.selected = Some("2".repeat(40));
        assert!(model.change_action(0).is_none());
        model.clear_selection();
        assert!(model.file_cursor.is_none());
        assert!(model.change_action(0).is_none());
    }

    #[test]
    fn empty_graph_and_page_edges() {
        assert_eq!(position("end", 0, 0, 6), None);
        assert_eq!(position("home", 9, 12, 6), Some(0));
        assert_eq!(position("end", 0, 12, 6), Some(11));
        assert_eq!(position("pageup", 2, 12, 6), Some(0));
        assert_eq!(position("pagedown", 3, 12, 6), Some(9));
        assert_eq!(position("down", 11, 12, 6), Some(11));
        assert_eq!(position("up", 0, 12, 6), Some(0));
        assert_eq!(position("enter", 0, 12, 6), None);
    }
}
