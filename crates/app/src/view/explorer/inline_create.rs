use super::*;

pub(super) type InlineScrollKey = (String, String, bool, usize, usize);

struct InlineScrollState {
    handle: ScrollHandle,
    key: Option<InlineScrollKey>,
}

thread_local! {
    static INLINE_SCROLL: std::cell::RefCell<InlineScrollState> =
        std::cell::RefCell::new(InlineScrollState {
            handle: ScrollHandle::new(),
            key: None,
        });
}

pub(super) fn reset_inline_scroll() {
    INLINE_SCROLL.with(|cell| {
        if cell.borrow().key.is_some() {
            cell.borrow_mut().key = None;
        }
    });
}

pub(super) fn sync_inline_scroll(
    session_key: InlineScrollKey,
    anchor_row: usize,
    row_h: f32,
    fallback_vh: f32,
    top_banner_h: f32,
    total_rows: usize,
) -> ScrollHandle {
    INLINE_SCROLL.with(|cell| {
        let mut state = cell.borrow_mut();
        let handle = state.handle.clone();
        if state.key.as_ref() != Some(&session_key) {
            let own_vh = f32::from(handle.bounds().size.height);
            let viewport_h = if own_vh > 1. { own_vh } else { fallback_vh };
            let target_y =
                inline_scroll_target_y(anchor_row, row_h, viewport_h, top_banner_h, total_rows);
            handle.set_offset(point(px(0.), px(-target_y)));
            if viewport_h > 1. {
                state.key = Some(session_key);
            }
        }
        handle
    })
}

pub(super) fn dir_label(path: &str) -> String {
    let key = normalize_dir_key(path);
    if key == "/" || key == "." {
        key.to_owned()
    } else {
        let base = key
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(key);
        format!("{base}/")
    }
}

pub(super) fn inline_scroll_target_y(
    anchor_row: usize,
    row_h: f32,
    viewport_h: f32,
    top_banner_h: f32,
    total_rows: usize,
) -> f32 {
    if total_rows == 0 || row_h <= 0. {
        return 0.;
    }
    let row_top = top_banner_h + anchor_row as f32 * row_h;
    let content_h = top_banner_h + total_rows as f32 * row_h;
    let view_h = viewport_h.max(0.);
    let max_scroll = (content_h - view_h).max(0.);
    let centered = if view_h > 0. {
        row_top + row_h * 0.5 - view_h * 0.5
    } else {
        row_top
    };
    centered.clamp(0., max_scroll)
}

pub(super) struct InlineCreate {
    pub(super) dir: String,
    pub(super) is_dir: bool,
    pub(super) value: String,
    pub(super) marked: String,
    pub(super) has_slash: bool,
    pub(super) status: String,
}

pub(super) fn normalize_dir_key(path: &str) -> &str {
    let path = path.trim();
    if path.is_empty() {
        "."
    } else {
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() && path.starts_with('/') {
            "/"
        } else {
            trimmed
        }
    }
}

fn is_inline_entry_error(status: &str) -> bool {
    !status.is_empty()
        && !status.starts_with("正在")
        && !status.starts_with("已创建")
        && !status.starts_with("已保存")
        && !status.starts_with("已复制")
        && !status.starts_with("已折叠")
        && !status.starts_with("已取消")
}

pub(super) fn inline_window_bounds(total: usize, anchor: usize, max_rows: usize) -> (usize, usize) {
    if total <= max_rows {
        return (0, total);
    }
    let half = max_rows / 2;
    let start = anchor
        .saturating_sub(half)
        .min(total.saturating_sub(max_rows));
    let end = (start + max_rows).min(total);
    (start, end)
}

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_inline_create_row(
        &self,
        inline: &InlineCreate,
        depth: usize,
        rails: u16,
        parent_badge: Option<String>,
        p: Palette,
        row_h: f32,
        indent: f32,
        zoom: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let has_error = is_inline_entry_error(&inline.status);
        let border_color = if has_error { p.error } else { p.accent };
        let caret_color = if has_error { p.error } else { p.accent };
        let icon_glyph = if inline.is_dir {
            "folder-plus"
        } else {
            "file-plus"
        };
        let placeholder = if inline.is_dir {
            "新建文件夹"
        } else {
            "新建文件"
        };
        let is_empty = inline.value.is_empty() && inline.marked.is_empty();
        let input_text = if is_empty {
            placeholder.to_owned()
        } else {
            format!("{}{}", inline.value, inline.marked)
        };
        let text_px = (13.0 * zoom).round().max(forge_ui::TEXT_CAPTION);
        let box_h_val = (22. * zoom).round().max(18.);
        let box_h = px(box_h_val);
        let input_px = text_px.max(11.);
        let caret_h = (input_px + 2.).min((box_h_val - 4.).max(8.));
        let focus = self.focus.clone();
        let entity = cx.entity();
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: input_text.len(),
                    font: font(fonts::ui()),
                    color: rgb(if is_empty { p.muted } else { p.primary }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(input_text.into(), px(input_px), &[run], None);
                let advance = if is_empty { px(0.) } else { line.width };
                let inset = (advance + px(2.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let caret_top = bounds.top() + (bounds.size.height - px(caret_h)) * 0.5;
                let caret = Bounds::new(point(x + advance, caret_top), size(px(1.5), px(caret_h)));
                let origin = point(if is_empty { x + px(1.) } else { x }, bounds.top());
                let paint_h = bounds.size.height.max(px(14.));
                let _ = line.paint(origin, paint_h, window, cx);
                window.paint_quad(fill(caret, rgb(caret_color)));
                entity.update(cx, |s, _| s.interaction.ime = caret);
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .w_full()
        .h_full();
        let pad_left = TREE_PAD + indent * depth.min(GUIDE_LEVELS) as f32;
        let row_bg = if has_error {
            rgba((p.error << 8) | 0x14)
        } else {
            rgba(p.soft)
        };
        div()
            .id("remote-inline-create")
            .relative()
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(row_h))
            .pl(px(pad_left))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .bg(row_bg)
            .child(guides::inline_guides(depth, rails, p, row_h / 2., indent))
            .child(div().flex_none().w(px(12.)).h(px(12.)))
            .child(icon(
                icon_glyph,
                crate::icons::IconSize::Control,
                border_color,
            ))
            .when_some(parent_badge, |d, badge| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px((132. * zoom).round()))
                        .px(px(5.))
                        .h(px((18. * zoom).round()))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .rounded(px(forge_ui::R_XS))
                        .bg(rgba((p.accent << 8) | 0x1c))
                        .border_1()
                        .border_color(rgba((p.accent << 8) | 0x44))
                        .child(
                            div()
                                .min_w_0()
                                .line_height(px((14. * zoom).round()))
                                .text_size(px((10.5 * zoom).round().max(forge_ui::TEXT_CAPTION)))
                                .text_color(rgb(p.accent))
                                .truncate()
                                .child(badge),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(box_h)
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(forge_ui::R_XS))
                    .bg(rgb(p.canvas))
                    .border_1()
                    .border_color(rgb(border_color))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(field),
            )
    }

    pub(super) fn render_inline_create_helper(
        &self,
        inline: &InlineCreate,
        p: Palette,
    ) -> Stateful<Div> {
        let has_error = is_inline_entry_error(&inline.status);
        let (msg, msg_color) = if has_error && inline.has_slash {
            (
                format!("{} · 将自动创建多级目录", inline.status),
                p.error,
            )
        } else if has_error {
            (inline.status.clone(), p.error)
        } else if inline.has_slash {
            ("将自动创建多级目录".to_owned(), p.accent)
        } else {
            (String::new(), p.secondary)
        };
        div()
            .id("remote-inline-create-helper")
            .flex_none()
            .w_full()
            .min_w_0()
            .h(px(22.))
            .px_3()
            .flex()
            .items_center()
            .gap(px(8.))
            .overflow_hidden()
            .border_t_1()
            .border_color(rgba(if has_error {
                (p.error << 8) | 0x44
            } else {
                p.hairline
            }))
            .bg(rgba(if has_error {
                (p.error << 8) | 0x14
            } else {
                (p.elevated << 8) | 0x66
            }))
            .text_size(px(forge_ui::TEXT_CAPTION))
            .line_height(px(14.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(msg_color))
                    .child(msg),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(rgb(p.muted))
                    .child("Enter 创建 · Esc 取消"),
            )
    }
}
