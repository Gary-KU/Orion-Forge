//! Unified spacing, corner-radius, and typography scale tokens (4px base grid).

/// Corner radius scale (matches DESIGN.md + R_XS for micro badges/keycaps).
pub const R_XS: f32 = 4.;
pub const R_SM: f32 = 6.;
pub const R_MD: f32 = 10.;
pub const R_LG: f32 = 14.;
pub const R_XL: f32 = 20.;

/// 4px base spacing scale (Fluent 2 / Material 3 / Carbon compatible).
pub const SPACE_1: f32 = 4.;
pub const SPACE_2: f32 = 8.;
pub const SPACE_3: f32 = 12.;
pub const SPACE_4: f32 = 16.;
pub const SPACE_6: f32 = 24.;
pub const SPACE_8: f32 = 32.;

/// Semantic UI typography scale (enforces >= 11px floor for desktop readability).
pub const TEXT_CAPTION: f32 = 11.;
pub const TEXT_META: f32 = 12.;
pub const TEXT_BODY: f32 = 13.;
pub const TEXT_FIELD: f32 = 15.;
pub const TEXT_HEADING: f32 = 16.;
pub const TEXT_TITLE: f32 = 18.;

/// Minimum comfortable desktop hit target dimensions.
pub const HIT_COMPACT: f32 = 26.;
pub const HIT_CONTROL: f32 = 32.;
