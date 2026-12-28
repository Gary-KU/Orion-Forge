//! A passive key reference. The terminal/editor retains focus; this panel
//! neither registers shortcuts nor injects keystrokes.
use super::*;
use crate::bindings::CommandId;
use crate::bindings::{Bindings, Navigation};

type Group = &'static [(&'static str, &'static str)];

const WORKSPACE: Group = &[
    Navigation::NEXT_REGION,
    Navigation::PREV_REGION,
    ("操作菜单", "Ctrl+K"),
    ("Git Graph", "Ctrl+Shift+G"),
    ("快速打开", "Ctrl+P"),
    ("打开文件", CommandId::Open.default_label()),
    ("全文搜索", CommandId::Search.default_label()),
    ("新建终端", CommandId::NewTerminal.default_label()),
    ("切换标签", CommandId::SwitchTab.default_label()),
    Navigation::NUMBER,
    Navigation::PREVIOUS,
    ("下个标签", CommandId::NextTab.default_label()),
    ("关闭标签", CommandId::Close.default_label()),
    ("左侧栏", CommandId::Sidebar.default_label()),
    ("专注模式", "Alt+Z"),
    ("切换全局静音", "Ctrl+Alt+M"),
    ("切换主题", CommandId::Theme.default_label()),
    ("放大字号", CommandId::ZoomIn.default_label()),
    ("缩小字号", CommandId::ZoomOut.default_label()),
    ("还原字号", CommandId::ZoomReset.default_label()),
    ("设置", CommandId::Settings.default_label()),
];
const TERMINAL: Group = &[
    ("复制", "Ctrl+Shift+C"),
    ("粘贴", "Ctrl+Shift+V"),
    ("查找输出", "Ctrl+Alt+F"),
    ("快捷命令", "Ctrl+Shift+K"),
    ("行号显示", "Ctrl+Shift+N"),
    ("时间戳", CommandId::Timestamps.default_label()),
    ("上条命令", "Ctrl+Alt+↑"),
    ("下条命令", "Ctrl+Alt+↓"),
];
const SSH: Group = &[
    ("远程项目", CommandId::OpenRemote.default_label()),
    ("远端开发工具", "Ctrl+Shift+I"),
    ("终端与代码", CommandId::SwitchPeer.default_label()),
    ("远程指南", "Ctrl+F1"),
];
const BUILD: Group = &[("下个报错", "F8"), ("上个报错", "Shift+F8")];
const EDITOR: Group = &[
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
    ("查找", "Ctrl+F"),
    ("替换", CommandId::Replace.default_label()),
    ("跳转行", CommandId::Goto.default_label()),
    ("下个同名词", "Ctrl+D"),
    ("行注释", CommandId::Comment.default_label()),
    ("折叠代码块", CommandId::Fold.default_label()),
    ("展开代码块", CommandId::Unfold.default_label()),
    ("全部折叠", CommandId::FoldAll.default_label()),
    ("全部展开", CommandId::UnfoldAll.default_label()),
    ("保存", CommandId::Save.default_label()),
    ("另存副本", CommandId::SaveCopy.default_label()),
    ("行号显示", "Ctrl+Shift+N"),
    ("代码缩略图", CommandId::Minimap.default_label()),
    ("下个报错", "F8"),
    ("上个报错", "Shift+F8"),
];
const HISTORY: Group = &[("提示符历史", "Ctrl+R")];
const RELOAD: Group = &[("从磁盘重载", "Ctrl+Shift+R")];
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
        let group = |title: &'static str, rows: Group| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .child(
                    div()
                        .text_color(rgb(p.secondary))
                        .pt_2()
                        .pb_1()
                        .child(title),
                )
                .children(rows.iter().filter_map(|&(action, key)| {
                    if key == CommandId::Theme.default_label() && self.state.managed {
                        return None;
                    }
                    let label = self.keys.visible_hint(key, self.state.context)?;
                    Some(
                        div()
                            .flex()
                            .flex_none()
                            .h(px(29.))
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
                                    .rounded(px(view::R_SM))
                                    .bg(rgb(p.elevated))
                                    .px(px(5.))
                                    .py(px(2.))
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .child(SharedString::from(label)),
                            ),
                    )
                }))
        };
        let mut list = div()
            .id(("shortcut-reference", focus as usize))
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll();
        if let Some((title, rows)) = focus.primary() {
            list = list.child(group(title, rows));
        }
        if self.state.history {
            list = list.child(group("命令记录", HISTORY));
        }
        if self.state.reload {
            list = list.child(group("本地文件", RELOAD));
        }
        if self.state.remote {
            list = list.child(group("远端索引", REMOTE));
        }
        for (title, rows) in focus.extra() {
            list = list.child(group(title, rows));
        }
        if self.state.split {
            list = list.child(group("分屏", PANE));
        }
        list.child(group("工作区", WORKSPACE))
    }
}

impl Focus {
    fn primary(self) -> Option<(&'static str, Group)> {
        match self {
            Self::Empty => None,
            Self::Terminal => Some(("终端", TERMINAL)),
            Self::Ssh => Some(("SSH", TERMINAL)),
            Self::Shell => Some(("本地 Shell", TERMINAL)),
            Self::Serial => Some(("串口", TERMINAL)),
            Self::Telnet => Some(("Telnet", TERMINAL)),
            Self::Local | Self::Remote => Some(("编辑器", EDITOR)),
            Self::Log => Some(("日志阅读", LOG)),
            Self::Graph => Some(("Git Graph", GRAPH)),
            Self::Patch => Some(("Git 差异", PATCH)),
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

#[cfg(test)]
fn resolved(
    keys: &Bindings,
    default: &'static str,
    editor: bool,
) -> Option<std::borrow::Cow<'static, str>> {
    use crate::bindings::KeyContext;
    keys.visible_hint(
        default,
        if editor {
            KeyContext::Editor
        } else {
            KeyContext::Terminal
        },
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
            .flex()
            .flex_col()
            .overflow_hidden()
            .whitespace_nowrap()
            .px(px(12.))
            .py(px(10.))
            .gap_2()
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(rgb(p.primary))
            .child(self.right_header(cx))
            .child(list)
            .child(
                div()
                    .id("configure-shortcuts")
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(view::R_MD))
                    .py_2()
                    .cursor_pointer()
                    .bg(rgba(p.soft))
                    .text_color(rgb(p.accent))
                    .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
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
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Bindings, EDITOR, Focus, GRAPH, PATCH, REMOTE, SSH, TERMINAL, WORKSPACE, resolved,
    };
    use crate::bindings::COMMANDS;
    #[test]
    fn every_configurable_action_has_a_reference_entry() {
        for &(title, default) in COMMANDS {
            assert!(
                [TERMINAL, SSH, EDITOR, WORKSPACE]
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
            (Focus::Ssh, "SSH", true, true, true),
            (Focus::Shell, "本地 Shell", false, false, true),
            (Focus::Serial, "串口", false, true, false),
            (Focus::Telnet, "Telnet", false, false, false),
        ] {
            assert_eq!(focus.primary(), Some((label, TERMINAL)));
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
        assert!(Focus::Empty.primary().is_none());
        assert!(
            Focus::Terminal
                .primary()
                .unwrap()
                .1
                .contains(&("粘贴", "Ctrl+Shift+V"))
        );
        assert!(
            Focus::Local
                .primary()
                .unwrap()
                .1
                .contains(&("跳转定义", "F12"))
        );
        assert!(REMOTE.contains(&("查找符号", "Ctrl+T")));
        assert_eq!(Focus::Graph.primary().unwrap().1, GRAPH);
        assert_eq!(Focus::Patch.primary().unwrap().1, PATCH);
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
        assert!(WORKSPACE.contains(&("Git Graph", "Ctrl+Shift+G")));
        assert!(WORKSPACE.contains(&("切换全局静音", "Ctrl+Alt+M")));
        assert!(!Focus::Graph.editor());
    }
}
