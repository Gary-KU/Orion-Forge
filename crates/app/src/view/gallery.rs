//! Native preferences sheet. Controls use the same actions in categories and search results.
use super::*;
use crate::appearance::{Choice, MotionLevel};
use crate::icons::icon;
use crate::theme::Theme;
use std::ops::Range;
use std::sync::LazyLock;
mod catalog;
pub(crate) use catalog::PAGE_ORDER;
use catalog::{CATEGORIES, Card};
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

impl Workspace {
    fn chip(
        &self,
        id: usize,
        label: &str,
        active: bool,
        op: Choice,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.theme.palette();
        div()
            .id(("setting", id))
            .min_w(px(32.))
            .h(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(R_SM))
            .px(px(10.))
            .text_size(px(13.))
            .cursor_pointer()
            .text_color(rgb(if active { p.primary } else { p.secondary }))
            .when(active, |d| {
                d.bg(rgba(p.soft)).font_weight(FontWeight::SEMIBOLD)
            })
            .when(!active, |d| {
                d.hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
            })
            .active(|d| d.opacity(0.74))
            .child(label.to_owned())
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                if !(active && matches!(op, Choice::Crlf | Choice::FtTab)) {
                    s.style_choice(op, cx);
                }
            }))
    }
    fn motion_row(&self, h: f32, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let current = self.prefs.motion_level();
        let hint = match current {
            MotionLevel::Reduced => "立即切换",
            MotionLevel::Standard => "标签和侧栏轻微缓动",
            MotionLevel::Rich => "列表和搜索面板也使用缓动",
        };
        let mut track = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded_full()
            .bg(rgb(p.canvas));
        for (id, label, level) in [
            (37, "减少", MotionLevel::Reduced),
            (38, "标准", MotionLevel::Standard),
            (39, "细腻", MotionLevel::Rich),
        ] {
            track = track.child(self.chip(id, label, current == level, Choice::Motion(level), cx));
        }
        preferences::row(h)
            .child(div().flex_none().whitespace_nowrap().child("动态效果"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(rgb(p.secondary))
                    .child(hint),
            )
            .child(track)
    }

    fn workspace_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let flags = self.prefs.flags();
        let simple = self.appearance.backdrop.minimal_tabs;
        let scrim = self.appearance.backdrop.scrim;
        let h = if compact { 39. } else { 53. };
        let mut area = group(p)
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .h(px(h))
                    .gap_2()
                    .child(div().flex_1().child("标签栏样式"))
                    .child(self.chip(35, "圆角滑轨", !simple, Choice::Minimal(false), cx))
                    .child(self.chip(36, "极简线条", simple, Choice::Minimal(true), cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .h(px(h))
                    .gap_2()
                    .child(div().flex_1().child("壁纸遮罩"))
                    .child(self.chip(37, "清透", scrim == 1, Choice::Scrim(1), cx))
                    .child(self.chip(38, "均衡", scrim == 0, Choice::Scrim(0), cx))
                    .child(self.chip(39, "护眼", scrim == 2, Choice::Scrim(2), cx)),
            );
        let motion = self.motion_row(h, cx);
        let toggle = |i: usize, name: &'static str, hint: &'static str| {
            let enabled = flags[i] ^ matches!(i, 0 | 1 | 4);
            self.setting_toggle(h, name, hint, enabled, Choice::Option(i), cx)
        };
        area = area
            .child(toggle(0, "显示标签编号", "标签栏和已打开列表"))
            .child(toggle(1, "显示状态栏", "隐藏后仍显示重要消息和传输进度"))
            .child(motion)
            .child(toggle(3, "紧凑侧栏", "减小行距"))
            .child(toggle(4, "首页插图", "纯色背景下，宽窗口显示峡湾插图"));
        area = area.child(self.setting_toggle(
            h,
            "恢复上次工作区",
            "恢复本地文件、位置、分屏和项目目录",
            self.prefs.restore,
            Choice::Restore,
            cx,
        ));
        area
    }
    fn theme_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();

        let gap = px(if compact { 6. } else { 8. });
        let mut tiles = div().flex().flex_none().flex_col().gap(gap);

        let columns = self.appearance.gallery_columns();
        for themes in Theme::ALL.chunks(columns) {
            let mut row = div().flex().flex_none().gap(gap);
            for &theme in themes {
                let t = theme.palette();
                let chosen = self.theme == theme;
                row = row.child(
                    div()
                        .id(("swatch", theme as usize))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .rounded(px(R_LG))
                        .bg(rgb(p.surface))
                        .overflow_hidden()
                        .border_1()
                        .border_color(if chosen {
                            rgba((p.accent << 8) | 255)
                        } else {
                            rgba(p.edge)
                        })
                        .cursor_pointer()
                        .when(!chosen, |d| {
                            d.hover(move |d| d.border_color(rgb(p.secondary)))
                        })
                        .active(|s| s.opacity(0.83))
                        .child(preview(t, compact, self.prefs.ty.editor.render_family()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .px(px(if compact { 7. } else { 11. }))
                                .h(px(if compact { 25. } else { 32. }))
                                .border_t_1()
                                .border_color(rgba(p.hairline))
                                .rounded_b(px(8.))
                                .text_color(rgb(p.primary))
                                .text_size(px(12.))
                                .when(chosen, |d| {
                                    d.bg(rgba(p.soft)).font_weight(FontWeight::SEMIBOLD)
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(theme.title()),
                                )
                                .when(chosen, |d| {
                                    d.child(
                                        div()
                                            .size(px(16.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .bg(rgb(p.accent))
                                            .child(icon("check", 12., p.canvas)),
                                    )
                                }),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            w.focus(&s.focus);
                            s.style_choice(Choice::Theme(theme), cx);
                        })),
                );
            }
            // Keep the last row aligned if the catalog grows by one theme.
            tiles = tiles.child(row.children((themes.len()..columns).map(|_| div().flex_1())));
        }

        tiles
    }

    fn scenery(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let bg = &self.appearance.backdrop;
        let setting = |title: &'static str| {
            preferences::row(42.)
                .flex_wrap()
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
        };
        let mut scenes = setting("背景")
            .child(self.chip(10, "纯色", !bg.has_source(), Choice::Plain, cx))
            .child(self.chip(
                15,
                "自定义图片…",
                bg.has_source() && bg.preset().is_none(),
                Choice::Picture,
                cx,
            ));
        // Display presets in their stored order; keep the original control IDs.
        for (i, title) in crate::backdrop::LANDSCAPES.into_iter().enumerate() {
            scenes = scenes.child(self.chip(
                if i == 3 { 16 } else { 11 + i },
                title,
                bg.preset() == Some(i),
                Choice::Scene(i),
                cx,
            ));
        }

        if self.appearance.can_restore_picture() {
            scenes = scenes.child(self.chip(14, "还原背景", false, Choice::Original, cx));
        }
        let mut levels = setting("可见度");
        if bg.image().is_some() {
            for (i, value) in [5, 10, 15, 20, 28, 35, 40].into_iter().enumerate() {
                levels = levels.child(self.chip(
                    20 + i,
                    &format!("{value}%"),
                    bg.opacity() == value,
                    Choice::Strength(value),
                    cx,
                ));
            }
        } else {
            levels = levels.child(
                div().text_size(px(12.)).text_color(rgb(p.secondary)).child(
                    bg.warning()
                        .unwrap_or("自定义图片支持本地 PNG、JPEG")
                        .to_owned(),
                ),
            );
        }
        group(p).child(scenes).child(levels).child(
            setting("天气反馈")
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(rgb(p.secondary))
                        .child("长命令成功显示极光，失败显示云层"),
                )
                .child(self.chip(
                    32,
                    "预览极光",
                    false,
                    Choice::Sky(crate::weather::Sky::Aurora),
                    cx,
                ))
                .child(self.chip(
                    33,
                    "预览遮云",
                    false,
                    Choice::Sky(crate::weather::Sky::Cloud),
                    cx,
                )),
        )
    }
    fn category_nav(&self, nav: f32, query: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.theme.palette();
        let mut rail = div()
            .id("settings-categories")
            .track_scroll(&self.appearance.category_scroll)
            .w(px(nav))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .overflow_y_scroll();
        for category in CATEGORIES {
            let i = category.id;
            let current = query.is_empty() && self.appearance.page == i;
            let matched =
                !query.is_empty() && category.cards.iter().any(|&c| category.matches(query, c));
            rail = rail.child(
                div()
                    .id(("setting", i))
                    .flex()
                    .flex_none()
                    .h(px(38.))
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .rounded(px(R_MD))
                    .cursor_pointer()
                    .text_color(rgb(if current || matched {
                        p.primary
                    } else {
                        p.secondary
                    }))
                    .when(current, |d| {
                        d.bg(rgba(p.soft)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!current, |d| d.hover(move |d| d.bg(rgb(p.hover))))
                    .child(icon(
                        category.glyph,
                        16.,
                        if current || matched {
                            p.accent
                        } else {
                            p.secondary
                        },
                    ))
                    .when(nav > 60., |d| d.child(category.title))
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
        if !self.appearance.search_focused {
            return self.prompt_input(prompt, hint, cx);
        }
        let p = self.theme.palette();
        div()
            .flex()
            .items_center()
            .bg(rgb(p.canvas))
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
                    s.marked.clear();
                    s.appearance.search_focused = false;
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
                            .child(icon("search", 16., p.secondary)),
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
                                .child(icon("close", 16., p.secondary))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.focus);
                                    s.appearance.search.clear();
                                    s.marked.clear();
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
                    .child(icon("close", 16., p.secondary))
                    .on_click(cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus);
                        s.close_settings(cx);
                    })),
            )
    }

    fn settings_card(&self, card: Card, compact: bool, cx: &mut Context<Self>) -> Div {
        use Card::*;
        let p = self.theme.palette();
        match card {
            Themes => self.theme_options(compact, cx),
            Scenery => self.scenery(cx),
            Selection => self.selection_controls(compact, cx),
            Workspace => self.workspace_options(compact, cx),
            Master | Cues | Beds | Timer => self.sound_card(card, compact, cx),
            TerminalType | EditorType => self.type_controls(card == EditorType, compact, cx),
            Terminal => self.terminal_preferences(compact, cx),
            Editor => self.editor_preferences(compact, cx),
            Shell | Config => self.remote_preferences(card, compact, cx),
            Index => self.index_preferences(48., cx),
            Updates | Contact => self.support_preferences(card, compact, cx),
            // Each editor has its own keyboard capture and composition field.
            // Only enter it when requested, never while typing a query.
            Shortcuts => group(p).child(
                preferences::row(52.)
                    .child(preferences::note(p, "查找、录制或重置快捷键"))
                    .child(self.chip(50, "编辑快捷键", false, Choice::Page(2), cx)),
            ),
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
            return self.hotkeys_panel(true, cx);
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
                    None,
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
                if (!searching && card == Card::Logs) || !category.matches(query, card) {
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
                section = section.child(self.settings_card(card, compact, cx));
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
            match page {
                1 => "workbench-options",
                3 => "terminal-settings",
                4 => "editor-settings",
                5 => "integration-settings",
                6 => "support-settings",
                7 => "audio-settings",
                _ => "appearance-scroll",
            }
        };
        let handle = if searching {
            Some(&self.appearance.results_scroll)
        } else if page == 0 {
            Some(&self.appearance.appearance_scroll)
        } else {
            None
        };
        preferences::scroll(id, list, handle)
    }

    fn settings_footer(&self, searching: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let page = self.appearance.page;
        let title = if self.appearance.busy() && self.appearance.log_editor {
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
                            && self.appearance.error.is_empty()
                            && self.appearance.notice.is_empty(),
                        |d| d.child(div().child("自动保存，Ctrl+Z 撤销")),
                    ),
            )
            .when(self.appearance.busy(), |d| {
                d.child(self.chip(41, "停止加载", false, Choice::StopPreview, cx))
            })
            .child(self.chip(40, "恢复默认", false, Choice::Defaults, cx))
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
                    .child(self.category_nav(nav, &query, cx))
                    .child(self.settings_body(&query, compact, cx)),
            )
            .child(self.settings_footer(!query.is_empty(), cx))
    }
}
#[cfg(test)]
mod tests {
    use super::{SOURCE, TOKENS, Theme};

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
