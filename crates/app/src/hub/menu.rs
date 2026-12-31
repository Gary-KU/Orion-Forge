use super::*;
use crate::bindings::CommandId as Cmd;
use std::borrow::Cow;

mod bar;
mod context;
mod popup;
mod surface;
#[cfg(test)]
mod tests;

pub(super) const MENU_ROW: f32 = 30.;
const BAR_HEADER: f32 = 44. + MENU_ROW + 6.;
const MENU_EDGE: f32 = 8.;
const MENU_CHROME: f32 = 10.; // outer p(4) * 2 + border_1 * 2
const BAR_MENU_WIDTH: f32 = 344.;
const CONTEXT_MENU_WIDTH: f32 = 284.;

fn place_context_axis(anchor: f32, extent: f32, viewport: f32, margin: f32) -> f32 {
    let max_pos = (viewport - extent - margin).max(margin);
    if anchor + extent <= viewport - margin {
        anchor.min(max_pos).max(margin)
    } else if anchor - extent >= margin {
        (anchor - extent).min(max_pos).max(margin)
    } else {
        max_pos
    }
}

fn menu_scroll_max_height(viewport_height: f32, top: f32, header_h: f32, error_h: f32) -> f32 {
    let popup_max_h = (viewport_height - top - MENU_EDGE).max(0.);
    (popup_max_h - MENU_CHROME - header_h - error_h).max(0.)
}

pub(super) const HEADINGS: [&str; 6] = ["会话", "文件", "编辑", "查看", "窗口", "工具"];
const SERIAL_BAUDS: &[(u32, &str)] = &[
    (9_600, "9600"),
    (115_200, "115200"),
    (460_800, "460800"),
    (921_600, "921600 · MTK"),
    (1_000_000, "1000000"),
    (1_500_000, "1500000 · RK"),
    (2_000_000, "2000000"),
    (3_000_000, "3000000"),
];

fn session_menu_state(sh: &Session) -> (bool, bool) {
    if sh.term.serial_config().is_some() {
        if sh.term.exited() {
            (false, false)
        } else {
            match sh.term.serial_state() {
                Some(forge_terminal::SerialState::Connected) => (true, false),
                Some(
                    forge_terminal::SerialState::Disconnected
                    | forge_terminal::SerialState::Waiting,
                ) => (false, true),
                None => (false, false),
            }
        }
    } else if sh.term.exited() {
        (false, sh.reconnect.is_some())
    } else {
        (true, false)
    }
}

pub(super) struct Item {
    title: &'static str,
    glyph: &'static str,
    hint: Cow<'static, str>,
    pub(super) op: Op,
    pub(super) enabled: bool,
    separator: bool,
    danger: bool,
}

pub(super) fn scroll_row(items: &[Item], index: usize) -> usize {
    index
        + items
            .iter()
            .take(index + 1)
            .filter(|item| item.separator)
            .count()
}

impl Item {
    fn new(title: &'static str, glyph: &'static str, op: Op) -> Self {
        Self {
            title,
            glyph,
            op,
            hint: Cow::Borrowed(""),
            enabled: true,
            separator: false,
            danger: false,
        }
    }
    fn when(mut self, b: bool) -> Self {
        self.enabled &= b;
        self
    }
    fn named(mut self, title: &'static str) -> Self {
        self.title = title;
        self
    }
    fn key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.hint = key.into();
        self
    }
    fn line(mut self) -> Self {
        self.separator = true;
        self
    }
    fn destructive(mut self) -> Self {
        self.danger = true;
        self
    }
}

fn filter_commands(rows: impl IntoIterator<Item = Item>, query: &str) -> Vec<Item> {
    let query = query.trim().to_ascii_lowercase().replace('＋', "+");
    let mut exact = Vec::new();
    let mut shortcut = Vec::new();
    let mut seen = [false; Cmd::ALL.len()];
    let mut filtered = Vec::new();
    for mut row in rows {
        // Grant changes require a deliberate visit to their original menu.
        if row.danger || matches!(&row.op, Op::ForgetProjects(_) | Op::HostFt(..) | Op::AutoFt) {
            continue;
        }
        let (id, name, alias) = match &row.op {
            Op::Command(id) => {
                if std::mem::replace(&mut seen[*id as usize], true) {
                    continue;
                }
                let alias = match *id {
                    Cmd::Search => "项目搜索",
                    Cmd::Settings => "外观与快捷键",
                    _ => "",
                };
                (id.id(), id.title(), alias)
            }
            _ => ("", "", ""),
        };
        let title = row.title.to_ascii_lowercase();
        let key = row.hint.to_ascii_lowercase();
        if query.split_whitespace().all(|word| {
            title.contains(word)
                || key.contains(word)
                || name.contains(word)
                || alias.contains(word)
                || id.contains(word)
        }) {
            row.separator = false;
            if query == key && query.starts_with("ctrl+") {
                shortcut.push(row);
            } else if query == id || query == title || query == alias || query == name {
                exact.push(row);
            } else {
                filtered.push(row);
            }
        }
    }
    // Never turn an unavailable Ctrl+S into a Ctrl+Shift+… action on Enter.
    if !shortcut.is_empty() {
        shortcut
    } else if exact.is_empty() {
        filtered
    } else {
        exact.extend(filtered);
        exact
    }
}

impl Workspace {
    pub(crate) fn clear_menu_selected(&self) -> bool {
        matches!(&self.hub.page, Page::Menu {kind:kind @ Menu::Surface(_),..}
            if self.menu_items(kind).get(self.hub.menu_index).is_some_and(|item| matches!(item.op, Op::Clear)))
    }

    pub(crate) fn smoke_symbol_menu(&mut self, name: &str, cx: &mut Context<Self>) {
        assert_eq!(self.desk().map(|d| d.host.as_str()), Some("fixture"));
        let item = self
            .menu_items(&Menu::Surface(None))
            .into_iter()
            .find(|item| item.title == name);
        assert!(item.is_some(), "missing smoke menu item: {name}");
        if let Some(row) = item {
            assert!(row.enabled, "{name}: {}", row.hint);
            self.open_menu(Menu::Surface(None), Point::default(), cx);
            self.hub_action(row.op, cx);
            assert!(
                matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Index(_))),
                "{name} · {}",
                self.status
            );
            assert!(self.jobs.operation.is_none());
        }
    }

    fn remote_copy_relative(&self, host: &str, path: &str) -> Option<String> {
        let desk = self.desk().filter(|d| d.host == host)?;
        let root = desk.folder.as_ref()?.path.trim_end_matches('/');
        if root.is_empty() || root == "." {
            let trimmed = path.trim_start_matches("./");
            return (trimmed != path || !path.starts_with('/')).then(|| trimmed.to_owned());
        }
        if path == root {
            return None;
        }
        path.strip_prefix(root)
            .and_then(|s| s.strip_prefix('/'))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    pub(crate) fn open_menu(&mut self, kind: Menu, at: Point<Pixels>, cx: &mut Context<Self>) {
        let items = self.menu_rows(&kind);
        let first = if matches!(kind, Menu::SerialBaud(_)) {
            items
                .iter()
                .position(|item| item.enabled && item.hint.starts_with("当前"))
                .or_else(|| items.iter().position(|item| item.enabled))
                .unwrap_or(0)
        } else {
            items.iter().position(|item| item.enabled).unwrap_or(0)
        };
        self.show_hub(Page::Menu { kind, at }, String::new(), cx);
        self.hub.menu_index = first;
        self.hub.menu_scroll = ScrollHandle::default();
    }

    fn menu_command(&self, id: Cmd) -> Item {
        let glyph = match id {
            Cmd::NewTerminal => "terminal",
            Cmd::Open => "file",
            Cmd::OpenRemote => "cloud",
            Cmd::SwitchPeer | Cmd::Comment => "code",
            Cmd::SwitchTab | Cmd::SaveCopy => "copy",
            Cmd::Sidebar => "sidebar",
            Cmd::Theme | Cmd::Settings | Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomReset => "sliders",
            Cmd::Search | Cmd::Replace => "search",
            Cmd::Close => "close",
            Cmd::Save => "upload",
            Cmd::NextTab | Cmd::Unfold | Cmd::UnfoldAll => "down",
            Cmd::Fold | Cmd::FoldAll => "chevron",
            Cmd::Goto => "arrow",
            Cmd::Minimap => "panel",
            Cmd::Timestamps => "clock",
            Cmd::NextDiagnostic => "down",
            Cmd::PrevDiagnostic => "up",
        };
        Item::new(id.title(), glyph, Op::Command(id))
            .key(self.keys.command_hint(id))
            .when(self.command_enabled(id))
    }

    fn menu_action_item(&self, title: &'static str, glyph: &'static str, action: Action) -> Item {
        if let Some(id) = Cmd::from_action(&action) {
            self.menu_command(id).named(title)
        } else {
            Item::new(title, glyph, Op::Action(action))
        }
    }

    fn menu_sidebar_item(&self) -> Item {
        self.menu_command(Cmd::Sidebar)
            .named(if self.panels.sidebar_hidden {
                "显示侧栏"
            } else {
                "隐藏侧栏"
            })
    }

    fn menu_minimap_item(&self) -> Item {
        self.menu_command(Cmd::Minimap).named(if self.minimap.hidden {
            "显示代码缩略图"
        } else {
            "隐藏代码缩略图"
        })
    }

    fn menu_fixed_hint(&self, label: &'static str) -> Cow<'static, str> {
        self.keys
            .fixed_hint(label, self.key_context())
            .unwrap_or_default()
    }

    fn menu_broadcast_item(&self) -> Item {
        Item::new(
            if self.interaction.broadcast_input {
                "关闭同步输入"
            } else {
                "同步输入（分屏终端）"
            },
            "terminal",
            Op::Broadcast,
        )
        .key(self.menu_fixed_hint("Ctrl+Alt+S"))
        .when(self.interaction.broadcast_input || self.broadcast_shell_count() >= 2)
    }

    // The Ctrl+K palette searches only application menu contributions.
    // Host/device context actions and saved terminal payloads are never indexed.
    pub(super) fn menu_items(&self, kind: &Menu) -> Vec<Item> {
        if matches!(kind, Menu::Bar(_))
            && let Some(Prompt {
                mode: Mode::Hub,
                value,
            }) = &self.prompt
            && !value.trim().is_empty()
        {
            let rows = (0..HEADINGS.len()).flat_map(|section| self.menu_rows(&Menu::Bar(section)));
            return filter_commands(rows, value);
        }
        self.menu_rows(kind)
    }

    pub(super) fn reset_menu_selection(&mut self) {
        if let Page::Menu {
            kind: kind @ Menu::Bar(_),
            ..
        } = &self.hub.page
        {
            let items = self.menu_items(kind);
            let first = items.iter().position(|item| item.enabled).unwrap_or(0);
            self.hub.menu_index = first;
            self.hub
                .menu_scroll
                .scroll_to_item(scroll_row(&items, first));
        }
    }

    fn menu_rows(&self, kind: &Menu) -> Vec<Item> {
        match kind {
            Menu::Minimap => vec![self.menu_minimap_item(), self.menu_sidebar_item().line()],
            Menu::Surface(_) => self.surface_menu_rows(),
            Menu::Bar(section) => self.bar_menu_rows(*section),
            Menu::Device(..)
            | Menu::RemoteFolder { .. }
            | Menu::RemoteFile { .. }
            | Menu::LocalFolder { .. }
            | Menu::LocalFile { .. }
            | Menu::GitFile { .. }
            | Menu::Tab(_)
            | Menu::SerialBaud(_)
            | Menu::Host(_) => self.context_menu_rows(kind),
        }
    }
}
