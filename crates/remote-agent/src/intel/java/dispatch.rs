//! Live F12 coordinator for zero-build Java/Kotlin navigation, AIDL/HIDL
//! source-first resolution, and bidirectional JNI Java <-> C/C++ jumps.
//!
//! Every emitted `Symbol` is strictly confined within `root`, uses a visible
//! relative POSIX path, 1-based line numbers, and a bounded printable signature.

use super::{aidl, cpp_to_jni, fallback, imports, jni_to_cpp, roots, syntax};
use crate::index::{Matches, Provider};
use crate::tags::Symbol;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;
const MAX_HITS: usize = 20;
const MAX_JNI_FILES: usize = 128;
const MAX_SUPERTYPE_DEPTH: usize = 3;
const MAX_SUPERTYPE_READS: usize = 24;
const MAX_DIRECT_SUPERTYPES: usize = 8;
const MAX_RECEIVER_TYPE_CANDIDATES: usize = 4;
const MAX_CHAIN_CALLS: usize = 6;
const MAX_CHAIN_SCAN_BYTES: usize = 8 * 1024;
const MAX_CHAIN_SCAN_LINES: usize = 128;
const MAX_SIG_LOOKAHEAD_LINES: usize = 8;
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

/// Well-known AOSP system manager/interface -> server implementation mappings
/// relative to `root`, checked when resolving `I<X>Manager` / `getService()` /
/// `mService` calls across `frameworks/base/core/java` -> `services/core/java`.
const AOSP_MANAGER_SERVICES: &[(&str, &str)] = &[
    (
        "ActivityManager",
        "frameworks/base/services/core/java/com/android/server/am/ActivityManagerService.java",
    ),
    (
        "ActivityTaskManager",
        "frameworks/base/services/core/java/com/android/server/wm/ActivityTaskManagerService.java",
    ),
    (
        "WindowManager",
        "frameworks/base/services/core/java/com/android/server/wm/WindowManagerService.java",
    ),
    (
        "PackageManager",
        "frameworks/base/services/core/java/com/android/server/pm/PackageManagerService.java",
    ),
    (
        "PowerManager",
        "frameworks/base/services/core/java/com/android/server/power/PowerManagerService.java",
    ),
    (
        "NotificationManager",
        "frameworks/base/services/core/java/com/android/server/notification/NotificationManagerService.java",
    ),
    (
        "AlarmManager",
        "frameworks/base/services/core/java/com/android/server/alarm/AlarmManagerService.java",
    ),
    (
        "AudioService",
        "frameworks/base/services/core/java/com/android/server/audio/AudioService.java",
    ),
    (
        "AudioManager",
        "frameworks/base/services/core/java/com/android/server/audio/AudioService.java",
    ),
    (
        "InputManager",
        "frameworks/base/services/core/java/com/android/server/input/InputManagerService.java",
    ),
    (
        "DisplayManager",
        "frameworks/base/services/core/java/com/android/server/display/DisplayManagerService.java",
    ),
    (
        "ConnectivityManager",
        "frameworks/base/services/core/java/com/android/server/ConnectivityService.java",
    ),
    (
        "WifiManager",
        "frameworks/base/services/core/java/com/android/server/wifi/WifiServiceImpl.java",
    ),
    (
        "LocationManager",
        "frameworks/base/services/core/java/com/android/server/location/LocationManagerService.java",
    ),
    (
        "BluetoothManager",
        "frameworks/base/services/core/java/com/android/server/bluetooth/BluetoothManagerService.java",
    ),
    (
        "StorageManager",
        "frameworks/base/services/core/java/com/android/server/StorageManagerService.java",
    ),
    (
        "StatusBarManager",
        "frameworks/base/services/core/java/com/android/server/statusbar/StatusBarManagerService.java",
    ),
    (
        "StatusBar",
        "frameworks/base/services/core/java/com/android/server/statusbar/StatusBarManagerService.java",
    ),
    (
        "MediaSessionManager",
        "frameworks/base/services/core/java/com/android/server/media/MediaSessionService.java",
    ),
    (
        "UsbManager",
        "frameworks/base/services/core/java/com/android/server/usb/UsbService.java",
    ),
    (
        "VibratorManager",
        "frameworks/base/services/core/java/com/android/server/vibrator/VibratorManagerService.java",
    ),
    (
        "BiometricService",
        "frameworks/base/services/core/java/com/android/server/biometrics/BiometricService.java",
    ),
    (
        "MountService",
        "frameworks/base/services/core/java/com/android/server/StorageManagerService.java",
    ),
    (
        "UserManager",
        "frameworks/base/services/core/java/com/android/server/pm/UserManagerService.java",
    ),
    (
        "DevicePolicyManager",
        "frameworks/base/services/core/java/com/android/server/devicepolicy/DevicePolicyManagerService.java",
    ),
    (
        "JobScheduler",
        "frameworks/base/services/core/java/com/android/server/job/JobSchedulerService.java",
    ),
    (
        "UsageStatsManager",
        "frameworks/base/services/core/java/com/android/server/usage/UsageStatsService.java",
    ),
    (
        "AppOpsManager",
        "frameworks/base/services/core/java/com/android/server/appop/AppOpsService.java",
    ),
];

fn normalize_manager_key(type_name: &str) -> &str {
    let simple = type_name.rsplit('.').next().unwrap_or(type_name);
    if let Some(rest) = simple.strip_prefix('I')
        && rest.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
    {
        rest
    } else {
        simple
    }
}

fn find_nested_type_member(
    source: &str,
    type_name: &str,
    symbol: &str,
    file_path: &Path,
) -> Option<u32> {
    let simple = type_name.rsplit('.').next().unwrap_or(type_name);
    if simple.is_empty() || symbol.is_empty() {
        return None;
    }
    let cleaned = strip_comments_and_strings(source);
    for kw in ["interface ", "class ", "object ", "enum "] {
        let pat = format!("{kw}{simple}");
        let mut from = 0usize;
        while let Some(rel) = cleaned[from..].find(&pat) {
            let abs = from + rel;
            let after = abs + pat.len();
            from = after;
            if abs > 0 && is_java_ident_byte(cleaned.as_bytes()[abs - 1]) {
                continue;
            }
            if cleaned
                .as_bytes()
                .get(after)
                .is_some_and(|b| is_java_ident_byte(*b))
            {
                continue;
            }
            // Only match genuinely nested types (brace depth >= 1), never the
            // file's own top-level class (e.g. `public class File` in `File.java`).
            let outer_depth = cleaned[..abs].bytes().fold(0usize, |d, b| match b {
                b'{' => d + 1,
                b'}' => d.saturating_sub(1),
                _ => d,
            });
            if outer_depth == 0 {
                continue;
            }
            // Locate the opening `{` for this nested type declaration.
            let Some(open_rel) = cleaned[after..].find('{') else {
                continue;
            };
            let open_abs = after + open_rel;
            // Ensure no `;` appeared before `{` (forward ref / import / field).
            if cleaned[after..open_abs].contains(';') {
                continue;
            }
            let start_line_offset = cleaned[..open_abs].bytes().filter(|&b| b == b'\n').count();
            let mut depth = 0usize;
            let mut close_abs = cleaned.len();
            for (idx, b) in cleaned[open_abs..].bytes().enumerate() {
                match b {
                    b'{' => depth += 1,
                    b'}' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            close_abs = open_abs + idx + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let body = &source[open_abs..close_abs];
            if let Some(hit) = fallback::find_same_file_match(body, symbol, file_path) {
                return Some(hit.line + start_line_offset as u32);
            }
            // Also check Java interface abstract method declarations (`void foo(...);`),
            // rejecting call sites such as `fs.createDirectory(this)` or `foo(x)`.
            let body_clean = &cleaned[open_abs..close_abs];
            let body_lines: Vec<&str> = body_clean.split('\n').collect();
            for (i, line) in body_lines.iter().enumerate() {
                let bytes = line.as_bytes();
                let sym = symbol.as_bytes();
                let mut pos_from = 0usize;
                while pos_from + sym.len() <= bytes.len() {
                    let Some(m) = bytes[pos_from..].windows(sym.len()).position(|w| w == sym)
                    else {
                        break;
                    };
                    let p = pos_from + m;
                    let e = p + sym.len();
                    pos_from = p + 1;
                    let left_ok = p == 0 || !is_java_ident_byte(bytes[p - 1]);
                    let right_ok = e == bytes.len() || !is_java_ident_byte(bytes[e]);
                    if !left_ok || !right_ok {
                        continue;
                    }
                    let prefix = line[..p].trim_end();
                    if prefix.ends_with('.') || prefix.ends_with("::") {
                        continue;
                    }
                    let mut open_paren = e;
                    while open_paren < bytes.len() && matches!(bytes[open_paren], b' ' | b'\t') {
                        open_paren += 1;
                    }
                    if bytes.get(open_paren).copied() != Some(b'(') {
                        continue;
                    }
                    if !has_java_method_terminator(&body_lines, i, open_paren) {
                        continue;
                    }
                    let has_void_ret = prefix
                        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '$')))
                        .find(|tok| !tok.is_empty())
                        .is_some_and(|tok| {
                            matches!(
                                tok,
                                "void" | "boolean" | "byte" | "short" | "int" | "long" | "float"
                                    | "double" | "char"
                            )
                        });
                    if has_void_ret || extract_type_before_ident(line, p).is_some() {
                        return Some((start_line_offset + i + 1) as u32);
                    }
                }
            }
        }
    }
    None
}

fn try_aosp_service_or_aidl(
    root: &Path,
    file_path: &Path,
    source_roots: &[PathBuf],
    parsed: &imports::JavaImports,
    type_name: &str,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() {
        return None;
    }
    let key = normalize_manager_key(type_name);
    let simple = type_name.rsplit('.').next().unwrap_or(type_name);
    let aosp_root = roots::infer_aosp_root(file_path, root).unwrap_or_else(|| root.to_path_buf());

    // 1. Check matching AOSP System Server implementation (`services/core/java/.../*Service.java`).
    for &(mgr_key, svc_rel) in AOSP_MANAGER_SERVICES {
        if cancel() {
            return None;
        }
        if mgr_key != key {
            continue;
        }
        let svc_path = aosp_root.join(svc_rel);
        let Some(src) = read_safe_text(root, &svc_path) else {
            continue;
        };
        if let Some(hit) = fallback::find_same_file_match(&src, symbol, &svc_path) {
            let mut items = Vec::new();
            push_symbol(&mut items, root, &svc_path, hit.line, symbol, &src);
            if !items.is_empty() {
                let svc_name = svc_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(svc_rel);
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note: format!("AOSP Manager → Service 跨层定位（{svc_name}.{symbol}）"),
                    items,
                });
            }
        }
    }

    // 2. Check corresponding `.aidl` interface file (e.g. `IActivityManager.aidl`).
    let is_iface = simple.starts_with('I')
        && simple
            .as_bytes()
            .get(1)
            .is_some_and(u8::is_ascii_uppercase);
    if is_iface {
        let mut aidl_rels = Vec::new();
        for java_rel in imports::candidate_relative_paths(type_name, parsed) {
            if let Some(stem) = java_rel.strip_suffix(".java") {
                let r = format!("{stem}.aidl");
                if !aidl_rels.contains(&r) {
                    aidl_rels.push(r);
                }
            }
        }
        // Fallback standard AOSP AIDL packages when not explicitly imported.
        for pkg in [
            "android/app",
            "android/os",
            "android/view",
            "android/content/pm",
            "android/media",
            "android/net",
            "android/hardware",
        ] {
            let r = format!("{pkg}/{simple}.aidl");
            if !aidl_rels.contains(&r) {
                aidl_rels.push(r);
            }
        }
        for base in source_roots {
            for rel in &aidl_rels {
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
                    aidl::find_declaration_in_interface(&src, simple, Some(symbol))
                {
                    let mut items = Vec::new();
                    push_symbol(&mut items, root, &cand, line, symbol, &src);
                    if !items.is_empty() {
                        return Some(Matches {
                            source: Provider::Jdtls,
                            fallback: None,
                            note: format!("AOSP Manager → AIDL 接口定位（{simple}.aidl）"),
                            items,
                        });
                    }
                }
            }
        }
    }
    None
}

fn is_java_or_kotlin(file: &str) -> bool {
    matches!(
        file.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("java" | "kt" | "kts")
    )
}

fn is_cpp_like(file: &str) -> bool {
    matches!(
        file.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("c" | "cc" | "cpp" | "cxx" | "h" | "hpp")
    )
}

fn rel_posix(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let s = rel.to_str()?;
    #[cfg(windows)]
    let normalized = s.replace('\\', "/");
    #[cfg(not(windows))]
    let normalized = s.to_owned();
    if !crate::visible_path(&normalized)
        || normalized.contains(['\\', ':'])
        || normalized.chars().any(crate::forbidden)
        || !normalized
            .split('/')
            .all(|part| part.trim() == part && forge_project::public_name(part))
    {
        return None;
    }
    Some(normalized)
}

fn read_safe_text(root: &Path, path: &Path) -> Option<String> {
    if !path.starts_with(root) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_READ_BYTES {
        return None;
    }
    let canon = fs::canonicalize(path).ok()?;
    let root_canon = fs::canonicalize(root).ok()?;
    if !canon.starts_with(&root_canon) {
        return None;
    }
    let text = fs::read_to_string(&canon).ok()?;
    (!forge_project::binary_or_private(text.as_bytes())).then_some(text)
}

fn snippet_at(text: &str, line_1based: u32) -> String {
    let idx = line_1based.saturating_sub(1) as usize;
    let raw = text
        .split('\n')
        .nth(idx)
        .unwrap_or_default()
        .trim_end_matches('\r')
        .trim();
    let cleaned = raw
        .chars()
        .take(126)
        .collect::<String>()
        .replace('\t', " ");
    if forge_remote::toolchain::printable(&cleaned) {
        cleaned
    } else {
        String::new()
    }
}

fn push_symbol(
    out: &mut Vec<Symbol>,
    root: &Path,
    path: &Path,
    line_1based: u32,
    name: &str,
    text: &str,
) {
    if out.len() >= MAX_HITS || line_1based == 0 {
        return;
    }
    let Some(rel) = rel_posix(root, path) else {
        return;
    };
    if out.iter().any(|s| s.path == rel && s.line == line_1based) {
        return;
    }
    out.push(Symbol {
        path: rel,
        line: line_1based,
        name: name.chars().take(256).collect(),
        signature: snippet_at(text, line_1based),
    });
}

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

fn try_aidl_or_hidl(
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

fn try_jni_java_to_cpp(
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

fn strip_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() && bytes[i] != quote {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            out.push(' ');
            continue;
        }
        let ch = source[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn clean_supertype_token(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some((before_by, _)) = s.split_once(" by ") {
        s = before_by.trim();
    }
    // Drop Kotlin constructor args `( ... )` and generic args `< ... >`.
    let cutoff = s.find(['(', '<']).unwrap_or(s.len());
    let name = s[..cutoff].trim().trim_end_matches('?').trim();
    if name.is_empty()
        || matches!(name, "Any" | "Object" | "Enum" | "Record" | "Throwable")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.'))
    {
        return None;
    }
    let starts_ok = name
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_' || *b == b'$');
    starts_ok.then(|| name.to_owned())
}

fn split_top_level_commas(list: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut start = 0usize;
    for (idx, ch) in list.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            ',' if angle == 0 && paren == 0 => {
                parts.push(&list[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts
}

fn extract_header_end(text: &str) -> &str {
    // Stop at body open `{` (not inside `(...)` or `<...>`) or Kotlin `where `.
    let mut angle = 0usize;
    let mut paren = 0usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '{' if angle == 0 && paren == 0 => return &text[..idx],
            _ => {}
        }
    }
    text
}

fn push_supertype(out: &mut Vec<String>, raw: &str) {
    if out.len() >= MAX_DIRECT_SUPERTYPES {
        return;
    }
    if let Some(name) = clean_supertype_token(raw)
        && !out.contains(&name)
    {
        out.push(name);
    }
}

/// Extract direct superclass and interface names from Java (`extends`/`implements`)
/// or Kotlin (`: Super(), Iface`) type declarations.
pub(super) fn extract_supertypes(source: &str, is_kotlin: bool) -> Vec<String> {
    let cleaned = strip_comments_and_strings(source);
    let mut out = Vec::new();
    for kw in ["class ", "interface ", "object "] {
        let mut search_from = 0;
        while let Some(pos) = cleaned[search_from..].find(kw) {
            let abs = search_from + pos;
            search_from = abs + kw.len();
            if abs > 0
                && cleaned.as_bytes()[abs - 1]
                    .is_ascii_alphanumeric()
            {
                continue;
            }
            let header = extract_header_end(&cleaned[search_from..]);
            if is_kotlin {
                // Find the top-level `:` separating class header from supertypes.
                let mut angle = 0usize;
                let mut paren = 0usize;
                let mut colon = None;
                for (idx, ch) in header.char_indices() {
                    match ch {
                        '<' => angle += 1,
                        '>' => angle = angle.saturating_sub(1),
                        '(' => paren += 1,
                        ')' => paren = paren.saturating_sub(1),
                        ':' if angle == 0 && paren == 0 => {
                            colon = Some(idx);
                            break;
                        }
                        _ => {}
                    }
                }
                if let Some(c) = colon {
                    let list = header[c + 1..]
                        .split(" where ")
                        .next()
                        .unwrap_or_default();
                    for item in split_top_level_commas(list) {
                        push_supertype(&mut out, item);
                    }
                }
            } else {
                for clause in ["extends ", "implements "] {
                    let mut cpos = 0;
                    while let Some(found) = header[cpos..].find(clause) {
                        let start = cpos + found + clause.len();
                        let tail = &header[start..];
                        let end = tail
                            .find("implements ")
                            .or_else(|| tail.find("permits "))
                            .unwrap_or(tail.len());
                        for item in split_top_level_commas(&tail[..end]) {
                            push_supertype(&mut out, item);
                        }
                        cpos = start + end;
                    }
                }
            }
            if out.len() >= MAX_DIRECT_SUPERTYPES {
                return out;
            }
        }
    }
    out
}

/// Extract supertypes declared on enclosing scopes around `row` (0-based),
/// ordered **innermost-first** so anonymous classes (`new Handler() { ... }`),
/// Kotlin object expressions (`object : Runnable { ... }`), and nested classes
/// take priority over the outer top-level class.
pub(super) fn extract_enclosing_supertypes(
    source: &str,
    row: usize,
    is_kotlin: bool,
) -> Vec<String> {
    let cleaned = strip_comments_and_strings(source);
    let mut cursor_byte = 0usize;
    for (idx, line) in cleaned.split('\n').enumerate() {
        if idx >= row {
            break;
        }
        cursor_byte = (cursor_byte + line.len() + 1).min(cleaned.len());
    }
    while cursor_byte < cleaned.len() && !cleaned.is_char_boundary(cursor_byte) {
        cursor_byte += 1;
    }

    let bytes = cleaned.as_bytes();
    let mut stack: Vec<Vec<String>> = Vec::new();
    let mut stmt_start = 0usize;
    for (idx, &b) in bytes[..cursor_byte].iter().enumerate() {
        match b {
            b';' | b'}' => {
                if b == b'}' {
                    stack.pop();
                }
                stmt_start = idx + 1;
            }
            b'{' => {
                let header = cleaned[stmt_start..idx].trim();
                let mut scope_supers = Vec::new();
                // 1. Java anonymous class: `... = new Handler() {` or `foo(new Runnable() {`
                if !is_kotlin && let Some(new_pos) = header.rfind("new ") {
                    let ok_left = new_pos == 0 || !is_java_ident_byte(header.as_bytes()[new_pos - 1]);
                    if ok_left {
                        let tail = header[new_pos + 4..].trim_start();
                        let end = tail.find(['(', '<']).unwrap_or(tail.len());
                        let cand = tail[..end].trim();
                        if !cand.is_empty()
                            && tail[end..].contains('(')
                            && let Some(name) = clean_supertype_token(cand)
                        {
                            scope_supers.push(name);
                        }
                    }
                }
                // 2. Kotlin object expression: `object : Foo(), Bar {`
                if is_kotlin
                    && let Some(obj_pos) = header.rfind("object")
                    && header[obj_pos + 6..].trim_start().starts_with(':')
                {
                    let after_colon = header[obj_pos + 6..]
                        .trim_start()
                        .trim_start_matches(':')
                        .split(" where ")
                        .next()
                        .unwrap_or_default();
                    for item in split_top_level_commas(after_colon) {
                        push_supertype(&mut scope_supers, item);
                    }
                }
                // 3. Named class/interface/object header directly opening this `{`.
                if scope_supers.is_empty()
                    && (header.contains("class ")
                        || header.contains("interface ")
                        || header.contains("object "))
                {
                    scope_supers = extract_supertypes(&format!("{header}{{"), is_kotlin);
                }
                stack.push(scope_supers);
                stmt_start = idx + 1;
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    for scope in stack.into_iter().rev() {
        for sup in scope {
            if out.len() >= MAX_DIRECT_SUPERTYPES {
                return out;
            }
            if !out.contains(&sup) {
                out.push(sup);
            }
        }
    }
    out
}

fn try_supertype_chain(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    try_supertype_chain_at(
        root,
        (file_path, text, is_kotlin),
        parsed,
        source_roots,
        symbol,
        None,
        cancel,
    )
}

fn try_supertype_chain_at(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    symbol: &str,
    cursor_row: Option<usize>,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    use std::collections::{HashSet, VecDeque};
    let mut visited = HashSet::new();
    if let Ok(canon) = fs::canonicalize(file_path) {
        visited.insert(canon);
    }
    let mut queue = VecDeque::new();
    let mut seeded = HashSet::new();
    if let Some(row) = cursor_row {
        for sup in extract_enclosing_supertypes(text, row, is_kotlin) {
            if seeded.insert(sup.clone()) {
                queue.push_back((1usize, sup, parsed.clone()));
            }
        }
    }
    for sup in extract_supertypes(text, is_kotlin) {
        if seeded.insert(sup.clone()) {
            queue.push_back((1usize, sup, parsed.clone()));
        }
    }
    let mut reads = 0usize;
    while let Some((depth, sup, owner_imports)) = queue.pop_front() {
        if cancel() || reads >= MAX_SUPERTYPE_READS {
            return None;
        }
        let rel_paths = imports::candidate_relative_paths(&sup, &owner_imports);
        for base in source_roots {
            for rel in &rel_paths {
                if cancel() || reads >= MAX_SUPERTYPE_READS {
                    return None;
                }
                let cand = base.join(rel);
                if !cand.starts_with(root) || !cand.is_file() {
                    continue;
                }
                let Ok(canon) = fs::canonicalize(&cand) else {
                    continue;
                };
                if !visited.insert(canon) {
                    continue;
                }
                reads += 1;
                let Some(src) = read_safe_text(root, &cand) else {
                    continue;
                };
                if let Some(hit) = fallback::find_same_file_match(&src, symbol, &cand) {
                    let mut items = Vec::new();
                    push_symbol(&mut items, root, &cand, hit.line, symbol, &src);
                    if !items.is_empty() {
                        return Some(Matches {
                            source: Provider::Jdtls,
                            fallback: None,
                            note: format!("Java/Kotlin 父类/接口链定位（{sup}，免 JDT LS）"),
                            items,
                        });
                    }
                }
                if depth < MAX_SUPERTYPE_DEPTH {
                    let next_kt = cand.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("kt") || e.eq_ignore_ascii_case("kts")
                    });
                    let next_imports = imports::parse_imports(&src);
                    for next_sup in extract_supertypes(&src, next_kt) {
                        queue.push_back((depth + 1, next_sup, next_imports.clone()));
                    }
                }
            }
        }
    }
    None
}

fn is_java_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

fn is_java_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

fn is_non_type_keyword(word: &str) -> bool {
    matches!(
        word,
        "abstract"
            | "as"
            | "assert"
            | "boolean"
            | "break"
            | "by"
            | "byte"
            | "case"
            | "catch"
            | "char"
            | "class"
            | "const"
            | "continue"
            | "default"
            | "do"
            | "double"
            | "else"
            | "enum"
            | "extends"
            | "false"
            | "final"
            | "finally"
            | "float"
            | "for"
            | "fun"
            | "goto"
            | "if"
            | "implements"
            | "import"
            | "in"
            | "instanceof"
            | "int"
            | "interface"
            | "is"
            | "lateinit"
            | "long"
            | "native"
            | "new"
            | "null"
            | "object"
            | "open"
            | "override"
            | "package"
            | "private"
            | "protected"
            | "public"
            | "record"
            | "return"
            | "sealed"
            | "short"
            | "static"
            | "strictfp"
            | "super"
            | "switch"
            | "synchronized"
            | "this"
            | "throw"
            | "throws"
            | "transient"
            | "true"
            | "try"
            | "val"
            | "var"
            | "void"
            | "volatile"
            | "when"
            | "while"
            | "yield"
    )
}

/// Extract the receiver identifier immediately preceding `.` or Kotlin `?.`
/// for the identifier containing `byte_col`.
pub(super) fn extract_receiver_at(line: &str, byte_col: usize) -> Option<&str> {
    let bytes = line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = byte_col.min(bytes.len());
    if start == bytes.len() || !is_java_ident_byte(bytes[start]) {
        if start > 0 && is_java_ident_byte(bytes[start - 1]) {
            start -= 1;
        } else {
            return None;
        }
    }
    while start > 0 && is_java_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut i = start;
    while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    if i == 0 || bytes[i - 1] != b'.' {
        return None;
    }
    i -= 1;
    // Allow Kotlin safe-call `?.`.
    if i > 0 && bytes[i - 1] == b'?' {
        i -= 1;
    }
    while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    let recv_end = i;
    while i > 0 && is_java_ident_byte(bytes[i - 1]) {
        i -= 1;
    }
    if i == recv_end || !is_java_ident_start(bytes[i]) {
        return None;
    }
    line.get(i..recv_end)
}

fn clean_declared_type_token(raw: &str) -> Option<String> {
    let cutoff = raw.find(['<', '[', '?']).unwrap_or(raw.len());
    let name = raw[..cutoff].trim();
    if name.is_empty()
        || is_non_type_keyword(name)
        || matches!(name, "Any" | "Object")
        || !name
            .bytes()
            .all(|b| is_java_ident_byte(b) || b == b'.')
    {
        return None;
    }
    let last = name.rsplit('.').next().unwrap_or(name);
    if last.is_empty() || is_non_type_keyword(last) || !is_java_ident_start(last.as_bytes()[0]) {
        return None;
    }
    Some(name.to_owned())
}

fn extract_type_before_ident(line: &str, ident_start: usize) -> Option<String> {
    let bytes = line.as_bytes();
    let mut i = ident_start;
    while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    // Skip trailing array brackets `[]` and varargs `...`.
    loop {
        if i >= 3 && &bytes[i - 3..i] == b"..." {
            i -= 3;
        } else if i >= 2 && bytes[i - 2] == b'[' && bytes[i - 1] == b']' {
            i -= 2;
        } else {
            break;
        }
        while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
            i -= 1;
        }
    }
    // Skip balanced generic arguments `<...>` (and Kotlin nullable `?`).
    if i > 0 && bytes[i - 1] == b'?' {
        i -= 1;
    }
    if i > 0 && bytes[i - 1] == b'>' {
        let mut depth = 0usize;
        while i > 0 {
            i -= 1;
            match bytes[i] {
                b'>' => depth += 1,
                b'<' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 {
            return None;
        }
        while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
            i -= 1;
        }
    }
    let type_end = i;
    while i > 0 && (is_java_ident_byte(bytes[i - 1]) || bytes[i - 1] == b'.') {
        i -= 1;
    }
    if i == type_end {
        return None;
    }
    let raw = line.get(i..type_end)?;
    if raw == "var" || raw == "val" {
        return None;
    }
    // Reject member chains where `raw` is preceded by `.` or looks like `return foo`.
    clean_declared_type_token(raw)
}

fn extract_initializer_type(after_eq: &str) -> Option<String> {
    let mut s = after_eq.trim_start();
    if let Some(rest) = s.strip_prefix("new ") {
        s = rest.trim_start();
    }
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '.') {
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let tok = &s[..end];
    let tail = s[end..].trim_start();
    // Require constructor call `(` or generic constructor `<...>` so plain
    // variable copies (`val a = b`) don't look like types.
    if !tail.starts_with('(') && !tail.starts_with('<') {
        return None;
    }
    let last = tok.rsplit('.').next().unwrap_or(tok);
    if !last.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) {
        return None;
    }
    clean_declared_type_token(tok)
}

fn extract_kotlin_annotated_type(after_colon: &str) -> Option<String> {
    let s = after_colon.trim_start();
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '.') {
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    clean_declared_type_token(&s[..end])
}

/// Infer candidate declared type names for `receiver` inside `source`,
/// prioritizing declarations closest before `cursor_row` (0-based).
pub(super) fn infer_receiver_types(
    source: &str,
    receiver: &str,
    cursor_row: usize,
    is_kotlin: bool,
) -> Vec<String> {
    if receiver.is_empty() || is_non_type_keyword(receiver) {
        return Vec::new();
    }
    let cleaned = strip_comments_and_strings(source);
    let mut hits: Vec<(bool, usize, String)> = Vec::new();

    for (line_idx, line) in cleaned.split('\n').enumerate() {
        let bytes = line.as_bytes();
        let recv = receiver.as_bytes();
        let mut from = 0usize;
        while from + recv.len() <= bytes.len() {
            let Some(rel) = bytes[from..]
                .windows(recv.len())
                .position(|w| w == recv)
            else {
                break;
            };
            let pos = from + rel;
            let end = pos + recv.len();
            from = pos + 1;

            let left_ok = pos == 0 || !is_java_ident_byte(bytes[pos - 1]);
            let right_ok = end == bytes.len() || !is_java_ident_byte(bytes[end]);
            if !left_ok || !right_ok {
                continue;
            }
            // Skip member accesses (`this.view`, `obj.view`).
            let mut prev_ws = pos;
            while prev_ws > 0 && matches!(bytes[prev_ws - 1], b' ' | b'\t') {
                prev_ws -= 1;
            }
            if prev_ws > 0 && bytes[prev_ws - 1] == b'.' {
                continue;
            }

            let mut next_ws = end;
            while next_ws < bytes.len() && matches!(bytes[next_ws], b' ' | b'\t') {
                next_ws += 1;
            }
            let next_byte = bytes.get(next_ws).copied();

            // Skip method declarations (`View view(...)`) and calls (`view.foo()`).
            if matches!(next_byte, Some(b'(' | b'.' | b'?')) {
                continue;
            }

            let mut found_type: Option<String> = None;

            // Kotlin typed declaration: `view: View`, `val painting: Painting? = null`.
            if is_kotlin
                && next_byte == Some(b':')
                && bytes.get(next_ws + 1).copied() != Some(b':')
                && let Some(after) = line.get(next_ws + 1..)
            {
                found_type = extract_kotlin_annotated_type(after);
            }

            // Java typed declaration: `View view`, `private Painting painting = null;`,
            // `for (View v : children)`, `catch (IOException e)`.
            if found_type.is_none()
                && matches!(
                    next_byte,
                    None | Some(b'=' | b';' | b',' | b')' | b':')
                )
            {
                found_type = extract_type_before_ident(line, pos);
            }

            // Java `var x = new Foo(...)` / Kotlin `val x = Foo(...)`.
            if found_type.is_none()
                && next_byte == Some(b'=')
                && bytes.get(next_ws + 1).copied() != Some(b'=')
                && let Some(after) = line.get(next_ws + 1..)
                && let Some(init_ty) = extract_initializer_type(after)
            {
                // Require `var`/`val` right before receiver so plain reassignments
                // (`view = new Button()`) still work as a lower-confidence fallback.
                let prefix = line[..pos].trim_end();
                let has_var_kw = prefix.ends_with("var") || prefix.ends_with("val");
                if has_var_kw || found_type.is_none() {
                    found_type = Some(init_ty);
                }
            }

            if let Some(ty) = found_type {
                let before_or_at = line_idx <= cursor_row;
                let dist = cursor_row.abs_diff(line_idx);
                hits.push((before_or_at, dist, ty));
            }
        }
    }

    // Declarations at/before cursor beat declarations after cursor; closer wins.
    hits.sort_by_key(|(before, dist, _)| (!*before, *dist));
    let mut out = Vec::new();
    for (_, _, ty) in hits {
        if out.len() >= MAX_RECEIVER_TYPE_CANDIDATES {
            break;
        }
        if !out.contains(&ty) {
            out.push(ty);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReceiverChain {
    pub(super) base: String,
    pub(super) calls: Vec<String>,
}

fn ident_start_in_line(line: &str, byte_col: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = byte_col.min(bytes.len());
    if start == bytes.len() || !is_java_ident_byte(bytes[start]) {
        if start > 0 && is_java_ident_byte(bytes[start - 1]) {
            start -= 1;
        } else {
            return None;
        }
    }
    while start > 0 && is_java_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    Some(start)
}

fn skip_ws_back(bytes: &[u8], mut i: usize) -> usize {
    while i > 0 && bytes[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    i
}

fn consume_dot_back(bytes: &[u8], i: usize) -> Option<usize> {
    let i = skip_ws_back(bytes, i);
    if i == 0 || bytes[i - 1] != b'.' {
        return None;
    }
    let mut i = i - 1;
    // Allow Kotlin safe-call `?.`.
    if i > 0 && bytes[i - 1] == b'?' {
        i -= 1;
    }
    Some(i)
}

fn skip_balanced_parens_back(bytes: &[u8], mut i: usize) -> Option<usize> {
    if i == 0 || bytes[i - 1] != b')' {
        return None;
    }
    let mut depth = 0usize;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn read_ident_back(s: &str, i: usize) -> Option<(usize, &str)> {
    let bytes = s.as_bytes();
    let end = i;
    let mut start = i;
    while start > 0 && is_java_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start == end || !is_java_ident_start(bytes[start]) {
        return None;
    }
    s.get(start..end).map(|tok| (start, tok))
}

/// Extract a fluent/chained receiver path immediately preceding `.` or `?.`
/// across lines, comments, and balanced `(...)` call arguments.
pub(super) fn extract_receiver_chain(
    text: &str,
    row: usize,
    byte_col: usize,
) -> Option<ReceiverChain> {
    let mut line_start = 0usize;
    let mut target_line = "";
    for (idx, line) in text.split('\n').enumerate() {
        if idx == row {
            target_line = line.trim_end_matches('\r');
            break;
        }
        line_start += line.len() + 1;
    }
    let ident_start = ident_start_in_line(target_line, byte_col)?;
    let target_start = (line_start + ident_start).min(text.len());
    if !text.is_char_boundary(target_start) {
        return None;
    }

    let mut window_start = target_start.saturating_sub(MAX_CHAIN_SCAN_BYTES);
    while window_start < target_start && !text.is_char_boundary(window_start) {
        window_start += 1;
    }
    // Snap forward to a line boundary when possible so leading `//` comments
    // are not truncated mid-line.
    if window_start > 0
        && text.as_bytes().get(window_start - 1) != Some(&b'\n')
        && let Some(nl) = text[window_start..target_start].find('\n')
        && window_start + nl < line_start
    {
        window_start += nl + 1;
    }
    // Also limit lookback line count.
    let window_text = &text[window_start..target_start];
    let mut nl_count = 0usize;
    let mut line_cut = 0usize;
    for (idx, b) in window_text.bytes().enumerate().rev() {
        if b == b'\n' {
            nl_count += 1;
            if nl_count > MAX_CHAIN_SCAN_LINES {
                line_cut = idx + 1;
                break;
            }
        }
    }
    let cleaned = strip_comments_and_strings(&window_text[line_cut..]);
    let bytes = cleaned.as_bytes();
    let mut i = consume_dot_back(bytes, bytes.len())?;

    let mut calls_rev = Vec::new();
    let base: String;
    loop {
        i = skip_ws_back(bytes, i);
        if i == 0 {
            return None;
        }
        if bytes[i - 1] == b')' {
            let open_paren = skip_balanced_parens_back(bytes, i)?;
            let before_paren = skip_ws_back(bytes, open_paren);
            let (id_start, name) = read_ident_back(&cleaned, before_paren)?;
            if is_non_type_keyword(name) {
                return None;
            }
            let before_id = skip_ws_back(bytes, id_start);
            if let Some(prev_dot) = consume_dot_back(bytes, before_id) {
                if calls_rev.len() >= MAX_CHAIN_CALLS {
                    return None;
                }
                calls_rev.push(name.to_owned());
                i = prev_dot;
                continue;
            }
            // Handle `new TypeName().method()`.
            if let Some((_, prev_kw)) = read_ident_back(&cleaned, before_id)
                && prev_kw == "new"
            {
                base = name.to_owned();
                break;
            }
            // Implicit `this.firstCall().secondCall()`.
            if calls_rev.len() >= MAX_CHAIN_CALLS {
                return None;
            }
            calls_rev.push(name.to_owned());
            base = "this".to_owned();
            break;
        }
        let (id_start, name) = read_ident_back(&cleaned, i)?;
        let before_id = skip_ws_back(bytes, id_start);
        // Reject chained field access (`a.b.c()`) so a field is not treated as a method.
        if consume_dot_back(bytes, before_id).is_some() {
            return None;
        }
        if is_non_type_keyword(name) && !matches!(name, "this" | "super") {
            return None;
        }
        base = name.to_owned();
        break;
    }

    calls_rev.reverse();
    Some(ReceiverChain {
        base,
        calls: calls_rev,
    })
}

fn prev_non_empty_line_str<'a>(lines: &[&'a str], idx: usize) -> Option<&'a str> {
    let mut cur = idx;
    for _ in 0..2 {
        if cur == 0 {
            return None;
        }
        cur -= 1;
        let trimmed = lines[cur].trim_end();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

fn has_java_method_terminator(lines: &[&str], start_idx: usize, open_paren: usize) -> bool {
    let mut depth = 0usize;
    let mut closed = false;
    let last_idx = (start_idx + MAX_SIG_LOOKAHEAD_LINES).min(lines.len());
    for (line_idx, line) in lines.iter().enumerate().take(last_idx).skip(start_idx) {
        let bytes = line.as_bytes();
        let mut i = if line_idx == start_idx { open_paren } else { 0 };
        while i < bytes.len() {
            let b = bytes[i];
            if !closed {
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            closed = true;
                        }
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if matches!(b, b'{' | b';') {
                return true;
            }
            let tail = &bytes[i..];
            return (tail.starts_with(b"throws")
                && tail.get(6).is_none_or(|c| !is_java_ident_byte(*c)))
                || (tail.starts_with(b"default")
                    && tail.get(7).is_none_or(|c| !is_java_ident_byte(*c)));
        }
    }
    false
}

fn extract_kotlin_return_type(lines: &[&str], start_idx: usize, open_paren: usize) -> Option<String> {
    let mut depth = 0usize;
    let mut closed = false;
    let last_idx = (start_idx + MAX_SIG_LOOKAHEAD_LINES).min(lines.len());
    for (line_idx, line) in lines.iter().enumerate().take(last_idx).skip(start_idx) {
        let bytes = line.as_bytes();
        let mut i = if line_idx == start_idx { open_paren } else { 0 };
        while i < bytes.len() {
            let b = bytes[i];
            if !closed {
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            closed = true;
                        }
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if b == b':' && bytes.get(i + 1).copied() != Some(b':') {
                return line.get(i + 1..).and_then(extract_kotlin_annotated_type);
            }
            return None;
        }
    }
    None
}

/// Extract the declared return type name of `method` from a Java or Kotlin source file.
pub(super) fn extract_method_return_type(
    source: &str,
    method: &str,
    is_kotlin: bool,
) -> Option<String> {
    if method.is_empty() || is_non_type_keyword(method) {
        return None;
    }
    let cleaned = strip_comments_and_strings(source);
    let lines: Vec<&str> = cleaned.split('\n').collect();
    let needle = method.as_bytes();

    for (line_idx, line) in lines.iter().enumerate() {
        let bytes = line.as_bytes();
        let mut from = 0usize;
        while from + needle.len() <= bytes.len() {
            let Some(rel) = bytes[from..]
                .windows(needle.len())
                .position(|w| w == needle)
            else {
                break;
            };
            let pos = from + rel;
            let end = pos + needle.len();
            from = pos + 1;

            let left_ok = pos == 0 || !is_java_ident_byte(bytes[pos - 1]);
            let right_ok = end == bytes.len() || !is_java_ident_byte(bytes[end]);
            if !left_ok || !right_ok {
                continue;
            }

            let mut after = end;
            while after < bytes.len() && matches!(bytes[after], b' ' | b'\t') {
                after += 1;
            }
            if bytes.get(after).copied() != Some(b'(') {
                continue;
            }

            let prefix = line[..pos].trim_end();
            if is_kotlin {
                let is_fun = prefix
                    .rsplit(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '$')))
                    .find(|tok| !tok.is_empty())
                    == Some("fun")
                    || (prefix.ends_with('.') && prefix.contains("fun "));
                if is_fun
                    && let Some(ret) = extract_kotlin_return_type(&lines, line_idx, after)
                {
                    return Some(ret);
                }
                continue;
            }

            if prefix.ends_with('.') || prefix.ends_with("::") {
                continue;
            }
            if !has_java_method_terminator(&lines, line_idx, after) {
                continue;
            }
            let ret_ty = if prefix.is_empty() {
                prev_non_empty_line_str(&lines, line_idx)
                    .and_then(|prev| extract_type_before_ident(prev, prev.len()))
            } else {
                extract_type_before_ident(line, pos)
            };
            if let Some(ty) = ret_ty {
                return Some(ty);
            }
        }
    }
    None
}

type CachedTypeFile = (PathBuf, String, imports::JavaImports, bool);

struct ChainLoader<'a> {
    root: &'a Path,
    source_roots: &'a [PathBuf],
    cache: std::collections::HashMap<PathBuf, Option<CachedTypeFile>>,
    reads: usize,
    cancel: &'a dyn Fn() -> bool,
}

impl<'a> ChainLoader<'a> {
    fn new(root: &'a Path, source_roots: &'a [PathBuf], cancel: &'a dyn Fn() -> bool) -> Self {
        Self {
            root,
            source_roots,
            cache: std::collections::HashMap::new(),
            reads: 0,
            cancel,
        }
    }

    fn load(&mut self, cand: &Path) -> Option<&CachedTypeFile> {
        if (self.cancel)() || !cand.starts_with(self.root) || !cand.is_file() {
            return None;
        }
        let canon = fs::canonicalize(cand).ok()?;
        if !self.cache.contains_key(&canon) {
            if self.reads >= MAX_SUPERTYPE_READS {
                return None;
            }
            self.reads += 1;
            let entry = read_safe_text(self.root, cand).map(|src| {
                let is_kt = cand.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("kt") || e.eq_ignore_ascii_case("kts")
                });
                let imps = imports::parse_imports(&src);
                (cand.to_path_buf(), src, imps, is_kt)
            });
            self.cache.insert(canon.clone(), entry);
        }
        self.cache.get(&canon).and_then(Option::as_ref)
    }

    fn find_return_type(
        &mut self,
        start_type: &str,
        start_imports: &imports::JavaImports,
        method: &str,
    ) -> Option<(String, imports::JavaImports)> {
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back((0usize, start_type.to_owned(), start_imports.clone()));

        while let Some((depth, cur_type, cur_imports)) = queue.pop_front() {
            if (self.cancel)() || self.reads >= MAX_SUPERTYPE_READS {
                return None;
            }
            let rel_paths = imports::candidate_relative_paths(&cur_type, &cur_imports);
            for base in self.source_roots {
                for rel in &rel_paths {
                    if (self.cancel)() {
                        return None;
                    }
                    let cand = base.join(rel);
                    if !cand.starts_with(self.root) || !cand.is_file() {
                        continue;
                    }
                    let Ok(canon) = fs::canonicalize(&cand) else {
                        continue;
                    };
                    if !visited.insert(canon) {
                        continue;
                    }
                    let Some((_, src, file_imports, is_kt)) = self.load(&cand) else {
                        continue;
                    };
                    if let Some(ret_ty) = extract_method_return_type(src, method, *is_kt) {
                        return Some((ret_ty, file_imports.clone()));
                    }
                    if depth < MAX_SUPERTYPE_DEPTH {
                        for sup in extract_supertypes(src, *is_kt) {
                            queue.push_back((depth + 1, sup, file_imports.clone()));
                        }
                    }
                }
            }
        }
        None
    }

    fn find_symbol(
        &mut self,
        start_type: &str,
        start_imports: &imports::JavaImports,
        symbol: &str,
    ) -> Option<(PathBuf, u32, String, String)> {
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back((0usize, start_type.to_owned(), start_imports.clone()));

        while let Some((depth, cur_type, cur_imports)) = queue.pop_front() {
            if (self.cancel)() || self.reads >= MAX_SUPERTYPE_READS {
                return None;
            }
            let rel_paths = imports::candidate_relative_paths(&cur_type, &cur_imports);
            for base in self.source_roots {
                for rel in &rel_paths {
                    if (self.cancel)() {
                        return None;
                    }
                    let cand = base.join(rel);
                    if !cand.starts_with(self.root) || !cand.is_file() {
                        continue;
                    }
                    let Ok(canon) = fs::canonicalize(&cand) else {
                        continue;
                    };
                    if !visited.insert(canon) {
                        continue;
                    }
                    let Some((resolved_path, src, file_imports, is_kt)) = self.load(&cand) else {
                        continue;
                    };
                    if let Some(hit) = fallback::find_same_file_match(src, symbol, resolved_path) {
                        return Some((resolved_path.clone(), hit.line, cur_type, src.clone()));
                    }
                    if depth < MAX_SUPERTYPE_DEPTH {
                        for sup in extract_supertypes(src, *is_kt) {
                            queue.push_back((depth + 1, sup, file_imports.clone()));
                        }
                    }
                }
            }
        }
        None
    }
}

fn try_receiver_chain(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    (chain, symbol, row): (&ReceiverChain, &str, usize),
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() || chain.calls.is_empty() {
        return None;
    }

    let mut loader = ChainLoader::new(root, source_roots, cancel);

    if chain.base == "this" {
        let mut cur_type = extract_method_return_type(text, &chain.calls[0], is_kotlin)?;
        let mut cur_imports = parsed.clone();
        for call in &chain.calls[1..] {
            if cancel() {
                return None;
            }
            let (next_ty, next_imports) = loader.find_return_type(&cur_type, &cur_imports, call)?;
            cur_type = next_ty;
            cur_imports = next_imports;
        }
        if let Some((path, line, owner_type, src)) =
            loader.find_symbol(&cur_type, &cur_imports, symbol)
        {
            let mut items = Vec::new();
            push_symbol(&mut items, root, &path, line, symbol, &src);
            if !items.is_empty() {
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note: format!("Java/Kotlin 链式调用定位（{owner_type}.{symbol}，免 JDT LS）"),
                    items,
                });
            }
        }
        return None;
    }

    let initial_states: Vec<(String, imports::JavaImports)> = if chain.base == "super" {
        extract_supertypes(text, is_kotlin)
            .into_iter()
            .map(|sup| (sup, parsed.clone()))
            .collect()
    } else {
        let mut type_candidates = infer_receiver_types(text, &chain.base, row, is_kotlin);
        if type_candidates.is_empty()
            && chain
                .base
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_uppercase)
        {
            type_candidates.push(chain.base.clone());
        }
        type_candidates
            .into_iter()
            .map(|ty| (ty, parsed.clone()))
            .collect()
    };

    for (start_type, start_imports) in initial_states {
        if cancel() {
            return None;
        }
        let mut cur_type = start_type.clone();
        let mut cur_imports = start_imports;
        let mut ok = true;
        for call in &chain.calls {
            if cancel() {
                return None;
            }
            let Some((next_ty, next_imports)) =
                loader.find_return_type(&cur_type, &cur_imports, call)
            else {
                ok = false;
                break;
            };
            cur_type = next_ty;
            cur_imports = next_imports;
        }
        if !ok {
            continue;
        }
        if let Some((path, line, owner_type, src)) =
            loader.find_symbol(&cur_type, &cur_imports, symbol)
        {
            let mut items = Vec::new();
            push_symbol(&mut items, root, &path, line, symbol, &src);
            if !items.is_empty() {
                let note = if owner_type == start_type {
                    format!("Java/Kotlin 链式调用定位（{owner_type}.{symbol}，免 JDT LS）")
                } else {
                    format!(
                        "Java/Kotlin 链式调用定位（{start_type} → {owner_type}.{symbol}，免 JDT LS）"
                    )
                };
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note,
                    items,
                });
            }
        }
        if let Some(svc_res) = try_aosp_service_or_aidl(
            root,
            file_path,
            source_roots,
            &cur_imports,
            &cur_type,
            symbol,
            cancel,
        ) {
            return Some(svc_res);
        }
    }
    let _ = file_path;
    None
}

fn try_receiver_member(
    root: &Path,
    (file_path, text, is_kotlin): (&Path, &str, bool),
    parsed: &imports::JavaImports,
    source_roots: &[PathBuf],
    (receiver, symbol, row): (&str, &str, usize),
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if receiver == "this" || cancel() {
        return None;
    }
    if receiver == "super" {
        return try_supertype_chain_at(
            root,
            (file_path, text, is_kotlin),
            parsed,
            source_roots,
            symbol,
            Some(row),
            cancel,
        );
    }

    let mut type_candidates = infer_receiver_types(text, receiver, row, is_kotlin);
    if type_candidates.is_empty()
        && receiver
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_uppercase)
    {
        type_candidates.push(receiver.to_owned());
    }
    if type_candidates.is_empty() {
        return None;
    }

    let mut visited = HashSet::new();
    let mut reads = 0usize;
    for type_name in type_candidates {
        if cancel() || reads >= MAX_SUPERTYPE_READS {
            return None;
        }
        // Check same-file nested type (`OnUidImportanceListener mListener; mListener.onUidImportance()`).
        if let Some(line) = find_nested_type_member(text, &type_name, symbol, file_path) {
            let mut items = Vec::new();
            push_symbol(&mut items, root, file_path, line, symbol, text);
            if !items.is_empty() {
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note: format!(
                        "Java/Kotlin 嵌套类型成员定位（{type_name}.{symbol}，免 JDT LS）"
                    ),
                    items,
                });
            }
        }
        let rel_paths = imports::candidate_relative_paths(&type_name, parsed);
        for base in source_roots {
            for rel in &rel_paths {
                if cancel() || reads >= MAX_SUPERTYPE_READS {
                    return None;
                }
                let cand = base.join(rel);
                if !cand.starts_with(root) || !cand.is_file() {
                    continue;
                }
                let Ok(canon) = fs::canonicalize(&cand) else {
                    continue;
                };
                if !visited.insert(canon) {
                    continue;
                }
                reads += 1;
                let Some(src) = read_safe_text(root, &cand) else {
                    continue;
                };
                if let Some(hit) = fallback::find_same_file_match(&src, symbol, &cand) {
                    let mut items = Vec::new();
                    push_symbol(&mut items, root, &cand, hit.line, symbol, &src);
                    if !items.is_empty() {
                        return Some(Matches {
                            source: Provider::Jdtls,
                            fallback: None,
                            note: format!(
                                "Java/Kotlin 成员方法定位（{type_name}.{symbol}，免 JDT LS）"
                            ),
                            items,
                        });
                    }
                }
                let target_kt = cand.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("kt") || e.eq_ignore_ascii_case("kts")
                });
                let target_imports = imports::parse_imports(&src);
                if let Some(mut inherited) = try_supertype_chain(
                    root,
                    (&cand, &src, target_kt),
                    &target_imports,
                    source_roots,
                    symbol,
                    cancel,
                ) {
                    inherited.note = format!(
                        "Java/Kotlin 成员方法定位（{type_name} → {}）",
                        inherited
                            .note
                            .trim_start_matches("Java/Kotlin 父类/接口链定位（")
                            .trim_end_matches('）')
                    );
                    return Some(inherited);
                }
            }
        }
        // Cross-layer AOSP Manager -> Service / `.aidl` resolution.
        if let Some(svc_res) = try_aosp_service_or_aidl(
            root,
            file_path,
            source_roots,
            parsed,
            &type_name,
            symbol,
            cancel,
        ) {
            return Some(svc_res);
        }
    }
    None
}

fn try_java_file(
    root: &Path,
    file: &str,
    text: &str,
    row: usize,
    col: usize,
    fallback_symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() {
        return None;
    }
    let file_path = root.join(file);
    let is_kotlin = file
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("kt") || ext.eq_ignore_ascii_case("kts"));
    let line_str = text
        .split('\n')
        .nth(row)
        .unwrap_or_default()
        .trim_end_matches('\r');
    let byte_col = line_str
        .char_indices()
        .nth(col)
        .map_or(line_str.len(), |(i, _)| i);
    let symbol = fallback::extract_identifier_at(line_str, byte_col)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_symbol);
    if symbol.is_empty() {
        return None;
    }
    let parsed = imports::parse_imports(text);

    // 1. JNI Java -> C/C++ bridge when cursor is on a native/external method.
    if let Some(jni_res) =
        try_jni_java_to_cpp(root, &file_path, text, is_kotlin, &parsed, symbol, cancel)
    {
        return Some(jni_res);
    }

    // 2. AIDL / HIDL source-first penetration (prefer `.aidl`/`.hal` over generated stubs).
    let aidl_sym = if fallback_symbol.contains('.') {
        fallback_symbol
    } else {
        symbol
    };
    if let Some(aidl_res) = try_aidl_or_hidl(root, &file_path, &parsed, aidl_sym, cancel) {
        return Some(aidl_res);
    }

    let source_roots = roots::candidate_source_roots(&file_path, root);

    // 3. Receiver member resolution (`view.setSelected()`, `painting.clear()`, `super.foo()`, `View.bar()`).
    if let Some(receiver) = extract_receiver_at(line_str, byte_col)
        && let Some(recv_res) = try_receiver_member(
            root,
            (&file_path, text, is_kotlin),
            &parsed,
            &source_roots,
            (receiver, symbol, row),
            cancel,
        )
    {
        return Some(recv_res);
    }

    // 4. Fluent / chained call resolution across lines (`bar.animate().translationY(...).withEndAction(...)`).
    if let Some(chain) = extract_receiver_chain(text, row, byte_col) {
        if chain.calls.is_empty() {
            if let Some(recv_res) = try_receiver_member(
                root,
                (&file_path, text, is_kotlin),
                &parsed,
                &source_roots,
                (&chain.base, symbol, row),
                cancel,
            ) {
                return Some(recv_res);
            }
        } else if let Some(chain_res) = try_receiver_chain(
            root,
            (&file_path, text, is_kotlin),
            &parsed,
            &source_roots,
            (&chain, symbol, row),
            cancel,
        ) {
            return Some(chain_res);
        }
    }

    // 5. Instant same-file declaration lookup.
    if let Some(hit) = fallback::find_same_file_match(text, symbol, &file_path) {
        let mut items = Vec::new();
        push_symbol(&mut items, root, &file_path, hit.line, symbol, text);
        if !items.is_empty() {
            return Some(Matches {
                source: Provider::Jdtls,
                fallback: None,
                note: "Java/Kotlin 当前文件快速定位（免 JDT LS）".into(),
                items,
            });
        }
    }

    // 5. Cross-file import / package / AOSP root lookup (bounded 64 file reads).
    let rel_paths = imports::candidate_relative_paths(symbol, &parsed);
    if !rel_paths.is_empty() && !source_roots.is_empty() {
        let hits = fallback::resolve_via_candidates(
            symbol,
            &rel_paths,
            &source_roots,
            |p| read_safe_text(root, p),
            cancel,
        );
        let mut items = Vec::new();
        for hit in hits {
            if let Some(src) = read_safe_text(root, &hit.path) {
                push_symbol(&mut items, root, &hit.path, hit.line, symbol, &src);
            }
        }
        if !items.is_empty() {
            return Some(Matches {
                source: Provider::Jdtls,
                fallback: None,
                note: "Java/Kotlin 快速定位（import/包路径，免 JDT LS）".into(),
                items,
            });
        }
    }

    // 6. Bounded superclass / interface chain fallback (including enclosing
    // anonymous classes like `new Handler() { ... sendEmptyMessageDelayed(...) }`).
    if !source_roots.is_empty()
        && let Some(super_res) = try_supertype_chain_at(
            root,
            (&file_path, text, is_kotlin),
            &parsed,
            &source_roots,
            symbol,
            Some(row),
            cancel,
        )
    {
        return Some(super_res);
    }
    None
}

fn is_java_or_kt_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("java") || ext.eq_ignore_ascii_case("kt"))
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

fn try_cpp_reverse_jni(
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

/// Entry point wired into `crates/remote-agent/src/index.rs` for live F12 calls.
pub(crate) fn try_fast_navigate(
    root: &Path,
    file: &str,
    text: &str,
    row: usize,
    col: usize,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if is_java_or_kotlin(file) {
        try_java_file(root, file, text, row, col, symbol, cancel)
    } else if is_cpp_like(file) {
        try_cpp_reverse_jni(root, file, text, row, symbol, cancel)
    } else {
        None
    }
}
