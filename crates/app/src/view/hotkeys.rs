//! Shortcut editing shares the settings draft. Capturing and persistence are
//! handled by the workspace keyboard and preference handlers.
use super::*;
use crate::appearance::SettingClick;
use crate::{bindings::COMMANDS, icons::icon};

use crate::bindings::GROUPS;

const FIXED_SHORTCUTS: &[(&str, &str)] = &[
    ("命令面板", "Ctrl+K"),
    ("快速打开", "Ctrl+P"),
    ("查找（编辑器 / Git 历史）", "Ctrl+F"),
    ("终端复制", "Ctrl+Shift+C"),
    ("终端粘贴", "Ctrl+Shift+V"),
    ("跳转定义", "F12"),
    ("查找引用", "Shift+F12"),
    ("预览定义", "Alt+F12"),
    ("返回上一位置", "Alt+←"),
    ("前进到下一位置", "Alt+→"),
    ("头/源互切", "Alt+O"),
    ("重命名符号", "F2"),
    ("符号大纲", "Ctrl+Shift+O"),
    ("搜索符号", "Ctrl+T"),
    ("折叠全部目录", "Ctrl+Shift+Alt+E"),
    ("显示或隐藏行号", "Ctrl+Shift+N"),
    ("同步输入（分屏终端）", "Ctrl+Alt+S"),
    ("会话日志", "Ctrl+Alt+L"),
    ("专注模式", "Alt+Z"),
    ("终端输出搜索", "Ctrl+Alt+F"),
    ("源代码管理", "Ctrl+Shift+G"),
    ("快捷命令", "Ctrl+Shift+K"),
    ("远端开发工具", "Ctrl+Shift+I"),
    ("从磁盘重载", "Ctrl+Shift+R"),
    ("切换全局静音", "Ctrl+Alt+M"),
];

fn command_aliases(name: &str) -> &'static str {
    if name.contains("字号") {
        "缩放 zoom"
    } else if name.contains("报错") || name.contains("错误") {
        "diagnostic error f8 报错 错误 截图 冲突"
    } else {
        ""
    }
}

fn matches_query(query: &str, name: &str, binding: &str) -> bool {
    let keys = binding.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let aliases = command_aliases(&name);
    // A trailing second '+' denotes the zoom key; a single interior '+'
    // continues to separate modifiers in queries like Ctrl+Shift+T.
    let query = query.trim().replace('＋', "+").to_ascii_lowercase();
    if (query == "+" || query.ends_with("++")) && !binding.ends_with('+') {
        return false;
    }
    let split = |c: char| c.is_whitespace() || c == '+';
    query.split(split).filter(|s| !s.is_empty()).all(|part| {
        let token = match part {
            "control" | "⌃" => "ctrl",
            "⇧" => "shift",
            "option" | "⌥" => "alt",
            "=" | "plus" => return binding.ends_with('+'),
            "slash" => "/",
            "minus" => "-",
            word => word,
        };
        // A single 's' in Ctrl+S must not match 'Shift'. Function keys
        // also need exact matches, otherwise F1 includes F10 through F12.
        name.contains(token)
            || aliases.split_whitespace().any(|alias| {
                alias == token
                    || (!token.is_ascii() && alias.contains(token))
                    || (token.len() > 1
                        && token.chars().all(|c| c.is_ascii_alphabetic())
                        && alias.starts_with(token))
            })
            || keys.split(split).any(|key| {
                key == token
                    || (token.len() > 1
                        && token.chars().all(|c| c.is_ascii_alphabetic())
                        && key.starts_with(token))
            })
    })
}

fn keycap(key: &str, p: Palette, compact: bool) -> Div {
    div()
        .flex_none()
        .flex()
        .justify_center()
        .items_center()
        .min_w(px(if compact { 22. } else { 25. }))
        .h(px(if compact { 21. } else { 24. }))
        .px(px(6.))
        .rounded(px(forge_ui::R_XS))
        .bg(rgb(p.canvas))
        .border_1()
        .border_color(rgba(p.edge))
        .text_size(px(12.))
        .text_color(rgb(p.primary))
        .child(key.to_owned())
}

fn unbound_pill(p: Palette, compact: bool) -> Div {
    div()
        .flex_none()
        .flex()
        .justify_center()
        .items_center()
        .h(px(if compact { 21. } else { 24. }))
        .px(px(8.))
        .rounded(px(forge_ui::R_XS))
        .bg(rgba((p.warn << 8) | 0x22))
        .border_1()
        .border_color(rgba((p.warn << 8) | 0x44))
        .text_size(px(forge_ui::TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(p.warn))
        .child("未设置")
}

fn shortcut(label: &str, p: Palette, compact: bool) -> Div {
    if label == "未设置" {
        return unbound_pill(p, compact);
    }
    let mut keys = div().flex().items_center().flex_none().gap(px(4.));
    for key in label.split('+').filter(|k| !k.is_empty()) {
        keys = keys.child(keycap(key.trim(), p, compact));
    }
    if label.ends_with('+') {
        keys = keys.child(keycap("+", p, compact));
    }
    keys
}

impl Workspace {
    fn shortcut_toolbar(
        &self,
        prompt: &Prompt,
        compact: bool,
        custom: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let current = self.appearance.recording;
        let field_height = if compact { 34. } else { 40. };
        let toolbar = div()
            .flex()
            .items_center()
            .flex_none()
            .gap_2()
            .h(px(field_height));
        let can_clear = !prompt.value.is_empty()
            || (!self.appearance.search_focused && !self.interaction.marked.is_empty());
        if let Some(&(name, _)) = current.and_then(|i| COMMANDS.get(i)) {
            toolbar
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .px_3()
                        .h_full()
                        .rounded(px(R_SM))
                        .bg(rgba(p.soft))
                        .child(
                            div()
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(rgb(p.accent)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(rgb(p.accent))
                                .child("按新键 / Backspace 解绑 / Esc 取消"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name),
                        ),
                )
                .child(
                    div()
                        .id("cancel-binding")
                        .cursor_pointer()
                        .flex_none()
                        .flex()
                        .items_center()
                        .h_full()
                        .rounded(px(R_SM))
                        .px_2()
                        .gap_2()
                        .text_color(rgb(p.secondary))
                        .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                        .child("取消")
                        .child(keycap("Esc", p, compact))
                        .setting_click(self, cx, move |s, cx| {
                            s.appearance.recording = None;
                            s.appearance.error.clear();
                            cx.notify();
                            cx.stop_propagation();
                        }),
                )
        } else {
            toolbar
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(
                            self.nested_settings_input(prompt, "搜索命令或快捷键", cx)
                                .h(px(field_height))
                                .pl(px(35.))
                                .pr(px(34.))
                                .border_color(rgba(p.edge)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(11.))
                                .h_full()
                                .flex()
                                .items_center()
                                .child(icon(
                                    "search",
                                    crate::icons::IconSize::Control,
                                    p.secondary,
                                )),
                        )
                        .when(can_clear, |d| {
                            d.child(
                                div()
                                    .id("clear-key-filter")
                                    .absolute()
                                    .top_0()
                                    .right(px(3.))
                                    .h_full()
                                    .w(px(32.))
                                    .cursor_pointer()
                                    .flex()
                                    .justify_center()
                                    .items_center()
                                    .child(icon(
                                        "close",
                                        crate::icons::IconSize::Small,
                                        p.secondary,
                                    ))
                                    .setting_click(self, cx, move |s, cx| {
                                        if s.appearance_open()
                                            && let Some(prompt) = &mut s.prompt
                                        {
                                            prompt.value.clear();
                                            s.interaction.marked.clear();
                                            s.appearance.error.clear();
                                            cx.notify();
                                        }
                                        cx.stop_propagation();
                                    }),
                            )
                        }),
                )
                .child(
                    div()
                        .id("reset-all-bindings")
                        .flex_none()
                        .px_3()
                        .h_full()
                        .flex()
                        .items_center()
                        .rounded(px(R_SM))
                        .border_1()
                        .border_color(rgba(p.hairline))
                        .text_color(rgb(if custom > 0 { p.primary } else { p.muted }))
                        .child("全部还原")
                        .when(custom > 0, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .setting_click(self, cx, move |s, cx| {
                                    if s.appearance_open() {
                                        s.keys = Default::default();
                                        s.save_settings(cx);
                                        s.appearance.error.clear();
                                        cx.notify();
                                    }
                                    cx.stop_propagation();
                                })
                        }),
                )
        }
    }
    fn shortcut_row(
        &self,
        i: usize,
        label: &str,
        default: &str,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let current = self.appearance.recording;
        let name = COMMANDS[i].0;
        let recording = current == Some(i);

        let changed = label != default;
        let unbound = label == "未设置";
        let body = div()
            .id(("shortcut-row", i))
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .px_2()
            .gap_2()
            .rounded(px(R_SM))
            .cursor_pointer()
            .overflow_hidden()
            .when(recording, |d| d.bg(rgba(p.soft)))
            .when(!recording, |d| d.hover(move |h| h.bg(rgb(p.hover))))
            .child(
                div()
                    .flex_none()
                    .w(px(2.))
                    .h(px(14.))
                    .rounded_full()
                    .when(changed || recording, |d| {
                        d.bg(rgb(if unbound && !recording {
                            p.warn
                        } else {
                            p.accent
                        }))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_color(rgb(if recording { p.accent } else { p.primary }))
                    .child(name),
            )
            .when(changed && !recording && !compact, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(p.secondary))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(format!("原为  {default}")),
                )
            })
            .when(recording, |d| {
                d.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(rgb(p.accent))
                        .text_size(px(forge_ui::TEXT_CAPTION))
                        .child("按新键 / Backspace 解绑 / Esc 取消"),
                )
            })
            .when(!recording, |d| d.child(shortcut(label, p, compact)))
            .setting_click(self, cx, move |s, cx| {
                if s.appearance_open() {
                    s.interaction.marked.clear();
                    s.appearance.error.clear();
                    s.appearance.search_focused = false;
                    s.appearance.recording = (s.appearance.recording != Some(i)).then_some(i);
                    cx.notify();
                }
                cx.stop_propagation();
            });
        let reset = div()
            .flex_none()
            .w(px(46.))
            .flex()
            .items_center()
            .justify_end()
            .when(changed && !recording, |d| {
                d.child(
                    div()
                        .id(("reset-key", i))
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .px_2()
                        .rounded(px(forge_ui::R_XS))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child("还原")
                        .hover(move |h| h.bg(rgb(p.active)).text_color(rgb(p.primary)))
                        .setting_click(self, cx, move |s, cx| {
                            if s.appearance_open() {
                                s.appearance.recording = None;
                                s.appearance.error = s.keys.reset(i).err().unwrap_or_default();
                                if s.appearance.error.is_empty() {
                                    s.save_settings(cx);
                                }
                                cx.notify();
                            }
                            cx.stop_propagation();
                        }),
                )
            });
        div()
            .flex()
            .items_center()
            .w_full()
            .flex_none()
            .h(px(if compact { 36. } else { 43. }))
            .pr_2()
            .gap_2()
            .overflow_hidden()
            .child(body)
            .child(reset)
    }

    pub(crate) fn hotkeys_panel(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .text_size(px(13.))
            .text_color(rgb(p.primary));
        let Some(prompt) = self.prompt.as_ref() else {
            return panel;
        };
        let current = self.appearance.recording;
        let query = prompt.value.to_ascii_lowercase();

        let defaults = crate::bindings::Bindings::default();
        let mut custom = 0;
        for i in 0..COMMANDS.len() {
            custom += usize::from(self.keys.label(i) != defaults.label(i));
        }
        let mut count = 0usize;
        let mut children: Vec<AnyElement> = Vec::with_capacity(
            COMMANDS.len()
                + GROUPS.len()
                + crate::bindings::Navigation::FIXED.len()
                + FIXED_SHORTCUTS.len()
                + 2,
        );
        let heading = |title: &'static str, first: bool| {
            div()
                .flex_none()
                .px_2()
                .pt(px(if first { 4. } else { 12. }))
                .pb(px(4.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.secondary))
                .child(title)
                .into_any_element()
        };
        let fixed_row = |name: &'static str, label: &'static str| {
            div()
                .flex()
                .items_center()
                .w_full()
                .flex_none()
                .h(px(if compact { 36. } else { 43. }))
                .px_2()
                .gap_2()
                .overflow_hidden()
                .child(div().flex_none().w(px(2.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(name),
                )
                .child(shortcut(label, p, compact))
                .child(div().flex_none().w(px(46.)))
                .into_any_element()
        };
        // Editable bindings appear first so users can rebind or unbind keys
        // immediately when opening Settings -> Shortcuts.
        for &(group, indices) in GROUPS {
            let mut section_rows = Vec::new();
            for &i in indices {
                let Some(&(name, _)) = COMMANDS.get(i) else {
                    continue;
                };
                let label = self.keys.label(i);
                let default = defaults.label(i);
                if current == Some(i) || matches_query(&query, name, &label) {
                    section_rows.push(self.shortcut_row(i, &label, &default, compact, cx));
                }
            }
            if !section_rows.is_empty() {
                count += section_rows.len();
                children.push(heading(group, children.is_empty()));
                for row in section_rows {
                    children.push(row.into_any_element());
                }
            }
        }
        // Navigation and core fixed shortcuts are routed outside editable
        // bindings. Show the same keycaps below editable groups as a read-only
        // lookup reference without capture or reset actions.
        for &(title, tag, items) in &[
            (
                "固定导航 · 只读",
                "固定导航 只读",
                crate::bindings::Navigation::FIXED,
            ),
            ("固定快捷键 · 只读", "固定快捷键 只读", FIXED_SHORTCUTS),
        ] {
            let mut section_rows = Vec::new();
            for &(name, label) in items {
                if matches_query(&query, &format!("{tag} {name}"), label) {
                    section_rows.push(fixed_row(name, label));
                }
            }
            if !section_rows.is_empty() {
                count += section_rows.len();
                children.push(heading(title, children.is_empty()));
                children.extend(section_rows);
            }
        }
        let toolbar = self.shortcut_toolbar(prompt, compact, custom, cx);
        panel = panel.child(toolbar).child(
            div()
                .flex_none()
                .flex()
                .justify_between()
                .items_center()
                .px_2()
                .h(px(if compact { 29. } else { 36. }))
                .text_size(px(12.))
                .text_color(rgb(p.secondary))
                .child(if custom == 0 {
                    format!("{count} 项命令")
                } else {
                    format!("{count} 项命令   ·   已自定义 {custom} 项")
                })
                .child(div().flex_none().mr(px(54.)).child(if current.is_some() {
                    "等待按键"
                } else {
                    "当前快捷键"
                })),
        );
        if count == 0 {
            return panel.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(p.secondary))
                    .child("无匹配命令，试试键名"),
            );
        }
        panel.child(
            div()
                .id("shortcut-list")
                .track_scroll(&self.appearance.controls.scroll)
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .children(children),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::matches_query;

    #[test]
    fn fixed_navigation_can_be_found_by_name_or_chord() {
        for &(name, chord) in crate::bindings::Navigation::FIXED {
            assert!(matches_query(&name.to_ascii_lowercase(), name, chord));
            assert!(matches_query(&chord.to_ascii_lowercase(), name, chord));
        }
    }

    #[test]
    fn fixed_shortcuts_can_be_found_by_name_or_chord() {
        for &(name, chord) in super::FIXED_SHORTCUTS {
            assert_ne!(name, "下个报错");
            assert_ne!(name, "上个报错");
            assert!(matches_query(&name.to_ascii_lowercase(), name, chord));
            assert!(matches_query(&chord.to_ascii_lowercase(), name, chord));
        }
    }
    #[test]
    fn diagnostic_aliases_match_even_when_unbound() {
        for query in ["diagnostic", "error", "f8", "报错", "错误", "截图", "冲突"] {
            assert!(matches_query(query, "下个报错", "未设置"));
            assert!(matches_query(query, "上个报错", "未设置"));
        }
        assert!(!matches_query("diagnostic", "打开文件", "Ctrl+O"));
    }
    #[test]
    fn filter_matches_tokens_in_any_order_without_confusing_modifiers() {
        assert!(matches_query("shift 终端", "打开终端", "Ctrl+Shift+T"));
        assert!(matches_query("⇧+ctrl+t", "打开终端", "Ctrl+Shift+T"));
        assert!(matches_query("ctrl＋s", "保存", "Ctrl+S"));
        assert!(!matches_query("ctrl+s", "打开终端", "Ctrl+Shift+T"));
        assert!(!matches_query("f1", "定义", "F12"));
        assert!(matches_query("ctrl++", "放大字号", "Ctrl++"));
        assert!(matches_query("ctrl＋=", "放大字号", "Ctrl++"));
        assert!(!matches_query("ctrl++", "缩小字号", "Ctrl+-"));
        assert!(!matches_query("+", "打开终端", "Ctrl+Shift+T"));
        assert!(matches_query("ctrl+slash", "切换行注释", "Ctrl+/"));
        assert!(matches_query("缩放", "放大字号", "Ctrl++"));
        assert!(matches_query("zoom", "缩小字号", "Ctrl+-"));
        assert!(matches_query("ZOOM", "还原字号", "Ctrl+0"));
        assert!(!matches_query("zoom", "打开文件", "Ctrl+O"));
        assert!(!matches_query("ctrl+o", "放大字号", "Ctrl++"));
    }

    #[test]
    fn groups_cover_every_command_once() {
        let mut seen = vec![0usize; crate::bindings::COMMANDS.len()];
        for &(_, indices) in super::GROUPS {
            for &i in indices {
                seen[i] += 1;
            }
        }
        assert!(seen.iter().all(|&count| count == 1));
    }
}
