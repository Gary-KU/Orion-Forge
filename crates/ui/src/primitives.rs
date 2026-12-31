//! Reusable GPUI layout & focus primitives shared across ForgeTerm panels.

use crate::metrics::R_SM;
use gpui::{Div, InteractiveElement, Styled, div, px, rgb, rgba};

/// Applies ForgeTerm's unified 2px accent focus ring matching the host control radius.
pub fn focus_ring(el: Div, radius: f32, accent: u32) -> Div {
    el.border_2().border_color(rgb(accent)).rounded(px(radius))
}

/// Fixed-size centered icon container (`size × size` px) that decouples the
/// layout/hit-target box from the inner SVG glyph size and prevents flex shrink.
///
/// Typical sizes from `DESIGN.md`: `HIT_COMPACT` (26px) for inline list actions,
/// `HIT_CONTROL` (32px) for sidebar/toolbar buttons, or the glyph size itself
/// when reserving an optical alignment slot.
pub fn icon_box_size(size: f32) -> Div {
    let side = size.max(0.);
    div()
        .flex_none()
        .w(px(side))
        .h(px(side))
        .flex()
        .items_center()
        .justify_center()
}

/// Three-part responsive modal shell: fixed header (`flex_none`), scrollable
/// middle body ([`modal_body_scroll`] with `flex_1().min_h_0()`), and fixed
/// footer (`flex_none`).
///
/// Clamps `max_h` to at least `120px` so short windows or split panes never
/// collapse the container or clip primary action buttons, and applies `.occlude()`
/// so pointer hit-testing does not bleed through to underlying panes.
/// For standard `R_XL` dialogs with drop shadow and [`crate::UiTokens`] colors,
/// prefer [`crate::modal_card`].
pub fn modal_shell(max_h: f32, bg_rgb: u32, edge_rgba: u32, radius: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .max_h(px(max_h.max(120.)))
        .overflow_hidden()
        .rounded(px(radius))
        .bg(rgb(bg_rgb))
        .border_1()
        .border_color(rgba(edge_rgba))
        .occlude()
}

/// Scrollable middle body container for `modal_shell`.
pub fn modal_body_scroll() -> Div {
    div().flex_1().min_h_0().overflow_hidden()
}

/// High-contrast semantic destructive action button styling (uses theme error color).
pub fn danger_button_style(el: Div, error_rgb: u32, text_rgb: u32) -> Div {
    el.rounded(px(R_SM))
        .bg(rgb(error_rgb))
        .text_color(rgb(text_rgb))
}
