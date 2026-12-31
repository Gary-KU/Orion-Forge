//! JNI Java → C/C++ bridge lookup helpers.
//!
//! Computes JNI mangled export names from Java package/class/method components
//! and scans C/C++ sources for both direct `Java_...` function definitions and
//! `JNINativeMethod` dynamic registration table entries.

use std::{
    ffi::OsStr,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

mod exports;
mod lexer;
mod native_table;
#[cfg(test)]
mod tests;

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const SKIP_DIRS: &[&str] = &[
    "out",
    "out_sys",
    "out_vnd",
    "out_hal",
    "out_krn",
    ".git",
    ".repo",
    "prebuilts",
    "node_modules",
    "build",
];
const CPP_EXTENSIONS: &[&str] = &["c", "cc", "cpp", "cxx", "h", "hpp"];

/// A C/C++ source location matching a JNI native method binding.
///
/// `line` and `col` are 1-based (UTF-8 character column).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JniCppHit {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub matched_form: JniMatchForm,
}

/// How the JNI binding was expressed in C/C++ source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JniMatchForm {
    /// Direct exported symbol such as `Java_com_example_Foo_bar(...)`.
    MangledExport,
    /// Dynamic registration entry such as `{ "bar", "()V", (void*)bar }`,
    /// `MAKE_JNI_NATIVE_METHOD(...)`, or `NATIVE_METHOD(Class, bar, sig)`.
    NativeMethodTable,
}

/// Escape a single JNI name segment according to the JNI specification:
/// - ASCII alphanumeric characters are kept verbatim.
/// - `_` → `_1`
/// - `;` → `_2`
/// - `[` → `_3`
/// - All other characters (including `$` and non-ASCII Unicode scalars) are
///   encoded as `_0xxxx` using lowercase 4-digit hex UTF-16 code units.
pub fn jni_escape(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    let mut utf16 = [0u16; 2];
    for ch in segment.chars() {
        match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' => out.push(ch),
            '_' => out.push_str("_1"),
            ';' => out.push_str("_2"),
            '[' => out.push_str("_3"),
            other => {
                for unit in other.encode_utf16(&mut utf16) {
                    let _ = write!(out, "_0{unit:04x}");
                }
            }
        }
    }
    out
}

/// Produce candidate JNI mangled export names `Java_<pkg>_<Class>_<method>`.
///
/// When `class_name` contains nested class separators (`.` or `/`), both the
/// standard `$`-escaped form (`Outer_00024Inner`) and the `_`-joined form
/// (`Outer_Inner`) are returned.
pub fn jni_symbol_names(package: Option<&str>, class_name: &str, method: &str) -> Vec<String> {
    let class_parts: Vec<&str> = class_name
        .trim()
        .split(['.', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    if class_parts.is_empty() || method.is_empty() {
        return Vec::new();
    }

    let pkg_prefix = package
        .map(|p| {
            p.trim()
                .split(['.', '/'])
                .filter(|s| !s.is_empty())
                .map(jni_escape)
                .collect::<Vec<_>>()
                .join("_")
        })
        .filter(|s| !s.is_empty());

    let escaped_method = jni_escape(method);
    let mut class_variants = Vec::with_capacity(2);
    if class_parts.len() > 1 {
        class_variants.push(jni_escape(&class_parts.join("$")));
        class_variants.push(
            class_parts
                .iter()
                .map(|s| jni_escape(s))
                .collect::<Vec<_>>()
                .join("_"),
        );
    } else {
        class_variants.push(jni_escape(class_parts[0]));
    }

    let mut out = Vec::with_capacity(class_variants.len());
    for cls in class_variants {
        let name = match &pkg_prefix {
            Some(pkg) => format!("Java_{pkg}_{cls}_{escaped_method}"),
            None => format!("Java_{cls}_{escaped_method}"),
        };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Search a C/C++ source string for direct `Java_...` function definitions and
/// `JNINativeMethod` registration table entries.
pub fn search_cpp_source(
    source: &str,
    path: &Path,
    mangled_names: &[String],
    method: &str,
) -> Vec<JniCppHit> {
    if source.is_empty() || (mangled_names.is_empty() && method.is_empty()) {
        return Vec::new();
    }

    let lexed = lexer::LexedCpp::new(source);
    let mut hits = Vec::new();

    if !mangled_names.is_empty() {
        exports::find_mangled_exports(source, &lexed, path, mangled_names, &mut hits);
    }

    if !method.is_empty() {
        native_table::find_brace_native_method_entries(source, &lexed, path, method, &mut hits);
        native_table::find_make_jni_native_method_entries(source, &lexed, path, method, &mut hits);
        native_table::find_native_method_macro_entries(source, &lexed, path, method, &mut hits);
    }

    hits.sort_by_key(|h| {
        (
            h.line,
            h.col,
            match h.matched_form {
                JniMatchForm::MangledExport => 0u8,
                JniMatchForm::NativeMethodTable => 1u8,
            },
        )
    });
    hits.dedup_by(|a, b| a.line == b.line && a.col == b.col && a.matched_form == b.matched_form);
    hits
}

/// Recursively scan `dir` for C/C++ files matching `mangled_names` or `method`.
///
/// Only files with extensions `.c`, `.cc`, `.cpp`, `.cxx`, `.h`, `.hpp` are
/// read. Directories named `out`, `.git`, `prebuilts`, and `node_modules` are
/// skipped. Symlinks are not followed. Traversal stops once `max_files` source
/// files have been scanned or `cancelled()` returns `true`.
pub fn scan_jni_dir(
    dir: &Path,
    mangled_names: &[String],
    method: &str,
    max_files: usize,
    cancelled: impl Fn() -> bool,
) -> Vec<JniCppHit> {
    if max_files == 0 || (mangled_names.is_empty() && method.is_empty()) || cancelled() {
        return Vec::new();
    }

    let mut stack = vec![dir.to_path_buf()];
    let mut hits = Vec::new();
    let mut scanned = 0usize;

    while let Some(current) = stack.pop() {
        if cancelled() || scanned >= max_files {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&current) else {
            continue;
        };

        let mut entries: Vec<(OsStrBuf, PathBuf, fs::FileType)> = Vec::new();
        for entry in read_dir.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            entries.push((entry.file_name(), entry.path(), ft));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        // Push subdirectories in reverse order so the stack pops them in sorted order.
        let mut subdirs = Vec::new();
        for (name, path, ft) in entries {
            if cancelled() || scanned >= max_files {
                return hits;
            }
            if ft.is_dir() {
                if !is_skipped_dir(name.as_os_str()) {
                    subdirs.push(path);
                }
            } else if ft.is_file() && is_cpp_source_file(&path) {
                let Ok(meta) = fs::metadata(&path) else {
                    continue;
                };
                if meta.len() > MAX_FILE_BYTES {
                    continue;
                }
                scanned += 1;
                if let Ok(source) = fs::read_to_string(&path) {
                    hits.extend(search_cpp_source(&source, &path, mangled_names, method));
                }
            }
        }
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }

    hits
}

type OsStrBuf = std::ffi::OsString;

fn is_skipped_dir(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|s| SKIP_DIRS.contains(&s))
}

fn is_cpp_source_file(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| CPP_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}
