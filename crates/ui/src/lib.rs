//! ForgeTerm shared Design System & GPUI Component Library (`forge-ui`).
//!
//! This crate isolates cross-cutting visual tokens, WCAG contrast guards,
//! file-type badge palettes, layout/focus primitives, and shared stateless GPUI
//! components so feature panels stay visually consistent and future UI
//! updates happen in one place.

#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod components;
pub mod file_icons;
pub mod metrics;
pub mod primitives;
pub mod tokens;

pub use components::{
    empty_state, keycap, modal_backdrop, modal_card, primary_button, secondary_button,
    status_badge, toggle_track, tooltip_shell,
};
pub use metrics::{
    HIT_COMPACT, HIT_CONTROL, R_LG, R_MD, R_SM, R_XL, R_XS, SPACE_1, SPACE_2, SPACE_3, SPACE_4,
    SPACE_6, SPACE_8, TEXT_BODY, TEXT_CAPTION, TEXT_FIELD, TEXT_HEADING, TEXT_META, TEXT_TITLE,
};
pub use primitives::{
    danger_button_style, focus_ring, icon_box_size, modal_body_scroll, modal_shell,
};
pub use tokens::{
    CLOSE_ICON_ON_DANGER, UiTokens, contrast_ratio, is_light_rgb, relative_luminance,
};
