use super::{RESOURCE_ENTRIES, ResourceEntry};

const CURATED_OVERVIEW_IDS: &[&str] = &[
    "lk_logo",
    "bootanimation",
    "dts",
    "defconfig",
    "lk_lcm",
    "kernel_panel",
    "touchscreen",
    "audio_hal",
    "camera_hal",
    "charger_battery",
    "preloader_partition",
    "init_rc",
    "sepolicy",
    "framework_services",
    "rro_wallpaper",
    "project_mk",
];

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn contains_with_boundary(haystack: &str, needle: &str) -> (bool, bool) {
    if needle.is_empty() {
        return (false, false);
    }
    let mut found_any = false;
    let mut start = 0;
    let needle_is_ascii = needle.is_ascii();
    while let Some(pos) = haystack[start..].find(needle) {
        found_any = true;
        let abs = start + pos;
        let end = abs + needle.len();
        if !needle_is_ascii {
            return (true, true);
        }
        let left_ok = abs == 0 || !is_word_byte(haystack.as_bytes()[abs - 1]);
        let right_ok = end == haystack.len() || !is_word_byte(haystack.as_bytes()[end]);
        if left_ok && right_ok {
            return (true, true);
        }
        let step = haystack[abs..].chars().next().map_or(1, char::len_utf8);
        start = abs + step;
    }
    (found_any, false)
}

fn score_text_field(
    raw: &str,
    token: &str,
    exact_w: u32,
    boundary_w: u32,
    substr_w: u32,
    allow_plain_sub: bool,
) -> u32 {
    let lower = raw.to_lowercase();
    if lower == token {
        return exact_w;
    }
    let (any, boundary) = contains_with_boundary(&lower, token);
    if boundary {
        boundary_w
    } else if any && allow_plain_sub {
        substr_w
    } else {
        0
    }
}

fn score_slice_best(
    items: &[&str],
    token: &str,
    exact_w: u32,
    boundary_w: u32,
    substr_w: u32,
    allow_plain_sub: bool,
) -> u32 {
    items
        .iter()
        .map(|s| score_text_field(s, token, exact_w, boundary_w, substr_w, allow_plain_sub))
        .max()
        .unwrap_or(0)
}

fn score_paths(paths: &[&str], token: &str, allow_plain_sub: bool) -> u32 {
    let mut best = 0u32;
    for path in paths {
        let s = score_text_field(path, token, 40, 30, 10, allow_plain_sub);
        if s > best {
            best = s;
        }
    }
    best
}

fn score_entry_for_token(entry: &ResourceEntry, token: &str) -> u32 {
    let allow_plain_sub = !token.is_ascii() || token.len() > 2;
    let mut score = 0u32;

    score += score_text_field(entry.title, token, 160, 75, 40, allow_plain_sub);
    score += score_text_field(entry.id, token, 140, 65, 30, allow_plain_sub);
    score += score_slice_best(entry.keywords, token, 130, 60, 30, allow_plain_sub);
    score += score_slice_best(entry.config_keys, token, 120, 55, 25, allow_plain_sub);
    score += score_text_field(entry.category, token, 90, 45, 35, allow_plain_sub);

    score += score_paths(entry.mtk_paths, token, allow_plain_sub);
    score += score_paths(entry.rk_paths, token, allow_plain_sub);
    score += score_paths(entry.aosp_paths, token, allow_plain_sub);

    if (token == "rk" || token == "rockchip")
        && entry.rk_paths.iter().any(|p| {
            let low = p.to_lowercase();
            low.contains("rockchip") || contains_with_boundary(&low, "rk").1
        })
    {
        score += 40;
    }
    if (token == "mtk" || token == "mediatek")
        && entry.mtk_paths.iter().any(|p| {
            let low = p.to_lowercase();
            low.contains("mediatek") || contains_with_boundary(&low, "mtk").1
        })
    {
        score += 40;
    }

    score
}

pub(crate) fn search_resources(query: &str) -> Vec<&'static ResourceEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        let mut overview = Vec::with_capacity(CURATED_OVERVIEW_IDS.len());
        for id in CURATED_OVERVIEW_IDS {
            if let Some(entry) = RESOURCE_ENTRIES.iter().find(|e| e.id == *id) {
                overview.push(entry);
            }
        }
        return overview;
    }

    let tokens: Vec<String> = trimmed
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }

    let mut scored: Vec<(u32, usize, &'static ResourceEntry)> = Vec::new();
    for (idx, entry) in RESOURCE_ENTRIES.iter().enumerate() {
        let mut total = 0u32;
        let mut matched = 0usize;
        for token in &tokens {
            let s = score_entry_for_token(entry, token);
            if s > 0 {
                total += s;
                matched += 1;
            }
        }
        if matched > 0 {
            if tokens.len() > 1 && matched == tokens.len() {
                total += 200;
            }
            scored.push((total, idx, entry));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, entry)| entry).collect()
}
