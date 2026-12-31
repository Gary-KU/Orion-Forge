//! Live F12 coordinator for zero-build Java/Kotlin navigation, AIDL/HIDL
//! source-first resolution, and bidirectional JNI Java <-> C/C++ jumps.
//!
//! Every emitted `Symbol` is strictly confined within `root`, uses a visible
//! relative POSIX path, 1-based line numbers, and a bounded printable signature.

mod aosp;
mod chain;
mod chain_parse;
mod io;
mod jni_aidl;
mod lex;
mod nested;
mod receiver;
mod supertypes;

pub(super) use chain_parse::extract_receiver_chain;
pub(super) use receiver::extract_receiver_at;
#[cfg(test)]
pub(super) use chain_parse::{ReceiverChain, extract_method_return_type};
#[cfg(test)]
pub(super) use receiver::infer_receiver_types;
#[cfg(test)]
pub(super) use supertypes::{extract_enclosing_supertypes, extract_supertypes};

use super::{fallback, imports, roots};
use crate::index::{Matches, Provider};
use chain::try_receiver_chain;
use io::{is_cpp_like, is_java_or_kotlin, push_symbol, read_safe_text};
use jni_aidl::{try_aidl_or_hidl, try_cpp_reverse_jni, try_jni_java_to_cpp};
use receiver::try_receiver_member;
use std::path::Path;
use supertypes::try_supertype_chain_at;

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
