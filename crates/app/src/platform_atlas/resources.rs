mod display_drivers;
mod media_power;
mod system_build;

/// Safe grep prefix that skips build outputs, VCS metadata, and prebuilts
/// so searches never stall on or dump giant files like `out/.module_paths/files.db`.
pub(crate) const SAFE_GREP_TEMPLATE: &str =
    "grep -nr --exclude-dir=out --exclude-dir=out_sys --exclude-dir=.git --exclude-dir=prebuilts";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResourceEntry {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub keywords: &'static [&'static str],
    pub mtk_paths: &'static [&'static str],
    pub rk_paths: &'static [&'static str],
    pub aosp_paths: &'static [&'static str],
    pub config_keys: &'static [&'static str],
    pub search_hint: &'static str,
    pub notes: &'static str,
}

const ENTRY_GROUPS: &[&[ResourceEntry]] = &[
    display_drivers::ENTRIES,
    media_power::ENTRIES,
    system_build::ENTRIES,
];

const fn count_entries(groups: &[&[ResourceEntry]]) -> usize {
    let mut total = 0;
    let mut i = 0;
    while i < groups.len() {
        total += groups[i].len();
        i += 1;
    }
    total
}

const TOTAL_RESOURCE_ENTRIES: usize = count_entries(ENTRY_GROUPS);

const EMPTY_ENTRY: ResourceEntry = ResourceEntry {
    id: "",
    category: "",
    title: "",
    keywords: &[],
    mtk_paths: &[],
    rk_paths: &[],
    aosp_paths: &[],
    config_keys: &[],
    search_hint: "",
    notes: "",
};

const fn flatten_entries<const N: usize>(groups: &[&[ResourceEntry]]) -> [ResourceEntry; N] {
    let mut out = [EMPTY_ENTRY; N];
    let mut out_idx = 0;
    let mut g = 0;
    while g < groups.len() {
        let group = groups[g];
        let mut i = 0;
        while i < group.len() {
            out[out_idx] = group[i];
            out_idx += 1;
            i += 1;
        }
        g += 1;
    }
    out
}

const ALL_RESOURCE_ENTRIES: [ResourceEntry; TOTAL_RESOURCE_ENTRIES] =
    flatten_entries(ENTRY_GROUPS);

pub(crate) const RESOURCE_ENTRIES: &[ResourceEntry] = &ALL_RESOURCE_ENTRIES;
