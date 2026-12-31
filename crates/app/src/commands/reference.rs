//! A passive key reference. The terminal/editor retains focus; this panel
//! neither registers shortcuts nor injects keystrokes.
use super::*;
use crate::bindings::CommandId;
use crate::bindings::{Bindings, Navigation};

type Group = &'static [(&'static str, &'static str)];

// Workspace groups: split into task-intent sections so users locate chords immediately.
const WORKSPACE_OPEN: Group = &[
    ("操作菜单", "Ctrl+K"),
    ("快速打开", "Ctrl+P"),
    ("打开文件", CommandId::Open.default_label()),
    ("全文搜索", CommandId::Search.default_label()),
    ("Git Graph", "Ctrl+Shift+G"),
    ("新建终端", CommandId::NewTerminal.default_label()),
    ("设置", CommandId::Settings.default_label()),
];
const WORKSPACE_TABS: Group = &[
    ("切换标签", CommandId::SwitchTab.default_label()),
    ("下个标签", CommandId::NextTab.default_label()),
    Navigation::PREVIOUS,
    Navigation::NUMBER,
    ("关闭标签", CommandId::Close.default_label()),
    Navigation::NEXT_REGION,
    Navigation::PREV_REGION,
];
const WORKSPACE_VIEW: Group = &[
    ("左侧栏", CommandId::Sidebar.default_label()),
    ("专注模式", "Alt+Z"),
    ("切换主题", CommandId::Theme.default_label()),
    ("切换全局静音", "Ctrl+Alt+M"),
    ("放大字号", CommandId::ZoomIn.default_label()),
    ("缩小字号", CommandId::ZoomOut.default_label()),
    ("还原字号", CommandId::ZoomReset.default_label()),
];

// Terminal groups: clipboard/find separated from command history and display toggles.
const TERM_CLIPBOARD: Group = &[
    ("复制", "Ctrl+Shift+C"),
    ("粘贴", "Ctrl+Shift+V"),
    ("查找输出", "Ctrl+Alt+F"),
];
const TERM_COMMAND: Group = &[
    ("快捷命令", "Ctrl+Shift+K"),
    ("上条命令", "Ctrl+Alt+↑"),
    ("下条命令", "Ctrl+Alt+↓"),
    ("行号显示", "Ctrl+Shift+N"),
    ("时间戳", CommandId::Timestamps.default_label()),
];

const SSH: Group = &[
    ("远程项目", CommandId::OpenRemote.default_label()),
    ("远端开发工具", "Ctrl+Shift+I"),
    ("终端与代码", CommandId::SwitchPeer.default_label()),
    ("远程指南", "Ctrl+F1"),
];
const BUILD: Group = &[("下个报错", "F8"), ("上个报错", "Shift+F8")];

// Editor groups: ordered by coding workflow (navigate -> find/edit -> fold -> diagnostics -> file/view).
const EDITOR_NAV: Group = &[
    ("跳转定义", "F12"),
    (
        "点击定义",
        if cfg!(target_os = "macos") {
            "Cmd+单击"
        } else {
            "Ctrl+单击"
        },
    ),
    ("后退", "Alt+←"),
    ("前进", "Alt+→"),
    ("头/源互切", "Alt+O"),
    ("跳转行", CommandId::Goto.default_label()),
];
const EDITOR_EDIT: Group = &[
    ("查找", "Ctrl+F"),
    ("替换", CommandId::Replace.default_label()),
    ("下个同名词", "Ctrl+D"),
    ("行注释", CommandId::Comment.default_label()),
];
const EDITOR_FOLD: Group = &[
    ("折叠代码块", CommandId::Fold.default_label()),
    ("展开代码块", CommandId::Unfold.default_label()),
    ("全部折叠", CommandId::FoldAll.default_label()),
    ("全部展开", CommandId::UnfoldAll.default_label()),
];
const EDITOR_FILE: Group = &[
    ("保存", CommandId::Save.default_label()),
    ("另存副本", CommandId::SaveCopy.default_label()),
];
const EDITOR_FILE_RELOAD: Group = &[
    ("保存", CommandId::Save.default_label()),
    ("另存副本", CommandId::SaveCopy.default_label()),
    ("从磁盘重载", "Ctrl+Shift+R"),
];
const EDITOR_VIEW: Group = &[
    ("行号显示", "Ctrl+Shift+N"),
    ("代码缩略图", CommandId::Minimap.default_label()),
];

// File explorer panel shortcuts (fixed chords handled in panel_keys.rs).
const EXPLORER: Group = &[
    ("折叠全部目录", "Ctrl+Shift+Alt+E"),
    ("展开 / 折叠", "← / →"),
    ("打开项", "Enter"),
];

const HISTORY: Group = &[("提示符历史", "Ctrl+R")];
const REMOTE: Group = &[
    ("文件大纲", "Ctrl+Shift+O"),
    ("查找符号", "Ctrl+T"),
    ("终端与代码", CommandId::SwitchPeer.default_label()),
    ("返回终端", "Esc"),
];
const GRAPH: Group = &[
    ("搜索提交", "Ctrl+F"),
    ("刷新", "F5"),
    ("选择提交", "↑ / ↓"),
    ("提交与文件", "Tab"),
    ("打开差异", "Enter"),
    ("分支范围", "B"),
    ("路径筛选", "P"),
    ("当前文件 / 清除", "X"),
    ("更多提交", "M"),
    ("复制提交 ID", "Ctrl+C"),
    ("返回提交", "Esc"),
];
const PATCH: Group = &[
    ("搜索提交", "Ctrl+F"),
    ("刷新", "F5"),
    ("下个变更块", "F7"),
    ("上个变更块", "Shift+F7"),
    ("退出差异", "Esc"),
];
const LOG: Group = &[
    ("下个匹配", "F3"),
    ("上个匹配", "Shift+F3"),
    ("追踪日志", "F4"),
    ("下个报错", "F8"),
    ("上个报错", "Shift+F8"),
];
const PANE: Group = &[
    ("上个窗格", "Ctrl+Alt+←"),
    ("下个窗格", "Ctrl+Alt+→"),
    ("调窄分屏", "Ctrl+Alt+["),
    ("调宽分屏", "Ctrl+Alt+]"),
    ("最大化切换", "Ctrl+Alt+Enter"),
    ("同步输入", "Ctrl+Alt+S"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Empty,
    Terminal,
    Ssh,
    Shell,
    Serial,
    Telnet,
    Local,
    Remote,
    Log,
    Graph,
    Patch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ReferenceState {
    focus: Focus,
    context: crate::bindings::KeyContext,
    theme: theme::Theme,
    history: bool,
    reload: bool,
    remote: bool,
    has_tree: bool,
    split: bool,
    managed: bool,
}

pub(crate) struct ShortcutList {
    scroll: ScrollHandle,
    state: ReferenceState,
    keys: Bindings,
}

impl Render for ShortcutList {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.state.theme.palette();
        let focus = self.state.focus;
        let mut first = true;
        let mut section = |title: &'static str, rows: Group, literal: bool| {
            let items: Vec<_> = rows
                .iter()
                .filter_map(|&(action, key)| {
                    if !literal && key == CommandId::Theme.default_label() && self.state.managed {
                        return None;
                    }
                    let label = reference_label(&self.keys, key, self.state.context, literal)?;
                    Some(
                        div()
                            .flex()
                            .flex_none()
                            .w_full()
                            .min_w_0()
                            .overflow_x_hidden()
                            .h(px(25.))
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(action),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(150.))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .rounded(px(forge_ui::R_XS))
                                    .bg(rgb(p.elevated))
                                    .px(px(5.))
                                    .py(px(1.))
                                    .text_size(px(forge_ui::TEXT_META))
                                    .line_height(px(16.))
                                    .child(SharedString::from(label)),
                            ),
                    )
                })
                .collect();
            if items.is_empty() {
                return None;
            }
            let is_first = first;
            first = false;
            Some(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .when(!is_first, |d| {
                        d.mt(px(forge_ui::SPACE_2))
                            .pt(px(forge_ui::SPACE_2))
                            .border_t_1()
                            .border_color(rgba(p.edge))
                    })
                    .child(
                        div()
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.secondary))
                            .pb(px(forge_ui::SPACE_1))
                            .child(title),
                    )
                    .children(items),
            )
        };
        let mut sections = Vec::new();
        let mut push = |title: &'static str, rows: Group, literal: bool| {
            if let Some(el) = section(title, rows, literal) {
                sections.push(el);
            }
        };
        for (title, rows) in focus.primary_groups(self.state.reload) {
            push(title, rows, false);
        }
        if self.state.remote {
            push("远端索引", REMOTE, false);
        }
        if self.state.history {
            push("命令记录", HISTORY, false);
        }
        for (title, rows) in focus.extra() {
            push(title, rows, false);
        }
        if self.state.has_tree {
            push("文件栏", EXPLORER, true);
        }
        if self.state.split {
            push("分屏", PANE, false);
        }
        push("打开与面板", WORKSPACE_OPEN, false);
        push("标签与区域", WORKSPACE_TABS, false);
        push("界面与字号", WORKSPACE_VIEW, false);
        div()
            .id(("shortcut-reference", focus as usize))
            .size_full()
            .px(px(forge_ui::SPACE_3))
            .pb(px(forge_ui::SPACE_2))
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .children(sections)
    }
}

impl Focus {
    fn primary_groups(self, reload: bool) -> Vec<(&'static str, Group)> {
        match self {
            Self::Empty => Vec::new(),
            Self::Terminal | Self::Ssh | Self::Shell | Self::Serial | Self::Telnet => {
                let kind = match self {
                    Self::Terminal => "终端 · 剪贴板与查找",
                    Self::Ssh => "SSH · 剪贴板与查找",
                    Self::Shell => "本地 Shell · 剪贴板与查找",
                    Self::Serial => "串口 · 剪贴板与查找",
                    Self::Telnet => "Telnet · 剪贴板与查找",
                    _ => unreachable!(),
                };
                vec![(kind, TERM_CLIPBOARD), ("命令与显示", TERM_COMMAND)]
            }
            Self::Local | Self::Remote => vec![
                ("跳转与导航", EDITOR_NAV),
                ("查找与编辑", EDITOR_EDIT),
                ("代码折叠", EDITOR_FOLD),
                ("诊断定位", BUILD),
                (
                    "文件",
                    if reload {
                        EDITOR_FILE_RELOAD
                    } else {
                        EDITOR_FILE
                    },
                ),
                ("编辑器视图", EDITOR_VIEW),
            ],
            Self::Log => vec![("日志阅读", LOG)],
            Self::Graph => vec![("Git Graph", GRAPH)],
            Self::Patch => vec![("Git 差异", PATCH)],
        }
    }
    fn extra(self) -> impl Iterator<Item = (&'static str, Group)> {
        const RECORD: Group = &[("会话日志", "Ctrl+Alt+L")];
        [
            matches!(self, Self::Ssh).then_some(("远程开发", SSH)),
            matches!(self, Self::Ssh | Self::Shell).then_some(("编译定位", BUILD)),
            matches!(self, Self::Ssh | Self::Serial).then_some(("日志", RECORD)),
        ]
        .into_iter()
        .flatten()
    }
    #[cfg(test)]
    fn editor(self) -> bool {
        matches!(self, Self::Local | Self::Remote | Self::Log)
    }
}

fn reference_label(
    keys: &Bindings,
    key: &'static str,
    context: crate::bindings::KeyContext,
    literal: bool,
) -> Option<std::borrow::Cow<'static, str>> {
    if literal {
        Some(std::borrow::Cow::Borrowed(key))
    } else if matches!(key, "F8" | "Shift+F8") {
        // Keep diagnostic entries visible via Bindings::hint, including "未设置" when unbound.
        Some(keys.hint(key))
    } else {
        keys.visible_hint(key, context)
    }
}

#[cfg(test)]
fn resolved(
    keys: &Bindings,
    default: &'static str,
    editor: bool,
) -> Option<std::borrow::Cow<'static, str>> {
    use crate::bindings::KeyContext;
    reference_label(
        keys,
        default,
        if editor {
            KeyContext::Editor
        } else {
            KeyContext::Terminal
        },
        false,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RightPanel {
    Sessions,
    Shortcuts,
}

impl Workspace {
    pub(crate) fn toggle_shortcut_rail(&mut self, cx: &mut Context<Self>) {
        if self.prompt.is_none() && self.picker.is_none() && self.welcome.is_none() {
            self.panels.zen_restore = None;
            self.panels.shortcut_rail = !(self.panels.shortcut_rail && self.right_expanded());
            self.request_right(self.panels.shortcut_rail || self.panels.right_tools);
            let pref = if self.panels.shortcut_rail {
                1
            } else if self.panels.right_tools {
                2
            } else {
                0
            };
            if self.prefs.right_panel != pref {
                self.prefs.right_panel = pref;
                self.persist_options_toggle(cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn set_right_panel(&mut self, panel: Option<RightPanel>, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.picker.is_some() || self.welcome.is_some() {
            return;
        }
        self.panels.zen_restore = None;
        self.panels.right_tools = panel == Some(RightPanel::Sessions);
        self.panels.shortcut_rail = panel == Some(RightPanel::Shortcuts);
        self.request_right(panel.is_some());
        let pref = if self.panels.right_tools {
            2
        } else if self.panels.shortcut_rail {
            1
        } else {
            0
        };
        if self.prefs.right_panel != pref {
            self.prefs.right_panel = pref;
            self.persist_options_toggle(cx);
        }
        cx.notify();
    }

    fn panel_tabs(&self, vertical: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        div()
            .flex()
            .gap_1()
            .when(vertical, |d| d.flex_col())
            .children([RightPanel::Sessions, RightPanel::Shortcuts].map(|panel| {
                let (id, name, icon) = match panel {
                    RightPanel::Sessions => ("show-sessions", "会话", "terminal"),
                    RightPanel::Shortcuts => ("show-shortcuts", "快捷键", "bolt"),
                };
                let selected =
                    !vertical && (panel == RightPanel::Shortcuts) == self.panels.shortcut_rail;
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(view::R_SM))
                    .cursor_pointer()
                    .text_color(rgb(if selected { p.primary } else { p.secondary }))
                    .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                    .when(vertical, |d| {
                        d.w_full()
                            .flex_col()
                            .gap_1()
                            .py_2()
                            .text_size(px(12.))
                            .child(crate::icons::icon(
                                icon,
                                crate::icons::IconSize::Small,
                                p.secondary,
                            ))
                            .children(name.chars().map(|c| c.to_string()))
                    })
                    .when(!vertical, |d| {
                        d.h(px(28.))
                            .px_1()
                            .text_size(px(13.))
                            .child(name)
                            .when(selected, |d| d.bg(rgba(p.soft)))
                    })
                    .map(|button| {
                        self.panel_button(button, true, cx, move |s, _, _, cx| {
                            s.set_right_panel(Some(panel), cx)
                        })
                    })
            }))
    }

    pub(crate) fn shortcut_tab(&self, width: f32, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(width))
            .flex_none()
            .h_full()
            .bg(rgb(self.theme.palette().surface))
            .border_l_1()
            .border_color(rgba(self.theme.palette().edge))
            .pt_1()
            .child(self.panel_tabs(true, cx))
    }

    pub(crate) fn right_header(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        div()
            .flex()
            .items_center()
            .justify_between()
            .flex_none()
            .child(self.panel_tabs(false, cx))
            .child(
                div()
                    .id("hide-right")
                    .cursor_pointer()
                    .rounded(px(view::R_SM))
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .text_color(rgb(p.secondary))
                    .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                    .child("收起")
                    .map(|button| {
                        self.panel_button(button, true, cx, |s, _, _, cx| {
                            s.set_right_panel(None, cx)
                        })
                    }),
            )
    }

    pub(crate) fn shortcut_reference(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let active = self.tabs.get(self.active).map(|t| &t.content);
        let focus = match active {
            Some(Content::Graph(repo)) if repo.model.borrow().patch.is_some() => Focus::Patch,
            Some(Content::Graph(_)) => Focus::Graph,
            Some(Content::Shell(s)) if s.desk.is_some() => Focus::Ssh,
            Some(Content::Shell(s)) if s.term.serial_state().is_some() => Focus::Serial,
            Some(Content::Shell(s)) if s.term.is_telnet() => Focus::Telnet,
            Some(Content::Shell(s)) if s.local_root.is_some() => Focus::Shell,
            Some(Content::Shell(_)) => Focus::Terminal,
            Some(Content::Code(_)) if self.paged() => Focus::Log,
            Some(Content::Code(e)) if e.origin.remote().is_some() => Focus::Remote,
            Some(Content::Code(_)) => Focus::Local,
            None => Focus::Empty,
        };
        // Do not rebuild the passive shortcut rows for each PTY repaint.
        // Only the scrollable list is cached. Buttons retain workspace focus.
        let state = ReferenceState {
            focus,
            context: self.key_context(),
            theme: self.theme,
            history: matches!(active, Some(Content::Shell(s)) if s.recall.enabled && s.recall_supported() && !s.term.alternate_screen()),
            reload: focus == Focus::Local && self.can_reload() && !self.reload_key().is_empty(),
            remote: focus == Focus::Remote && self.desk_index().is_some(),
            has_tree: self.desk_index().is_some() || self.project.has_tree,
            split: self.split.is_some(),
            managed: self.config_file.controls_theme(),
        };
        let mut cache = self.panels.shortcut_list.borrow_mut();
        if cache.as_ref().is_some_and(|entity| {
            let old = entity.read(cx);
            old.state != state || old.keys != self.keys
        }) {
            *cache = None;
        }
        let entity = cache.get_or_insert_with(|| {
            cx.new(|_| ShortcutList {
                scroll: self.panels.keyboard.reference.clone(),
                state,
                keys: self.keys.clone(),
            })
        });
        let list = AnyView::from(entity.clone())
            .cached(StyleRefinement::default().min_h_0().flex_1().w_full());
        self.glass_surface(p.surface, 0.)
            .w(px(width))
            .h_full()
            .flex_none()
            .border_l_1()
            .border_color(rgba(p.edge))
            .flex()
            .flex_col()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(forge_ui::TEXT_BODY))
            .line_height(px(19.))
            .text_color(rgb(p.primary))
            .child(
                div()
                    .flex_none()
                    .px(px(forge_ui::SPACE_3))
                    .pt(px(forge_ui::SPACE_3))
                    .pb(px(forge_ui::SPACE_2))
                    .child(self.right_header(cx)),
            )
            .child(list)
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .border_t_1()
                    .border_color(rgba(p.edge))
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .id("configure-shortcuts")
                            .flex()
                            .h(px(28.))
                            .w_full()
                            .items_center()
                            .justify_center()
                            .rounded(px(view::R_SM))
                            .border_1()
                            .border_color(rgba(p.edge))
                            .bg(rgb(p.surface))
                            .text_size(px(forge_ui::TEXT_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.primary))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child("自定义快捷键")
                            .map(|button| {
                                self.panel_button(button, true, cx, |s, _, w, cx| {
                                    if s.prompt.is_none()
                                        && s.picker.is_none()
                                        && s.jobs.operation.is_none()
                                    {
                                        w.focus(&s.focus);
                                        s.open_appearance(cx);
                                        s.style_choice(appearance::Choice::Page(2), cx);
                                    }
                                })
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BUILD, Bindings, EDITOR_EDIT, EDITOR_FILE, EDITOR_FILE_RELOAD, EDITOR_FOLD, EDITOR_NAV,
        EDITOR_VIEW, EXPLORER, Focus, GRAPH, PATCH, REMOTE, SSH, TERM_CLIPBOARD, TERM_COMMAND,
        WORKSPACE_OPEN, WORKSPACE_TABS, WORKSPACE_VIEW, resolved,
    };
    use crate::bindings::COMMANDS;
    #[test]
    fn every_configurable_action_has_a_reference_entry() {
        for &(title, default) in COMMANDS {
            assert!(
                [
                    TERM_CLIPBOARD,
                    TERM_COMMAND,
                    SSH,
                    BUILD,
                    EDITOR_NAV,
                    EDITOR_EDIT,
                    EDITOR_FOLD,
                    EDITOR_FILE,
                    EDITOR_VIEW,
                    WORKSPACE_OPEN,
                    WORKSPACE_TABS,
                    WORKSPACE_VIEW,
                ]
                .into_iter()
                .any(|entries| entries.iter().any(|(_, key)| *key == default)),
                "{title} · {default}"
            );
        }
    }

    #[test]
    fn rail_uses_reassigned_keys_and_omits_shadowed_fixed_actions() {
        let mut keys = Bindings::default();
        let stamp = COMMANDS
            .iter()
            .position(|(_, k)| *k == "Ctrl+Shift+H")
            .unwrap();
        keys.assign(stamp, "q", true, false).unwrap();
        assert_eq!(
            resolved(&keys, "Ctrl+Shift+H", false).unwrap(),
            "Ctrl+Shift+Q"
        );
        let save = COMMANDS.iter().position(|(_, k)| *k == "Ctrl+S").unwrap();
        keys.assign(save, "g", true, false).unwrap();
        assert_eq!(resolved(&keys, "Ctrl+S", true).unwrap(), "Ctrl+Shift+G");
        assert!(resolved(&keys, "Ctrl+Shift+G", true).is_none());
        assert_eq!(
            resolved(&keys, "Ctrl+Shift+G", false).unwrap(),
            "Ctrl+Shift+G"
        );
        keys.assign(save, "k", false, false).unwrap();
        assert!(resolved(&keys, "Ctrl+K", true).is_none());
        assert_eq!(resolved(&keys, "Ctrl+K", false).unwrap(), "Ctrl+K");
        keys.assign(save, "r", true, false).unwrap();
        assert!(resolved(&keys, "Ctrl+Shift+R", true).is_none());
        assert_eq!(resolved(&keys, "Ctrl+S", true).unwrap(), "Ctrl+Shift+R");
    }
    #[test]
    fn only_offer_commands_supported_by_the_transport() {
        for (focus, label, remote, logs, build) in [
            (Focus::Ssh, "SSH · 剪贴板与查找", true, true, true),
            (Focus::Shell, "本地 Shell · 剪贴板与查找", false, false, true),
            (Focus::Serial, "串口 · 剪贴板与查找", false, true, false),
            (Focus::Telnet, "Telnet · 剪贴板与查找", false, false, false),
        ] {
            let groups = focus.primary_groups(false);
            assert_eq!(groups[0], (label, TERM_CLIPBOARD));
            assert_eq!(groups[1], ("命令与显示", TERM_COMMAND));
            let has = |key| {
                focus
                    .extra()
                    .any(|(_, rows)| rows.iter().any(|row| row.1 == key))
            };
            assert_eq!(has("Ctrl+Shift+E"), remote);
            assert_eq!(has("Ctrl+Shift+I"), remote);
            assert_eq!(has("Ctrl+Alt+L"), logs);
            assert_eq!(has("F8"), build);
        }
    }
    #[test]
    fn shortcuts_follow_the_current_surface() {
        assert!(Focus::Empty.primary_groups(false).is_empty());
        assert!(
            Focus::Terminal.primary_groups(false)[0]
                .1
                .contains(&("粘贴", "Ctrl+Shift+V"))
        );
        let editor_groups = Focus::Local.primary_groups(false);
        assert_eq!(
            editor_groups
                .iter()
                .map(|(t, _)| *t)
                .collect::<Vec<_>>(),
            vec![
                "跳转与导航",
                "查找与编辑",
                "代码折叠",
                "诊断定位",
                "文件",
                "编辑器视图",
            ]
        );
        assert!(editor_groups[0].1.contains(&("跳转定义", "F12")));
        assert_eq!(editor_groups[3].1, BUILD);
        assert!(
            Focus::Local.primary_groups(true)[4]
                .1
                .contains(&("从磁盘重载", "Ctrl+Shift+R"))
        );
        assert_eq!(Focus::Local.primary_groups(true)[4].1, EDITOR_FILE_RELOAD);
        assert!(EXPLORER.contains(&("折叠全部目录", "Ctrl+Shift+Alt+E")));
        assert!(REMOTE.contains(&("查找符号", "Ctrl+T")));
        assert_eq!(Focus::Graph.primary_groups(false)[0].1, GRAPH);
        assert_eq!(Focus::Patch.primary_groups(false)[0].1, PATCH);
        for key in [
            "Ctrl+F",
            "F5",
            "↑ / ↓",
            "Tab",
            "Enter",
            "Esc",
            "P",
            "B",
            "M",
            "X",
            "Ctrl+C",
        ] {
            assert!(GRAPH.iter().any(|(_, k)| *k == key));
        }
        assert!(PATCH.iter().any(|(_, k)| *k == "Esc"));
        for key in ["F7", "Shift+F7"] {
            assert!(!GRAPH.iter().any(|(_, k)| *k == key));
            assert!(PATCH.iter().any(|(_, k)| *k == key));
        }
        assert!(!PATCH.iter().any(|(_, k)| *k == "↑ / ↓"));
        assert!(WORKSPACE_OPEN.contains(&("Git Graph", "Ctrl+Shift+G")));
        assert!(WORKSPACE_VIEW.contains(&("切换全局静音", "Ctrl+Alt+M")));
        assert_eq!(
            resolved(&Bindings::default(), "F8", true).as_deref(),
            Some("F8")
        );
        assert_eq!(
            resolved(&Bindings::default(), "Shift+F8", false).as_deref(),
            Some("Shift+F8")
        );
        assert!(!Focus::Graph.editor());
    }
}
