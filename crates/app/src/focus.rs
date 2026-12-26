//! Derived on demand from the active overlay. Never cache a second focus stack:
//! cancelling a child immediately restores its parent and the current pane.
use crate::{Content, Mode, Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Workspace,
    EditorTool,
    TerminalSearch,
    Drawer,
    Menu,
    Hub,
    Settings,
    Session,
    Picker,
    Prompt,
    Welcome,
    Preview,
}
impl Route {
    pub(crate) fn allows_commands(self) -> bool {
        matches!(self, Self::Workspace | Self::TerminalSearch)
    }
    pub(crate) fn blocks_pane(self) -> bool {
        !matches!(
            self,
            Self::Workspace | Self::Drawer | Self::EditorTool | Self::TerminalSearch
        )
    }
    pub(crate) fn is_hub(self) -> bool {
        matches!(self, Self::EditorTool | Self::Menu | Self::Hub)
    }
}
impl Workspace {
    #[inline]
    pub(crate) fn focus_route(&self) -> Route {
        if self.weather.preview_sky().is_some() {
            return Route::Preview;
        }
        match self.prompt.as_ref().map(|p| &p.mode) {
            Some(Mode::Connect(_)) => Route::Session,
            Some(Mode::Hub) => self.hub_route(),
            Some(Mode::Appearance | Mode::Keys) => Route::Settings,
            _ if self.picker.is_some() => Route::Picker,
            Some(_) => Route::Prompt,
            None if self.welcome.is_some() => Route::Welcome,
            None if self.drawer_focused() => Route::Drawer,
            None if self.interaction.term_search.open
                && matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) =>
            {
                Route::TerminalSearch
            }
            None => Route::Workspace,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::Route::*;
    #[test]
    fn modal_input_cannot_reach_background_commands_or_panes() {
        for r in [
            Menu, Hub, Settings, Session, Picker, Prompt, Welcome, Preview,
        ] {
            assert!(r.blocks_pane());
            assert!(!r.allows_commands());
        }
        for r in [EditorTool, Drawer] {
            assert!(!r.blocks_pane());
            assert!(!r.allows_commands());
        }
        assert!(Workspace.allows_commands());
        assert!(EditorTool.is_hub() && Menu.is_hub() && Hub.is_hub());
    }
}
