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

impl Workspace {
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
            NextTab => self.cycle_tab(false),
            Settings => self.open_appearance(cx),
            Goto => self.editor_prompt(None, cx),
            Replace => self.editor_prompt(Some(true), cx),
            Comment => {
                if let Content::Code(e) = &mut self.tabs[self.active].content {
                    e.doc.toggle_comment_for_path(e.origin.syntax_path());
                    e.reveal(self.grid, &self.prefs);
                }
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
                    e.unfold_all();
                    e.reveal(self.grid, &self.prefs);
                }
            }
            ZoomIn => self.zoom_pane(self.active, 1, false),
            ZoomOut => self.zoom_pane(self.active, -1, false),
            ZoomReset => self.zoom_pane(self.active, 0, true),
            Minimap => self.toggle_minimap(cx),
            Timestamps => self.toggle_timestamps(cx),
        }
        cx.notify();
    }
}
