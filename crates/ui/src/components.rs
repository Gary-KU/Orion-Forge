//! Shared GPUI component constructors for ForgeTerm panels, modals, and chrome.
//!
//! All components here are pure, stateless builders parameterized by
//! [`UiTokens`] so visual updates to buttons, modals, keycaps, toggles,
//! tooltips, empty states, and status badges happen in a single place.

use crate::metrics::{
    R_SM, R_XL, R_XS, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_6, TEXT_BODY, TEXT_CAPTION,
    TEXT_META,
};
use crate::primitives::modal_shell;
use crate::tokens::UiTokens;
use gpui::{
    Div, FontWeight, InteractiveElement, ParentElement, SharedString, Styled, div, px, rgb, rgba,
};

/// Full-bleed modal backdrop overlay that occludes pointer events behind the
/// dialog and centers its child card.
///
/// Pass a scrim value produced by [`UiTokens::modal_scrim`],
/// [`UiTokens::modal_scrim_scaled`], or [`UiTokens::modal_scrim_weighted`].
pub fn modal_backdrop(scrim_rgba: u32) -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(scrim_rgba))
}

/// Elevated modal dialog container built on [`modal_shell`] with `R_XL` corner
/// radius, large drop shadow, and primary foreground ink.
///
/// Compose with a fixed header (`flex_none`), [`crate::modal_body_scroll`]
/// middle region, and fixed footer (`flex_none`).
pub fn modal_card(width: f32, max_h: f32, tokens: UiTokens) -> Div {
    modal_shell(max_h, tokens.elevated, tokens.edge, R_XL)
        .w(px(width.max(0.)))
        .shadow_lg()
        .text_color(rgb(tokens.primary))
}

/// High-contrast filled primary CTA button (`28px` height, `R_SM` corner radius).
///
/// Chain `.id(...)`, `.hover(...)`, and `.on_click(...)` in the calling view.
pub fn primary_button(label: impl Into<SharedString>, tokens: UiTokens) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(SPACE_3))
        .rounded(px(R_SM))
        .bg(rgb(tokens.primary))
        .text_color(rgb(tokens.canvas))
        .text_size(px(TEXT_META))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .cursor_pointer()
        .child(label)
}

/// Bordered secondary surface button (`28px` height, `R_SM` corner radius).
///
/// Chain `.id(...)`, `.hover(...)`, and `.on_click(...)` in the calling view.
pub fn secondary_button(label: impl Into<SharedString>, tokens: UiTokens) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(R_SM))
        .border_1()
        .border_color(rgba(tokens.edge))
        .bg(rgb(tokens.surface))
        .text_color(rgb(tokens.secondary))
        .text_size(px(TEXT_META))
        .whitespace_nowrap()
        .cursor_pointer()
        .child(label)
}

/// Monospace keyboard shortcut badge honoring the `TEXT_CAPTION` (`11px`)
/// typography floor and `R_XS` (`4px`) minimum corner radius.
pub fn keycap(
    text: impl Into<SharedString>,
    mono_family: impl Into<SharedString>,
    tokens: UiTokens,
) -> Div {
    let text: SharedString = text.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(R_XS))
        .bg(rgb(tokens.canvas))
        .border_1()
        .border_color(rgba(tokens.edge))
        .font_family(mono_family)
        .text_size(px(TEXT_CAPTION))
        .line_height(px(16.))
        .text_color(rgb(tokens.secondary))
        .whitespace_nowrap()
        .child(text)
}

/// Binary toggle switch track (`34 × 20px`) containing a `14px` circular knob
/// aligned right when enabled and left when disabled.
///
/// Disabled state pairs `tokens.active` with a `1px` `tokens.edge` border so
/// the control boundary remains WCAG 1.4.11 compliant on both light and dark
/// themes.
pub fn toggle_track(enabled: bool, tokens: UiTokens) -> Div {
    let track = div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(34.))
        .h(px(20.))
        .rounded_full()
        .p(px(2.))
        .border_1();
    let track = if enabled {
        track
            .justify_end()
            .bg(rgb(tokens.accent))
            .border_color(rgb(tokens.accent))
    } else {
        track
            .justify_start()
            .bg(rgb(tokens.active))
            .border_color(rgba(tokens.edge))
    };
    let knob_color = if enabled {
        tokens.canvas
    } else {
        tokens.secondary
    };
    track.child(
        div()
            .flex_none()
            .size(px(14.))
            .rounded_full()
            .bg(rgb(knob_color)),
    )
}

/// Floating tooltip container with `elevated` fill, `edge` border, medium
/// shadow, and `TEXT_CAPTION` (`11px`) primary foreground ink.
pub fn tooltip_shell(tokens: UiTokens, max_w: f32) -> Div {
    div()
        .max_w(px(max_w.max(0.)))
        .px(px(SPACE_2))
        .py(px(SPACE_1))
        .rounded(px(R_SM))
        .bg(rgb(tokens.elevated))
        .border_1()
        .border_color(rgba(tokens.edge))
        .shadow_md()
        .text_size(px(TEXT_CAPTION))
        .text_color(rgb(tokens.primary))
}

/// Centered vertical empty-state block with a `TEXT_BODY` primary title and
/// optional `TEXT_META` secondary hint.
pub fn empty_state(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    tokens: UiTokens,
) -> Div {
    let title: SharedString = title.into();
    let hint: SharedString = hint.into();
    let container = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_center()
        .py(px(SPACE_6))
        .px(px(SPACE_4))
        .gap(px(SPACE_1))
        .child(
            div()
                .text_size(px(TEXT_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(tokens.primary))
                .child(title),
        );
    if hint.as_str().is_empty() {
        container
    } else {
        container.child(
            div()
                .text_size(px(TEXT_META))
                .text_color(rgb(tokens.secondary))
                .child(hint),
        )
    }
}

/// Compact semantic status pill honoring the `R_XS` (`4px`) corner radius
/// floor and `TEXT_CAPTION` (`11px`) typography floor.
pub fn status_badge(
    text: impl Into<SharedString>,
    fg_rgb: u32,
    bg_rgba: u32,
    border_rgba: u32,
) -> Div {
    let text: SharedString = text.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(R_XS))
        .bg(rgba(bg_rgba))
        .border_1()
        .border_color(rgba(border_rgba))
        .text_size(px(TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg_rgb))
        .whitespace_nowrap()
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TOKENS: UiTokens = UiTokens {
        canvas: 0x181818,
        surface: 0x1f1f1f,
        elevated: 0x252526,
        hover: 0x2a2d2e,
        active: 0x34373c,
        primary: 0xd8dde6,
        secondary: 0x9ca2a8,
        muted: 0x7b828c,
        accent: 0x6ab0f3,
        soft: 0x6ab0f324,
        edge: 0xffffff22,
        hairline: 0xffffff14,
        ok: 0x8eb898,
        warn: 0xe4ba72,
        error: 0xea8981,
    };

    #[test]
    fn shared_components_construct_without_window() {
        let _ = modal_backdrop(SAMPLE_TOKENS.modal_scrim());
        let _ = modal_card(480., 520., SAMPLE_TOKENS);
        let _ = primary_button("Save", SAMPLE_TOKENS);
        let _ = primary_button(String::from("Apply"), SAMPLE_TOKENS);
        let _ = secondary_button("Cancel", SAMPLE_TOKENS);
        let _ = keycap("Ctrl+K", "JetBrains Mono", SAMPLE_TOKENS);
        let _ = toggle_track(true, SAMPLE_TOKENS);
        let _ = toggle_track(false, SAMPLE_TOKENS);
        let _ = tooltip_shell(SAMPLE_TOKENS, 320.);
        let _ = empty_state("No matches", "Try another query", SAMPLE_TOKENS);
        let _ = empty_state("Empty", "", SAMPLE_TOKENS);
        let _ = status_badge(
            "SSH",
            SAMPLE_TOKENS.accent,
            SAMPLE_TOKENS.soft,
            SAMPLE_TOKENS.edge,
        );
    }
}
