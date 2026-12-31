//! Native preferences sheet. Controls use the same actions in categories and search results.
use super::*;
use crate::appearance::{Choice, SettingClick};
use crate::icons::icon;
use crate::theme::Theme;
use std::ops::Range;
use std::sync::LazyLock;
mod catalog;
mod chrome;
mod diagnostics;
mod index;
mod logs;
mod preferences;
mod sections;
mod selection;
mod shortcuts;
mod sounds;
mod typography;
mod visual;
pub(crate) use catalog::PAGE_ORDER;
use catalog::{CATEGORIES, Card};
pub(crate) use visual::matches_theme;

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

impl Workspace {
    fn matches_card(&self, category: &catalog::Category, query: &str, card: Card) -> bool {
        category.matches(query, card)
            || (card == Card::Shortcuts && !shortcuts::shortcut_matches(&self.keys, query).is_empty())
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
                let hits = shortcuts::shortcut_matches(&self.keys, query);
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
