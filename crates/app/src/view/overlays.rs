//! Floating workbench overlays extracted from `view.rs` to keep the main
//! render path focused on pane layout and text painting.
use super::*;

// Shared anchor offsets coordinated with top-right banners (`broadcast_banner`,
// `jump_hint_banner`, `lsp_hover_overlay`) wired in `composition.rs`.
const TOP_OVERLAY_INSET: f32 = 8.;
const BROADCAST_BANNER_HEIGHT: f32 = 26.;
const BROADCAST_BANNER_CLEAR_TOP: f32 = TOP_OVERLAY_INSET + BROADCAST_BANNER_HEIGHT + 6.;
const RIGHT_BANNER_INSET: f32 = 16.;
const MINIMAP_RESTORE_HEIGHT: f32 = 28.;
const MINIMAP_RESTORE_TOP_INSET: f32 = 10.;
const MINIMAP_RESTORE_RIGHT_INSET: f32 = 20.;
const SCROLL_PILL_RIGHT_INSET: f32 = RIGHT_BANNER_INSET + 20.;
/// Scrollback search stops after this many hits; the counter shows `N/1000+`.
const TERM_SEARCH_CAP: usize = 1000;
const TERM_SEARCH_MAX_BYTES: usize = 256;

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[derive(Default)]
pub(crate) struct TermSearch {
    pub open: bool,
    pub query: String,
    pub caret: usize,
    pub selected: bool,
    pub case_sensitive: bool,
    pub hits: Vec<forge_terminal::SearchHit>,
    pub current: usize,
    pub search_total: usize,
}

impl TermSearch {
    pub(crate) fn clamp_caret(&mut self) {
        self.caret = floor_char_boundary(&self.query, self.caret);
        if self.query.is_empty() {
            self.selected = false;
        }
    }

    pub(crate) fn set_query(&mut self, query: String, select_all: bool) {
        self.query = query;
        self.caret = self.query.len();
        self.selected = select_all && !self.query.is_empty();
    }

    pub(crate) fn insert_text(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.clamp_caret();
        if self.selected {
            self.query.clear();
            self.caret = 0;
            self.selected = false;
        }
        if self.query.len() + text.len() > TERM_SEARCH_MAX_BYTES {
            return false;
        }
        self.query.insert_str(self.caret, text);
        self.caret += text.len();
        true
    }

    pub(crate) fn move_left(&mut self, word: bool) -> bool {
        self.clamp_caret();
        if self.selected {
            self.selected = false;
            self.caret = 0;
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let prefix = &self.query[..self.caret];
        self.caret = if word {
            let mut end = prefix.len();
            while let Some((i, ch)) = prefix[..end].char_indices().next_back() {
                if is_word_char(ch) {
                    break;
                }
                end = i;
            }
            while let Some((i, ch)) = prefix[..end].char_indices().next_back() {
                if !is_word_char(ch) {
                    break;
                }
                end = i;
            }
            end
        } else {
            prefix.char_indices().next_back().map_or(0, |(i, _)| i)
        };
        true
    }

    pub(crate) fn move_right(&mut self, word: bool) -> bool {
        self.clamp_caret();
        if self.selected {
            self.selected = false;
            self.caret = self.query.len();
            return true;
        }
        if self.caret >= self.query.len() {
            return false;
        }
        let suffix = &self.query[self.caret..];
        let step = if word {
            let mut pos = 0;
            let mut chars = suffix.char_indices().peekable();
            while let Some(&(i, ch)) = chars.peek() {
                if is_word_char(ch) {
                    break;
                }
                pos = i + ch.len_utf8();
                chars.next();
            }
            while let Some(&(i, ch)) = chars.peek() {
                if !is_word_char(ch) {
                    break;
                }
                pos = i + ch.len_utf8();
                chars.next();
            }
            pos
        } else {
            suffix.chars().next().map_or(0, char::len_utf8)
        };
        self.caret = (self.caret + step).min(self.query.len());
        true
    }

    pub(crate) fn move_home(&mut self) -> bool {
        let changed = self.caret != 0 || self.selected;
        self.caret = 0;
        self.selected = false;
        changed
    }

    pub(crate) fn move_end(&mut self) -> bool {
        let len = self.query.len();
        let changed = self.caret != len || self.selected;
        self.caret = len;
        self.selected = false;
        changed
    }

    pub(crate) fn select_all(&mut self) -> bool {
        if self.query.is_empty() {
            return false;
        }
        self.caret = self.query.len();
        self.selected = true;
        true
    }

    pub(crate) fn backspace(&mut self, word: bool) -> bool {
        self.clamp_caret();
        if self.selected {
            self.query.clear();
            self.caret = 0;
            self.selected = false;
            return true;
        }
        let end = self.caret;
        if end == 0 || !self.move_left(word) {
            return false;
        }
        self.query.drain(self.caret..end);
        true
    }

    pub(crate) fn delete_forward(&mut self, word: bool) -> bool {
        self.clamp_caret();
        if self.selected {
            self.query.clear();
            self.caret = 0;
            self.selected = false;
            return true;
        }
        let start = self.caret;
        if start >= self.query.len() || !self.move_right(word) {
            return false;
        }
        let end = self.caret;
        self.query.drain(start..end);
        self.caret = start;
        true
    }

    pub(crate) fn clear(&mut self) -> bool {
        if self.query.is_empty() && !self.selected {
            return false;
        }
        self.query.clear();
        self.caret = 0;
        self.selected = false;
        true
    }
}

impl Workspace {
    pub(super) fn focus_break_card(
        &self,
        reveal: f32,
        skin: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let reduced = self.prefs.motion_level() == appearance::MotionLevel::Reduced;
        let t = if reduced || reveal >= 1. {
            1.
        } else if let Some(started) = self.audio.break_decision {
            (started.elapsed().as_secs_f32() / 0.18).clamp(0., 1.)
        } else {
            (reveal * (0.38 / 0.18)).clamp(0., 1.)
        };
        let progress = 1. - (1. - t).powi(3);
        let (_, _, minutes) = self.audio.dial(self.appearance.audio);
        let keycap = |key: &'static str| forge_ui::keycap(key, fonts::mono(), skin.ui_tokens());
        div()
            .absolute()
            .top(px(64. + (1. - progress) * 8.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("focus-break-card")
                    .occlude()
                    .opacity(progress)
                    .w(px(330.))
                    .max_w_full()
                    .mx_3()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded(px(R_LG))
                    .border_1()
                    .border_color(rgba(skin.edge))
                    .bg(rgba((skin.elevated << 8) | 0xe9))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_color(rgb(skin.primary)).child("专注结束"))
                            .child(
                                div()
                                    .id("focus-break-dismiss")
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(4.))
                                    .py(px(2.))
                                    .rounded(px(R_SM))
                                    .hover(move |d| d.bg(rgb(skin.hover)))
                                    .child(keycap("Esc"))
                                    .child(crate::icons::icon(
                                        "close",
                                        crate::icons::IconSize::Small,
                                        skin.secondary,
                                    ))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        cx.stop_propagation();
                                        w.focus(&s.focus);
                                        s.audio.break_decision = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(skin.secondary))
                            .child(format!("休息 {minutes} 分钟，或开始下一轮专注。")),
                    )
                    .child(div().flex().justify_end().gap_2().children(
                        [(false, "继续工作", "Alt+Space"), (true, "开始休息", "Alt+Enter")].map(
                            |(rest, label, key)| {
                                div()
                                    .id(("focus-break-choice", usize::from(rest)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .h(px(forge_ui::metrics::HIT_COMPACT + 4.))
                                    .rounded(px(R_SM))
                                    .px_3()
                                    .text_size(px(13.))
                                    .when_else(
                                        rest,
                                        move |d| {
                                            d.text_color(rgb(skin.primary))
                                                .bg(rgba(skin.soft))
                                                .border_1()
                                                .border_color(rgba((skin.accent << 8) | 0x80))
                                                .hover(move |d| {
                                                    d.border_color(rgb(skin.accent))
                                                })
                                        },
                                        move |d| {
                                            d.text_color(rgb(skin.secondary))
                                                .border_1()
                                                .border_color(rgba(skin.edge))
                                                .hover(move |d| {
                                                    d.bg(rgb(skin.hover))
                                                        .text_color(rgb(skin.primary))
                                                })
                                        },
                                    )
                                    .child(label)
                                    .child(keycap(key))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        cx.stop_propagation();
                                        w.focus(&s.focus);
                                        s.choose_focus_break(rest, cx);
                                    }))
                            },
                        ),
                    )),
            )
    }

    pub(crate) fn open_term_search(&mut self, cx: &mut Context<Self>) {
        let Some(Content::Shell(sh)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return;
        };
        if let Some((a, b)) = self.interaction.selection
            && a.0 == b.0
            && a.1 != b.1
        {
            let text = sh.frame.selected_text(a, b);
            let trimmed = text.trim();
            if !trimmed.is_empty() && trimmed.len() <= 128 && !trimmed.contains('\n') {
                self.interaction
                    .term_search
                    .set_query(trimmed.to_owned(), true);
            }
        } else {
            let len = self.interaction.term_search.query.len();
            self.interaction.term_search.caret = len;
            self.interaction.term_search.selected = len > 0;
        }
        self.interaction.term_search.open = true;
        self.refresh_term_search(true);
        cx.notify();
    }

    pub(crate) fn close_term_search(&mut self) {
        self.interaction.term_search.open = false;
        self.interaction.term_search.hits.clear();
        self.interaction.term_search.current = 0;
        self.interaction.marked.clear();
    }

    pub(crate) fn refresh_term_search(&mut self, jump: bool) {
        let query = self.interaction.term_search.query.clone();
        let cs = self.interaction.term_search.case_sensitive;
        let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content)
        else {
            self.interaction.term_search.hits.clear();
            self.interaction.term_search.current = 0;
            return;
        };
        let mut hits = sh.term.search_scrollback(&query, cs, TERM_SEARCH_CAP);
        // `search_scrollback` returns newest-first so the cap keeps the most
        // recent matches; reverse into top-to-bottom reading order so Up (`^`)
        // moves upward to older matches and Down (`v`) moves downward to newer.
        hits.reverse();
        let total = sh.term.scroll_position().1;
        let target_idx = hits.len().saturating_sub(1);
        let jump_raw = jump.then(|| hits.get(target_idx).map(|h| h.raw)).flatten();
        if let Some(raw) = jump_raw {
            sh.term.scroll_to_raw_line(raw);
        }
        self.interaction.term_search.hits = hits;
        self.interaction.term_search.current = target_idx;
        self.interaction.term_search.search_total = total;
        if jump_raw.is_some() {
            self.board.scroll = None;
        }
    }

    pub(crate) fn step_term_search(&mut self, prev: bool) {
        // Re-scan if live output shifted scrollback rows since the last search.
        let needs_rescan = matches!(
            self.tabs.get(self.active).map(|t| &t.content),
            Some(Content::Shell(sh)) if sh.term.scroll_position().1 != self.interaction.term_search.search_total
        );
        if needs_rescan {
            let old_idx = self.interaction.term_search.current;
            self.refresh_term_search(false);
            let n = self.interaction.term_search.hits.len();
            if n > 0 {
                self.interaction.term_search.current = old_idx.min(n - 1);
            }
        }
        let n = self.interaction.term_search.hits.len();
        if n == 0 {
            return;
        }
        self.interaction.term_search.current = if prev {
            (self.interaction.term_search.current + n - 1) % n
        } else {
            (self.interaction.term_search.current + 1) % n
        };
        let raw = self.interaction.term_search.hits[self.interaction.term_search.current].raw;
        self.board.scroll = None;
        if let Some(Content::Shell(sh)) = self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            sh.term.scroll_to_raw_line(raw);
        }
    }

    pub(super) fn term_search_bar(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.interaction.term_search.open
            || !matches!(
                self.tabs.get(self.active).map(|t| &t.content),
                Some(Content::Shell(_))
            )
        {
            return None;
        }
        let skin = self.theme.palette();
        let has_broadcast = self.interaction.broadcast_input && self.broadcast_shell_count() >= 2;
        let top = f32::from(active_bounds.origin.y)
            + if has_broadcast {
                BROADCAST_BANNER_CLEAR_TOP
            } else {
                TOP_OVERLAY_INSET
            };
        // Size and anchor from the active pane so the bar never spills into
        // the neighbouring split.
        let width = (f32::from(active_bounds.size.width) - 32.)
            .min(room - 24.)
            .clamp(0., 420.);
        let show_esc_cue = width >= 300.;
        let right = (room - f32::from(active_bounds.right())).max(0.) + RIGHT_BANNER_INSET;
        let hit_count = self.interaction.term_search.hits.len();
        let has_hits = hit_count > 0;
        let no_hits = !self.interaction.term_search.query.is_empty() && !has_hits;
        let count_text = if self.interaction.term_search.query.is_empty() {
            String::new()
        } else if !has_hits {
            "无匹配".to_owned()
        } else {
            format!(
                "{}/{}{}",
                self.interaction.term_search.current + 1,
                hit_count,
                if hit_count >= TERM_SEARCH_CAP {
                    "+"
                } else {
                    ""
                }
            )
        };
        let tip = move |text: &'static str| {
            move |_: &mut Window, cx: &mut App| -> AnyView {
                cx.new(|_| FindHint {
                    text: text.to_owned(),
                    palette: skin,
                })
                .into()
            }
        };
        let focused = self.focus_route() == crate::focus::Route::TerminalSearch;
        let marked = &self.interaction.marked;
        let has_marked = focused && !marked.is_empty();
        let query = &self.interaction.term_search.query;
        let empty = query.is_empty() && !has_marked;
        let selected = focused && self.interaction.term_search.selected && !query.is_empty();
        let caret = floor_char_boundary(query, self.interaction.term_search.caret);
        let start = if selected && has_marked { 0 } else { caret };
        let end = start + if has_marked { marked.len() } else { 0 };
        let input_text = if empty {
            "查找终端输出…".to_owned()
        } else if selected && has_marked {
            marked.clone()
        } else if has_marked {
            format!("{}{}{}", &query[..caret], marked, &query[caret..])
        } else {
            query.clone()
        };
        let hit: std::rc::Rc<std::cell::RefCell<Option<(Pixels, ShapedLine)>>> =
            std::rc::Rc::new(std::cell::RefCell::new(None));
        let painted = hit.clone();
        let focus_handle = self.focus.clone();
        let entity = cx.entity();
        const FIELD_LINE_H: f32 = 18.;
        let field_canvas = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: input_text.len(),
                    font: font(fonts::mono()),
                    color: rgb(if empty { skin.secondary } else { skin.primary }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    input_text.into(),
                    px(12.),
                    &[run],
                    None,
                );
                let advance = if empty { px(0.) } else { line.x_for_index(end) };
                let inset = (advance + px(3.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let y = bounds.top() + ((bounds.size.height - px(FIELD_LINE_H)) * 0.5).max(px(0.));
                let cursor = Bounds::new(
                    point(x + advance, y + px(2.)),
                    size(px(1.5), px(FIELD_LINE_H - 4.)),
                );
                if selected && start == end {
                    window.paint_quad(fill(
                        Bounds::new(point(x, y + px(1.)), size(line.width, px(FIELD_LINE_H - 2.))),
                        rgba(skin.soft),
                    ));
                }
                if end > start {
                    let at = line.x_for_index(start);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(x + at, y + px(FIELD_LINE_H - 2.)),
                            size((advance - at).max(px(1.)), px(1.)),
                        ),
                        rgb(skin.accent),
                    ));
                }
                let _ = line.paint(
                    point(x + if empty && focused { px(3.) } else { px(0.) }, y),
                    px(FIELD_LINE_H),
                    window,
                    cx,
                );
                if focused {
                    window.paint_quad(fill(cursor, rgb(skin.accent)));
                    entity.update(cx, |s, _| s.interaction.ime = cursor);
                    window.handle_input(
                        &focus_handle,
                        ElementInputHandler::new(bounds, entity),
                        cx,
                    );
                }
                *painted.borrow_mut() = Some((x, line));
            },
        )
        .w_full()
        .h(px(FIELD_LINE_H));
        let cs = self.interaction.term_search.case_sensitive;
        Some(
            div()
                .absolute()
                .top(px(top))
                .right(px(right))
                .w(px(width))
                .h(px(36.))
                .occlude()
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(R_MD))
                .bg(rgba((skin.elevated << 8) | 0xf2))
                .border_1()
                .border_color(rgba(if no_hits {
                    (skin.error << 8) | 0xb3
                } else if focused {
                    (skin.accent << 8) | 0x99
                } else {
                    skin.edge
                }))
                .shadow_md()
                .text_size(px(12.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(26.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(R_SM))
                        .bg(rgb(skin.canvas))
                        .border_1()
                        .border_color(rgba(if focused {
                            (skin.accent << 8) | 0xcc
                        } else {
                            skin.hairline
                        }))
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                w.focus(&s.focus);
                                cx.stop_propagation();
                                if !s.interaction.marked.is_empty() {
                                    return;
                                }
                                let ts = &mut s.interaction.term_search;
                                if let Some((x, line)) = hit.borrow().as_ref() {
                                    ts.selected = e.click_count > 1 && !ts.query.is_empty();
                                    ts.caret = if ts.selected {
                                        ts.query.len()
                                    } else if ts.query.is_empty() {
                                        0
                                    } else {
                                        floor_char_boundary(
                                            &ts.query,
                                            line.closest_index_for_x(e.position.x - *x),
                                        )
                                    };
                                    cx.notify();
                                }
                            }),
                        )
                        .child(crate::icons::icon(
                            "search",
                            crate::icons::IconSize::Small,
                            if focused { skin.accent } else { skin.secondary },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .child(field_canvas),
                        ),
                )
                .when(!count_text.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .min_w(px(46.))
                            .px(px(4.))
                            .flex()
                            .justify_center()
                            .font_family(fonts::mono())
                            .text_size(px(11.))
                            .text_color(rgb(if self.interaction.term_search.hits.is_empty() {
                                skin.error
                            } else {
                                skin.secondary
                            }))
                            .child(count_text),
                    )
                })
                .child(
                    div()
                        .id("ts-case")
                        .flex_none()
                        .w(px(26.))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .text_size(px(11.))
                        .border_1()
                        .when(cs, |d| {
                            d.bg(rgb(skin.active))
                                .border_color(rgb(skin.accent))
                                .text_color(rgb(skin.accent))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(!cs, |d| {
                            d.border_color(rgba(skin.edge))
                                .text_color(rgb(skin.secondary))
                        })
                        .hover(move |h| h.bg(rgb(skin.hover)))
                        .tooltip(tip("区分大小写 (Alt+C)"))
                        .child("Aa")
                        .on_click(cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus);
                            s.interaction.term_search.case_sensitive =
                                !s.interaction.term_search.case_sensitive;
                            s.refresh_term_search(true);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("ts-prev")
                        .flex_none()
                        .w(px(26.))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(R_SM))
                        .tooltip(tip("上一个 (Shift+Enter)"))
                        .when(!has_hits, |d| d.opacity(0.45))
                        .when(has_hits, |d| {
                            d.cursor_pointer()
                                .hover(move |h| h.bg(rgb(skin.hover)))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&s.focus);
                                    s.step_term_search(true);
                                    cx.notify();
                                }))
                        })
                        .child(crate::icons::icon(
                            "up",
                            crate::icons::IconSize::Small,
                            skin.secondary,
                        )),
                )
                .child(
                    div()
                        .id("ts-next")
                        .flex_none()
                        .w(px(26.))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(R_SM))
                        .tooltip(tip("下一个 (Enter)"))
                        .when(!has_hits, |d| d.opacity(0.45))
                        .when(has_hits, |d| {
                            d.cursor_pointer()
                                .hover(move |h| h.bg(rgb(skin.hover)))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&s.focus);
                                    s.step_term_search(false);
                                    cx.notify();
                                }))
                        })
                        .child(crate::icons::icon(
                            "down",
                            crate::icons::IconSize::Small,
                            skin.secondary,
                        )),
                )
                .child(
                    div()
                        .id("ts-close")
                        .flex_none()
                        .when(show_esc_cue, |d| d.px(px(6.)).gap(px(4.)))
                        .when(!show_esc_cue, |d| d.w(px(26.)))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .hover(move |h| h.bg(rgb(skin.hover)))
                        .when(show_esc_cue, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px(px(4.))
                                    .py(px(1.))
                                    .rounded(px(forge_ui::R_XS))
                                    .bg(rgb(skin.canvas))
                                    .border_1()
                                    .border_color(rgba(skin.hairline))
                                    .font_family(fonts::mono())
                                    .text_size(px(forge_ui::TEXT_CAPTION))
                                    .line_height(px(14.))
                                    .text_color(rgb(skin.secondary))
                                    .child("Esc"),
                            )
                        })
                        .child(crate::icons::icon(
                            "close",
                            crate::icons::IconSize::Small,
                            skin.secondary,
                        ))
                        .on_click(cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus);
                            s.close_term_search();
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn minimap_restore_button(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let skin = self.theme.palette();
        let overlays_open = self.prompt.is_none() && self.picker.is_none();
        let has_broadcast = self.interaction.broadcast_input && self.broadcast_shell_count() >= 2;
        let has_jump_hint = overlays_open && self.interaction.jump_hint.is_some();
        let hover_cursor_near_top = if overlays_open && self.interaction.hover.card.is_some() {
            match self.tabs.get(self.active).map(|t| &t.content) {
                Some(Content::Code(ed)) => {
                    let (doc_row, _) = ed.doc.cursor();
                    let (top_vis, _) = ed.top_visual();
                    let cursor_vis = if ed.folding.state.is_empty() {
                        doc_row
                    } else {
                        ed.folding.state.doc_to_visual(doc_row).unwrap_or(doc_row)
                    };
                    Some(cursor_vis >= top_vis && cursor_vis - top_vis < 8)
                }
                _ => None,
            }
        } else {
            None
        };
        let has_top_hover = hover_cursor_near_top == Some(false);
        let has_bottom_hover = hover_cursor_near_top == Some(true);
        let origin_y = f32::from(active_bounds.origin.y);
        let top = if has_jump_hint || has_top_hover {
            if !has_bottom_hover {
                (f32::from(active_bounds.bottom()) - MINIMAP_RESTORE_HEIGHT - 12.)
                    .max(origin_y + MINIMAP_RESTORE_TOP_INSET)
            } else {
                (origin_y + (f32::from(active_bounds.size.height) - MINIMAP_RESTORE_HEIGHT) * 0.5)
                    .max(origin_y + MINIMAP_RESTORE_TOP_INSET)
            }
        } else if has_broadcast {
            origin_y + BROADCAST_BANNER_CLEAR_TOP
        } else {
            origin_y + MINIMAP_RESTORE_TOP_INSET
        };
        let right = (room - f32::from(active_bounds.right())).max(0.) + MINIMAP_RESTORE_RIGHT_INSET;
        div()
            .id("minimap-restore")
            .occlude()
            .absolute()
            .top(px(top))
            .right(px(right))
            .w(px(forge_ui::metrics::HIT_COMPACT))
            .h(px(MINIMAP_RESTORE_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(R_SM))
            .bg(rgba((skin.elevated << 8) | 0xcc))
            .border_1()
            .border_color(rgba(skin.hairline))
            .cursor_pointer()
            .hover(move |h| h.bg(rgb(skin.hover)).border_color(rgba(skin.edge)))
            .child(crate::icons::icon(
                "panel",
                crate::icons::IconSize::Small,
                skin.secondary,
            ))
            .on_click(cx.listener(|s, _, w, cx| {
                cx.stop_propagation();
                w.focus(&s.focus);
                s.toggle_minimap(cx);
            }))
    }

    pub(super) fn scroll_to_bottom_pill(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let Some(Tab {
            content: Content::Shell(sh),
            ..
        }) = self.tabs.get(self.active)
        else {
            return None;
        };
        let (at, max) = sh.term.scroll_position();
        if max == 0 || at >= max {
            return None;
        }
        let skin = self.theme.palette();
        let has_new = sh.term.is_dirty();
        let right = (room - f32::from(active_bounds.right())).max(0.) + SCROLL_PILL_RIGHT_INSET;
        let bottom_offset = f32::from(active_bounds.origin.y + active_bounds.size.height);
        let top = (bottom_offset - 40.).max(f32::from(active_bounds.origin.y) + TOP_OVERLAY_INSET);
        Some(
            div()
                .id("scroll-to-bottom")
                .occlude()
                .absolute()
                .top(px(top))
                .right(px(right))
                .h(px(28.))
                .px(px(11.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .shadow_md()
                .bg(rgba((skin.elevated << 8) | 0xf4))
                .border_1()
                .border_color(rgba(if has_new {
                    (skin.accent << 8) | 0xcc
                } else {
                    skin.edge
                }))
                .text_size(px(12.))
                .text_color(rgb(skin.primary))
                .cursor_pointer()
                .hover(move |h| h.bg(rgb(skin.hover)))
                .when(has_new, |d| {
                    d.child(div().size(px(6.)).rounded_full().bg(rgb(skin.accent)))
                })
                .child(crate::icons::icon(
                    "down",
                    crate::icons::IconSize::Small,
                    skin.secondary,
                ))
                .child("回到最新")
                .on_click(cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    w.focus(&s.focus);
                    s.board.scroll = None;
                    if let Some(Tab {
                        content: Content::Shell(sh),
                        ..
                    }) = s.tabs.get_mut(s.active)
                    {
                        let (_, max) = sh.term.scroll_position();
                        sh.term.scroll_with_edges(-(max as i32));
                        s.interaction.selection = None;
                        cx.notify();
                    }
                })),
        )
    }

    pub(super) fn broadcast_banner(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.interaction.broadcast_input {
            return None;
        }
        let count = self.broadcast_shell_count();
        if count < 2 {
            return None;
        }
        let skin = self.theme.palette();
        let top = f32::from(active_bounds.origin.y) + TOP_OVERLAY_INSET;
        let right = (room - f32::from(active_bounds.right())).max(0.) + RIGHT_BANNER_INSET;
        Some(
            div()
                .id("broadcast-banner")
                .occlude()
                .absolute()
                .top(px(top))
                .right(px(right))
                .h(px(BROADCAST_BANNER_HEIGHT))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(R_SM))
                .bg(rgba((skin.warn << 8) | 0x26))
                .border_1()
                .border_color(rgba((skin.warn << 8) | 0xc8))
                .text_size(px(12.))
                .text_color(rgb(skin.primary))
                .cursor_pointer()
                .hover(move |h| h.bg(rgba((skin.warn << 8) | 0x3a)))
                .child(div().size(px(6.)).rounded_full().bg(rgb(skin.warn)))
                .child(format!("同步输入中 · {count} 窗格 · 点击关闭"))
                .on_click(cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    w.focus(&s.focus);
                    s.toggle_broadcast(cx);
                })),
        )
    }

    pub(super) fn divider_line(
        &self,
        drag: tiles::Drag,
        line: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let dragging = self.layout.divider_drag.is_some_and(|d| d.id == drag.id);
        let mut hit = line;
        let mut strip = line;
        strip.origin = point(px(0.), px(0.));
        if drag.down {
            hit.origin.y -= px(4.);
            hit.size.height += px(8.);
            strip.origin.y = px(4.);
        } else {
            hit.origin.x -= px(4.);
            hit.size.width += px(8.);
            strip.origin.x = px(4.);
        }
        let mut highlight = strip;
        if drag.down {
            highlight.origin.y = px(3.5);
            highlight.size.height = px(2.);
        } else {
            highlight.origin.x = px(3.5);
            highlight.size.width = px(2.);
        }
        let group_name = SharedString::from(format!("split-divider-{}", drag.id));
        pane_at(hit)
            .group(group_name.clone())
            .occlude()
            .cursor(if drag.down {
                CursorStyle::ResizeUpDown
            } else {
                CursorStyle::ResizeLeftRight
            })
            .hover(move |d| d.bg(rgba((skin.accent << 8) | 0x16)))
            .when(!dragging, |d| {
                d.child(pane_at(strip).bg(rgba(skin.edge))).child(
                    pane_at(highlight)
                        .bg(rgb(skin.accent))
                        .opacity(0.)
                        .group_hover(group_name, |s| s.opacity(1.)),
                )
            })
            .when(dragging, |d| {
                d.bg(rgba((skin.accent << 8) | 0x1e))
                    .child(pane_at(highlight).bg(rgb(skin.accent)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if s.prompt.is_none() && s.picker.is_none() {
                        s.layout.divider_drag = Some(drag);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
    }

    pub(super) fn divider_drag_overlay(
        &self,
        drag: tiles::Drag,
        rail: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .cursor(if drag.down {
                CursorStyle::ResizeUpDown
            } else {
                CursorStyle::ResizeLeftRight
            })
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.dragging() {
                    let coord = if drag.down {
                        f32::from(e.position.y) - TOP
                    } else {
                        f32::from(e.position.x) - rail
                    };
                    if let Some(t) = &mut s.split {
                        t.set_ratio(
                            drag.id,
                            ((coord - drag.start) * 100. / drag.span.max(1.)).round() as i16,
                        );
                        s.layout.reveal_layout = true;
                    }
                } else {
                    s.layout.divider_drag = None;
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.layout.divider_drag = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.layout.divider_drag = None;
                    cx.notify();
                }),
            )
    }

    pub(super) fn autocomplete_popup(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        face: Face,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let crate::commands::suggest::Menu {
            prefix,
            items,
            selected,
            cursor: (cur_col, cur_row),
        } = self.suggest_menu()?;
        let skin = self.theme.palette();
        const ROW_H: f32 = 26.;
        const CHROME_H: f32 = 10.;
        let has_hints = items.iter().any(|it| !it.hint.is_empty());
        let pane_w = f32::from(active_bounds.size.width).min(room);
        let pane_h = f32::from(active_bounds.size.height);
        if pane_w < 108. || pane_h < ROW_H + CHROME_H + 4. {
            return None;
        }
        let max_text_cols = items
            .iter()
            .map(|it| columns(&it.text, usize::MAX))
            .max()
            .unwrap_or(6);
        let content_w = if has_hints {
            (max_text_cols as f32 * 7.5 + 108.).clamp(228., 288.)
        } else {
            (max_text_cols as f32 * 7.8 + 72.).clamp(164., 304.)
        };
        let popup_w = content_w.min(pane_w - 12.);
        let cell_w = face.cell();
        let line_h = f32::from(face.height);
        let (_, stamp_width, _) =
            self.serial_grid(self.active, Panes::extent(active_bounds.size, face));
        let anchor_col = cur_col.saturating_sub(columns(&prefix, usize::MAX));
        let left_bound = f32::from(active_bounds.left());
        let raw_left = left_bound + INSET_X + stamp_width + anchor_col as f32 * cell_w;
        let max_left = (f32::from(active_bounds.right()) - popup_w - 8.).max(left_bound + 4.);
        let left = raw_left.clamp(left_bound + 4., max_left);
        let cursor_top = f32::from(active_bounds.origin.y) + INSET_Y + cur_row as f32 * line_h;
        let below = cursor_top + line_h + 2.;
        let above = cursor_top - 2.;
        let bottom = f32::from(active_bounds.origin.y + active_bounds.size.height);
        let upper = f32::from(active_bounds.origin.y) + 4.;
        let down = bottom - 4. - below;
        let up = above - upper;
        let avail = down.max(up);
        if avail < ROW_H + CHROME_H {
            return None;
        }
        // Keep keyboard focus in the visible row window; preserve original
        // item indexes for mouse acceptance.
        let capacity = ((avail - CHROME_H) / ROW_H).floor() as usize;
        if capacity == 0 {
            return None;
        }
        let count = items.len().min(capacity);
        let start = selected
            .unwrap_or(0)
            .saturating_sub(count / 2)
            .min(items.len() - count);
        let popup_h = count as f32 * ROW_H + CHROME_H;
        let top = if popup_h <= down || down >= up {
            below
        } else {
            above - popup_h
        };
        let rows = items
            .into_iter()
            .enumerate()
            .skip(start)
            .take(count)
            .map(|(i, item)| {
                let is_sel = selected == Some(i);
                let hint = item.hint;
                let source = if hint.is_empty() {
                    item.kind.source_label()
                } else {
                    hint
                };
                let ink = skin.suggestion_ink(if is_sel { skin.active } else { skin.elevated });
                let mut label = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .px(px(7.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(fonts::mono())
                    .text_size(px(12.));
                // One element per style run, not per character.
                let mut from = 0;
                let mut bold = item.matches.contains(&0);
                for bi in item
                    .text
                    .char_indices()
                    .map(|(i, _)| i)
                    .skip(1)
                    .chain([item.text.len()])
                {
                    let next = item.matches.binary_search(&bi).is_ok();
                    if bi == item.text.len() || next != bold {
                        label = label.child(
                            div()
                                .flex_none()
                                .text_color(rgb(if bold || is_sel { skin.primary } else { ink }))
                                .when(bold, |d| d.font_weight(FontWeight::BOLD))
                                .child(item.text[from..bi].to_owned()),
                        );
                        from = bi;
                        bold = next;
                    }
                }
                div()
                    .id(("ac-item", i))
                    .h(px(ROW_H))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .gap(px(forge_ui::SPACE_2))
                    .rounded(px(R_SM))
                    .when(is_sel, |d| d.bg(rgb(skin.active)))
                    .when(!is_sel, |d| d.hover(move |h| h.bg(rgb(skin.hover))))
                    .child(label)
                    .when(popup_w >= if hint.is_empty() { 132. } else { 168. }, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .pr(px(8.))
                                .text_size(px(11.))
                                .text_color(rgb(ink))
                                .child(source),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        w.focus(&s.focus);
                        s.accept_suggestion(i, !hint.is_empty(), cx);
                        cx.notify();
                    }))
            });
        Some(
            div()
                .absolute()
                .top(px(top))
                .left(px(left))
                .w(px(popup_w))
                .occlude()
                .p(px(4.))
                .flex()
                .flex_col()
                .rounded(px(R_MD))
                .overflow_hidden()
                .bg(rgb(skin.elevated))
                .border_1()
                .border_color(rgba(skin.edge))
                .children(rows),
        )
    }

    pub(super) fn wallpaper_scrim(&self) -> Div {
        let p = self.theme.palette();
        let light = p.is_light();
        // 0 = 均衡 (default), 1 = 清透, 2 = 护眼
        let alpha = match (self.appearance.backdrop.scrim, light) {
            (1, true) => 0x30,
            (1, false) => 0x22,
            (2, true) => 0x86,
            (2, false) => 0x70,
            (_, true) => 0x58,
            (_, false) => 0x42,
        };
        div().absolute().inset_0().bg(rgba((p.canvas << 8) | alpha))
    }
}

#[cfg(test)]
mod term_search_tests {
    use super::TermSearch;
    use core::prelude::v1::test;

    #[test]
    fn caret_navigation_and_edits_handle_utf8_words_and_selection() {
        let mut ts = TermSearch::default();
        assert!(ts.insert_text("test_音频"));
        assert_eq!(ts.caret, "test_音频".len());

        // Move left across CJK and ASCII chars, insert in the middle.
        assert!(ts.move_left(false));
        assert!(ts.move_left(false));
        assert_eq!(&ts.query[..ts.caret], "test_");
        assert!(ts.insert_text("mtk_"));
        assert_eq!(ts.query, "test_mtk_音频");

        // Home, right, delete forward, end, backspace.
        assert!(ts.move_home());
        assert_eq!(ts.caret, 0);
        assert!(ts.move_right(false));
        assert!(ts.delete_forward(false));
        assert_eq!(ts.query, "tst_mtk_音频");
        assert!(ts.move_end());
        assert!(ts.backspace(false));
        assert_eq!(ts.query, "tst_mtk_音");

        // Select all -> left collapses to start; select all -> typing replaces.
        assert!(ts.select_all());
        assert!(ts.selected);
        assert!(ts.move_left(false));
        assert_eq!(ts.caret, 0);
        assert!(!ts.selected);

        assert!(ts.select_all());
        assert!(ts.insert_text("logo"));
        assert_eq!(ts.query, "logo");
        assert_eq!(ts.caret, 4);
        assert!(!ts.selected);
    }
}
