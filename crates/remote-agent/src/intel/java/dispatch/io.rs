//! Shared traversal limits, path confinement, safe file I/O, and symbol helpers.

use crate::tags::Symbol;
use std::fs;
use std::path::Path;

pub(super) const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;
pub(super) const MAX_HITS: usize = 20;
pub(super) const MAX_SUPERTYPE_DEPTH: usize = 3;
pub(super) const MAX_SUPERTYPE_READS: usize = 24;

pub(super) fn is_java_or_kotlin(file: &str) -> bool {
    matches!(
        file.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("java" | "kt" | "kts")
    )
}

pub(super) fn is_cpp_like(file: &str) -> bool {
    matches!(
        file.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("c" | "cc" | "cpp" | "cxx" | "h" | "hpp")
    )
}

pub(super) fn is_java_or_kt_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("java") || ext.eq_ignore_ascii_case("kt"))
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

pub(super) fn read_safe_text(root: &Path, path: &Path) -> Option<String> {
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

pub(super) fn push_symbol(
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
