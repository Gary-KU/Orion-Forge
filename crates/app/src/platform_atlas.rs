//! Optional, zero-allocation path-layer hints for AOSP, MediaTek (MTK), and
//! Rockchip (RK) trees. Disabled by default so veteran engineers see zero noise.

mod layers;
mod resources;
mod search;

#[cfg(test)]
mod tests;

pub(crate) use layers::{PathHint, append_hint, describe_path};
pub(crate) use resources::{RESOURCE_ENTRIES, ResourceEntry, SAFE_GREP_TEMPLATE};
pub(crate) use search::search_resources;
