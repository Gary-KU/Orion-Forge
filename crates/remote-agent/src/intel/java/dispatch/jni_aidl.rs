//! AIDL/HIDL source-first penetration and bidirectional JNI Java <-> C/C++ navigation.

use super::io::{MAX_HITS, MAX_READ_BYTES, is_java_or_kt_path, push_symbol, read_safe_text};
use crate::index::{Matches, Provider};
use crate::intel::java::{aidl, cpp_to_jni, imports, jni_to_cpp, roots, syntax};
use crate::tags::Symbol;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_JNI_FILES: usize = 128;
const MAX_REVERSE_JNI_FILES: usize = 48;
const REVERSE_JNI_SKIP_DIRS: &[&str] = &[
    "out",
    "out_sys",
    "out_vnd",
    "out_hal",
    "out_krn",
    ".git",
    ".repo",
    "prebuilts",
    "build",
    "node_modules",
];

fn nearby_jni_dirs(root: &Path, java_file: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_if = |p: PathBuf| {
        if p.starts_with(root) && p.is_dir() && !dirs.contains(&p) {
            dirs.push(p);
        }
    };
    if let Some(parent) = java_file.parent() {
        let mut cur = Some(parent);
        for _ in 0..5 {
            let Some(dir) = cur else { break };
            if !dir.starts_with(root) {
                break;
            }
            push_if(dir.join("jni"));
            if dir.join("Android.bp").is_file() || dir.join("Android.mk").is_file() {
                push_if(dir.to_path_buf());
                break;
            }
            cur = dir.parent();
        }
    }
    push_if(root.join("frameworks/base/core/jni"));
    push_if(root.join("frameworks/base/services/core/jni"));
    dirs
}

fn java_import_lines(parsed: &imports::JavaImports) -> Vec<String> {
    let mut lines = Vec::new();
    for s in &parsed.single {
        lines.push(format!("import {s};"));
    }
    for s in &parsed.statics {
        lines.push(format!("import static {s};"));
    }
    for (fqn, _) in &parsed.aliases {
        lines.push(format!("import {fqn};"));
    }
    lines
}

pub(super) fn try_aidl_or_hidl(
    root: &Path,
    file_path: &Path,
    parsed: &imports::JavaImports,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    let import_list = java_import_lines(parsed);
    let iref = aidl::parse_interface_ref(symbol, &import_list)?;
    let rel_paths = aidl::candidate_interface_paths(&iref);
    if rel_paths.is_empty() {
        return None;
    }
    let source_roots = roots::candidate_source_roots(file_path, root);
    let mut items = Vec::new();
    for base in &source_roots {
        for rel in &rel_paths {
            if cancel() {
                return None;
            }
            let cand = base.join(rel);
            if aidl::is_generated_stub_path(&cand) {
                continue;
            }
            let Some(src) = read_safe_text(root, &cand) else {
                continue;
            };
            if let Some((line, _col)) =
                aidl::find_declaration_in_interface(&src, &iref.name, iref.member.as_deref())
            {
                let label = iref.member.as_deref().unwrap_or(&iref.name);
                push_symbol(&mut items, root, &cand, line, label, &src);
            }
        }
    }
    (!items.is_empty()).then(|| Matches {
        source: Provider::Jdtls,
        fallback: None,
        note: match iref.kind {
            aidl::InterfaceKind::Aidl => "AIDL 接口源码穿透（跳过 out/ 生成桩）".into(),
            aidl::InterfaceKind::Hidl => "HIDL 接口源码穿透（跳过 out/ 生成桩）".into(),
        },
        items,
    })
}

pub(super) fn try_jni_java_to_cpp(
    root: &Path,
    file_path: &Path,
    text: &str,
    is_kotlin: bool,
    parsed: &imports::JavaImports,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    let decl = syntax::find_declaration(text, symbol, is_kotlin)?;
    if !decl.is_native {
        return None;
    }
    let class_name = decl
        .container
        .as_deref()
        .or_else(|| file_path.file_stem().and_then(|s| s.to_str()))?;
    let mangled = jni_to_cpp::jni_symbol_names(parsed.package.as_deref(), class_name, symbol);
    if mangled.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    for dir in nearby_jni_dirs(root, file_path) {
        if cancel() || items.len() >= MAX_HITS {
            break;
        }
        let hits = jni_to_cpp::scan_jni_dir(&dir, &mangled, symbol, MAX_JNI_FILES, cancel);
        for hit in hits {
            if let Some(src) = read_safe_text(root, &hit.path) {
                push_symbol(&mut items, root, &hit.path, hit.line, symbol, &src);
            }
        }
    }
    (!items.is_empty()).then(|| Matches {
        source: Provider::Jdtls,
        fallback: None,
        note: "JNI 跨层跳转 → C/C++ 实现".into(),
        items,
    })
}

fn scan_native_method_in_roots(
    root: &Path,
    source_roots: &[PathBuf],
    method: &str,
    max_files: usize,
    cancel: &dyn Fn() -> bool,
    items: &mut Vec<Symbol>,
) {
    let Ok(root_canon) = fs::canonicalize(root) else {
        return;
    };
    let mut visited_dirs = HashSet::new();
    let mut visited_files = HashSet::new();
    let mut queue = VecDeque::new();
    let mut scanned = 0usize;

    for base in source_roots {
        if cancel() {
            return;
        }
        if !base.starts_with(root) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(base) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        if let Ok(canon) = fs::canonicalize(base)
            && canon.starts_with(&root_canon)
            && visited_dirs.insert(canon)
        {
            queue.push_back(base.clone());
        }
    }

    while let Some(dir) = queue.pop_front() {
        if cancel() || scanned >= max_files || items.len() >= MAX_HITS {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            if cancel() || scanned >= max_files || items.len() >= MAX_HITS {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                let skip = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| REVERSE_JNI_SKIP_DIRS.contains(&name));
                if !skip
                    && path.starts_with(root)
                    && let Ok(canon) = fs::canonicalize(&path)
                    && canon.starts_with(&root_canon)
                    && visited_dirs.insert(canon)
                {
                    queue.push_back(path);
                }
                continue;
            }
            if !ft.is_file() || !is_java_or_kt_path(&path) || !path.starts_with(root) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_READ_BYTES {
                continue;
            }
            let Ok(canon) = fs::canonicalize(&path) else {
                continue;
            };
            if !canon.starts_with(&root_canon) || !visited_files.insert(canon) {
                continue;
            }
            scanned += 1;
            let Some(src) = read_safe_text(root, &path) else {
                continue;
            };
            if !src.contains(method) {
                continue;
            }
            if let Some((line_0, _col)) = cpp_to_jni::find_java_native_method(&src, method) {
                push_symbol(items, root, &path, line_0.saturating_add(1), method, &src);
            }
        }
    }
}

pub(super) fn try_cpp_reverse_jni(
    root: &Path,
    file: &str,
    text: &str,
    row: usize,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() {
        return None;
    }
    let file_path = root.join(file);
    let line_str = text
        .split('\n')
        .nth(row)
        .unwrap_or_default()
        .trim_end_matches('\r');
    let source_roots = roots::candidate_source_roots(&file_path, root);
    let mut items = Vec::new();
    if let Some(target) = cpp_to_jni::parse_jni_export(symbol) {
        for base in &source_roots {
            for rel in &target.relative_paths {
                if cancel() || items.len() >= MAX_HITS {
                    break;
                }
                let cand = base.join(rel);
                let Some(src) = read_safe_text(root, &cand) else {
                    continue;
                };
                if let Some((line_0, _col)) =
                    cpp_to_jni::find_java_native_method(&src, &target.method)
                {
                    push_symbol(
                        &mut items,
                        root,
                        &cand,
                        line_0.saturating_add(1),
                        &target.method,
                        &src,
                    );
                }
            }
        }
    }
    if items.is_empty()
        && let Some(method) = cpp_to_jni::parse_native_method_entry(line_str)
    {
        scan_native_method_in_roots(
            root,
            &source_roots,
            &method,
            MAX_REVERSE_JNI_FILES,
            cancel,
            &mut items,
        );
    }
    if cancel() {
        return None;
    }
    (!items.is_empty()).then(|| Matches {
        source: Provider::Clangd,
        fallback: None,
        note: "JNI 反向跳转 → Java/Kotlin native 声明".into(),
        items,
    })
}
