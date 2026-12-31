//! Native preferences sheet. Controls use the same actions in categories and search results.
use super::*;
use crate::appearance::SettingClick;
use crate::appearance::{Choice, MotionLevel};
use crate::icons::icon;
use crate::theme::Theme;
use std::ops::Range;
use std::sync::LazyLock;
mod catalog;
mod diagnostics;
mod visual;
pub(crate) use catalog::PAGE_ORDER;
use catalog::{CATEGORIES, Card};
pub(crate) use visual::matches_theme;
mod index;
mod logs;
mod preferences;
mod selection;
mod sounds;
mod typography;

// Tokenize the fixed sample just once. Each preview resolves the same editor
// token classes and terminal colour indices as an open workspace.
const SOURCE: [&str; 2] = ["let n:u8 = 7;", r#"log("ok", n);"#];
type Tokens = Vec<(Range<usize>, u32)>;
static TOKENS: LazyLock<[Tokens; 2]> = LazyLock::new(|| {
    SOURCE.map(|line| {
        let mut start = 0;
        forge_editor::highlight(line)
            .into_iter()
            .map(|(text, class)| {
                let range = start..start + text.len();
                start = range.end;
                (range, class)
            })
            .collect()
    })
});

fn sample_line(t: Palette, index: usize) -> StyledText {
    StyledText::new(SOURCE[index]).with_highlights(
        TOKENS[index]
            .iter()
            .map(|(range, class)| (range.clone(), rgb(t.ink(*class, true)).into())),
    )
}

fn preview(t: Palette, compact: bool, family: &'static str) -> Div {
    let inset = if compact { 8. } else { 6. };
    let ansi = t.ansi();
    let editor = div()
        .flex()
        .flex_col()
        .justify_center()
        .px(px(inset))
        .h(px(if compact { 33. } else { 47. }))
        .children((0..SOURCE.len()).map(|i| sample_line(t, i)));
    let shell = div()
        .flex()
        .items_center()
        .px(px(inset))
        .h(px(if compact { 19. } else { 27. }))
        .border_t_1()
        .border_color(rgba(t.hairline))
        .child(StyledText::new("$ cargo test").with_highlights([
            (0..1, rgb(ansi[10]).into()),
            (2..7, rgb(ansi[12]).into()),
            (8..12, rgb(ansi[11]).into()),
        ]))
        .child(div().ml(px(3.)).w(px(1.5)).h(px(11.)).bg(rgb(t.accent)));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .overflow_hidden()
        .rounded_t(px(8.))
        .bg(rgb(t.canvas))
        .font_family(family)
        .text_size(px(if compact { 11. } else { 11.5 }))
        .line_height(px(if compact { 14. } else { 17. }))
        .text_color(rgb(t.primary))
        .whitespace_nowrap()
        .child(editor)
        .child(shell)
}

fn group(p: Palette) -> Div {
    // A tonal card: separated from the sheet by surface level, not a rule.
    div()
        .flex()
        .flex_col()
        .flex_none()
        .rounded(px(R_LG))
        .overflow_hidden()
        .bg(rgb(p.surface))
}

pub(super) fn managed_badge(p: Palette) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(forge_ui::R_XS))
        .bg(rgb(p.canvas))
        .border_1()
        .border_color(rgba(p.edge))
        .text_size(px(11.))
        .line_height(px(14.))
        .text_color(rgb(p.secondary))
        .child("toml")
}

fn matches_shortcut_command(query: &str, name: &str, binding: &str, aliases: &str) -> bool {
    let query = query.trim().replace('＋', "+").to_ascii_lowercase();
    if query.is_empty() {
        return false;
    }
    if (query == "+" || query.ends_with("++")) && !binding.ends_with('+') {
        return false;
    }
    let keys = binding.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let split = |c: char| c.is_whitespace() || c == '+';
    let mut matched_token = false;
    for part in query.split(split).filter(|s| !s.is_empty()) {
        if part == "快捷键" {
            continue;
        }
        let token = match part {
            "control" | "⌃" => "ctrl",
            "⇧" => "shift",
            "option" | "⌥" => "alt",
            "=" | "plus" => {
                if !binding.ends_with('+') {
                    return false;
                }
                matched_token = true;
                continue;
            }
            "slash" => "/",
            "minus" => "-",
            word => word,
        };
        let hit = name.contains(token)
            || aliases.contains(token)
            || keys.split(split).any(|key| {
                key == token
                    || (token.len() > 1
                        && token.chars().all(|c| c.is_ascii_alphabetic())
                        && key.starts_with(token))
            });
        if !hit {
            return false;
        }
        matched_token = true;
    }
    matched_token
}

fn command_aliases(title: &str) -> &'static str {
    if title.contains("字号") {
        "缩放 zoom"
    } else {
        ""
    }
}

const FIXED_SHORTCUTS: &[(&str, &str)] = &[
    ("命令面板", "Ctrl+K"),
    ("快速打开", "Ctrl+P"),
    ("跳转定义", "F12"),
    ("查找引用", "Shift+F12"),
    ("预览定义", "Alt+F12"),
    ("重命名符号", "F2"),
    ("符号大纲", "Ctrl+Shift+O"),
    ("搜索符号", "Ctrl+T"),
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

fn shortcut_matches(keys: &crate::bindings::Bindings, query: &str) -> Vec<(&'static str, String)> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (i, &(name, default_label)) in crate::bindings::COMMANDS.iter().enumerate() {
        let current = keys.label(i);
        let aliases = command_aliases(name);
        if matches_shortcut_command(query, name, &current, aliases)
            || (current != default_label
                && matches_shortcut_command(query, name, default_label, aliases))
        {
            hits.push((name, current));
        }
    }
    for &(name, label) in crate::bindings::Navigation::FIXED
        .iter()
        .chain(FIXED_SHORTCUTS.iter())
    {
        if matches_shortcut_command(query, name, label, "") {
            hits.push((name, label.to_owned()));
        }
    }
    hits
}

impl Workspace {
    fn matches_card(&self, category: &catalog::Category, query: &str, card: Card) -> bool {
        category.matches(query, card)
            || (card == Card::Shortcuts && !shortcut_matches(&self.keys, query).is_empty())
    }

    fn chip(
        &self,
        id: usize,
        label: &str,
        active: bool,
        op: Choice,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        let managed = self.config_file.manages(op);
        div()
            .id((
                if matches!(op, Choice::Motion(_)) {
                    "setting-motion"
                } else {
                    "setting"
                },
                id,
            ))
            .min_w(px(32.))
            .h(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(R_SM))
            .px(px(10.))
            .text_size(px(13.))
            .when(managed, |d| d.cursor_not_allowed().opacity(0.62))
            .when(!managed, |d| d.cursor_pointer().active(|d| d.opacity(0.74)))
            .text_color(rgb(if active { p.primary } else { p.secondary }))
            .when(active, |d| {
                d.bg(rgba(p.soft)).font_weight(FontWeight::SEMIBOLD)
            })
            .when(!active && !managed, |d| {
                d.hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            })
            .child(label.to_owned())
            .setting_click(self, cx, move |s, cx| {
                if !(active && matches!(op, Choice::Crlf)) {
                    s.style_choice(op, cx);
                }
            })
    }
    fn motion_row(&self, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let current = self.prefs.motion_level();
        let hint = match current {
            MotionLevel::Reduced => "立即切换",
            MotionLevel::Standard => "标签、侧栏和设置页轻微缓动",
            MotionLevel::Rich => "列表和搜索面板也使用缓动",
        };
        let mut track = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(R_MD))
            .bg(rgb(p.canvas));
        for (id, label, level) in [
            (37, "减少", MotionLevel::Reduced),
            (38, "标准", MotionLevel::Standard),
            (39, "细腻", MotionLevel::Rich),
        ] {
            track = track.child(self.chip(id, label, current == level, Choice::Motion(level), cx));
        }
        let managed = self.config_file.manages(Choice::Motion(current));
        group(p).child(preferences::heading("界面过渡")).child(
            preferences::row(h)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child("动画强度")
                                .when(managed, |d| d.child(managed_badge(p))),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.secondary))
                                .child(hint),
                        ),
                )
                .child(track),
        )
    }

    fn weather_options(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut area = group(p)
            .child(preferences::heading("长命令完成时的天气反馈"))
            .child(self.setting_toggle(
                44.,
                "启用长命令天气反馈",
                "命令运行超过 10 秒完成时显示极光或遮云",
                self.prefs.weather_feedback,
                Choice::WeatherFeedback,
                cx,
            ));
        for (id, outcome, title, sky) in [
            (32, "命令成功", "预览极光", crate::weather::Sky::Aurora),
            (33, "命令失败", "预览遮云", crate::weather::Sky::Cloud),
        ] {
            area = area.child(
                preferences::row(44.)
                    .child(preferences::label(outcome))
                    .child(self.chip(id, title, false, Choice::Sky(sky), cx)),
            );
        }
        area
    }

    fn workspace_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let flags = self.prefs.flags();
        let simple = self.appearance.backdrop.minimal_tabs;
        let h = if compact { 44. } else { 52. };
        let toggle = |i: usize, name: &'static str, hint: &'static str| {
            let enabled = flags[i] ^ matches!(i, 0 | 1 | 4);
            self.setting_toggle(h, name, hint, enabled, Choice::Option(i), cx)
        };
        let mut bars = group(p)
            .child(preferences::heading("标签与面板"))
            .child(
                preferences::row(h)
                    .child(preferences::label("标签栏样式"))
                    .child(self.chip(35, "圆角滑轨", !simple, Choice::Minimal(false), cx))
                    .child(self.chip(36, "极简线条", simple, Choice::Minimal(true), cx)),
            )
            .child(toggle(0, "显示标签编号", "适用于标签栏和已打开列表"))
            .child(self.setting_toggle(
                h,
                "默认显示左侧栏",
                "侧栏显示与宽度调整均自动记住 · Ctrl+Shift+B",
                !self.prefs.hide_sidebar,
                Choice::SidebarVisible,
                cx,
            ));
        if self.prefs.sidebar_width != crate::view::BAR as u16 {
            bars = bars.child(
                preferences::row(36.)
                    .child(preferences::note(
                        p,
                        format!("左侧栏宽度 · {} px", self.prefs.sidebar_width),
                    ))
                    .child(self.chip(43, "重置宽度", false, Choice::ResetSidebarWidth, cx)),
            );
        }
        bars = bars
            .child(toggle(3, "紧凑侧栏", "减小侧栏列表的行距"))
            .child(
                preferences::row(h)
                    .child(preferences::label("右侧面板"))
                    .child(self.chip(
                        45,
                        "收起",
                        self.prefs.right_panel == 0,
                        Choice::RightPanel(0),
                        cx,
                    ))
                    .child(self.chip(
                        46,
                        "快捷键",
                        self.prefs.right_panel == 1,
                        Choice::RightPanel(1),
                        cx,
                    ))
                    .child(self.chip(
                        47,
                        "会话",
                        self.prefs.right_panel == 2,
                        Choice::RightPanel(2),
                        cx,
                    )),
            )
            .child(toggle(1, "显示状态栏", "隐藏后仍显示重要消息和传输进度"));
        let startup = group(p)
            .child(preferences::heading("启动与恢复"))
            .child(toggle(
                4,
                "首页插图",
                "使用纯色背景时，在宽窗口显示峡湾插图",
            ))
            .child(self.setting_toggle(
                h,
                "恢复上次工作区",
                "恢复本地文件、位置、分屏与项目目录（窗口尺寸自动记住）",
                self.prefs.restore,
                Choice::Restore,
                cx,
            ))
            .child(
                preferences::row(h)
                    .child(preferences::label("启动引导"))
                    .child(self.chip(44, "重新打开引导…", false, Choice::OpenWelcome, cx)),
            );
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(12.))
            .child(bars)
            .child(startup)
    }

    fn scenery(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let bg = &self.appearance.backdrop;
        let preset = bg.preset();
        let mut area = group(p).child(preferences::heading("背景与材质")).child(
            preferences::row(44.)
                .child(preferences::label("背景类型"))
                .child(self.chip(10, "纯色", !bg.has_source(), Choice::Plain, cx))
                .child(self.chip(
                    17,
                    "内置壁纸",
                    preset.is_some(),
                    Choice::Scene(preset.unwrap_or(0)),
                    cx,
                ))
                .child(self.chip(
                    15,
                    "自定义图片…",
                    bg.has_source() && preset.is_none(),
                    Choice::Picture,
                    cx,
                )),
        );
        if let Some(selected) = preset {
            let mut scenes = preferences::row(44.).child(preferences::label("壁纸"));
            for (i, title) in crate::backdrop::LANDSCAPES.into_iter().enumerate() {
                scenes = scenes.child(self.chip(
                    if i == 3 { 16 } else { 11 + i },
                    title,
                    selected == i,
                    Choice::Scene(i),
                    cx,
                ));
            }
            area = area.child(scenes);
        }
        area = area.child(self.opacity_slider(cx));
        let scrim = bg.scrim;
        let mut mask = preferences::row(44.).child(preferences::label("壁纸遮罩"));
        if bg.image().is_some() {
            mask = mask
                .child(self.chip(37, "清透", scrim == 1, Choice::Scrim(1), cx))
                .child(self.chip(38, "均衡", scrim == 0, Choice::Scrim(0), cx))
                .child(self.chip(39, "护眼", scrim == 2, Choice::Scrim(2), cx));
        } else {
            mask = mask.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child("选择壁纸后可用"),
            );
        }
        area = area.child(mask).child(self.setting_toggle(
            52.,
            "磨砂效果",
            "柔化侧栏和菜单背景",
            self.prefs.glass,
            Choice::Glass,
            cx,
        ));
        if self.appearance.can_restore_picture() {
            area = area.child(preferences::row(44.).justify_end().child(self.chip(
                14,
                "还原背景",
                false,
                Choice::Original,
                cx,
            )));
        }
        area
    }
    fn category_nav(
        &self,
        nav: f32,
        short: bool,
        query: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.theme.palette();
        let (row_height, gap) = if short { (32., 1.) } else { (38., 4.) };
        let mut rail = div()
            .id("settings-categories")
            .relative()
            .track_scroll(&self.appearance.category_scroll)
            .w(px(nav))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(gap))
            .overflow_y_scroll();
        if query.is_empty() {
            rail = rail.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .w_full()
                    .top(px(self.page_position().0 * (row_height + gap)))
                    .h(px(row_height))
                    .rounded(px(R_MD))
                    .bg(rgba(p.soft))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(((row_height - 16.) * 0.5).max(0.)))
                            .w(px(2.))
                            .h(px(16.))
                            .rounded_full()
                            .bg(rgb(p.accent)),
                    ),
            );
        }
        let icon_only = nav <= 60.;
        for category in CATEGORIES {
            let i = category.id;
            let title = category.title;
            let current = query.is_empty() && self.appearance.page == i;
            let matched = !query.is_empty()
                && category
                    .cards
                    .iter()
                    .any(|&c| self.matches_card(category, query, c));
            rail = rail.child(
                div()
                    .id(("settings-category", i))
                    .flex()
                    .flex_none()
                    .h(px(row_height))
                    .items_center()
                    .when(icon_only, |d| d.justify_center())
                    .when(!icon_only, |d| d.gap(px(10.)).px(px(12.)))
                    .rounded(px(R_MD))
                    .cursor_pointer()
                    .text_color(rgb(if current || matched {
                        p.primary
                    } else {
                        p.secondary
                    }))
                    .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(!query.is_empty() && !matched, |d| d.opacity(0.45))
                    .when(!current, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                    .child(icon(
                        category.glyph,
                        crate::icons::IconSize::Control,
                        if current || matched {
                            p.accent
                        } else {
                            p.secondary
                        },
                    ))
                    .when(!icon_only, |d| d.child(title))
                    .when(icon_only, |d| {
                        d.tooltip(move |_, cx| {
                            cx.new(|_| FindHint {
                                text: title.into(),
                                palette: p,
                            })
                            .into()
                        })
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus);
                        s.style_choice(Choice::Page(i), cx);
                    })),
            );
        }
        rail
    }

    // The nested log/shortcut filter and the global search share the same
    // workspace focus handle. Register only one IME input/caret at a time.
    pub(super) fn nested_settings_input(
        &self,
        prompt: &Prompt,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        if !self.appearance.search_focused && !self.appearance.controls.focused() {
            return self.prompt_input(prompt, hint, cx);
        }
        let p = self.theme.palette();
        div()
            .flex()
            .items_center()
            .bg(rgb(p.canvas))
            .border_1()
            .border_color(rgba(p.edge))
            .rounded(px(R_SM))
            .h(px(40.))
            .px(px(12.))
            .cursor_text()
            .text_color(rgb(p.secondary))
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(if prompt.value.is_empty() {
                        hint.to_owned()
                    } else {
                        prompt.value.clone()
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus);
                    s.interaction.marked.clear();
                    s.appearance.search_focused = false;
                    s.appearance.controls.blur();
                    cx.notify();
                }),
            )
    }

    fn settings_heading(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let a = &self.appearance;
        let hint = "搜索设置";
        let field = if a.search_focused {
            let prompt = Prompt {
                mode: Mode::Appearance,
                value: a.search.clone(),
            };
            self.prompt_input(&prompt, hint, cx)
        } else {
            div()
                .flex()
                .items_center()
                .bg(rgb(p.canvas))
                .border_1()
                .border_color(rgba(p.edge))
                .cursor_text()
                .text_color(rgb(if a.search.is_empty() {
                    p.secondary
                } else {
                    p.primary
                }))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(if a.search.is_empty() {
                            hint.to_owned()
                        } else {
                            a.search.clone()
                        }),
                )
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("设置"),
            )
            .child(
                div()
                    .id("settings-search")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .child(field.h(px(36.)).pl(px(36.)).pr(px(34.)).rounded(px(R_MD)))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(11.))
                            .h_full()
                            .flex()
                            .items_center()
                            .child(icon("search", crate::icons::IconSize::Control, p.secondary)),
                    )
                    .when(!a.search.is_empty(), |d| {
                        d.child(
                            div()
                                .id("clear-settings-search")
                                .absolute()
                                .top(px(2.))
                                .right(px(2.))
                                .size(px(32.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.active)))
                                .child(icon("close", crate::icons::IconSize::Control, p.secondary))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus);
                                    s.appearance.search.clear();
                                    s.interaction.marked.clear();
                                    s.focus_settings_search(cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus);
                            s.focus_settings_search(cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id("close-settings")
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(icon("close", crate::icons::IconSize::Control, p.secondary))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus);
                        s.close_settings(cx);
                    })),
            )
    }

    fn settings_card(&self, card: Card, query: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        use Card::*;
        let p = self.theme.palette();
        match card {
            Themes => self.theme_options(compact, cx),
            Scenery => self.scenery(cx),
            Selection => self.selection_controls(compact, cx),
            Workspace => self.workspace_options(compact, cx),
            Animation => self.motion_row(56., cx),
            Weather => self.weather_options(cx),
            Master | Cues | Beds | Timer => self.sound_card(card, compact, cx),
            #[cfg(windows)]
            Music => self.music_card(compact, cx),
            TerminalType | EditorType => self.type_controls(card == EditorType, compact, cx),
            Terminal => self.terminal_preferences(compact, cx),
            Editor => self.editor_preferences(compact, cx),
            Shell | Config => self.remote_preferences(card, compact, cx),
            Diagnostics => self.diagnostics_preferences(compact, cx),
            Index => self.index_preferences(48., cx),
            Updates | Contact => self.support_preferences(card, compact, cx),
            // Each editor has its own keyboard capture and composition field.
            // Only enter it when requested, never while typing a query.
            Shortcuts => {
                let hits = shortcut_matches(&self.keys, query);
                let hint = if hits.is_empty() {
                    None
                } else {
                    let preview = hits
                        .iter()
                        .take(3)
                        .map(|(name, key)| format!("{name} {key}"))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    Some(if hits.len() > 3 {
                        format!("命中 {} 项：{preview} 等", hits.len())
                    } else {
                        format!("命中快捷键：{preview}")
                    })
                };
                group(p)
                    .child(
                        preferences::row(52.)
                            .child(preferences::note(p, "查找、录制或重置快捷键"))
                            .child(self.chip(50, "编辑快捷键", false, Choice::Page(2), cx)),
                    )
                    .when_some(hint, |d, summary| {
                        d.child(
                            div()
                                .px(px(12.))
                                .pb(px(10.))
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(rgb(p.secondary))
                                .child(summary),
                        )
                    })
            }
            Logs => group(p).child(
                preferences::row(52.)
                    .child(preferences::note(p, "高亮规则、日志目录和自动记录"))
                    .child(self.log_settings_link(cx)),
            ),
        }
    }

    fn settings_body(&self, query: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        let page = self.appearance.page;
        let searching = !query.is_empty();
        if !searching && page == 2 {
            return self.hotkeys_panel(compact, cx);
        }
        let p = self.theme.palette();
        let mut list = div().flex().flex_col().gap(px(14.)).min_w_0();
        let mut count = 0;
        if !searching && page == 3 {
            list = list.child(self.terminal_nav(cx));
            if self.appearance.log_editor {
                return preferences::scroll(
                    "log-settings",
                    list.child(self.log_preferences(compact, cx)),
                    Some(&self.appearance.controls.scroll),
                );
            }
        }
        for category in CATEGORIES {
            if !searching && page != category.id {
                continue;
            }
            let mut section = div()
                .id(("settings-section", category.id))
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(12.));
            let mut first = true;
            for &card in category.cards {
                if (!searching && card == Card::Logs) || !self.matches_card(category, query, card) {
                    continue;
                }
                if searching && first {
                    section = section.child(
                        div()
                            .text_color(rgb(p.secondary))
                            .font_weight(FontWeight::MEDIUM)
                            .child(category.title),
                    );
                }
                section = section.child(self.settings_card(card, query, compact, cx));
                count += 1;
                first = false;
            }
            if !first {
                list = list.child(section);
            }
        }
        if count == 0 {
            list = list.child(
                div()
                    .pt(px(24.))
                    .text_color(rgb(p.secondary))
                    .child("没有匹配的设置"),
            );
        }
        let id = if searching {
            "settings-results"
        } else {
            CATEGORIES
                .iter()
                .find(|c| c.id == page)
                .map_or("settings-unknown", |c| c.scroll_id)
        };
        let handle = if searching {
            Some(&self.appearance.results_scroll)
        } else if page == 0 {
            Some(&self.appearance.appearance_scroll)
        } else if page == 8 {
            Some(&self.appearance.motion_scroll)
        } else {
            Some(&self.appearance.controls.scroll)
        };
        preferences::scroll(id, list, handle)
    }

    fn settings_footer(&self, searching: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let page = self.appearance.page;
        let managed_notice = self.appearance.notice == crate::config_file::MANAGED;
        let defaults_managed = self.config_file.manages(Choice::Defaults);
        let title = if managed_notice {
            "此项由 forgeterm.toml 管理，请在配置文件中修改".to_owned()
        } else if self.appearance.busy() && self.appearance.log_editor {
            "请选择本地日志目录…".to_owned()
        } else if self.appearance.busy() {
            "正在准备背景…".to_owned()
        } else if !self.appearance.error.is_empty() {
            self.appearance.error.clone()
        } else if !self.appearance.notice.is_empty() {
            self.appearance.notice.clone()
        } else if self.appearance.saving {
            "正在保存…".into()
        } else if page == 0 && !searching {
            let bg = &self.appearance.backdrop;
            let actual = bg.work_opacity(self.theme);
            let label = format!("{}   /   {}", self.theme.title(), bg.label());
            if bg.image().is_some() && actual < bg.opacity() {
                format!("{label} · 首页 {}% · 正文 {actual}%", bg.opacity())
            } else {
                label
            }
        } else {
            match page {
                2 if !searching => "点击录制，Esc 取消",
                3 if self.appearance.log_editor && !searching => "日志仅记录输出，可能包含敏感信息",
                7 if !searching => "最多两种声景，最小化或锁屏时暂停",
                _ => "自动保存，Ctrl+Z 撤销",
            }
            .into()
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(rgb(if self.appearance.error.is_empty() {
                        p.secondary
                    } else {
                        p.error
                    }))
                    .child(title)
                    .when(
                        !searching
                            && page == 0
                            && !self.appearance.saving
                            && !self.appearance.busy()
                            && self.appearance.error.is_empty()
                            && self.appearance.notice.is_empty(),
                        |d| d.child(div().child("自动保存，Ctrl+Z 撤销")),
                    ),
            )
            .when(managed_notice, |d| {
                d.child(
                    div()
                        .id(("setting", 42usize))
                        .h(px(32.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(R_SM))
                        .px(px(10.))
                        .bg(rgb(p.surface))
                        .border_1()
                        .border_color(rgba(p.hairline))
                        .text_size(px(12.))
                        .text_color(rgb(p.primary))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(p.hover)))
                        .active(|d| d.opacity(0.74))
                        .child(icon("folder", crate::icons::IconSize::Small, p.secondary))
                        .child("打开配置目录")
                        .setting_click(self, cx, |s, cx| {
                            s.style_choice(Choice::OpenConfig, cx);
                        }),
                )
            })
            .when(self.appearance.busy(), |d| {
                d.child(self.chip(41, "停止加载", false, Choice::StopPreview, cx))
            })
            .child(
                div()
                    .id(("setting", 40usize))
                    .min_w(px(32.))
                    .h(px(32.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(R_SM))
                    .px(px(10.))
                    .border_1()
                    .border_color(rgba(p.hairline))
                    .text_size(px(13.))
                    .when(defaults_managed, |d| d.cursor_not_allowed().opacity(0.62))
                    .when(!defaults_managed, |d| {
                        d.cursor_pointer()
                            .hover(move |d| {
                                d.bg(rgba((p.error << 8) | 0x18))
                                    .border_color(rgba((p.error << 8) | 0x66))
                                    .text_color(rgb(p.error))
                            })
                            .active(|d| d.opacity(0.74))
                    })
                    .text_color(rgb(p.secondary))
                    .child("恢复全部默认")
                    .tooltip(move |_, cx| {
                        cx.new(|_| FindHint {
                            text: "将重置全部设置（含外观、终端、声音与快捷键），可按 Ctrl+Z 撤销本次修改"
                                .into(),
                            palette: p,
                        })
                        .into()
                    })
                    .setting_click(self, cx, |s, cx| {
                        s.style_choice(Choice::Defaults, cx);
                    }),
            )
    }

    pub(super) fn gallery(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.theme.palette();
        let width = width.min(680.);
        let nav = if width >= 612. {
            152.
        } else if width >= 544. {
            122.
        } else {
            42.
        };
        let pad = if width < 610. || height < 510. {
            12.
        } else {
            16.
        };
        let content = width - nav - pad * 3.;
        let query = self.appearance.search.trim().to_ascii_lowercase();
        let compact = content < 455.;
        self.appearance.compact_gallery.set(compact);
        self.appearance.controls.begin(false);
        div()
            .id("settings-sheet")
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(pad))
            .p(px(pad))
            .rounded(px(R_XL))
            .shadow_lg()
            .occlude()
            .bg(rgb(p.elevated))
            .text_color(rgb(p.primary))
            .text_size(px(13.))
            .child(self.settings_heading(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(pad))
                    .child(self.category_nav(nav, height < 510., &query, cx))
                    .child(
                        self.settings_body(&query, compact, cx)
                            .opacity(1. - 0.28 * self.page_position().1),
                    ),
            )
            .child({
                self.appearance.controls.footer.set(true);
                self.settings_footer(!query.is_empty(), cx)
            })
    }
}
#[cfg(test)]
mod tests {
    use super::{FIXED_SHORTCUTS, SOURCE, TOKENS, Theme, shortcut_matches};

    #[test]
    fn global_search_matches_shortcut_commands_and_chords() {
        let keys = crate::bindings::Bindings::default();
        let save = shortcut_matches(&keys, "保存");
        assert!(
            save.iter()
                .any(|(name, key)| *name == "保存" && key == "Ctrl+S")
        );
        let chord = shortcut_matches(&keys, "ctrl+s");
        assert!(
            chord
                .iter()
                .any(|(name, key)| *name == "保存" && key == "Ctrl+S")
        );
        assert!(!chord.iter().any(|(name, _)| *name == "新建终端"));
        let zoom = shortcut_matches(&keys, "缩放");
        assert!(zoom.iter().any(|(name, _)| *name == "放大字号"));
        assert!(zoom.iter().any(|(name, _)| *name == "缩小字号"));
        assert!(zoom.iter().any(|(name, _)| *name == "还原字号"));
        assert!(shortcut_matches(&keys, "快捷键").is_empty());
        assert!(!shortcut_matches(&keys, "快捷键 保存").is_empty());
        assert!(shortcut_matches(&keys, "无此设置").is_empty());
    }

    #[test]
    fn global_search_matches_fixed_shortcuts_by_name_and_chord() {
        let keys = crate::bindings::Bindings::default();
        for &(name, chord) in FIXED_SHORTCUTS {
            let by_name = shortcut_matches(&keys, name);
            assert!(
                by_name
                    .iter()
                    .any(|(hit, key)| *hit == name && key == chord),
                "missing fixed shortcut by name: {name}"
            );
            let by_chord = shortcut_matches(&keys, chord);
            assert!(
                by_chord
                    .iter()
                    .any(|(hit, key)| *hit == name && key == chord),
                "missing fixed shortcut by chord: {chord}"
            );
        }
        assert!(
            shortcut_matches(&keys, "Ctrl+K")
                .iter()
                .any(|(name, key)| *name == "命令面板" && key == "Ctrl+K")
        );
        assert!(
            shortcut_matches(&keys, "F12")
                .iter()
                .any(|(name, key)| *name == "跳转定义" && key == "F12")
        );
        assert!(
            shortcut_matches(&keys, "Alt+Z")
                .iter()
                .any(|(name, key)| *name == "专注模式" && key == "Alt+Z")
        );
        assert!(shortcut_matches(&keys, "F1").is_empty());
    }

    #[test]
    fn sample_preserves_lexer_boundaries_and_distinct_inks() {
        for (line, spans) in SOURCE.into_iter().zip(TOKENS.iter()) {
            let mut offset = 0;
            for (range, _) in spans {
                assert_eq!(range.start, offset);
                assert!(line.get(range.clone()).is_some());
                offset = range.end;
            }
            assert_eq!(offset, line.len());
        }
        for theme in Theme::ALL {
            let palette = theme.palette();
            let colors: std::collections::HashSet<_> = TOKENS
                .iter()
                .flatten()
                .map(|(_, class)| palette.ink(*class, true))
                .collect();
            assert!(colors.len() >= 5, "{theme:?}");
            assert!(!colors.contains(&palette.canvas), "{theme:?}");
        }
    }
}
