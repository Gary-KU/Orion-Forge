//! Calm, non-intrusive LSP overlays for the active code pane: diagnostic count
//! lookup for status cues and a floating hover card with pin/close controls.
use super::*;
use crate::icons::{IconSize, icon};

const HOVER_MAX_DOC_LINES: usize = 8;
const HOVER_MAX_WIDTH: f32 = 520.;

impl Workspace {
    /// Returns `(errors, warnings)` for the active tab, or `(0, 0)` when none are tracked.
    pub(super) fn active_diagnostic_counts(&self) -> (usize, usize) {
        self.interaction
            .diagnostics
            .get(&self.active)
            .map_or((0, 0), |d| d.counts())
    }

    /// Renders the floating LSP hover card anchored calmly inside the active code pane,
    /// avoiding minimap and cursor overlap, with compact pin/close controls.
    pub(super) fn lsp_hover_overlay(
        &self,
        active_bounds: Bounds<Pixels>,
        room: f32,
        height: f32,
        minimap_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.prompt.is_some() || self.picker.is_some() || self.hub_open() {
            return None;
        }
        let Some(Content::Code(ed)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return None;
        };
        let card = self.interaction.hover.card.as_ref()?;
        let p = self.theme.palette();

        let (doc_row, _) = ed.doc.cursor();
        let (top_vis, _) = ed.top_visual();
        let cursor_vis = if ed.folding.state.is_empty() {
            doc_row
        } else {
            ed.folding.state.doc_to_visual(doc_row).unwrap_or(doc_row)
        };
        let cursor_near_top = cursor_vis >= top_vis && cursor_vis - top_vis < 8;

        let top = f32::from(active_bounds.origin.y) + 12.;
        let pane_bottom_gap = (height - f32::from(active_bounds.bottom())).max(0.);
        let bottom = pane_bottom_gap + 12.;
        let pane_right_gap = (room - f32::from(active_bounds.right())).max(0.);
        let inset = if minimap_width > 0. {
            minimap_width + 16.
        } else {
            16.
        };
        let right = pane_right_gap + inset;
        let pane_w = f32::from(active_bounds.size.width);
        let max_w = (pane_w - inset - 16.).clamp(0., HOVER_MAX_WIDTH);
        if max_w <= 0. {
            return None;
        }

        let pinned = card.pinned;
        let doc = card.compact_doc(HOVER_MAX_DOC_LINES);
        let controls = div()
            .w_full()
            .h(px(22.))
            .px(px(6.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .rounded(px(R_SM))
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgba(p.hairline))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(forge_ui::TEXT_CAPTION))
                    .line_height(px(14.))
                    .text_color(rgb(p.secondary))
                    .child(
                        div()
                            .flex_none()
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(if pinned { p.accent } else { p.muted })),
                    )
                    .child("悬停信息"),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .id("hover-pin")
                            .h(px(18.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .rounded(px(R_XS))
                            .cursor_pointer()
                            .text_size(px(forge_ui::TEXT_CAPTION))
                            .line_height(px(14.))
                            .when(pinned, |d| {
                                d.bg(rgba(p.soft))
                                    .text_color(rgb(p.accent))
                                    .font_weight(FontWeight::MEDIUM)
                            })
                            .when(!pinned, |d| d.text_color(rgb(p.secondary)))
                            .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.primary)))
                            .child(if pinned { "取消固定" } else { "固定" })
                            .on_click(cx.listener(|s, _, w, cx| {
                                cx.stop_propagation();
                                w.focus(&s.focus);
                                s.toggle_hover_pin(cx);
                            })),
                    )
                    .child(
                        div()
                            .id("hover-close")
                            .w(px(18.))
                            .h(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(R_XS))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .child(icon("close", IconSize::Marker, p.secondary))
                            .on_click(cx.listener(|s, _, w, cx| {
                                cx.stop_propagation();
                                w.focus(&s.focus);
                                s.dismiss_hover(cx);
                            })),
                    ),
            );

        let body = lsp_widgets::hover_card(
            p,
            card.signature.as_deref(),
            card.macro_value.as_deref(),
            &doc,
            pinned,
        )
        .max_w_full();

        Some(
            div()
                .absolute()
                .when(cursor_near_top, |d| d.bottom(px(bottom)))
                .when(!cursor_near_top, |d| d.top(px(top)))
                .right(px(right))
                .max_w(px(max_w))
                .occlude()
                .flex()
                .flex_col()
                .gap(px(4.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .child(controls)
                .child(body),
        )
    }
}
