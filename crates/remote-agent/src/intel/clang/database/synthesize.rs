use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Debug)]
enum BpToken {
    Ident(String),
    Str(String),
    Colon,
    LBracket,
    RBracket,
    Plus,
    Other,
}

fn lex_android_bp(src: &str) -> Vec<BpToken> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'"' {
            i += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let Some(ch) = src[i + 1..].chars().next() else {
                        break;
                    };
                    match ch {
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        _ => {
                            s.push('\\');
                            s.push(ch);
                        }
                    }
                    i += 1 + ch.len_utf8();
                } else {
                    let Some(ch) = src[i..].chars().next() else {
                        break;
                    };
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
            }
            tokens.push(BpToken::Str(s));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(BpToken::Ident(src[start..i].to_owned()));
            continue;
        }
        match b {
            b':' => tokens.push(BpToken::Colon),
            b'[' => tokens.push(BpToken::LBracket),
            b']' => tokens.push(BpToken::RBracket),
            b'+' => tokens.push(BpToken::Plus),
            _ => tokens.push(BpToken::Other),
        }
        let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    tokens
}

pub(super) fn parse_android_bp(
    src: &str,
    lang: &str,
    local_includes: &mut Vec<String>,
    root_includes: &mut Vec<String>,
    raw_flags: &mut Vec<String>,
) {
    let tokens = lex_android_bp(src);
    let mut i = 0;
    while i < tokens.len() {
        let BpToken::Ident(key) = &tokens[i] else {
            i += 1;
            continue;
        };
        if !matches!(tokens.get(i + 1), Some(BpToken::Colon)) {
            i += 1;
            continue;
        }
        let target: Option<&mut Vec<String>> = match key.as_str() {
            "local_include_dirs" | "export_include_dirs" => Some(local_includes),
            "include_dirs" => Some(root_includes),
            "cflags" => Some(raw_flags),
            "cppflags" if lang != "c" => Some(raw_flags),
            "conlyflags" if lang == "c" => Some(raw_flags),
            _ => None,
        };
        let Some(target) = target else {
            i += 2;
            continue;
        };
        i += 2;
        while matches!(tokens.get(i), Some(BpToken::LBracket)) {
            i += 1;
            let mut depth = 1usize;
            while i < tokens.len() && depth > 0 {
                match &tokens[i] {
                    BpToken::LBracket => depth += 1,
                    BpToken::RBracket => depth -= 1,
                    BpToken::Str(s) if depth == 1 => target.push(s.clone()),
                    _ => {}
                }
                i += 1;
            }
            if matches!(tokens.get(i), Some(BpToken::Plus)) {
                i += 1;
            } else {
                break;
            }
        }
    }
}

fn strip_mk_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_mk_assignment(line: &str) -> Option<(&str, &str)> {
    let eq = line.find('=')?;
    let lhs_end = if eq > 0 && matches!(line.as_bytes()[eq - 1], b':' | b'+' | b'?') {
        eq - 1
    } else {
        eq
    };
    Some((&line[..lhs_end], &line[eq + 1..]))
}

pub(super) fn parse_android_mk(
    src: &str,
    mk_dir: &Path,
    root: &Path,
    lang: &str,
    local_includes: &mut Vec<String>,
    root_includes: &mut Vec<String>,
    raw_flags: &mut Vec<String>,
) {
    let Some(mk_dir_str) = mk_dir.to_str() else {
        return;
    };
    let Some(root_str) = root.to_str() else {
        return;
    };
    let mut logical_lines = Vec::new();
    let mut current = String::new();
    for raw_line in src.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(stripped) = line.strip_suffix('\\') {
            current.push_str(stripped);
            current.push(' ');
        } else {
            current.push_str(line);
            logical_lines.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        logical_lines.push(current);
    }

    for line in logical_lines {
        let trimmed = strip_mk_comment(&line).trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((lhs, rhs)) = split_mk_assignment(trimmed) else {
            continue;
        };
        let key = lhs.trim();
        let val = rhs.trim();
        if val.is_empty() {
            continue;
        }
        match key {
            "LOCAL_C_INCLUDES" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                for tok in tokens {
                    if let Some(rel) = tok
                        .strip_prefix("$(TOP)/")
                        .or_else(|| tok.strip_prefix("${TOP}/"))
                    {
                        if !rel.contains("$(") && !rel.contains("${") {
                            root_includes.push(rel.to_owned());
                        }
                        continue;
                    }
                    if tok == "$(TOP)" || tok == "${TOP}" {
                        root_includes.push(".".to_owned());
                        continue;
                    }
                    let expanded = tok
                        .replace("$(LOCAL_PATH)", mk_dir_str)
                        .replace("${LOCAL_PATH}", mk_dir_str)
                        .replace("$(TOP)", root_str)
                        .replace("${TOP}", root_str);
                    if expanded.contains("$(") || expanded.contains("${") {
                        continue;
                    }
                    if tok.contains("LOCAL_PATH") {
                        local_includes.push(expanded);
                    } else if tok.contains("TOP") {
                        root_includes.push(expanded);
                    } else {
                        root_includes.push(expanded.clone());
                        local_includes.push(expanded);
                    }
                }
            }
            "LOCAL_CFLAGS" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            "LOCAL_CPPFLAGS" if lang != "c" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            "LOCAL_CONLYFLAGS" if lang == "c" => {
                let tokens = shlex::split(val)
                    .unwrap_or_else(|| val.split_whitespace().map(str::to_owned).collect());
                raw_flags.extend(tokens);
            }
            _ => {}
        }
    }
}

pub(super) fn read_build_file(root: &Path, path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let canon = canonical(path)?;
    if canon != path || !canon.starts_with(root) {
        return None;
    }
    let file = File::open(&canon).ok()?;
    let cap = meta.len().min(MAX_BUILD_FILE_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    file.take(MAX_BUILD_FILE_BYTES).read_to_end(&mut buf).ok()?;
    if forge_project::binary_or_private(&buf) {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_angle_include(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start();
    let rest = rest.strip_prefix("include")?.trim_start();
    let rest = rest.strip_prefix('<')?;
    let end = rest.find('>')?;
    let header = rest[..end].trim();
    if header.is_empty()
        || header.len() > 256
        || header.starts_with('/')
        || header.contains('\\')
        || header.contains("..")
        || header
            .chars()
            .any(|c| c.is_control() || crate::forbidden(c))
    {
        return None;
    }
    Some(header)
}

fn is_likely_stdlib_header(header: &str) -> bool {
    if !header.contains('/') && !header.contains('.') {
        return true;
    }
    if let Some((prefix, _)) = header.split_once('/')
        && matches!(
            prefix,
            "sys" | "arpa" | "netinet" | "asm" | "linux" | "bits"
        )
    {
        return true;
    }
    matches!(
        header,
        "assert.h"
            | "ctype.h"
            | "dlfcn.h"
            | "errno.h"
            | "fcntl.h"
            | "float.h"
            | "inttypes.h"
            | "limits.h"
            | "math.h"
            | "poll.h"
            | "pthread.h"
            | "signal.h"
            | "stdarg.h"
            | "stdbool.h"
            | "stddef.h"
            | "stdint.h"
            | "stdio.h"
            | "stdlib.h"
            | "string.h"
            | "strings.h"
            | "time.h"
            | "unistd.h"
    )
}

pub(super) fn extract_angle_includes(file: &Path) -> Vec<String> {
    let Ok(meta) = file.symlink_metadata() else {
        return Vec::new();
    };
    if !meta.is_file() {
        return Vec::new();
    }
    let Ok(f) = File::open(file) else {
        return Vec::new();
    };
    let cap = meta.len().min(INCLUDE_SCAN_MAX_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    if f.take(INCLUDE_SCAN_MAX_BYTES)
        .read_to_end(&mut buf)
        .is_err()
    {
        return Vec::new();
    }
    if forge_project::binary_or_private(&buf) {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut headers = Vec::new();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let Some(header) = parse_angle_include(line) else {
            continue;
        };
        if is_likely_stdlib_header(header) {
            continue;
        }
        if seen.insert(header.to_owned()) {
            headers.push(header.to_owned());
            if headers.len() >= INCLUDE_SCAN_MAX_HEADERS {
                break;
            }
        }
    }
    headers
}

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

/// Synthesize a safe, allowlisted clangd argument vector when no
/// `compile_commands.json` exists, combining local layout heuristics,
/// nearest `Android.bp`/`Android.mk` metadata, curated AOSP roots,
/// Linux kernel include directories, and bounded `#include <...>` lookup
/// strictly inside `root`.
pub(in crate::intel) fn synthesize_arguments(
    root: &Path,
    file: &Path,
    lang: &str,
) -> Result<Vec<String>, Failure> {
    let root = canonical(root)
        .filter(|r| absolute(r))
        .ok_or(Failure::Root)?;
    let file = canonical(file)
        .filter(|f| absolute(f) && f.starts_with(&root))
        .ok_or(Failure::Root)?;
    let file_str = file.to_str().ok_or(Failure::Root)?;
    let parent = file.parent().ok_or(Failure::Root)?;
    let scope = module_scope(&root, &file);
    let aosp_base = detect_aosp_base(&root, &file);

    let mut inc_cache: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut includes: Vec<String> = Vec::new();
    let mut seen_includes: HashSet<String> = HashSet::new();
    let mut push_include = |base: &Path, rel: &str| -> bool {
        if let Some(resolved) = include_cached(&root, base, rel, false, &mut inc_cache) {
            if seen_includes.insert(resolved.clone()) {
                includes.push(resolved);
            }
            true
        } else {
            false
        }
    };

    // a) Active file's own directory.
    push_include(parent, ".");

    // b) Walk up from `file.parent()` to `module_scope(root, file)` (and up to 4
    //    ancestors within `root`), collecting conventional include subdirectories
    //    and `../include` siblings of `main`/`src`/`service`.
    let mut cur = parent;
    let mut steps = 0usize;
    let mut reached_scope = scope.is_none();
    while cur.starts_with(&root) {
        if scope.as_deref() == Some(cur) {
            reached_scope = true;
        }
        for sub in [".", "include", "inc", "includes", "common", "headers"] {
            push_include(cur, sub);
        }
        if matches!(
            cur.file_name().and_then(|n| n.to_str()),
            Some("main" | "src" | "service")
        ) {
            push_include(cur, "../include");
        }
        if cur == root || (reached_scope && steps >= 4) || steps >= 16 {
            break;
        }
        let Some(next) = cur.parent() else {
            break;
        };
        cur = next;
        steps += 1;
    }

    // c) Lightweight read-only parser for nearest `Android.bp` / `Android.mk`.
    let mut raw_flags: Vec<String> = Vec::new();
    let mut found_android = aosp_base != root;
    let scope_depth = scope
        .as_deref()
        .and_then(|s| s.strip_prefix(&root).ok())
        .map_or(0, |rel| rel.components().count());
    let mut bp_dir = parent;
    while bp_dir.starts_with(&root) {
        let mut parsed_here = false;
        let bp_path = bp_dir.join("Android.bp");
        if let Some(src) = read_build_file(&root, &bp_path) {
            let mut local_inc = Vec::new();
            let mut root_inc = Vec::new();
            parse_android_bp(&src, lang, &mut local_inc, &mut root_inc, &mut raw_flags);
            for rel in &local_inc {
                push_include(bp_dir, rel);
            }
            for rel in &root_inc {
                if !push_include(&aosp_base, rel) && aosp_base != root {
                    push_include(&root, rel);
                }
            }
            found_android = true;
            parsed_here = true;
        }
        let mk_path = bp_dir.join("Android.mk");
        if let Some(src) = read_build_file(&root, &mk_path) {
            let mut local_inc = Vec::new();
            let mut root_inc = Vec::new();
            parse_android_mk(
                &src,
                bp_dir,
                &aosp_base,
                lang,
                &mut local_inc,
                &mut root_inc,
                &mut raw_flags,
            );
            for rel in &local_inc {
                push_include(bp_dir, rel);
            }
            for rel in &root_inc {
                if !push_include(&aosp_base, rel) && aosp_base != root {
                    push_include(&root, rel);
                }
            }
            found_android = true;
            parsed_here = true;
        }
        if parsed_here || bp_dir == root {
            break;
        }
        if scope.as_deref() == Some(bp_dir) && scope_depth > 2 {
            break;
        }
        let Some(next) = bp_dir.parent() else {
            break;
        };
        bp_dir = next;
    }

    // d) Curated AOSP common include roots under `aosp_base` (falling back to `root`).
    for rel in AOSP_COMMON_INCLUDES {
        let mut hit = push_include(&aosp_base, rel);
        if !hit && aosp_base != root {
            hit = push_include(&root, rel);
        }
        if hit
            && matches!(
                *rel,
                "system/core/include"
                    | "system/libhidl/transport/include"
                    | "frameworks/native/include"
            )
        {
            found_android = true;
        }
    }

    // e) Kernel include heuristic.
    let mut kdir = parent;
    while kdir.starts_with(&root) {
        let is_kernel = kdir
            .join("Kconfig")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
            && kdir
                .join("Makefile")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
            && kdir
                .join("include")
                .join("linux")
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir());
        if is_kernel {
            for rel in [
                "include",
                "include/uapi",
                "arch/arm64/include",
                "arch/arm64/include/uapi",
            ] {
                push_include(kdir, rel);
            }
            break;
        }
        if kdir == root {
            break;
        }
        let Some(next) = kdir.parent() else {
            break;
        };
        kdir = next;
    }

    // f) Bounded read-only resolution of missing `#include <...>` headers.
    resolve_missing_angle_includes(
        &root,
        &aosp_base,
        &file,
        &mut inc_cache,
        &mut seen_includes,
        &mut includes,
    );

    // Validate extracted flags through the strict allowlist validator.
    let mut validated_flags: Vec<String> = Vec::new();
    let mut seen_flags: HashSet<String> = HashSet::new();
    let mut has_std = false;
    let mut flag_iter = raw_flags.iter().map(String::as_str);
    while let Some(tok) = flag_iter.next() {
        if !is_safe_arg(tok) || tok.contains("$(") || tok.contains("${") {
            continue;
        }
        if let Some(flag) = ["-D", "-U"].into_iter().find(|f| tok.starts_with(*f)) {
            let value = if tok == flag {
                let Some(next) = flag_iter.next() else {
                    break;
                };
                if next.contains("$(") || next.contains("${") {
                    continue;
                }
                next
            } else {
                &tok[flag.len()..]
            };
            if let Some(valid) = validate_define_or_undef(flag, value)
                && seen_flags.insert(valid.clone())
            {
                validated_flags.push(valid);
            }
        } else if let Some(valid) = validate_std_or_target(tok, false)
            && std_matches_lang(&valid, lang)
            && seen_flags.insert(valid.clone())
        {
            has_std = true;
            validated_flags.push(valid);
        }
    }

    let mut result = vec![
        if lang != "c" { "clang++" } else { "clang" }.to_owned(),
        "-fsyntax-only".to_owned(),
    ];
    for inc in includes {
        result.push("-I".to_owned());
        result.push(inc);
    }
    result.extend(validated_flags);
    if !has_std {
        result.push(
            if lang == "c" {
                "-std=gnu11"
            } else {
                "-std=gnu++17"
            }
            .to_owned(),
        );
    }
    if found_android && seen_flags.insert("-D__ANDROID__".to_owned()) {
        result.push("-D__ANDROID__".to_owned());
    }
    result.extend([
        "-x".to_owned(),
        if lang == "c" { "c" } else { "c++" }.to_owned(),
        file_str.to_owned(),
    ]);
    Ok(result)
}

pub(super) fn is_binary_or_private_file(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return true;
    };
    let mut probe = Vec::with_capacity(8192);
    if file.take(8192).read_to_end(&mut probe).is_err() {
        return true;
    }
    forge_project::binary_or_private(&probe)
}

pub(super) fn adapt_args_for_sibling(
    active_args: &[String],
    active_file_str: &str,
    sibling_file_str: &str,
    sibling_is_c: bool,
) -> Vec<String> {
    let sibling_lang = if sibling_is_c { "c" } else { "cpp" };
    let default_std = if sibling_is_c {
        "-std=gnu11"
    } else {
        "-std=gnu++17"
    };
    let mut args = active_args.to_vec();
    if let Some(driver) = args.first_mut() {
        *driver = if sibling_is_c { "clang" } else { "clang++" }.to_owned();
    }
    for arg in &mut args {
        if arg.starts_with("-std=") && !std_matches_lang(arg, sibling_lang) {
            *arg = default_std.to_owned();
        }
    }
    let mut updated_x = false;
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == "-x" {
            args[i + 1] = if sibling_is_c { "c" } else { "c++" }.to_owned();
            updated_x = true;
        }
    }
    if let Some(last) = args.last_mut()
        && (updated_x || last == active_file_str)
    {
        *last = sibling_file_str.to_owned();
    } else {
        if !updated_x {
            args.push("-x".to_owned());
            args.push(if sibling_is_c { "c" } else { "c++" }.to_owned());
        }
        args.push(sibling_file_str.to_owned());
    }
    args
}

/// Write a bounded synthetic `compile_commands.json` covering the active file
/// and nearby module siblings when no real compilation database is present.
pub(in crate::intel) fn write_synthetic_db(
    root: &Path,
    active_file: &Path,
    active_args: &[String],
    scope: Option<&Path>,
    output_path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize, Failure> {
    if cancelled() {
        return Err(Failure::Unavailable);
    }
    let root = canonical(root)
        .filter(|r| absolute(r))
        .ok_or(Failure::Root)?;
    let active_file = canonical(active_file)
        .filter(|f| absolute(f) && f.starts_with(&root))
        .ok_or(Failure::Root)?;
    let root_str = root.to_str().ok_or(Failure::Root)?;
    let active_str = active_file.to_str().ok_or(Failure::Root)?;

    let mut output =
        BufWriter::new(File::create_new(output_path).map_err(|_| Failure::Unavailable)?);
    output.write_all(b"[").map_err(|_| Failure::Unavailable)?;
    let mut write_record =
        |first: &mut bool, file_str: &str, args: &[String]| -> Result<(), Failure> {
            if !*first {
                output.write_all(b",").map_err(|_| Failure::Unavailable)?;
            }
            *first = false;
            let record = serde_json::json!({
                "directory": root_str,
                "file": file_str,
                "arguments": args
            });
            serde_json::to_writer(&mut output, &record).map_err(|_| Failure::Unavailable)
        };

    let mut first = true;
    write_record(&mut first, active_str, active_args)?;
    let mut count = 1usize;

    let mut seen = HashSet::new();
    seen.insert(active_file.clone());

    let start_raw = scope.unwrap_or_else(|| active_file.parent().unwrap_or(&root));
    let mut queue = VecDeque::new();
    if let Some(start) = canonical(start_raw).filter(|d| d.starts_with(&root) && d.is_dir()) {
        queue.push_back((start, 0usize));
    }

    let started = Instant::now();
    let mut visited_dirs = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if count >= SYNTH_MAX_FILES
            || visited_dirs >= SYNTH_MAX_DIRS
            || started.elapsed() >= SYNTH_BUDGET
        {
            break;
        }
        if cancelled() {
            return Err(Failure::Unavailable);
        }
        visited_dirs += 1;
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if count >= SYNTH_MAX_FILES || started.elapsed() >= SYNTH_BUDGET {
                break;
            }
            if cancelled() {
                return Err(Failure::Unavailable);
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.')
                || name_str.chars().any(crate::forbidden)
                || !forge_project::public_name(name_str)
            {
                continue;
            }
            let entry_path = entry.path();
            let Ok(meta) = entry_path.symlink_metadata() else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth >= SYNTH_MAX_DEPTH
                    || matches!(
                        name_str,
                        "out"
                            | "out_sys"
                            | "out_vnd"
                            | "out_hal"
                            | "out_krn"
                            | "build"
                            | "prebuilts"
                            | "node_modules"
                    )
                {
                    continue;
                }
                if canonical(&entry_path).as_deref() == Some(entry_path.as_path())
                    && entry_path.starts_with(&root)
                {
                    queue.push_back((entry_path, depth + 1));
                }
            } else if ft.is_file() {
                let Some(ext) = entry_path.extension().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !matches!(ext, "c" | "cc" | "cpp" | "cxx") {
                    continue;
                }
                let Some(canon) = canonical(&entry_path) else {
                    continue;
                };
                if canon != entry_path
                    || !canon.starts_with(&root)
                    || seen.contains(&canon)
                    || is_binary_or_private_file(&canon)
                {
                    continue;
                }
                let Some(canon_str) = canon.to_str() else {
                    continue;
                };
                seen.insert(canon.clone());
                let sibling_args =
                    adapt_args_for_sibling(active_args, active_str, canon_str, ext == "c");
                write_record(&mut first, canon_str, &sibling_args)?;
                count += 1;
            }
        }
    }

    output.write_all(b"]").map_err(|_| Failure::Unavailable)?;
    output.flush().map_err(|_| Failure::Unavailable)?;
    Ok(count)
}
