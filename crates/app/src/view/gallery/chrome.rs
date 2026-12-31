//! Settings sheet category navigation rail, search header, and status footer.
use super::*;

impl Workspace {
    pub(super) fn category_nav(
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

    pub(super) fn settings_heading(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let a = &self.appearance;
        let hint = if a.page == 2 {
            "搜索其他设置分类…"
        } else {
            "搜索设置"
        };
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
                .border_color(rgba(if a.page == 2 && a.search.is_empty() {
                    p.hairline
                } else {
                    p.edge
                }))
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

    pub(super) fn settings_footer(&self, searching: bool, cx: &mut Context<Self>) -> Div {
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
                2 if !searching => "点击录制 · Backspace 解绑 · Esc 取消",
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
}
