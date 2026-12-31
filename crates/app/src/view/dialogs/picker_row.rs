//! Individual picker row rendering, leaf/parent path splitting, and selection indicator.
use super::*;

fn picker_primary_content(
    p: &picker::Picker,
    i: usize,
    name: String,
    selected: bool,
    skin: Palette,
) -> Div {
    let trust = matches!(
        &p.items,
        picker::Choices::Trust(_) | picker::Choices::Launch(_)
    );
    if trust {
        return div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_normal()
            .text_size(px(forge_ui::TEXT_META))
            .line_height(px(15.))
            .text_color(rgb(skin.primary))
            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
            .child(name);
    }
    let split: Option<(String, Option<String>)> = match &p.items {
        picker::Choices::Definitions(_) => {
            let (leaf, parent) = crate::quick::split_leaf_parent(&name);
            Some((leaf.to_owned(), parent.map(str::to_owned)))
        }
        picker::Choices::RemoteHits(results) => results.report.hits.get(i).map(|hit| {
            let (leaf, parent) = crate::quick::split_leaf_parent(&hit.path);
            let primary = format!("{leaf}:{}", hit.line);
            let secondary = match parent {
                Some(dir) if !hit.preview.is_empty() => {
                    format!("{dir}  ·  {}", hit.preview)
                }
                Some(dir) => dir.to_owned(),
                None => hit.preview.clone(),
            };
            (primary, (!secondary.is_empty()).then_some(secondary))
        }),
        picker::Choices::Symbols(results) => results.hits.items.get(i).map(|hit| {
            let (leaf, parent) = crate::quick::split_leaf_parent(&hit.path);
            let primary = if results.hits.source != forge_remote_agent::index::Provider::Ctags
                && !hit.signature.is_empty()
            {
                hit.signature.clone()
            } else {
                hit.name.clone()
            };
            let location = match parent {
                Some(dir) => format!("{leaf}:{}  ·  {dir}", hit.line),
                None => format!("{leaf}:{}", hit.line),
            };
            (primary, Some(location))
        }),
        _ => None,
    };
    if let Some((leaf, parent)) = split {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .overflow_hidden()
            .child(
                div()
                    .min_w_0()
                    .when(parent.is_some(), |d| d.max_w(relative(0.62)))
                    .when(parent.is_none(), |d| d.flex_1())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(rgb(skin.primary))
                    .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(leaf),
            )
            .when_some(parent, |d, dir| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(forge_ui::TEXT_META))
                        .text_color(rgb(skin.secondary))
                        .child(dir),
                )
            })
    } else {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(rgb(skin.primary))
            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
            .child(name)
    }
}

impl Workspace {
    pub(super) fn picker_row(
        &self,
        p: &picker::Picker,
        i: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let skin = self.theme.palette();
        let is_transfers = matches!(&p.items, picker::Choices::Transfers(_));
        let selected = p.selected == i;
        let editable = matches!(
            &p.items,
            picker::Choices::Files { entries, .. } if i > 0 && !entries[i - 1].is_dir
        );
        let cancel_id = match &p.items {
            picker::Choices::Transfers(rows) => {
                rows.get(i).filter(|r| r.state == "等待中").map(|r| r.id)
            }
            _ => None,
        };
        let (name, raw_detail) = p.label(i);
        let detail = match &p.items {
            picker::Choices::Files { entries, .. } if i > 0 => {
                if let Some(item) = entries.get(i - 1) {
                    if item.is_dir {
                        "打开".into()
                    } else {
                        format!("{}  ↓", crate::transfer::format_bytes(item.size))
                    }
                } else {
                    raw_detail
                }
            }
            _ => raw_detail,
        };
        let detail_color = match &p.items {
            picker::Choices::Transfers(rows) => rows
                .get(i)
                .map_or(skin.secondary, |r| crate::transfer::state_color(r.state, skin)),
            _ => skin.accent,
        };
        let primary_content = picker_primary_content(p, i, name, selected, skin);
        div()
            .id(("choice", i))
            .flex_none()
            .h(px(32.))
            .px_2()
            .flex()
            .gap_2()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .rounded(px(R_SM))
            .border_1()
            .when(selected, |d| {
                d.bg(rgba(skin.soft))
                    .border_color(rgba((skin.accent << 8) | 0x99))
            })
            .when(!selected, |d| {
                d.bg(rgb(skin.elevated))
                    .border_color(rgba(0))
                    .hover(move |s| s.bg(rgb(skin.hover)))
            })
            .child(
                div()
                    .flex_none()
                    .w(px(3.))
                    .h(px(16.))
                    .rounded_full()
                    .bg(if selected {
                        rgb(skin.accent)
                    } else {
                        rgba(0)
                    }),
            )
            .child(primary_content)
            .when(editable, |d| {
                d.child(
                    div()
                        .id(("edit-file", i))
                        .rounded(px(R_SM))
                        .px_2()
                        .flex_none()
                        .text_color(rgb(skin.secondary))
                        .hover(|s| s.bg(rgb(skin.active)))
                        .child("编辑")
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus);
                            s.edit_remote(i, cx);
                            cx.notify();
                        })),
                )
            })
            .when_some(cancel_id, |d, id| {
                d.child(
                    div()
                        .id(("cancel-transfer", i))
                        .rounded(px(R_SM))
                        .px_2()
                        .flex_none()
                        .text_color(rgb(skin.secondary))
                        .hover(|s| s.bg(rgb(skin.active)))
                        .child("取消")
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            w.focus(&s.focus);
                            s.cancel_waiting(id);
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_color(rgb(detail_color))
                    .text_size(px(forge_ui::TEXT_CAPTION))
                    .when(is_transfers, |d| {
                        d.child(div().size(px(6.)).rounded_full().bg(rgb(detail_color)))
                    })
                    .child(detail),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                w.focus(&s.focus);
                s.pick(i, cx);
            }))
    }
}
