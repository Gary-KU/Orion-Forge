//! A directory is installed only after the SFTP worker has validated it.
//! Each visible row captures the same immutable listing and a row index.
use super::*;
use crate::{
    bridge::{GUIDE_LEVELS, TreeRow},
    icons::icon,
};
use std::time::Duration;

pub(crate) struct Tip {
    pub(crate) text: String,
    pub(crate) palette: Palette,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .max_w(px(360.))
            .rounded(px(R_SM))
            .bg(rgb(self.palette.elevated))
            .border_1()
            .border_color(rgba(self.palette.edge))
            .font_family(fonts::mono())
            .text_size(px(11.5))
            .text_color(rgb(self.palette.primary))
            .child(self.text.clone())
    }
}

const CHEVRON_W: f32 = 14.;

fn seg_width(label: &str) -> f32 {
    let cols = unicode_width::UnicodeWidthStr::width(label) as f32;
    cols * 7.2 + 8.
}

/// Split ancestors into `(hidden_prefix, visible_tail)` so the breadcrumb bar
/// stays on one crisp line. The current (last) folder is always kept visible;
/// when the full path overflows `budget_px`, leading/middle ancestors fold into
/// the clickable `…` dropdown while preserving the nearest parents that fit.
type Crumb = (String, String);

fn fold_crumbs(
    ancestors: Vec<Crumb>,
    root_label: &str,
    budget_px: f32,
) -> (Vec<Crumb>, Vec<Crumb>) {
    if ancestors.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let root_w = seg_width(root_label);
    let full_w: f32 = root_w
        + ancestors
            .iter()
            .map(|(l, _)| CHEVRON_W + seg_width(l))
            .sum::<f32>();
    if full_w <= budget_px {
        return (Vec::new(), ancestors);
    }
    let ellipsis_w = 22. + CHEVRON_W;
    let mut used = ellipsis_w;
    let mut split = ancestors.len();
    for (idx, (label, _)) in ancestors.iter().enumerate().rev() {
        let w = seg_width(label) + if idx + 1 == ancestors.len() { 0. } else { CHEVRON_W };
        if idx + 1 == ancestors.len() || used + w <= budget_px {
            used += w;
            split = idx;
        } else {
            break;
        }
    }
    let mut hidden = ancestors;
    let visible = hidden.split_off(split);
    (hidden, visible)
}

const TOOLBAR_BTN: f32 = forge_ui::metrics::HIT_COMPACT;
const ROW_ACTION_BTN: f32 = 20.;

fn icon_btn(
    id: &'static str,
    glyph: &'static str,
    glyph_color: u32,
    tip: &'static str,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(TOOLBAR_BTN))
        .h(px(TOOLBAR_BTN))
        .rounded(px(R_SM))
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(p.hover)))
        .active(move |d| d.bg(rgb(p.active)))
        .child(icon(glyph, crate::icons::IconSize::Small, glyph_color))
        .tooltip(move |_, cx| {
            cx.new(|_| Tip {
                text: tip.into(),
                palette: p,
            })
            .into()
        })
}

const TREE_ROW: f32 = 26.;
const TREE_INDENT: f32 = 14.;
const TREE_PAD: f32 = 10.;
const MAX_INLINE_ROWS: usize = 300;
const INLINE_BANNER_H: f32 = 22.;

type InlineScrollKey = (String, String, bool, usize, usize);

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

fn dir_label(path: &str) -> String {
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

fn inline_scroll_target_y(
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

struct InlineCreate {
    dir: String,
    is_dir: bool,
    value: String,
    marked: String,
    has_slash: bool,
    status: String,
}

fn normalize_dir_key(path: &str) -> &str {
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

fn child_guide_state(parent_depth: usize, parent_rails: u16, parent_last: bool) -> (usize, u16) {
    let child_depth = (parent_depth + 1).min(GUIDE_LEVELS);
    let child_rails = if parent_depth > 0 && parent_depth < GUIDE_LEVELS && !parent_last {
        parent_rails | (1 << (parent_depth - 1))
    } else {
        parent_rails
    };
    (child_depth, child_rails)
}

fn inline_window_bounds(total: usize, anchor: usize, max_rows: usize) -> (usize, usize) {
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

fn inline_guides(depth: usize, rails: u16, p: Palette, elbow_y: f32, indent: f32) -> Div {
    let depth = depth.min(GUIDE_LEVELS);
    let guide_color = rgba((p.secondary << 8) | 0x2a);
    let mut guides = div().absolute().top_0().left_0().w_full().h_full();
    for column in 0..depth {
        let elbow = column + 1 == depth;
        if elbow || rails & (1 << column) != 0 {
            let x = TREE_PAD + 6. + column as f32 * indent;
            guides = guides.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(x))
                    .w(px(1.))
                    .when(elbow, |d| d.h(px(elbow_y)))
                    .when(!elbow, |d| d.h_full())
                    .bg(guide_color),
            );
            if elbow {
                guides = guides.child(
                    div()
                        .absolute()
                        .top(px(elbow_y))
                        .left(px(x))
                        .h(px(1.))
                        .w(px((indent - 6.).max(4.)))
                        .bg(guide_color),
                );
            }
        }
    }
    guides
}

fn tree_guides(row: &TreeRow, p: Palette, row_h: f32, indent: f32) -> Div {
    let depth = row.depth.min(GUIDE_LEVELS);
    let guide_color = rgba((p.secondary << 8) | 0x2a);
    let mut guides = div().absolute().top_0().left_0().w_full().h_full();
    for column in 0..depth {
        let elbow = column + 1 == depth;
        if elbow || row.rails & (1 << column) != 0 {
            let x = TREE_PAD + 6. + column as f32 * indent;
            guides = guides.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(x))
                    .w(px(1.))
                    .h(px(if elbow && row.last {
                        row_h / 2.
                    } else {
                        row_h
                    }))
                    .bg(guide_color),
            );
            if elbow {
                guides = guides.child(
                    div()
                        .absolute()
                        .top(px(row_h / 2.))
                        .left(px(x))
                        .h(px(1.))
                        .w(px((indent - 6.).max(4.)))
                        .bg(guide_color),
                );
            }
        }
    }
    guides
}

impl Workspace {
    pub(super) fn sidebar_zoom(&self) -> f32 {
        let base = f32::from(appearance::Face::for_pane(true).size).max(1.);
        (f32::from(self.prefs.ty.editor.size) / base).clamp(0.75, 1.85)
    }

    #[allow(clippy::too_many_arguments)]
    fn compact_remote_action(
        &self,
        id: &'static str,
        glyph: &'static str,
        glyph_color: u32,
        label: &'static str,
        shortcut: &'static str,
        action: Action,
        show_hint: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let command = crate::bindings::CommandId::from_action(&action);
        let hint = self.keys.hint(shortcut);
        let tip = if hint == "未设置" {
            label.to_owned()
        } else {
            format!("{label} ({hint})")
        };
        let visible_hint = show_hint
            .then(|| {
                self.keys
                    .visible_hint(shortcut, self.key_context())
                    .unwrap_or_default()
                    .replace("Shift+", "⇧ ")
                    .replace('+', " ")
            })
            .filter(|text| !text.is_empty());
        div()
            .id(id)
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h(px(28.))
            .px(px(8.))
            .gap(px(5.))
            .items_center()
            .when(visible_hint.is_none(), |d| d.justify_center())
            .rounded(px(R_SM))
            .bg(rgba((p.elevated << 8) | 0xb0))
            .border_1()
            .border_color(rgba(p.hairline))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.primary))
            .hover(move |d| d.bg(rgb(p.hover)))
            .active(move |d| d.bg(rgb(p.active)))
            .child(icon(glyph, crate::icons::IconSize::Small, glyph_color))
            .child(
                div()
                    .min_w_0()
                    .when(visible_hint.is_some(), |d| d.flex_1())
                    .truncate()
                    .child(label),
            )
            .when_some(visible_hint, |d, text| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(p.secondary))
                        .child(text),
                )
            })
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    text: tip.clone(),
                    palette: p,
                })
                .into()
            })
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    if let Some(id) = command {
                        s.execute_command(id, cx);
                    } else {
                        s.act(action.clone(), cx);
                    }
                })
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inline_create_row(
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
            .child(inline_guides(depth, rails, p, row_h / 2., indent))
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

    fn render_inline_create_helper(&self, inline: &InlineCreate, p: Palette) -> Stateful<Div> {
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

    #[allow(clippy::too_many_arguments)]
    fn render_tree_row(
        &self,
        rows: &Rc<Vec<TreeRow>>,
        idx: usize,
        owner_host: &str,
        active_path: Option<&str>,
        p: Palette,
        row_h: f32,
        indent: f32,
        zoom: f32,
        text_px: f32,
        badge_px: f32,
        highlight_keyboard: bool,
        inline_target: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = &rows[idx];
        let item = row.entry();
        let path = row.path();
        let tip_base = if row.loading {
            format!("{path} · 正在读取…")
        } else {
            path.clone()
        };
        let tip = crate::platform_atlas::append_hint(tip_base, &path, self.prefs.platform_hints);
        let current = active_path.is_some_and(|a| a == path);
        let snapshot = rows.clone();
        let is_dir = item.is_dir;
        let dir_hover = is_dir.then(|| {
            (
                SharedString::from(format!("rdir-{idx}")),
                path.clone(),
                item.name.clone(),
            )
        });
        let dir_ctx = is_dir.then(|| (owner_host.to_owned(), path.clone(), item.name.clone()));
        let file_ctx = (!is_dir).then(|| {
            let parent = match path.rsplit_once('/') {
                Some(("", _)) => "/".to_owned(),
                Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
                _ => ".".to_owned(),
            };
            (owner_host.to_owned(), path.clone(), parent, item.name.clone())
        });
        div()
            .id(ElementId::Name(path.into()))
            .when_some(dir_hover.as_ref().map(|(g, _, _)| g.clone()), |d, g| {
                d.group(g)
            })
            .when_some(dir_ctx, |d, (host, path, name)| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        s.interaction.crumb_menu = false;
                        w.focus(&s.focus);
                        s.open_menu(
                            hub::Menu::RemoteFolder {
                                host: host.clone(),
                                path: path.clone(),
                                name: name.clone(),
                            },
                            e.position,
                            cx,
                        );
                    }),
                )
            })
            .when_some(file_ctx, |d, (host, path, parent, name)| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        s.interaction.crumb_menu = false;
                        w.focus(&s.focus);
                        s.open_menu(
                            hub::Menu::RemoteFile {
                                host: host.clone(),
                                path: path.clone(),
                                parent: parent.clone(),
                                name: name.clone(),
                            },
                            e.position,
                            cx,
                        );
                    }),
                )
            })
            .when(highlight_keyboard, |d| self.panel_row(d, idx, cx))
            .relative()
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(row_h))
            .pl(px(TREE_PAD + indent * row.depth.min(GUIDE_LEVELS) as f32))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(text_px))
            .cursor_pointer()
            .rounded(px(R_SM))
            .when(current, |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
            .when(inline_target, |d| {
                d.bg(rgba((p.accent << 8) | 0x18))
                    .border_1()
                    .border_color(rgba((p.accent << 8) | 0x4a))
                    .text_color(rgb(p.primary))
            })
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(tree_guides(row, p, row_h, indent))
            .child(
                div()
                    .w(px(12.))
                    .h(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .when(is_dir, |d| {
                        d.child(icon(
                            if row.expanded { "down" } else { "chevron" },
                            crate::icons::IconSize::Marker,
                            p.secondary,
                        ))
                    }),
            )
            .map(|d| {
                if is_dir {
                    d.child(icon(
                        "folder",
                        crate::icons::IconSize::Control,
                        p.folder(),
                    ))
                } else if let Some(badge) = file_icons::badge_for_palette(&item.name, p) {
                    d.child(file_icons::render_badge(badge, badge_px))
                } else {
                    d.child(icon("file", crate::icons::IconSize::Control, p.secondary))
                }
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .line_height(px((22. * zoom).round()))
                            .truncate()
                            .child(item.name.clone()),
                    ),
            )
            .when_some(
                if row.loading {
                    Some("读取中…")
                } else if row.empty {
                    Some("空目录")
                } else {
                    None
                },
                |d, label| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .line_height(px((18. * zoom).round()))
                            .text_color(rgb(p.secondary))
                            .child(label),
                    )
                },
            )
            .when_some(dir_hover, |d, (group_name, dir_path, dir_name)| {
                // Overlay the trailing edge instead of reserving width: the
                // actions take no layout space and, while invisible, paint no
                // click/tooltip handlers, so the row keeps its full hit area.
                let mut dir_actions = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(4.))
                    .pl(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .bg(rgb(p.hover))
                    .invisible()
                    .group_hover(group_name, |d| d.visible());
                for (id, glyph, tip, new_dir) in [
                    (
                        "remote-dir-new-file",
                        "file-plus",
                        format!("在 {dir_name} 中新建文件"),
                        false,
                    ),
                    (
                        "remote-dir-new-folder",
                        "folder-plus",
                        format!("在 {dir_name} 中新建文件夹"),
                        true,
                    ),
                ] {
                    let target_dir = dir_path.clone();
                    dir_actions = dir_actions.child(
                        div()
                            .id((id, idx))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(ROW_ACTION_BTN))
                            .h(px(ROW_ACTION_BTN))
                            .rounded(px(forge_ui::R_XS))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.active)))
                            .child(icon(glyph, crate::icons::IconSize::Marker, p.secondary))
                            .tooltip(move |_, cx| {
                                cx.new(|_| Tip {
                                    text: tip.clone(),
                                    palette: p,
                                })
                                .into()
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| {
                                    cx.stop_propagation();
                                }),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.interaction.crumb_menu = false;
                                w.focus(&s.focus);
                                s.start_new_remote_entry(target_dir.clone(), new_dir, cx);
                            })),
                    );
                }
                d.child(dir_actions)
            })
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    text: tip.clone(),
                    palette: p,
                })
                .into()
            })
            .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                let count = click.click_count();
                let new_tab = count == 2;
                if count > 2 || (is_dir && new_tab) {
                    return;
                }
                if !is_dir {
                    w.focus(&s.focus);
                }
                s.interaction.crumb_menu = false;
                s.prompt = None;
                s.open_tree_row(&snapshot, idx, w.modifiers().shift, new_tab, cx);
            }))
    }

    pub(super) fn explorer(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let Some(d) = self.desk() else { return div() };
        let in_shell = self.desk_index() == Some(self.active);
        let peer = self.peer_index();
        let mut host_bar = div()
            .flex_none()
            .flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(32.))
            .px_3()
            .gap(px(6.))
            .items_center()
            .child(icon("server", crate::icons::IconSize::Small, p.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .font_family(fonts::mono())
                    .text_size(px(12.5))
                    .child(d.host.clone()),
            );
        if let Some(scope) = &d.scope {
            let enabled = scope.enabled;
            let follow_tip = if enabled {
                "跟随 cd 已启用 · 点击停止跟随终端目录"
            } else {
                "开启目录跟随…"
            };
            host_bar = host_bar.child(
                div()
                    .id("remote-follow-toggle")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(R_SM))
                    .border_1()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .when(enabled, |d| {
                        d.bg(rgba(p.soft))
                            .border_color(rgba((p.accent << 8) | 0x66))
                            .text_color(rgb(p.accent))
                            .font_weight(FontWeight::MEDIUM)
                            .hover(move |d| d.bg(rgba((p.accent << 8) | 0x33)))
                    })
                    .when(!enabled, |d| {
                        d.border_color(rgba(p.hairline))
                            .text_color(rgb(p.secondary))
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                    })
                    .child(icon(
                        "link",
                        crate::icons::IconSize::Marker,
                        if enabled { p.accent } else { p.secondary },
                    ))
                    .child("跟随")
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            text: follow_tip.into(),
                            palette: p,
                        })
                        .into()
                    })
                    .map(|button| {
                        self.panel_button(button, false, cx, |s, _, w, cx| {
                            s.interaction.crumb_menu = false;
                            w.focus(&s.focus);
                            s.act(Action::Follow, cx);
                        })
                    }),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .overflow_hidden()
            .child(host_bar);
        let Some(folder) = d.folder.clone() else {
            if peer.is_some() {
                panel = panel.child(
                    self.button(
                        94,
                        if in_shell {
                            "返回代码"
                        } else {
                            "切到终端"
                        }
                        .into(),
                        "Ctrl+Shift+J",
                        Action::SwitchPeer,
                        cx,
                    ),
                );
            }
            return panel
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .mt_1()
                        .pt_1()
                        .border_t_1()
                        .border_color(rgba(p.hairline))
                        .child(self.button(
                            93,
                            "打开远程项目".into(),
                            "Ctrl+Shift+E",
                            Action::OpenRemote,
                            cx,
                        ))
                        .child(self.button(
                            98,
                            "远端开发工具".into(),
                            "Ctrl+Shift+I",
                            Action::DevTools,
                            cx,
                        )),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .mx_4()
                        .mt_3()
                        .pt_3()
                        .border_t_1()
                        .border_color(rgba(p.hairline))
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .text_color(rgb(p.secondary))
                        .child(format!(
                            "打开一个远程目录后，点击文件即可编辑。使用 {} 在代码和当前终端之间切换。",
                            self.keys.hint("Ctrl+Shift+J")
                        )),
                );
        };
        // Compact primary actions: keep view switch & directory switch high-discoverability
        // on one tight row so the file tree keeps maximum vertical space.
        let mut action_row = div()
            .flex_none()
            .flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(6.))
            .px_3()
            .mb(px(4.));
        if peer.is_some() {
            action_row = action_row.child(self.compact_remote_action(
                "remote-switch-peer",
                if in_shell { "code" } else { "terminal" },
                p.accent,
                if in_shell {
                    "返回代码"
                } else {
                    "切到终端"
                },
                "Ctrl+Shift+J",
                Action::SwitchPeer,
                false,
                p,
                cx,
            ));
        }
        action_row = action_row.child(self.compact_remote_action(
            "remote-switch-dir",
            "folder",
            p.secondary,
            "切换目录",
            "Ctrl+Shift+E",
            Action::OpenRemote,
            peer.is_none() && self.rail_width() >= ICONS + 200.,
            p,
            cx,
        ));
        panel = panel.child(action_row);
        let path = folder.path.clone();
        let display = path
            .strip_prefix('.')
            .map_or_else(|| path.clone(), |p| format!("~{p}"));
        let count = folder.entries.len();
        let has_expanded = d.has_expanded();
        let copied = self.interaction.copied_path.as_deref() == Some(display.as_str());
        let controls = div()
            .flex()
            .flex_none()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(px(4.))
            .h(px(30.))
            .pl_3()
            .pr_2()
            .border_t_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .overflow_hidden()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.secondary))
                            .child("文件"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(rgb(p.muted))
                            .child(format!("{count}")),
                    ),
            );
        let mut actions = div().flex().flex_none().items_center().gap(px(2.));
        // New file and new folder in the current directory.
        for (id, glyph, tip, is_dir) in [
            ("remote-new-file", "file-plus", "在当前目录新建文件", false),
            (
                "remote-new-folder",
                "folder-plus",
                "在当前目录新建文件夹",
                true,
            ),
        ] {
            let root_dir = path.clone();
            let listing = folder.clone();
            actions = actions.child(icon_btn(id, glyph, p.secondary, tip, p).map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    let Some(d) = s.desk() else {
                        return;
                    };
                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                        return;
                    }
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    s.start_new_remote_entry(root_dir.clone(), is_dir, cx);
                })
            }));
        }
        // Copy full remote path with brief check feedback.
        let copy_value = display.clone();
        actions = actions.child(
            icon_btn(
                "remote-copy-path",
                if copied { "check" } else { "copy" },
                if copied { p.ok } else { p.secondary },
                if copied {
                    "已复制路径"
                } else {
                    "复制当前路径"
                },
                p,
            )
            .map(|button| {
                self.panel_button(button, false, cx, move |s, _, _, cx| {
                    let value = copy_value.clone();
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    s.interaction.copied_path = Some(value.clone());
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        Timer::after(Duration::from_millis(1500)).await;
                        let _ = this.update(cx, |s, cx| {
                            if s.interaction.copied_path.as_deref() == Some(value.as_str()) {
                                s.interaction.copied_path = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                })
            }),
        );
        // Quick-add current directory to the Ctags module index (when inside a valid module).
        let index_rel = d.bound_project().and_then(|root| {
            let rel = path
                .strip_prefix(root.path())
                .and_then(|tail| tail.strip_prefix('/'))?;
            crate::language::index::valid_module(rel).then(|| rel.to_owned())
        });
        if let Some(rel) = index_rel {
            let index_state = d.index.for_root(d.bound_project());
            let index_building = index_state.is_some_and(|st| st.building());
            let index_done = index_state.is_some_and(|st| st.modules().iter().any(|m| m == &rel));
            let (index_glyph, index_color, index_tip) = if index_building {
                ("stop", p.accent, "正在索引… 点击取消 (Ctags)")
            } else if index_done {
                ("stack", p.ok, "已建立索引 · 点击重建… (Ctags)")
            } else {
                ("stack", p.secondary, "索引此目录… (Ctags)")
            };
            let listing = folder.clone();
            actions = actions.child(
                icon_btn("remote-index-dir", index_glyph, index_color, index_tip, p)
                    .when(index_building, |d| d.bg(rgba(p.soft)))
                    .map(|button| {
                        self.panel_button(button, false, cx, move |s, _, w, cx| {
                            let Some(d) = s.desk() else {
                                return;
                            };
                            if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                return;
                            }
                            let op = if d
                                .index
                                .for_root(d.bound_project())
                                .is_some_and(|st| st.building())
                            {
                                crate::language::index::Op::Cancel
                            } else {
                                crate::language::index::Op::Build
                            };
                            s.interaction.crumb_menu = false;
                            w.focus(&s.focus);
                            s.ask_index(op, cx);
                            cx.notify();
                        })
                    }),
            );
        }
        // Collapse all expanded subdirectories in one click.
        if has_expanded {
            let listing = folder.clone();
            actions = actions.child(
                icon_btn(
                    "remote-collapse-all",
                    "collapse-all",
                    p.secondary,
                    "全部折叠 (Ctrl+Shift+Alt+E)",
                    p,
                )
                .map(|button| {
                    self.panel_button(button, false, cx, move |s, _, w, cx| {
                        let Some(d) = s.desk() else {
                            return;
                        };
                        if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                            return;
                        }
                        s.interaction.crumb_menu = false;
                        w.focus(&s.focus);
                        s.collapse_all(cx);
                    })
                }),
            );
        } else {
            actions = actions.child(
                div()
                    .id("remote-collapse-all")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(TOOLBAR_BTN))
                    .h(px(TOOLBAR_BTN))
                    .rounded(px(R_SM))
                    .opacity(0.42)
                    .child(icon("collapse-all", crate::icons::IconSize::Small, p.muted))
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            text: "全部折叠（无已展开目录 · Ctrl+Shift+Alt+E）".into(),
                            palette: p,
                        })
                        .into()
                    }),
            );
        }
        let at_root = d.scope.as_ref().is_some_and(|s| s.root() == path);
        let parent = path
            .rsplit_once('/')
            .and_then(|(dir, _)| (!dir.is_empty()).then(|| dir.to_owned()))
            .filter(|dir| !(at_root && dir == "."));
        for (id, glyph, tip, dir, authorize_up) in [
            ("remote-up", "up", "返回上级目录", parent, at_root),
            (
                "remote-refresh",
                "refresh",
                "刷新目录",
                Some(path.clone()),
                false,
            ),
        ] {
            let Some(dir) = dir else { continue };
            let listing = folder.clone();
            actions = actions.child(icon_btn(id, glyph, p.secondary, tip, p).map(|button| {
                self.panel_button(button, false, cx, move |s, _, w, cx| {
                    let Some(d) = s.desk() else {
                        return;
                    };
                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                        return;
                    }
                    let host = d.host.clone();
                    s.interaction.crumb_menu = false;
                    w.focus(&s.focus);
                    s.prompt = None;
                    if authorize_up {
                        s.authorize_parent_directory(host, dir.clone(), cx);
                    } else {
                        s.open_directory(host, dir.clone(), cx);
                    }
                })
            }));
        }
        let controls = controls.child(actions);
        let mut ancestors: Vec<Crumb> = Vec::new();
        let root_label = if path.starts_with('/') { "/" } else { "~" };
        if path.starts_with('/') {
            let mut current = String::new();
            for part in path.split('/').skip(1).filter(|p| !p.is_empty()) {
                current.push('/');
                current.push_str(part);
                ancestors.push((part.to_owned(), current.clone()));
            }
        } else if path != "." {
            let trimmed = path.strip_prefix("./").unwrap_or(&path);
            let mut current = String::from(".");
            for part in trimmed.split('/').filter(|p| !p.is_empty()) {
                current.push('/');
                current.push_str(part);
                ancestors.push((part.to_owned(), current.clone()));
            }
        }
        let inner_w = (self.rail_width() - ICONS - 36.).max(140.);
        let (hidden_crumbs, visible_crumbs) = fold_crumbs(ancestors, root_label, inner_w);
        let has_hidden = !hidden_crumbs.is_empty();
        let menu_open = self.interaction.crumb_menu && has_hidden;
        let scope_root = d.scope.as_ref().map(|s| s.root().to_owned());
        let host = d.host.clone();
        let tip_path = crate::platform_atlas::append_hint(
            display.clone(),
            &display,
            self.prefs.platform_hints,
        );
        let mut crumb_row = div()
            .id("remote-path")
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .h(px(26.))
            .px(px(6.))
            .gap(px(1.))
            .rounded(px(R_SM))
            .bg(rgba((p.elevated << 8) | 0x90))
            .border_1()
            .border_color(rgba(p.edge))
            .overflow_hidden()
            .font_family(fonts::mono())
            .text_size(px(12.))
            .text_color(rgb(p.secondary))
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    text: tip_path.clone(),
                    palette: p,
                })
                .into()
            });
        if visible_crumbs.is_empty() {
            crumb_row = crumb_row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.primary))
                    .child(display),
            );
        } else {
            if has_hidden {
                crumb_row = crumb_row
                    .child(
                        div()
                            .id("remote-crumb-more")
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(22.))
                            .h(px(20.))
                            .rounded(px(forge_ui::R_XS))
                            .cursor_pointer()
                            .when(menu_open, |d| d.bg(rgba(p.soft)).text_color(rgb(p.accent)))
                            .when(!menu_open, |d| {
                                d.hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                    .active(move |d| d.bg(rgb(p.active)))
                            })
                            .child(icon(
                                "more",
                                crate::icons::IconSize::Small,
                                if menu_open { p.accent } else { p.secondary },
                            ))
                            .tooltip(move |_, cx| {
                                cx.new(|_| Tip {
                                    text: "展开上级目录".into(),
                                    palette: p,
                                })
                                .into()
                            })
                            .map(|button| {
                                self.panel_button(button, false, cx, |s, _, w, cx| {
                                    w.focus(&s.focus);
                                    s.interaction.crumb_menu = !s.interaction.crumb_menu;
                                    cx.notify();
                                })
                            }),
                    )
                    .child(icon("chevron", crate::icons::IconSize::Marker, p.muted));
            } else {
                let root_target = if path.starts_with('/') { "/" } else { "." };
                let root_within = scope_root.as_ref().is_some_and(|root| root == root_target);
                let listing = folder.clone();
                let root_host = host.clone();
                crumb_row = crumb_row
                    .child(
                        div()
                            .id("remote-crumb-root")
                            .flex_none()
                            .px(px(3.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .rounded(px(forge_ui::R_XS))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                            .active(move |d| d.bg(rgb(p.active)))
                            .child(root_label)
                            .map(|button| {
                                self.panel_button(button, false, cx, move |s, _, w, cx| {
                                    let Some(d) = s.desk() else { return };
                                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                        return;
                                    }
                                    s.interaction.crumb_menu = false;
                                    w.focus(&s.focus);
                                    s.prompt = None;
                                    if root_within {
                                        s.open_directory(root_host.clone(), root_target.into(), cx);
                                    } else {
                                        s.authorize_project_ancestor(
                                            root_host.clone(),
                                            root_target.into(),
                                            cx,
                                        );
                                    }
                                })
                            }),
                    )
                    .child(icon("chevron", crate::icons::IconSize::Marker, p.muted));
            }
            let last_idx = visible_crumbs.len() - 1;
            for (i, (label, target)) in visible_crumbs.into_iter().enumerate() {
                let current = target == path || i == last_idx;
                let within = scope_root.as_ref().is_some_and(|root| {
                    target == *root
                        || target
                            .strip_prefix(root)
                            .is_some_and(|tail| tail.starts_with('/'))
                });
                let listing = folder.clone();
                let host = host.clone();
                let target_click = target.clone();
                if i > 0 {
                    crumb_row =
                        crumb_row.child(icon("chevron", crate::icons::IconSize::Marker, p.muted));
                }
                crumb_row = crumb_row.child(
                    div()
                        .id(("remote-crumb", i))
                        .px(px(3.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .rounded(px(forge_ui::R_XS))
                        .when(current, |d| {
                            d.min_w_0()
                                .flex_shrink()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.primary))
                        })
                        .when(!current, |d| {
                            d.flex_none()
                                .cursor_pointer()
                                .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                                .active(move |d| d.bg(rgb(p.active)))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .line_height(px(16.))
                                .truncate()
                                .child(label),
                        )
                        .when(!current, |d| {
                            d.map(|button| {
                                self.panel_button(button, false, cx, move |s, _, w, cx| {
                                    let Some(d) = s.desk() else { return };
                                    if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                        return;
                                    }
                                    s.interaction.crumb_menu = false;
                                    w.focus(&s.focus);
                                    s.prompt = None;
                                    if within {
                                        s.open_directory(host.clone(), target_click.clone(), cx);
                                    } else {
                                        s.authorize_project_ancestor(
                                            host.clone(),
                                            target_click.clone(),
                                            cx,
                                        );
                                    }
                                })
                            })
                        }),
                );
            }
        }
        let mut crumb_wrap = div()
            .relative()
            .flex_none()
            .min_w_0()
            .mx_3()
            .mb(px(4.))
            .child(crumb_row);
        if menu_open {
            let mut dropdown = div()
                .id("remote-crumb-menu")
                .absolute()
                .top(px(30.))
                .left_0()
                .right_0()
                .occlude()
                .flex()
                .flex_col()
                .py_1()
                .max_h(px(220.))
                .overflow_y_scroll()
                .rounded(px(R_LG))
                .bg(rgb(p.elevated))
                .border_1()
                .border_color(rgba(p.edge))
                .shadow_md()
                .font_family(fonts::mono())
                .text_size(px(12.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                );
            // Include root entry at the top of the expanded ancestor list.
            let root_target = if path.starts_with('/') { "/" } else { "." };
            let mut entries = vec![(root_label.to_owned(), root_target.to_owned())];
            entries.extend(hidden_crumbs);
            for (idx, (label, target)) in entries.into_iter().enumerate() {
                let within = scope_root.as_ref().is_some_and(|root| {
                    target == *root
                        || target
                            .strip_prefix(root)
                            .is_some_and(|tail| tail.starts_with('/'))
                });
                let listing = folder.clone();
                let host = host.clone();
                let target_click = target.clone();
                let indent = (idx.min(5) as f32) * 8.;
                dropdown = dropdown.child(
                    div()
                        .id(("remote-crumb-hidden", idx))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .h(px(26.))
                        .mx_1()
                        .pl(px(8. + indent))
                        .pr_2()
                        .rounded(px(R_SM))
                        .cursor_pointer()
                        .text_color(rgb(p.secondary))
                        .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                        .active(move |d| d.bg(rgb(p.active)))
                        .child(icon("folder", crate::icons::IconSize::Small, p.muted))
                        .child(div().min_w_0().flex_1().truncate().child(label))
                        .map(|button| {
                            self.panel_button(button, false, cx, move |s, _, w, cx| {
                                let Some(d) = s.desk() else { return };
                                if !d.folder.as_ref().is_some_and(|f| Rc::ptr_eq(f, &listing)) {
                                    return;
                                }
                                s.interaction.crumb_menu = false;
                                w.focus(&s.focus);
                                s.prompt = None;
                                if within {
                                    s.open_directory(host.clone(), target_click.clone(), cx);
                                } else {
                                    s.authorize_project_ancestor(
                                        host.clone(),
                                        target_click.clone(),
                                        cx,
                                    );
                                }
                            })
                        }),
                );
            }
            let dismiss_backdrop = anchored()
                .snap_to_window()
                .position(point(px(0.), px(0.)))
                .child(
                    div()
                        .id("remote-crumb-backdrop")
                        .w(px(16384.))
                        .h(px(16384.))
                        .occlude()
                        .on_any_mouse_down(cx.listener(|s, _, _, cx| {
                            s.interaction.crumb_menu = false;
                            cx.stop_propagation();
                            cx.notify();
                        })),
                );
            crumb_wrap = crumb_wrap
                .child(deferred(dismiss_backdrop).with_priority(1))
                .child(deferred(dropdown).with_priority(2));
        }
        panel = panel.child(controls).child(crumb_wrap);
        let zoom = self.sidebar_zoom();
        let row_h = (TREE_ROW * zoom).round();
        let indent = TREE_INDENT * zoom;
        let text_px = (13.0 * zoom).round().max(forge_ui::TEXT_CAPTION);
        let badge_px = (18. * zoom).clamp(14., 26.);
        let owner_host = d.host.clone();
        let inline = self.prompt.as_ref().and_then(|prompt| {
            let Mode::NewRemoteEntry {
                host: target_host,
                dir,
                is_dir,
            } = &prompt.mode
            else {
                return None;
            };
            (target_host == &owner_host).then(|| InlineCreate {
                dir: dir.clone(),
                is_dir: *is_dir,
                value: prompt.value.clone(),
                marked: self.interaction.marked.clone(),
                has_slash: prompt.value.contains('/'),
                status: self.status.clone(),
            })
        });
        let inline_at_root = inline
            .as_ref()
            .is_some_and(|item| normalize_dir_key(&item.dir) == normalize_dir_key(&folder.path));
        if count == 0 {
            INLINE_SCROLL.with(|cell| {
                if cell.borrow().key.is_some() {
                    cell.borrow_mut().key = None;
                }
            });
            let mut empty = div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .flex_1()
                .flex()
                .flex_col();
            if let Some(item) = inline.as_ref() {
                let badge = if inline_at_root {
                    dir_label(&folder.path)
                } else {
                    format!("新建于 {}", dir_label(&item.dir))
                };
                empty = empty.child(self.render_inline_create_row(
                    item,
                    0,
                    0,
                    Some(badge),
                    p,
                    row_h,
                    indent,
                    zoom,
                    cx,
                ));
            }
            panel = panel.child(empty.when(inline.is_none(), |d| {
                d.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_color(rgb(p.secondary))
                        .child("没有可见文件"),
                )
            }));
        } else {
            let Some(rows) = d.tree_rows() else {
                INLINE_SCROLL.with(|cell| {
                    if cell.borrow().key.is_some() {
                        cell.borrow_mut().key = None;
                    }
                });
                if let Some(item) = inline.as_ref() {
                    let badge = if inline_at_root {
                        dir_label(&folder.path)
                    } else {
                        format!("新建于 {}", dir_label(&item.dir))
                    };
                    panel = panel
                        .child(self.render_inline_create_row(
                            item,
                            0,
                            0,
                            Some(badge),
                            p,
                            row_h,
                            indent,
                            zoom,
                            cx,
                        ))
                        .child(self.render_inline_create_helper(item, p));
                }
                return panel;
            };
            let visible = rows.len();
            let inline_parent_idx = if inline_at_root {
                None
            } else {
                inline.as_ref().and_then(|item| {
                    let target_key = normalize_dir_key(&item.dir);
                    rows.iter()
                        .position(|r| r.entry().is_dir && normalize_dir_key(&r.path()) == target_key)
                })
            };
            if let (Some(item), Some(parent_idx)) = (inline.as_ref(), inline_parent_idx) {
                let active_path = self
                    .tabs
                    .get(self.active)
                    .and_then(Tab::remote_file)
                    .filter(|a| a.host == owner_host)
                    .map(|a| a.path.as_str());
                let (child_depth, child_rails) = {
                    let parent = &rows[parent_idx];
                    child_guide_state(parent.depth, parent.rails, parent.last)
                };
                let (win_start, win_end) =
                    inline_window_bounds(rows.len(), parent_idx, MAX_INLINE_ROWS);
                let top_banner_h = if win_start > 0 { INLINE_BANNER_H } else { 0. };
                let anchor_row = parent_idx + 1 - win_start;
                let total_rows = (win_end - win_start) + 1;
                let session_key: InlineScrollKey = (
                    owner_host.clone(),
                    normalize_dir_key(&item.dir).to_owned(),
                    item.is_dir,
                    parent_idx,
                    win_start,
                );
                let fallback_vh = f32::from(
                    self.panels
                        .keyboard
                        .remote
                        .0
                        .borrow()
                        .base_handle
                        .bounds()
                        .size
                        .height,
                );
                let scroll_handle = INLINE_SCROLL.with(|cell| {
                    let mut state = cell.borrow_mut();
                    let handle = state.handle.clone();
                    if state.key.as_ref() != Some(&session_key) {
                        let own_vh = f32::from(handle.bounds().size.height);
                        let viewport_h = if own_vh > 1. { own_vh } else { fallback_vh };
                        let target_y = inline_scroll_target_y(
                            anchor_row,
                            row_h,
                            viewport_h,
                            top_banner_h,
                            total_rows,
                        );
                        handle.set_offset(point(px(0.), px(-target_y)));
                        if viewport_h > 1. {
                            state.key = Some(session_key);
                        }
                    }
                    handle
                });
                let mut list = div()
                    .id("remote-entries-inline-scroll")
                    .track_scroll(&scroll_handle)
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col();
                if win_start > 0 {
                    list = list.child(
                        div()
                            .flex_none()
                            .h(px(INLINE_BANNER_H))
                            .px_3()
                            .flex()
                            .items_center()
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .text_color(rgb(p.muted))
                            .child(format!("… 上方已折叠 {win_start} 项")),
                    );
                }
                for idx in win_start..=parent_idx {
                    list = list.child(self.render_tree_row(
                        &rows,
                        idx,
                        &owner_host,
                        active_path,
                        p,
                        row_h,
                        indent,
                        zoom,
                        text_px,
                        badge_px,
                        false,
                        idx == parent_idx,
                        cx,
                    ));
                }
                list = list.child(self.render_inline_create_row(
                    item,
                    child_depth,
                    child_rails,
                    None,
                    p,
                    row_h,
                    indent,
                    zoom,
                    cx,
                ));
                for idx in (parent_idx + 1)..win_end {
                    list = list.child(self.render_tree_row(
                        &rows,
                        idx,
                        &owner_host,
                        active_path,
                        p,
                        row_h,
                        indent,
                        zoom,
                        text_px,
                        badge_px,
                        false,
                        false,
                        cx,
                    ));
                }
                if win_end < rows.len() {
                    list = list.child(
                        div()
                            .flex_none()
                            .h(px(INLINE_BANNER_H))
                            .px_3()
                            .flex()
                            .items_center()
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .text_color(rgb(p.muted))
                            .child(format!("… 下方已折叠 {} 项", rows.len() - win_end)),
                    );
                }
                panel = panel.child(list);
            } else {
                INLINE_SCROLL.with(|cell| {
                    if cell.borrow().key.is_some() {
                        cell.borrow_mut().key = None;
                    }
                });
                if let Some(item) = inline.as_ref() {
                    let badge = if inline_at_root {
                        dir_label(&folder.path)
                    } else {
                        format!("新建于 {}", dir_label(&item.dir))
                    };
                    panel = panel.child(self.render_inline_create_row(
                        item,
                        0,
                        0,
                        Some(badge),
                        p,
                        row_h,
                        indent,
                        zoom,
                        cx,
                    ));
                }
                let key = ElementId::NamedInteger(
                    format!("remote-entries:{}", folder.path).into(),
                    d.owner().as_ptr() as usize as u64,
                );
                let keyboard = rows.clone();
                if inline.is_none() {
                    self.panel_list(visible, move |s, i, w, cx| {
                        s.open_tree_row(&keyboard, i, w.modifiers().shift, false, cx)
                    });
                }
                let highlight_keyboard = inline.is_none();
                let list_host = owner_host;
                panel = panel.child(
                    uniform_list(
                        key,
                        visible,
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            let active_path = s
                                .tabs
                                .get(s.active)
                                .and_then(Tab::remote_file)
                                .filter(|a| a.host == list_host)
                                .map(|a| a.path.as_str());
                            range
                                .map(|idx| {
                                    s.render_tree_row(
                                        &rows,
                                        idx,
                                        &list_host,
                                        active_path,
                                        p,
                                        row_h,
                                        indent,
                                        zoom,
                                        text_px,
                                        badge_px,
                                        highlight_keyboard,
                                        false,
                                        cx,
                                    )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(self.panels.keyboard.remote.clone())
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0(),
                );
            }
        }
        if let Some(item) = inline.as_ref() {
            panel = panel.child(self.render_inline_create_helper(item, p));
        }
        let intel = self
            .tabs
            .get(self.active)
            .and_then(Tab::remote_file)
            .is_some_and(|f| forge_remote_agent::intel::supported(&f.path));
        panel.child(
            div()
                .flex_none()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .pt_1()
                .pb_2()
                .when(intel, |d| {
                    d.child(self.button(
                        101,
                        "远程定义".into(),
                        "Ctrl+F12",
                        Action::RemoteIntel(true),
                        cx,
                    ))
                    .child(self.button(
                        102,
                        "远程补全".into(),
                        "Ctrl+Alt+Space",
                        Action::RemoteIntel(false),
                        cx,
                    ))
                })
                .border_t_1()
                .border_color(rgba(p.hairline))
                .child(self.button(
                    96,
                    "远程搜索".into(),
                    "Ctrl+Shift+F",
                    Action::RemoteSearch,
                    cx,
                ))
                .child(self.button(97, "文件传输".into(), "", Action::RemoteParent, cx))
                .child(self.button(
                    98,
                    "远端开发工具".into(),
                    "Ctrl+Shift+I",
                    Action::DevTools,
                    cx,
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sample(parts: &[&str]) -> Vec<Crumb> {
        let mut cur = String::new();
        parts
            .iter()
            .map(|p| {
                cur.push('/');
                cur.push_str(p);
                ((*p).to_owned(), cur.clone())
            })
            .collect()
    }

    #[test]
    fn short_path_keeps_every_segment_visible() {
        let items = sample(&["mnt", "proj", "src"]);
        let (hidden, visible) = fold_crumbs(items.clone(), "/", 260.);
        assert!(hidden.is_empty());
        assert_eq!(visible, items);
    }

    #[test]
    fn deep_path_folds_leading_ancestors_and_keeps_current_folder() {
        let items = sample(&[
            "mnt",
            "vd2_hdd30t_raid5",
            "guhuanfa",
            "X1015_NEW",
            "operation",
            "alps",
            "kernel",
            "build",
            "abi",
        ]);
        let (hidden, visible) = fold_crumbs(items.clone(), "/", 220.);
        assert!(!hidden.is_empty());
        assert_eq!(visible.last().map(|c| c.0.as_str()), Some("abi"));
        assert_eq!(hidden.len() + visible.len(), items.len());
        assert!(visible.len() >= 2);
    }

    #[test]
    fn huge_single_folder_still_stays_visible() {
        let items = sample(&["mnt", "very_long_directory_name_exceeding_sidebar_width"]);
        let (hidden, visible) = fold_crumbs(items, "/", 140.);
        assert_eq!(hidden.len(), 1);
        assert_eq!(visible.len(), 1);
        assert_eq!(
            visible[0].0,
            "very_long_directory_name_exceeding_sidebar_width"
        );
    }

    #[test]
    fn cjk_segments_use_display_width_and_fold_before_clipping_current() {
        assert!(seg_width("中文目录") > seg_width("abcd"));
        let items = sample(&["项目根目录", "驱动源码", "音频模块", "当前工作目录"]);
        let (hidden, visible) = fold_crumbs(items, "/", 210.);
        assert!(!hidden.is_empty());
        assert_eq!(visible.last().map(|c| c.0.as_str()), Some("当前工作目录"));
    }

    #[test]
    fn normalize_dir_key_handles_empty_root_and_trailing_slashes() {
        assert_eq!(normalize_dir_key(""), ".");
        assert_eq!(normalize_dir_key("."), ".");
        assert_eq!(normalize_dir_key("./"), ".");
        assert_eq!(normalize_dir_key("/"), "/");
        assert_eq!(normalize_dir_key("/srv/app/"), "/srv/app");
        assert_eq!(normalize_dir_key("./src/"), "./src");
    }

    #[test]
    fn child_guide_state_advances_depth_and_keeps_sibling_rail() {
        assert_eq!(child_guide_state(0, 0, false), (1, 0));
        assert_eq!(child_guide_state(1, 0, false), (2, 1));
        assert_eq!(child_guide_state(1, 0, true), (2, 0));
        assert_eq!(child_guide_state(GUIDE_LEVELS, 0b101, false), (GUIDE_LEVELS, 0b101));
    }

    #[test]
    fn inline_window_bounds_centers_on_anchor_when_tree_is_large() {
        assert_eq!(inline_window_bounds(50, 10, 300), (0, 50));
        assert_eq!(inline_window_bounds(1000, 500, 300), (350, 650));
        assert_eq!(inline_window_bounds(1000, 10, 300), (0, 300));
        assert_eq!(inline_window_bounds(1000, 995, 300), (700, 1000));
    }

    #[test]
    fn dir_label_formats_basename_and_roots() {
        assert_eq!(dir_label("/"), "/");
        assert_eq!(dir_label(""), ".");
        assert_eq!(dir_label("./"), ".");
        assert_eq!(dir_label("/mnt/proj/alps/"), "alps/");
        assert_eq!(dir_label("./rar_path"), "rar_path/");
    }

    #[test]
    fn inline_scroll_target_y_centers_and_clamps() {
        assert_eq!(inline_scroll_target_y(0, 26., 260., 0., 0), 0.);
        assert_eq!(inline_scroll_target_y(2, 26., 260., 0., 40), 0.);
        assert_eq!(inline_scroll_target_y(20, 26., 260., 0., 40), 403.);
        assert_eq!(inline_scroll_target_y(20, 26., 260., 22., 40), 425.);
        assert_eq!(inline_scroll_target_y(39, 26., 260., 0., 40), 780.);
        assert_eq!(inline_scroll_target_y(10, 26., 0., 22., 40), 282.);
    }
}
