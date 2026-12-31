mod rules;

use rules::{ANCHORED_DIRS, DISTINCTIVE_DIRS, SEGMENT_RULES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PathHint {
    pub platform: &'static str,
    pub badge: &'static str,
    pub summary: &'static str,
}

impl PathHint {
    pub(crate) fn chip_text(self) -> String {
        format!("{} · {}", self.platform, self.badge)
    }

    pub(crate) fn tooltip_line(self) -> String {
        format!("[{}] {} — {}", self.platform, self.badge, self.summary)
    }
}

struct Rule {
    needle: &'static str,
    hint: PathHint,
}

const fn hint(platform: &'static str, badge: &'static str, summary: &'static str) -> PathHint {
    PathHint {
        platform,
        badge,
        summary,
    }
}

fn contains_segments(lower_path: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = lower_path[start..].find(needle) {
        let abs = start + pos;
        let end = abs + needle.len();
        let left_ok = abs == 0 || lower_path.as_bytes()[abs - 1] == b'/';
        let right_ok = end == lower_path.len() || lower_path.as_bytes()[end] == b'/';
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn has_android_anchor(lower_path: &str) -> bool {
    [
        "alps",
        "android",
        "aosp",
        "rockchip",
        "rk356",
        "rk357",
        "rk358",
        "rk339",
        "rk332",
        "mediatek",
        "mtk",
        "frameworks/",
        "hardware/interfaces",
        "hardware/rockchip",
        "vendor/mediatek",
        "vendor/rockchip",
        "device/rockchip",
        "device/mediatek",
        "kernel-4.",
        "kernel-5.",
        "kernel-6.",
        "out_sys",
        "out_hal",
        "out_krn",
        "rockdev",
    ]
    .iter()
    .any(|m| lower_path.contains(m))
}

fn kernel_dir_hint(lower_path: &str) -> Option<PathHint> {
    for seg in lower_path.split('/') {
        if let Some(ver) = seg.strip_prefix("kernel-")
            && ver.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            return Some(if lower_path.contains("rockchip") || lower_path.contains("rk35") || lower_path.contains("rk33") {
                hint("RK", "Linux 内核", "Rockchip 平台 Linux 内核源码（驱动、DTS、defconfig）")
            } else if lower_path.contains("mediatek") || lower_path.contains("alps") || lower_path.contains("mtk") {
                hint("MTK", "Linux 内核", "MTK 平台 Linux 内核源码（驱动、DTS、defconfig）")
            } else {
                hint("内核", "Linux 内核", "Android Linux 内核源码（驱动、DTS、defconfig）")
            });
        }
    }
    None
}

pub(crate) fn describe_path(raw: &str) -> Option<PathHint> {
    if raw.is_empty() {
        return None;
    }
    let mut lower = raw.replace('\\', "/");
    while lower.ends_with('/') && lower.len() > 1 {
        lower.pop();
    }
    lower.make_ascii_lowercase();
    for rule in SEGMENT_RULES {
        if contains_segments(&lower, rule.needle) {
            return Some(rule.hint);
        }
    }
    for rule in DISTINCTIVE_DIRS {
        if contains_segments(&lower, rule.needle) {
            return Some(rule.hint);
        }
    }
    if has_android_anchor(&lower) {
        if let Some(k) = kernel_dir_hint(&lower) {
            return Some(k);
        }
        for rule in ANCHORED_DIRS {
            if contains_segments(&lower, rule.needle) {
                return Some(rule.hint);
            }
        }
    }
    None
}

pub(crate) fn append_hint(base: String, path: &str, enabled: bool) -> String {
    if !enabled {
        return base;
    }
    match describe_path(path) {
        Some(h) => format!("{base}\n{}", h.tooltip_line()),
        None => base,
    }
}
