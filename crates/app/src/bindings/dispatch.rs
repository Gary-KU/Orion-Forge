//! All menu and keyboard invocations use the same context checks and handlers.
//! Parameterized actions (a particular shell, file, host, tab...) must retain
//! their payload; they are not aliases for a context-dependent command.
use super::{CommandId, KeyContext};
use crate::{Action, Content, Section, Workspace};
use gpui::Context;

impl CommandId {
    pub(crate) fn from_action(action: &Action) -> Option<Self> {
        Some(match action {
            Action::PreferredShell => Self::NewTerminal,
            Action::Open => Self::Open,
            Action::OpenRemote => Self::OpenRemote,
            Action::SwitchPeer => Self::SwitchPeer,
            Action::Switch => Self::SwitchTab,
            Action::Search => Self::Search,
            Action::Close => Self::Close,
            Action::Save => Self::Save,
            Action::SaveCopy => Self::SaveCopy,
            _ => return None,
        })
    }
}

/// Keep the cursor at the same visual screen row when expanding all folds so
/// the code the user is looking at is not pushed to the bottom of the viewport.
fn unfold_all_preserving_anchor(
    e: &mut crate::Editor,
    grid: (u16, u16),
    prefs: &crate::appearance::Options,
) {
    if e.folding.state.is_empty() {
        e.reveal(grid, prefs);
        return;
    }
    let height = usize::from(grid.1).max(1);
    let (cursor_row, cursor_col) = e.doc.cursor();
    let screen_row = if prefs.wrap {
        let wrap = crate::wrapped::Wrap::new(grid, e.typography(prefs.ty));
        wrap.visible(e, height).position(|r| {
            r.line == cursor_row && r.start <= cursor_col && (cursor_col < r.end || r.last)
        })
    } else {
        let (top_vis, _) = e.top_visual();
        let safe = e.folding.state.snap_backward(cursor_row);
        let cursor_vis = e.folding.state.doc_to_visual(safe).unwrap_or(cursor_row);
        (cursor_vis >= top_vis && cursor_vis < top_vis + height).then(|| cursor_vis - top_vis)
    };
    if e.unfold_all()
        && let Some(offset) = screen_row
    {
        if prefs.wrap {
            let wrap = crate::wrapped::Wrap::new(grid, e.typography(prefs.ty));
            e.top = cursor_row;
            e.wrap_start = 0;
            e.wrap_column = 0;
            let target = wrap
                .visible(e, usize::MAX)
                .take_while(|r| r.line == cursor_row)
                .find(|r| r.start <= cursor_col && (cursor_col < r.end || r.last));
            if let Some(target) = target {
                e.top = target.line;
                e.wrap_start = target.start;
                e.wrap_column = target.column;
            }
            if offset > 0 {
                wrap.scroll(e, offset.min(i32::MAX as usize) as i32);
            }
        } else {
            let new_cursor_vis = e.doc.cursor().0;
            e.top = new_cursor_vis.saturating_sub(offset);
            e.wrap_start = 0;
            e.wrap_column = 0;
        }
    }
    e.reveal(grid, prefs);
}

fn flip_mute(mut prefs: crate::ambience::Preferences) -> crate::ambience::Preferences {
    prefs.muted = !prefs.muted;
    if !prefs.muted && prefs.master == 0 {
        prefs.master = 30;
    }
    prefs
}

impl Workspace {
    pub(crate) fn persist_audio_toggle(&mut self, cx: &mut Context<Self>) {
        if self.jobs.saving_audio || self.appearance.saving {
            self.jobs.queued_audio = true;
            return;
        }
        let next = self.appearance.audio;
        let expected = self.audio.saved;
        if next == expected {
            return;
        }
        self.jobs.saving_audio = true;
        let save = cx
            .background_executor()
            .spawn(async move { next.save(expected) });
        cx.spawn(async move |this, cx| {
            let result = save.await;
            let _ = this.update(cx, |s, cx| {
                s.jobs.saving_audio = false;
                match result {
                    Ok(()) => {
                        s.audio.saved = next;
                    }
                    Err(error) => {
                        if !s.appearance_open() && !s.jobs.queued_audio {
                            s.appearance.audio = s.audio.saved;
                            s.audio.update(s.audio.saved, None, cx);
                        }
                        s.status = format!("声音偏好未保存 · {error}");
                    }
                }
                if std::mem::take(&mut s.jobs.queued_audio) {
                    if s.appearance_open() {
                        s.save_settings(cx);
                    } else {
                        s.persist_audio_toggle(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.appearance_open() {
            let next = flip_mute(self.appearance.audio);
            self.appearance.audio = next;
            self.audio.update(next, None, cx);
            self.appearance.error.clear();
            self.appearance.notice = if next.muted {
                "已全局静音 · Ctrl+Alt+M 取消"
            } else {
                "已取消全局静音"
            }
            .into();
            self.save_settings(cx);
            cx.notify();
            return;
        }
        let next = flip_mute(self.audio.current_prefs());
        self.appearance.audio = next;
        self.audio.update(next, None, cx);
        self.status = if next.muted {
            "已全局静音 · Ctrl+Alt+M 取消"
        } else {
            "已取消全局静音"
        }
        .into();
        self.persist_audio_toggle(cx);
        cx.notify();
    }
    pub(crate) fn key_context(&self) -> KeyContext {
        match self.tabs.get(self.active).map(|tab| &tab.content) {
            Some(Content::Code(_)) => KeyContext::Editor,
            Some(Content::Shell(_)) => KeyContext::Terminal,
            Some(Content::Graph(_)) | None => KeyContext::Other,
        }
    }

    // A menu must be able to compute availability before it releases focus.
    pub(crate) fn command_enabled(&self, id: CommandId) -> bool {
        if !id.applies(self.key_context()) {
            return false;
        }
        match id {
            CommandId::Close | CommandId::SwitchTab | CommandId::NextTab => !self.tabs.is_empty(),
            CommandId::Theme => !self.config_file.controls_theme(),
            _ => true,
        }
    }

    pub(crate) fn execute_command(&mut self, id: CommandId, cx: &mut Context<Self>) {
        if !self.focus_route().allows_commands() {
            return;
        }
        if !self.command_enabled(id) {
            if id == CommandId::Theme {
                self.status = crate::config_file::MANAGED.into();
                cx.notify();
            }
            return;
        }
        use CommandId::*;
        match id {
            NewTerminal => self.act(self.new_terminal(), cx),
            Open => self.act(Action::Open, cx),
            OpenRemote => self.act(Action::OpenRemote, cx),
            SwitchPeer => self.act(Action::SwitchPeer, cx),
            SwitchTab => self.act(Action::Switch, cx),
            Sidebar => self.toggle_sidebar(cx),
            Theme => self.cycle_theme(cx),
            Search => self.act(
                if self.panels.section == Section::Remote {
                    Action::RemoteSearch
                } else {
                    Action::Search
                },
                cx,
            ),
            Close => self.act(Action::Close, cx),
            Save => self.act(Action::Save, cx),
            SaveCopy => self.act(Action::SaveCopy, cx),
            NextTab => {
                self.cycle_tab(false);
                self.reveal_active_file_if_enabled(cx);
            }
            Settings => self.open_appearance(cx),
            Goto => self.editor_prompt(None, cx),
            Replace => self.editor_prompt(Some(true), cx),
            Comment => {
                if let Content::Code(e) = &mut self.tabs[self.active].content {
                    e.doc.toggle_comment_for_path(e.origin.syntax_path());
                    e.reveal(self.grid, &self.prefs);
                }
            }
            Fold | Unfold | FoldAll | UnfoldAll if !self.prefs.code_folding => {
                self.status = "已在设置中关闭代码折叠".into();
            }
            Fold => {
                if let Content::Code(e) = &mut self.tabs[self.active].content {
                    e.fold_at_cursor();
                    e.reveal(self.grid, &self.prefs);
                }
            }
            Unfold => {
                if let Content::Code(e) = &mut self.tabs[self.active].content {
                    e.unfold_at_cursor();
                    e.reveal(self.grid, &self.prefs);
                }
            }
            FoldAll => {
                if let Content::Code(e) = &mut self.tabs[self.active].content {
                    e.fold_all();
                    e.reveal(self.grid, &self.prefs);
                }
            }
            UnfoldAll => {
                if let Content::Code(e) = &mut self.tabs[self.active].content {
                    unfold_all_preserving_anchor(e, self.grid, &self.prefs);
                }
            }
            ZoomIn => self.zoom_pane(self.active, 1, false),
            ZoomOut => self.zoom_pane(self.active, -1, false),
            ZoomReset => self.zoom_pane(self.active, 0, true),
            Minimap => self.toggle_minimap(cx),
            Timestamps => self.toggle_timestamps(cx),
            NextDiagnostic | PrevDiagnostic => {
                let moved = self.diagnostic(id == PrevDiagnostic, cx);
                if moved {
                    self.dismiss_hover_if_unpinned();
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::unfold_all_preserving_anchor;
    use crate::{Content, RemoteFile, Tab, appearance};

    fn folded_c_editor() -> Box<crate::Editor> {
        let mut src = String::new();
        for i in 0..10 {
            src.push_str(&format!("void fn_{i}(void) {{\n"));
            for j in 0..12 {
                src.push_str(&format!("    int v_{j} = {j};\n"));
            }
            src.push_str("}\n");
        }
        let Content::Code(ed) = Tab::from_remote(
            RemoteFile {
                host: "fixture".into(),
                path: "demo.c".into(),
            },
            src,
        )
        .unwrap()
        .content
        else {
            unreachable!()
        };
        ed
    }

    #[test]
    fn unfold_all_keeps_cursor_at_same_viewport_row() {
        let mut ed = folded_c_editor();
        let grid = (80, 20);
        let prefs = appearance::Options::default();
        assert!(ed.fold_all());
        // Each collapsed function leaves header + closing brace (2 visual rows),
        // so fn_6 sits at doc line 84 (6 * 14) -> visual row 12.
        let cursor_line = 6 * 14;
        ed.top = 0;
        ed.doc.set_cursor(cursor_line, 0);
        assert_eq!(ed.top_visual().0, 0);
        assert_eq!(ed.folding.state.doc_to_visual(cursor_line), Some(12));

        unfold_all_preserving_anchor(&mut ed, grid, &prefs);
        assert!(ed.folding.state.is_empty());
        assert_eq!(ed.doc.cursor().0, cursor_line);
        assert_eq!(cursor_line - ed.top, 12);
    }

    #[test]
    fn unfold_all_keeps_cursor_anchor_in_wrapped_mode() {
        let mut ed = folded_c_editor();
        let grid = (80, 20);
        let prefs = appearance::Options {
            wrap: true,
            ..Default::default()
        };
        assert!(ed.fold_all());
        let cursor_line = 6 * 14;
        ed.top = 0;
        ed.wrap_start = 0;
        ed.wrap_column = 0;
        ed.doc.set_cursor(cursor_line, 0);

        unfold_all_preserving_anchor(&mut ed, grid, &prefs);
        assert!(ed.folding.state.is_empty());
        let wrap = crate::wrapped::Wrap::new(grid, ed.typography(prefs.ty));
        let row = wrap
            .visible(&ed, usize::from(grid.1))
            .position(|r| r.line == cursor_line);
        assert_eq!(row, Some(12));
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn flip_mute_preserves_audio_preferences_and_raises_zero_master() {
        use super::flip_mute;
        let mut initial = crate::ambience::Preferences::default();
        initial.enabled = [true, false, true, false, false];
        initial.volume = [70, 55, 65, 55, 55];
        initial.master = 0;
        initial.muted = true;

        let unmuted = flip_mute(initial);
        assert!(!unmuted.muted);
        assert_eq!(unmuted.master, 30);
        assert_eq!(unmuted.enabled, initial.enabled);
        assert_eq!(unmuted.volume, initial.volume);

        let muted_again = flip_mute(unmuted);
        assert!(muted_again.muted);
        assert_eq!(muted_again.master, 30);
        assert_eq!(muted_again.enabled, initial.enabled);
        assert_eq!(muted_again.volume, initial.volume);

        let mut custom = muted_again;
        custom.master = 75;
        let restored = flip_mute(custom);
        assert!(!restored.muted);
        assert_eq!(restored.master, 75);
    }
}
