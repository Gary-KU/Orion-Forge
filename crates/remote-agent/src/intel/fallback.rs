//! Fast, bounded C/C++ definition fallback when `compile_commands.json` and
//! ctags are unavailable or return no hits. Walks `#include` headers, paired
//! implementation `.cpp`/`.c` files, and local module sources strictly inside
//! the authorized project root without following symlinks.
use super::clang::canonical;
use crate::index::{Symbol, relative};
use forge_project::{binary_or_private, public_name};
use forge_remote::toolchain::printable;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const TIME_BUDGET: Duration = Duration::from_millis(1500);
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_HEADERS: usize = 96;
const MAX_MODULE_FILES: usize = 128;
const MAX_RESULTS: usize = 16;
const MAX_SIG_BYTES: usize = 256;

const AOSP_MARKERS: &[(&str, bool)] = &[
    ("system/libhidl/transport/include", true),
    ("system/core/include", true),
    ("frameworks/native/include", true),
    ("build/envsetup.sh", false),
];

const AOSP_INCLUDE_ROOTS: &[&str] = &[
    "system/libhidl/transport/include",
    "system/libhidl/base/include",
    "system/core/include",
    "system/core/libutils/include",
    "system/core/libcutils/include",
    "system/logging/liblog/include",
    "system/libbase/include",
    "system/libhwbinder/include",
    "frameworks/native/include",
    "frameworks/native/libs/binder/include",
    "frameworks/native/libs/binder/ndk/include_cpp",
    "frameworks/native/libs/binder/ndk/include_ndk",
    "frameworks/native/libs/binder/ndk/include_platform",
    "frameworks/native/libs/utils/include",
    "system/core/libsystem/include",
    "hardware/libhardware/include",
    "hardware/libhardware/modules/include",
    "hardware/interfaces",
    "bionic/libc/include",
];

struct Budget<'a> {
    deadline: Instant,
    cancel: &'a dyn Fn() -> bool,
}

impl<'a> Budget<'a> {
    fn new(cancel: &'a dyn Fn() -> bool) -> Self {
        Self {
            deadline: Instant::now() + TIME_BUDGET,
            cancel,
        }
    }

    fn expired(&self) -> bool {
        (self.cancel)() || Instant::now() >= self.deadline
    }
}

#[derive(Clone, Debug)]
struct Candidate {
    priority: u8,
    path: String,
    line: u32,
    signature: String,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn valid_symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes().all(is_ident_byte)
        && s.as_bytes().first().is_some_and(|b| !b.is_ascii_digit())
        && printable(s)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn safe_dir(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let norm = normalize_lexical(candidate);
    if !norm.starts_with(root) {
        return None;
    }
    let meta = fs::symlink_metadata(&norm).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let canon = canonical(&norm)?;
    (canon == norm && canon.starts_with(root) && canon.is_dir()).then_some(canon)
}

fn safe_file(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let norm = normalize_lexical(candidate);
    if !norm.starts_with(root) {
        return None;
    }
    let meta = fs::symlink_metadata(&norm).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let canon = canonical(&norm)?;
    (canon == norm && canon.starts_with(root) && canon.is_file()).then_some(canon)
}

fn relative_posix(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let raw = rel.to_str()?;
    let posix = raw.replace('\\', "/");
    relative(&posix).then_some(posix)
}

fn is_header_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "h" | "hpp" | "hh" | "hxx"
            )
        })
}

fn is_c_cpp_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "h" | "hpp" | "hh" | "hxx" | "c" | "cpp" | "cc" | "cxx"
            )
        })
}

fn skip_dir_name(name: &str) -> bool {
    name.is_empty()
        || name.starts_with('.')
        || name == "out"
        || name.starts_with("out_")
        || matches!(name, "prebuilts" | "build" | "node_modules")
        || !public_name(name)
}

fn read_source_file(root: &Path, path: &Path, budget: &Budget<'_>) -> Option<(PathBuf, String)> {
    if budget.expired() {
        return None;
    }
    let canon = safe_file(root, path)?;
    let mut options = File::options();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let fd = options.open(&canon).ok()?;
    let meta = fd.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let cap = meta.len().min(MAX_FILE_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    fd.take(MAX_FILE_BYTES).read_to_end(&mut buf).ok()?;
    if binary_or_private(&buf) {
        return None;
    }
    Some((canon, String::from_utf8_lossy(&buf).into_owned()))
}


mod scan;
mod syntax;
#[cfg(test)]
mod tests;

use scan::*;
use syntax::*;

/// Fast C/C++ definition fallback searching `#include` headers, paired
/// implementation `.cpp`/`.c` files, the current document, and nearby module
/// sources strictly within `root`.
pub(crate) fn find_definition(
    root: &Path,
    file: &Path,
    doc_text: &str,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Vec<Symbol> {
    if !valid_symbol(symbol) || cancel() {
        return Vec::new();
    }
    let budget = Budget::new(cancel);
    let Some(canon_root) = canonical(root) else {
        return Vec::new();
    };
    if !canon_root.is_dir() {
        return Vec::new();
    }

    // Rebase `file` onto `canon_root` when caller passed a non-canonical root.
    let rebased = file
        .strip_prefix(root)
        .ok()
        .map(|rel| canon_root.join(rel))
        .unwrap_or_else(|| file.to_path_buf());
    let norm_file = normalize_lexical(&rebased);
    let active_file = if let Ok(meta) = fs::symlink_metadata(&norm_file) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Vec::new();
        }
        let Some(canon) = canonical(&norm_file) else {
            return Vec::new();
        };
        if canon != norm_file || !canon.starts_with(&canon_root) {
            return Vec::new();
        }
        canon
    } else if norm_file.starts_with(&canon_root) {
        norm_file
    } else {
        return Vec::new();
    };

    let Some(file_dir) = active_file
        .parent()
        .and_then(|dir| safe_dir(&canon_root, dir))
    else {
        return Vec::new();
    };

    // Step 1: Locate `aosp_base` and build include search roots.
    let (aosp_base, found_aosp) = locate_aosp_base(&canon_root, &file_dir);
    let include_roots = collect_include_roots(&canon_root, &file_dir, &aosp_base);

    let mut visited: HashSet<PathBuf> = HashSet::new();
    visited.insert(active_file.clone());
    let mut candidates: Vec<Candidate> = Vec::new();

    // Scan current document text first (zero disk I/O).
    if let Some(rel) = relative_posix(&canon_root, &active_file) {
        candidates.extend(scan_text_for_definitions(
            &rel,
            doc_text,
            symbol,
            is_header_path(&active_file),
        ));
    }

    // Step 2: Follow `#include` header chain (depth 0 + 1-level indirect) and
    // auto-discover paired sibling `.cpp`/`.c` implementations for matched headers.
    let mut header_queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    let mut queued_headers: HashSet<PathBuf> = HashSet::new();
    for (inc, angled) in extract_includes(doc_text) {
        if budget.expired() {
            break;
        }
        if let Some(resolved) =
            resolve_include(&canon_root, &file_dir, &inc, angled, &include_roots)
            && queued_headers.insert(resolved.clone())
        {
            header_queue.push_back((resolved, 0));
        }
    }

    let mut headers_read = 0usize;
    while let Some((hdr_path, depth)) = header_queue.pop_front() {
        if budget.expired() || headers_read >= MAX_HEADERS {
            break;
        }
        if !visited.insert(hdr_path.clone()) {
            continue;
        }
        let Some((canon_hdr, content)) = read_source_file(&canon_root, &hdr_path, &budget) else {
            continue;
        };
        headers_read += 1;

        let hdr_hits = match relative_posix(&canon_root, &canon_hdr) {
            Some(rel) => {
                scan_text_for_definitions(&rel, &content, symbol, is_header_path(&canon_hdr))
            }
            None => Vec::new(),
        };

        if !hdr_hits.is_empty() {
            candidates.extend(hdr_hits);
            for sibling in sibling_sources(&canon_root, &canon_hdr) {
                if budget.expired() {
                    break;
                }
                if !visited.insert(sibling.clone()) {
                    continue;
                }
                if let Some((canon_src, src_text)) =
                    read_source_file(&canon_root, &sibling, &budget)
                    && let Some(rel) = relative_posix(&canon_root, &canon_src)
                {
                    candidates.extend(scan_text_for_definitions(&rel, &src_text, symbol, false));
                }
            }
        }

        if depth < 1
            && !budget.expired()
            && let Some(hdr_dir) = canon_hdr.parent()
        {
            for (inc, angled) in extract_includes(&content) {
                if budget.expired() {
                    break;
                }
                if let Some(resolved) =
                    resolve_include(&canon_root, hdr_dir, &inc, angled, &include_roots)
                    && queued_headers.insert(resolved.clone())
                {
                    header_queue.push_back((resolved, depth + 1));
                }
            }
        }
    }

    // Step 3: Scan current module directory (up to 2 levels up) if we have not
    // yet found a Priority 1 function implementation definition.
    let has_impl = candidates.iter().any(|c| c.priority == 1);
    if !has_impl && !budget.expired() {
        scan_module_dirs(
            &canon_root,
            &file_dir,
            &aosp_base,
            found_aosp,
            symbol,
            &mut visited,
            &mut candidates,
            &budget,
        );
    }

    // Step 4: Deduplicate by `(path, line)` keeping best priority, sort, cap.
    let mut dedup: HashMap<(String, u32), Candidate> = HashMap::new();
    for cand in candidates {
        let key = (cand.path.clone(), cand.line);
        match dedup.get_mut(&key) {
            Some(existing) if cand.priority < existing.priority => *existing = cand,
            Some(_) => {}
            None => {
                dedup.insert(key, cand);
            }
        }
    }

    let mut ranked: Vec<Candidate> = dedup.into_values().collect();
    ranked.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
    ranked.truncate(MAX_RESULTS);

    ranked
        .into_iter()
        .map(|c| Symbol {
            path: c.path,
            line: c.line,
            name: symbol.to_owned(),
            signature: c.signature,
        })
        .collect()
}
