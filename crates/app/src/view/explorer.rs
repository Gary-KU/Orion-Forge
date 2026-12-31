//! A directory is installed only after the SFTP worker has validated it.
//! Each visible row captures the same immutable listing and a row index.
use super::*;
use crate::{
    bridge::{GUIDE_LEVELS, TreeRow},
    icons::icon,
};

mod breadcrumbs;
mod footer;
mod guides;
mod header;
mod inline_create;
mod row;
#[cfg(test)]
mod tests;

pub(crate) use guides::Tip;

const TOOLBAR_BTN: f32 = forge_ui::metrics::HIT_COMPACT;
const ROW_ACTION_BTN: f32 = 20.;
const TREE_ROW: f32 = 26.;
const TREE_INDENT: f32 = 14.;
const TREE_PAD: f32 = 10.;
const MAX_INLINE_ROWS: usize = 300;
const INLINE_BANNER_H: f32 = 22.;

impl Workspace {
    pub(super) fn sidebar_zoom(&self) -> f32 {
        let base = f32::from(appearance::Face::for_pane(true).size).max(1.);
        (f32::from(self.prefs.ty.editor.size) / base).clamp(0.75, 1.85)
    }

    pub(super) fn explorer(&self, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let Some(d) = self.desk() else { return div() };
        let in_shell = self.desk_index() == Some(self.active);
        let peer = self.peer_index();
        let host_bar = self.explorer_host_bar(d, p, cx);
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
            return self.explorer_empty_folder(panel, peer, in_shell, p, cx);
        };
        let action_row = self.explorer_action_row(peer, in_shell, p, cx);
        panel = panel.child(action_row);
        let display = folder
            .path
            .strip_prefix('.')
            .map_or_else(|| folder.path.clone(), |tail| format!("~{tail}"));
        let count = folder.entries.len();
        let controls = self.explorer_toolbar(d, &folder, &display, p, cx);
        let crumb_wrap = self.explorer_breadcrumbs(d, &folder, &display, p, cx);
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
            (target_host == &owner_host).then(|| inline_create::InlineCreate {
                dir: dir.clone(),
                is_dir: *is_dir,
                value: prompt.value.clone(),
                marked: self.interaction.marked.clone(),
                has_slash: prompt.value.contains('/'),
                status: self.status.clone(),
            })
        });
        let inline_at_root = inline.as_ref().is_some_and(|item| {
            inline_create::normalize_dir_key(&item.dir)
                == inline_create::normalize_dir_key(&folder.path)
        });
        if count == 0 {
            inline_create::reset_inline_scroll();
            let mut empty = div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .flex_1()
                .flex()
                .flex_col();
            if let Some(item) = inline.as_ref() {
                let badge = if inline_at_root {
                    inline_create::dir_label(&folder.path)
                } else {
                    format!("新建于 {}", inline_create::dir_label(&item.dir))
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
                inline_create::reset_inline_scroll();
                if let Some(item) = inline.as_ref() {
                    let badge = if inline_at_root {
                        inline_create::dir_label(&folder.path)
                    } else {
                        format!("新建于 {}", inline_create::dir_label(&item.dir))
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
                    let target_key = inline_create::normalize_dir_key(&item.dir);
                    rows.iter().position(|r| {
                        r.entry().is_dir && inline_create::normalize_dir_key(&r.path()) == target_key
                    })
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
                    guides::child_guide_state(parent.depth, parent.rails, parent.last)
                };
                let (win_start, win_end) =
                    inline_create::inline_window_bounds(rows.len(), parent_idx, MAX_INLINE_ROWS);
                let top_banner_h = if win_start > 0 { INLINE_BANNER_H } else { 0. };
                let anchor_row = parent_idx + 1 - win_start;
                let total_rows = (win_end - win_start) + 1;
                let session_key: inline_create::InlineScrollKey = (
                    owner_host.clone(),
                    inline_create::normalize_dir_key(&item.dir).to_owned(),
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
                let scroll_handle = inline_create::sync_inline_scroll(
                    session_key,
                    anchor_row,
                    row_h,
                    fallback_vh,
                    top_banner_h,
                    total_rows,
                );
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
                inline_create::reset_inline_scroll();
                if let Some(item) = inline.as_ref() {
                    let badge = if inline_at_root {
                        inline_create::dir_label(&folder.path)
                    } else {
                        format!("新建于 {}", inline_create::dir_label(&item.dir))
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
        panel.child(self.explorer_footer(p, cx))
    }
}
