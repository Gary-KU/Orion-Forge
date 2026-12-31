mod android_build;
mod header_resolve;
mod header_scan;
mod synthetic_db;

pub(in crate::intel) use synthetic_db::write_synthetic_db;

use android_build::{parse_android_bp, parse_android_mk, read_build_file};
use header_resolve::resolve_missing_angle_includes;
use super::{
    AOSP_COMMON_INCLUDES, Failure, absolute, canonical, detect_aosp_base,
    flags::{
        include_cached, is_safe_arg, std_matches_lang, validate_define_or_undef,
        validate_std_or_target,
    },
    module_scope,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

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
