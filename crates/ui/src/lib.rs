//! ForgeTerm shared Design System & UI Primitives (`forge-ui`).
//!
//! This crate isolates cross-cutting visual tokens, WCAG contrast guards,
//! file-type badge palettes, and reusable GPUI layout primitives so multiple
//! developers and UI review agents can work on feature panels in parallel
//! without diverging on radii, spacing, contrast, or focus rings.

#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod file_icons;
pub mod metrics;
pub mod primitives;
pub mod tokens;

pub use metrics::{
    R_LG, R_MD, R_SM, R_XL, R_XS, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_6, SPACE_8, TEXT_BODY,
    TEXT_CAPTION, TEXT_FIELD, TEXT_HEADING, TEXT_META, TEXT_TITLE,
};
pub use primitives::{danger_button_style, focus_ring, modal_body_scroll, modal_shell};
pub use tokens::{CLOSE_ICON_ON_DANGER, contrast_ratio, is_light_rgb, relative_luminance};
