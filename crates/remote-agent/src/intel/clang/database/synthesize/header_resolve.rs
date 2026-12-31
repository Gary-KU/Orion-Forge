use super::header_scan::extract_angle_includes;
use super::super::{
    INCLUDE_SCAN_BUDGET, INCLUDE_SCAN_MAX_DIRS, INCLUDE_SCAN_MAX_ENTRIES_PER_DIR,
    flags::include_cached,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

fn header_in_includes(includes: &[String], header: &str) -> bool {
    includes
        .iter()
        .any(|inc| Path::new(inc).join(header).is_file())
}

fn try_add_header_root(
    root: &Path,
    cand_dir: &Path,
    header: &str,
    inc_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    seen_includes: &mut HashSet<String>,
    includes: &mut Vec<String>,
) -> bool {
    if !cand_dir.join(header).is_file() {
        return false;
    }
    if let Some(resolved) = include_cached(root, cand_dir, ".", false, inc_cache) {
        if seen_includes.insert(resolved.clone()) {
            includes.push(resolved);
        }
        return true;
    }
    false
}

fn collect_child_include_dirs(
    parent: &Path,
    started: Instant,
    visited_dirs: &mut usize,
    out: &mut Vec<PathBuf>,
) {
    if *visited_dirs >= INCLUDE_SCAN_MAX_DIRS || started.elapsed() >= INCLUDE_SCAN_BUDGET {
        return;
    }
    if !parent
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_dir())
    {
        return;
    }
    *visited_dirs += 1;
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten().take(INCLUDE_SCAN_MAX_ENTRIES_PER_DIR) {
        if started.elapsed() >= INCLUDE_SCAN_BUDGET {
            break;
        }
        let path = entry.path();
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_dir())
        {
            continue;
        }
        for sub in ["include", "inc"] {
            let inc_dir = path.join(sub);
            if inc_dir
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
            {
                out.push(inc_dir);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn probe_soong_gen_tree(
    root: &Path,
    start: &Path,
    header: &str,
    max_depth: usize,
    started: Instant,
    visited_dirs: &mut usize,
    inc_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    seen_includes: &mut HashSet<String>,
    includes: &mut Vec<String>,
) -> bool {
    if *visited_dirs >= INCLUDE_SCAN_MAX_DIRS || started.elapsed() >= INCLUDE_SCAN_BUDGET {
        return false;
    }
    if !start
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_dir())
    {
        return false;
    }
    let mut queue = VecDeque::new();
    queue.push_back((start.to_path_buf(), 0usize));
    while let Some((dir, depth)) = queue.pop_front() {
        if *visited_dirs >= INCLUDE_SCAN_MAX_DIRS || started.elapsed() >= INCLUDE_SCAN_BUDGET {
            break;
        }
        for sub in ["gen/include", "gen"] {
            let cand = dir.join(sub);
            if try_add_header_root(root, &cand, header, inc_cache, seen_includes, includes) {
                return true;
            }
        }
        if depth >= max_depth {
            continue;
        }
        *visited_dirs += 1;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten().take(INCLUDE_SCAN_MAX_ENTRIES_PER_DIR) {
            if started.elapsed() >= INCLUDE_SCAN_BUDGET {
                break;
            }
            let name = entry.file_name();
            if let Some(name_str) = name.to_str()
                && matches!(name_str, "gen" | "obj" | "meta_lic" | ".git")
            {
                continue;
            }
            let child = entry.path();
            if child
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
            {
                queue.push_back((child, depth + 1));
            }
        }
    }
    false
}

pub(super) fn resolve_missing_angle_includes(
    root: &Path,
    aosp_base: &Path,
    file: &Path,
    inc_cache: &mut HashMap<PathBuf, Option<PathBuf>>,
    seen_includes: &mut HashSet<String>,
    includes: &mut Vec<String>,
) {
    let headers = extract_angle_includes(file);
    if headers.is_empty() {
        return;
    }
    let started = Instant::now();
    let mut visited_dirs = 0usize;
    let mut parent_inc_dirs: Option<Vec<PathBuf>> = None;

    for header in &headers {
        if started.elapsed() >= INCLUDE_SCAN_BUDGET {
            break;
        }
        if header_in_includes(includes, header) {
            continue;
        }

        let mut resolved = false;
        let segs: Vec<&str> = header.split('/').collect();
        if segs.len() >= 2 {
            let first = segs[0];
            let direct_candidates = [
                aosp_base.join(first).join("include"),
                aosp_base.join("system").join(first).join("include"),
                aosp_base
                    .join("system")
                    .join(format!("lib{first}"))
                    .join("include"),
                aosp_base
                    .join("system/core")
                    .join(format!("lib{first}"))
                    .join("include"),
                aosp_base
                    .join("frameworks/native/libs")
                    .join(first)
                    .join("include"),
                aosp_base
                    .join("hardware")
                    .join(format!("lib{first}"))
                    .join("include"),
                aosp_base.join("external").join(first).join("include"),
                aosp_base.join("vendor").join(first).join("include"),
                aosp_base.to_path_buf(),
            ];
            for cand in &direct_candidates {
                if try_add_header_root(root, cand, header, inc_cache, seen_includes, includes) {
                    resolved = true;
                    break;
                }
            }
            if !resolved && aosp_base != root {
                let root_cand = root.join(first).join("include");
                if try_add_header_root(root, &root_cand, header, inc_cache, seen_includes, includes)
                {
                    resolved = true;
                }
            }
        }
        if resolved || started.elapsed() >= INCLUDE_SCAN_BUDGET {
            continue;
        }

        let inc_dirs = parent_inc_dirs.get_or_insert_with(|| {
            let mut dirs = Vec::new();
            let mut scanned_containers = HashSet::new();
            if let Some(mut cur) = file.parent() {
                while cur.starts_with(aosp_base) {
                    if let Some(name) = cur.file_name().and_then(|n| n.to_str())
                        && matches!(
                            name,
                            "hardware" | "hal" | "libs" | "external" | "proprietary" | "interfaces"
                        )
                        && scanned_containers.insert(cur.to_path_buf())
                    {
                        collect_child_include_dirs(cur, started, &mut visited_dirs, &mut dirs);
                    }
                    if cur == aosp_base {
                        break;
                    }
                    let Some(next) = cur.parent() else {
                        break;
                    };
                    cur = next;
                }
            }
            for rel in [
                "vendor/mediatek/proprietary/hardware",
                "vendor/mediatek/proprietary/external",
                "vendor/mediatek/proprietary/frameworks",
                "vendor/mediatek/proprietary/system",
                "proprietary/hardware",
                "proprietary/external",
                "proprietary/frameworks",
                "proprietary/system",
                "hardware",
                "system",
                "frameworks/native/libs",
            ] {
                let container = aosp_base.join(rel);
                if scanned_containers.insert(container.clone()) {
                    collect_child_include_dirs(&container, started, &mut visited_dirs, &mut dirs);
                }
            }
            dirs
        });
        for cand in inc_dirs.iter() {
            if started.elapsed() >= INCLUDE_SCAN_BUDGET {
                break;
            }
            if try_add_header_root(root, cand, header, inc_cache, seen_includes, includes) {
                resolved = true;
                break;
            }
        }
        if resolved || started.elapsed() >= INCLUDE_SCAN_BUDGET {
            continue;
        }

        let dir_segs: &[&str] = if segs.len() >= 2 {
            &segs[..segs.len() - 1]
        } else {
            &[]
        };
        for out_name in ["out", "out_vnd", "out_sys", "out_hal", "out_krn"] {
            if started.elapsed() >= INCLUDE_SCAN_BUDGET || visited_dirs >= INCLUDE_SCAN_MAX_DIRS {
                break;
            }
            let inter = aosp_base.join(out_name).join("soong/.intermediates");
            if !inter
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
            {
                continue;
            }
            let mut targets: Vec<(PathBuf, usize)> = Vec::new();
            if dir_segs.len() >= 4 && dir_segs[0] == "android" && dir_segs[1] == "hardware" {
                targets.push((
                    inter
                        .join("hardware/interfaces")
                        .join(dir_segs[2])
                        .join(dir_segs[3]),
                    2,
                ));
            }
            if dir_segs.len() >= 4
                && dir_segs[0] == "aidl"
                && dir_segs[1] == "android"
                && dir_segs[2] == "hardware"
            {
                targets.push((
                    inter
                        .join("hardware/interfaces")
                        .join(dir_segs[3])
                        .join("aidl"),
                    2,
                ));
            }
            if dir_segs.len() >= 4 && dir_segs[0] == "aidl" {
                targets.push((
                    inter.join(dir_segs[1]).join(dir_segs[2]).join(dir_segs[3]),
                    2,
                ));
            }
            if dir_segs.len() >= 5 && dir_segs[0] == "vendor" && dir_segs[2] == "hardware" {
                let oem = dir_segs[1];
                let name = dir_segs[3];
                let ver = dir_segs[4];
                for mid in [
                    "proprietary/interfaces",
                    "hardware/interfaces",
                    "interfaces",
                ] {
                    targets.push((
                        inter
                            .join("vendor")
                            .join(oem)
                            .join(mid)
                            .join(name)
                            .join(ver),
                        2,
                    ));
                }
            }
            if dir_segs.len() >= 2 {
                targets.push((inter.join(dir_segs[0]).join(dir_segs[1]), 2));
            }
            if !dir_segs.is_empty() {
                targets.push((inter.join(dir_segs[0]), 2));
            }
            if let Some(rel_parent) = file.parent().and_then(|p| p.strip_prefix(aosp_base).ok()) {
                targets.push((inter.join(rel_parent), 2));
                if let Some(grand) = rel_parent.parent().filter(|p| !p.as_os_str().is_empty()) {
                    targets.push((inter.join(grand), 2));
                }
            }
            targets.push((inter, 1));

            for (target, depth) in targets {
                if probe_soong_gen_tree(
                    root,
                    &target,
                    header,
                    depth,
                    started,
                    &mut visited_dirs,
                    inc_cache,
                    seen_includes,
                    includes,
                ) {
                    resolved = true;
                    break;
                }
            }
            if resolved {
                break;
            }
        }
    }
}
