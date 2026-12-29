//! Lightweight, bounded pure-Rust parser for `Android.bp` (Soong Blueprint) and
//! `build.gradle` / `build.gradle.kts` files to support Android full-stack
//! Java/Kotlin/AIDL navigation and classpath hints.

use std::collections::HashSet;

/// Upper bound on input bytes scanned by [`parse_android_bp`] and
/// [`parse_gradle_deps`].
pub const MAX_PARSE_BYTES: usize = 256 * 1024;

/// Recognized module kinds from `Android.bp` and Gradle build scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleKind {
    JavaLibrary,
    AndroidApp,
    JavaSdkLibrary,
    AidlInterface,
    HidlInterface,
    GradleProject,
    Other,
}

impl ModuleKind {
    fn label(self) -> &'static str {
        match self {
            Self::JavaLibrary => "java_library",
            Self::AndroidApp => "android_app",
            Self::JavaSdkLibrary => "java_sdk_library",
            Self::AidlInterface => "aidl_interface",
            Self::HidlInterface => "hidl_interface",
            Self::GradleProject => "gradle_project",
            Self::Other => "other",
        }
    }

    fn from_bp_type(ident: &str) -> Option<Self> {
        match ident {
            "java_library" => Some(Self::JavaLibrary),
            "android_app" => Some(Self::AndroidApp),
            "java_sdk_library" => Some(Self::JavaSdkLibrary),
            "aidl_interface" => Some(Self::AidlInterface),
            "hidl_interface" => Some(Self::HidlInterface),
            _ => None,
        }
    }
}

/// Extracted metadata for a single Android build module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidModule {
    pub kind: ModuleKind,
    pub name: String,
    pub srcs: Vec<String>,
    pub deps: Vec<String>,
}

/// Parses top-level Soong module blocks from an `Android.bp` source string.
///
/// Input is bounded to [`MAX_PARSE_BYTES`] on a valid UTF-8 boundary. Skips
/// `//` and `/* ... */` comments, recognizes `java_library`, `android_app`,
/// `java_sdk_library`, `aidl_interface`, and `hidl_interface`, and extracts
/// `name`, `srcs`, and dependency lists (`static_libs`, `libs`, `shared_libs`).
pub fn parse_android_bp(source: &str) -> Vec<AndroidModule> {
    let bounded = bound_source(source);
    let mut cursor = Cursor::new(bounded);
    let mut modules = Vec::new();

    while !cursor.is_eof() {
        cursor.skip_ws_and_comments();
        if cursor.is_eof() {
            break;
        }

        let Some(ident) = cursor.read_ident() else {
            if matches!(cursor.peek(), Some(b'"')) {
                cursor.skip_quoted(b'"');
            } else {
                cursor.advance(1);
            }
            continue;
        };

        cursor.skip_ws_and_comments();
        match cursor.peek() {
            Some(b'{') => {
                cursor.advance(1);
                if let Some(kind) = ModuleKind::from_bp_type(ident) {
                    let module = parse_bp_module_body(&mut cursor, kind);
                    if !module.name.is_empty()
                        || !module.srcs.is_empty()
                        || !module.deps.is_empty()
                    {
                        modules.push(module);
                    }
                } else {
                    cursor.skip_balanced_after_open(b'{', b'}', false);
                }
            }
            Some(b'=') => {
                cursor.advance(1);
                skip_bp_value(&mut cursor);
            }
            _ => {}
        }
    }

    modules
}

/// Extracts dependency coordinates from Groovy (`build.gradle`) or Kotlin
/// (`build.gradle.kts`) DSL build files.
///
/// Input is bounded to [`MAX_PARSE_BYTES`] on a valid UTF-8 boundary. Skips
/// `//` and `/* ... */` comments and recognizes `implementation(...)`,
/// `api(...)`, `compileOnly(...)`, and `project(":...")` forms (with or
/// without Groovy parentheses). Results are deduplicated in first-seen order.
pub fn parse_gradle_deps(source: &str) -> Vec<String> {
    let bounded = bound_source(source);
    let mut cursor = Cursor::new(bounded);
    let mut deps = Vec::new();
    let mut seen = HashSet::new();

    while !cursor.is_eof() {
        cursor.skip_ws_and_comments();
        if cursor.is_eof() {
            break;
        }

        let byte = cursor.peek().unwrap();
        if byte == b'"' || byte == b'\'' {
            cursor.skip_quoted(byte);
            continue;
        }

        let prev_non_ws = cursor.prev_byte();
        let Some(ident) = cursor.read_ident() else {
            cursor.advance(1);
            continue;
        };

        if prev_non_ws == Some(b'.') {
            continue;
        }

        match ident {
            "implementation" | "api" | "compileOnly" => {
                parse_gradle_config_entry(&mut cursor, &mut deps, &mut seen);
            }
            "project" => {
                if let Some(proj) = parse_gradle_project_call(&mut cursor) {
                    push_unique(&mut deps, &mut seen, proj);
                }
            }
            _ => {}
        }
    }

    deps
}

/// Formats a concise one-line summary for an [`AndroidModule`].
///
/// Example: `android_app · SystemUI · 3 源码 · 8 依赖`.
pub fn summarize_module(module: &AndroidModule) -> String {
    let name = if module.name.is_empty() {
        "<unnamed>"
    } else {
        module.name.as_str()
    };
    format!(
        "{} · {} · {} 源码 · {} 依赖",
        module.kind.label(),
        name,
        module.srcs.len(),
        module.deps.len()
    )
}

fn bound_source(source: &str) -> &str {
    if source.len() <= MAX_PARSE_BYTES {
        return source;
    }
    let mut end = MAX_PARSE_BYTES;
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    &source[..end]
}

fn push_unique(out: &mut Vec<String>, seen: &mut HashSet<String>, value: String) {
    if !value.is_empty() && seen.insert(value.clone()) {
        out.push(value);
    }
}

fn parse_bp_module_body(cursor: &mut Cursor<'_>, kind: ModuleKind) -> AndroidModule {
    let mut name = String::new();
    let mut srcs = Vec::new();
    let mut srcs_seen = HashSet::new();
    let mut deps = Vec::new();
    let mut deps_seen = HashSet::new();

    while !cursor.is_eof() {
        cursor.skip_ws_and_comments();
        match cursor.peek() {
            None => break,
            Some(b'}') => {
                cursor.advance(1);
                break;
            }
            Some(b',') => {
                cursor.advance(1);
                continue;
            }
            _ => {}
        }

        let Some(prop) = cursor.read_ident() else {
            if matches!(cursor.peek(), Some(b'"')) {
                cursor.skip_quoted(b'"');
            } else if matches!(cursor.peek(), Some(b'{')) {
                cursor.advance(1);
                cursor.skip_balanced_after_open(b'{', b'}', false);
            } else if matches!(cursor.peek(), Some(b'[')) {
                cursor.advance(1);
                cursor.skip_balanced_after_open(b'[', b']', false);
            } else if matches!(cursor.peek(), Some(b'(')) {
                cursor.advance(1);
                cursor.skip_balanced_after_open(b'(', b')', false);
            } else {
                cursor.advance(1);
            }
            continue;
        };

        cursor.skip_ws_and_comments();
        if cursor.peek() != Some(b':') {
            continue;
        }
        cursor.advance(1);
        cursor.skip_ws_and_comments();

        match prop {
            "name" => {
                if let Some(value) = cursor.read_quoted(b'"') {
                    name = value;
                } else {
                    skip_bp_value(cursor);
                }
            }
            "srcs" => {
                read_bp_string_list_expr(cursor, &mut srcs, &mut srcs_seen);
            }
            "static_libs" | "libs" | "shared_libs" => {
                read_bp_string_list_expr(cursor, &mut deps, &mut deps_seen);
            }
            _ => {
                skip_bp_value(cursor);
            }
        }
    }

    AndroidModule {
        kind,
        name,
        srcs,
        deps,
    }
}

fn read_bp_string_list_expr(
    cursor: &mut Cursor<'_>,
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    loop {
        cursor.skip_ws_and_comments();
        match cursor.peek() {
            Some(b'[') => {
                cursor.advance(1);
                read_bp_string_list_body(cursor, out, seen);
            }
            Some(b'"') => {
                if let Some(value) = cursor.read_quoted(b'"') {
                    push_unique(out, seen, value);
                }
            }
            _ => {
                skip_bp_single_value(cursor);
            }
        }

        let checkpoint = cursor.pos;
        cursor.skip_ws_and_comments();
        if cursor.peek() == Some(b'+') {
            cursor.advance(1);
            continue;
        }
        cursor.pos = checkpoint;
        break;
    }
}

fn read_bp_string_list_body(
    cursor: &mut Cursor<'_>,
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    while !cursor.is_eof() {
        cursor.skip_ws_and_comments();
        match cursor.peek() {
            None => break,
            Some(b']') => {
                cursor.advance(1);
                break;
            }
            Some(b',') => {
                cursor.advance(1);
            }
            Some(b'"') => {
                if let Some(value) = cursor.read_quoted(b'"') {
                    push_unique(out, seen, value);
                }
            }
            Some(b'{') => {
                cursor.advance(1);
                cursor.skip_balanced_after_open(b'{', b'}', false);
            }
            Some(b'[') => {
                cursor.advance(1);
                cursor.skip_balanced_after_open(b'[', b']', false);
            }
            Some(b'(') => {
                cursor.advance(1);
                cursor.skip_balanced_after_open(b'(', b')', false);
            }
            _ => {
                cursor.advance(1);
            }
        }
    }
}

fn skip_bp_value(cursor: &mut Cursor<'_>) {
    loop {
        skip_bp_single_value(cursor);
        let checkpoint = cursor.pos;
        cursor.skip_ws_and_comments();
        if cursor.peek() == Some(b'+') {
            cursor.advance(1);
            continue;
        }
        cursor.pos = checkpoint;
        break;
    }
}

fn skip_bp_single_value(cursor: &mut Cursor<'_>) {
    cursor.skip_ws_and_comments();
    match cursor.peek() {
        None => {}
        Some(b'"') => {
            cursor.skip_quoted(b'"');
        }
        Some(b'{') => {
            cursor.advance(1);
            cursor.skip_balanced_after_open(b'{', b'}', false);
        }
        Some(b'[') => {
            cursor.advance(1);
            cursor.skip_balanced_after_open(b'[', b']', false);
        }
        Some(b'(') => {
            cursor.advance(1);
            cursor.skip_balanced_after_open(b'(', b')', false);
        }
        Some(_) if cursor.read_ident().is_none() => {
            while let Some(b) = cursor.peek() {
                if b.is_ascii_whitespace()
                    || matches!(b, b',' | b'}' | b']' | b')' | b'+' | b'/' | b'"')
                {
                    break;
                }
                cursor.advance(1);
            }
        }
        Some(_) => {}
    }
}

fn parse_gradle_config_entry(
    cursor: &mut Cursor<'_>,
    deps: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    cursor.skip_horizontal_ws();
    match cursor.peek() {
        Some(b'(') => {
            cursor.advance(1);
            parse_gradle_paren_args(cursor, deps, seen);
        }
        Some(b'"') | Some(b'\'') => {
            let quote = cursor.peek().unwrap();
            if let Some(value) = cursor.read_quoted(quote)
                && !is_followed_by_named_arg_sep(cursor)
            {
                push_unique(deps, seen, value);
            }
        }
        _ => {
            let checkpoint = cursor.pos;
            if cursor.read_ident() == Some("project") {
                if let Some(proj) = parse_gradle_project_call(cursor) {
                    push_unique(deps, seen, proj);
                }
            } else {
                cursor.pos = checkpoint;
            }
        }
    }
}

fn parse_gradle_paren_args(
    cursor: &mut Cursor<'_>,
    deps: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    let mut depth = 1usize;
    let mut after_label = false;

    while !cursor.is_eof() && depth > 0 {
        cursor.skip_ws_and_comments();
        match cursor.peek() {
            None => break,
            Some(b'(') => {
                depth += 1;
                cursor.advance(1);
            }
            Some(b')') => {
                depth -= 1;
                cursor.advance(1);
            }
            Some(b'{') => {
                cursor.advance(1);
                cursor.skip_balanced_after_open(b'{', b'}', true);
            }
            Some(b',') | Some(b';') => {
                after_label = false;
                cursor.advance(1);
            }
            Some(b'"') | Some(b'\'') => {
                let quote = cursor.peek().unwrap();
                if let Some(value) = cursor.read_quoted(quote)
                    && depth == 1
                    && !after_label
                {
                    push_unique(deps, seen, value);
                }
                after_label = false;
            }
            _ => {
                if let Some(ident) = cursor.read_ident() {
                    if depth == 1 && ident == "project" && !after_label {
                        if let Some(proj) = parse_gradle_project_call(cursor) {
                            push_unique(deps, seen, proj);
                        }
                        continue;
                    }
                    let checkpoint = cursor.pos;
                    cursor.skip_ws_and_comments();
                    if matches!(cursor.peek(), Some(b'=') | Some(b':')) {
                        cursor.advance(1);
                        after_label = true;
                    } else {
                        cursor.pos = checkpoint;
                    }
                } else {
                    cursor.advance(1);
                }
            }
        }
    }
}

fn parse_gradle_project_call(cursor: &mut Cursor<'_>) -> Option<String> {
    let checkpoint = cursor.pos;
    cursor.skip_horizontal_ws();
    if cursor.peek() != Some(b'(') {
        cursor.pos = checkpoint;
        return None;
    }
    cursor.advance(1);

    let mut found = None;
    let mut depth = 1usize;

    while !cursor.is_eof() && depth > 0 {
        cursor.skip_ws_and_comments();
        match cursor.peek() {
            None => break,
            Some(b'(') => {
                depth += 1;
                cursor.advance(1);
            }
            Some(b')') => {
                depth -= 1;
                cursor.advance(1);
            }
            Some(b'"') | Some(b'\'') => {
                let quote = cursor.peek().unwrap();
                if let Some(value) = cursor.read_quoted(quote)
                    && depth == 1
                    && found.is_none()
                {
                    found = Some(value);
                }
            }
            _ => {
                if let Some(ident) = cursor.read_ident() {
                    if ident == "path" {
                        cursor.skip_ws_and_comments();
                        if matches!(cursor.peek(), Some(b'=') | Some(b':')) {
                            cursor.advance(1);
                            cursor.skip_ws_and_comments();
                            if let Some(q @ (b'"' | b'\'')) = cursor.peek()
                                && let Some(value) = cursor.read_quoted(q)
                                && depth == 1
                                && found.is_none()
                            {
                                found = Some(value);
                            }
                        }
                    }
                } else {
                    cursor.advance(1);
                }
            }
        }
    }

    found
}

fn is_followed_by_named_arg_sep(cursor: &Cursor<'_>) -> bool {
    let mut pos = cursor.pos;
    let bytes = cursor.bytes;
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    matches!(bytes.get(pos), Some(b':'))
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            bytes: source.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn prev_byte(&self) -> Option<u8> {
        self.pos.checked_sub(1).and_then(|i| self.bytes.get(i).copied())
    }

    fn advance(&mut self, count: usize) {
        self.pos = self.pos.saturating_add(count).min(self.bytes.len());
    }

    fn skip_horizontal_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b == b' ' || b == b'\t' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn skip_ws_and_comments(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() {
                self.pos += 1;
                continue;
            }
            if b == b'/' && self.pos + 1 < self.bytes.len() {
                match self.bytes[self.pos + 1] {
                    b'/' => {
                        self.pos += 2;
                        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                            self.pos += 1;
                        }
                        continue;
                    }
                    b'*' => {
                        self.pos += 2;
                        let mut closed = false;
                        while self.pos + 1 < self.bytes.len() {
                            if self.bytes[self.pos] == b'*'
                                && self.bytes[self.pos + 1] == b'/'
                            {
                                self.pos += 2;
                                closed = true;
                                break;
                            }
                            self.pos += 1;
                        }
                        if !closed {
                            self.pos = self.bytes.len();
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            break;
        }
    }

    fn read_ident(&mut self) -> Option<&'a str> {
        let first = self.peek()?;
        if !(first.is_ascii_alphabetic() || first == b'_') {
            return None;
        }
        let start = self.pos;
        self.pos += 1;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.bytes[start..self.pos]).ok()
    }

    fn read_quoted(&mut self, quote: u8) -> Option<String> {
        if self.peek() != Some(quote) {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        let mut chunk_start = self.pos;

        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'\\' {
                if let Ok(seg) = std::str::from_utf8(&self.bytes[chunk_start..self.pos]) {
                    out.push_str(seg);
                }
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    return None;
                }
                match self.bytes[self.pos] {
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'\\' => out.push('\\'),
                    b'"' => out.push('"'),
                    b'\'' => out.push('\''),
                    other => {
                        if other.is_ascii() {
                            out.push(other as char);
                        } else {
                            // Preserve multi-byte UTF-8 sequence following backslash verbatim.
                            let rest_start = self.pos;
                            while self.pos + 1 < self.bytes.len()
                                && (self.bytes[self.pos + 1] & 0b1100_0000) == 0b1000_0000
                            {
                                self.pos += 1;
                            }
                            if let Ok(seg) =
                                std::str::from_utf8(&self.bytes[rest_start..=self.pos])
                            {
                                out.push_str(seg);
                            }
                        }
                    }
                }
                self.pos += 1;
                chunk_start = self.pos;
            } else if b == quote {
                if let Ok(seg) = std::str::from_utf8(&self.bytes[chunk_start..self.pos]) {
                    out.push_str(seg);
                }
                self.pos += 1;
                return Some(out);
            } else {
                self.pos += 1;
            }
        }

        None
    }

    fn skip_quoted(&mut self, quote: u8) {
        if self.peek() != Some(quote) {
            return;
        }
        self.pos += 1;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'\\' {
                self.pos = self.pos.saturating_add(2).min(self.bytes.len());
            } else if b == quote {
                self.pos += 1;
                return;
            } else {
                self.pos += 1;
            }
        }
    }

    fn skip_balanced_after_open(&mut self, open: u8, close: u8, allow_single_quote: bool) {
        let mut depth = 1usize;
        while self.pos < self.bytes.len() && depth > 0 {
            self.skip_ws_and_comments();
            let Some(b) = self.peek() else {
                break;
            };
            if b == b'"' || (allow_single_quote && b == b'\'') {
                self.skip_quoted(b);
            } else if b == open {
                depth += 1;
                self.pos += 1;
            } else if b == close {
                depth -= 1;
                self.pos += 1;
            } else {
                self.pos += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_supported_bp_module_kinds() {
        let src = r#"
            // Line comment mentioning java_library { name: "ignored" }
            /* Block comment mentioning
               android_app { name: "ignored_block" } */
            java_library {
                name: "framework-core",
                srcs: [
                    "src/**/*.java",
                    "kotlin/**/*.kt",
                ],
                static_libs: ["guava", "annotations"],
                libs: ["framework"],
                shared_libs: ["libnative", "guava"],
            }

            android_app {
                name: "SystemUI",
                srcs: ["src/Main.kt"],
                static_libs: ["framework-core"],
            }

            java_sdk_library {
                name: "android.test.sdk",
                srcs: ["api/*.java"],
                libs: ["core-oj"],
            }

            aidl_interface {
                name: "vendor.demo.service",
                srcs: ["vendor/demo/*.aidl"],
            }

            hidl_interface {
                name: "android.hardware.demo@1.0",
                srcs: ["IDemo.hal"],
            }

            cc_library {
                name: "libignored",
                srcs: ["foo.cpp"],
            }
        "#;

        let modules = parse_android_bp(src);
        assert_eq!(modules.len(), 5);

        assert_eq!(
            modules[0],
            AndroidModule {
                kind: ModuleKind::JavaLibrary,
                name: "framework-core".to_string(),
                srcs: vec!["src/**/*.java".to_string(), "kotlin/**/*.kt".to_string()],
                deps: vec![
                    "guava".to_string(),
                    "annotations".to_string(),
                    "framework".to_string(),
                    "libnative".to_string(),
                ],
            }
        );
        assert_eq!(modules[1].kind, ModuleKind::AndroidApp);
        assert_eq!(modules[1].name, "SystemUI");
        assert_eq!(modules[1].srcs, vec!["src/Main.kt"]);
        assert_eq!(modules[1].deps, vec!["framework-core"]);

        assert_eq!(modules[2].kind, ModuleKind::JavaSdkLibrary);
        assert_eq!(modules[2].name, "android.test.sdk");
        assert_eq!(modules[2].deps, vec!["core-oj"]);

        assert_eq!(modules[3].kind, ModuleKind::AidlInterface);
        assert_eq!(modules[3].name, "vendor.demo.service");
        assert_eq!(modules[3].srcs, vec!["vendor/demo/*.aidl"]);

        assert_eq!(modules[4].kind, ModuleKind::HidlInterface);
        assert_eq!(modules[4].name, "android.hardware.demo@1.0");
        assert_eq!(modules[4].srcs, vec!["IDemo.hal"]);
    }

    #[test]
    fn handles_nested_blocks_and_list_concat_in_bp() {
        let src = r#"
            android_app {
                name: "Launcher",
                srcs: ["a.java"] + ["b.java", "a.java"],
                target: {
                    android: {
                        name: "should-not-override",
                        srcs: ["nested.java"],
                    },
                },
                static_libs: ["dep-a"] + ["dep-b"],
                dist: {
                    tag: "apk",
                },
            }
        "#;

        let modules = parse_android_bp(src);
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].name, "Launcher");
        assert_eq!(modules[0].srcs, vec!["a.java", "b.java"]);
        assert_eq!(modules[0].deps, vec!["dep-a", "dep-b"]);
    }

    #[test]
    fn handles_bp_comments_escapes_and_top_level_assignments() {
        let src = r#"
            common_srcs = ["shared.java"]
            /* unclosed check later */
            java_library {
                name: "esc\"lib",
                srcs: [
                    "dir/File.java", // inline comment
                    /* block */ "dir/Other.java",
                ],
                libs: ["lib\\one"],
            }
        "#;

        let modules = parse_android_bp(src);
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].name, "esc\"lib");
        assert_eq!(
            modules[0].srcs,
            vec!["dir/File.java", "dir/Other.java"]
        );
        assert_eq!(modules[0].deps, vec!["lib\\one"]);
    }

    #[test]
    fn handles_malformed_and_truncated_bp_without_panicking() {
        assert!(parse_android_bp("").is_empty());
        assert!(parse_android_bp("// only comment").is_empty());
        assert!(parse_android_bp("/* unclosed block comment").is_empty());
        assert!(parse_android_bp("java_library { name: \"unclosed").is_empty());

        let partial = "java_library { name: \"partial\", srcs: [\"A.java\", \"B.java";
        let modules = parse_android_bp(partial);
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].name, "partial");
        assert_eq!(modules[0].srcs, vec!["A.java"]);

        let tight_comment = "java_library{name:\"tight\"/*end*/}";
        let modules = parse_android_bp(tight_comment);
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].name, "tight");
    }

    #[test]
    fn bounds_android_bp_input_to_max_parse_bytes() {
        let mut src = String::from("java_library { name: \"before\", srcs: [\"A.java\"] }\n");
        src.push_str("//");
        src.push_str(&"x".repeat(MAX_PARSE_BYTES));
        src.push_str("\njava_library { name: \"after\", srcs: [\"B.java\"] }\n");

        let modules = parse_android_bp(&src);
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].name, "before");
    }

    #[test]
    fn parses_gradle_kotlin_and_groovy_deps() {
        let src = r#"
            android {
                namespace = "com.example.ignored"
                defaultConfig {
                    applicationId = "com.example.app"
                }
            }

            dependencies {
                // implementation("com.ignored:commented:1.0.0")
                /* api("com.ignored:block-commented:2.0.0") */
                implementation("androidx.core:core-ktx:1.12.0")
                implementation("androidx.core:core-ktx:1.12.0")
                api("com.google.guava:guava:32.1.3-android")
                compileOnly("org.jetbrains:annotations:24.0.0")
                implementation(project(":core:common"))
                api(project(path = ":feature:api"))
                implementation 'com.squareup.okhttp3:okhttp:4.12.0'
                api "com.google.code.gson:gson:2.10.1"
                compileOnly project(':stubs')
                implementation("com.example:lib:1.0") {
                    exclude(group = "com.excluded")
                }
                testImplementation("junit:junit:4.13.2")
                foo.api("com.ignored:method-call:1.0")
                val standalone = project(":shared:model")
            }
        "#;

        let deps = parse_gradle_deps(src);
        assert_eq!(
            deps,
            vec![
                "androidx.core:core-ktx:1.12.0",
                "com.google.guava:guava:32.1.3-android",
                "org.jetbrains:annotations:24.0.0",
                ":core:common",
                ":feature:api",
                "com.squareup.okhttp3:okhttp:4.12.0",
                "com.google.code.gson:gson:2.10.1",
                ":stubs",
                "com.example:lib:1.0",
                ":shared:model",
            ]
        );
    }

    #[test]
    fn bounds_gradle_input_and_handles_edge_cases() {
        assert!(parse_gradle_deps("").is_empty());
        assert!(parse_gradle_deps("/* unclosed implementation(\"a:b:1\")").is_empty());
        assert!(parse_gradle_deps("implementation(\"unclosed").is_empty());
        assert!(parse_gradle_deps("project(").is_empty());

        let mut src = String::from("implementation(\"com.first:dep:1.0\")\n//");
        src.push_str(&"é".repeat(MAX_PARSE_BYTES / 2));
        src.push_str("\nimplementation(\"com.after:dep:2.0\")\n");

        let deps = parse_gradle_deps(&src);
        assert_eq!(deps, vec!["com.first:dep:1.0"]);
    }

    #[test]
    fn summarizes_module_concisely() {
        let module = AndroidModule {
            kind: ModuleKind::AndroidApp,
            name: "SystemUI".to_string(),
            srcs: vec!["A.kt".into(), "B.kt".into(), "C.kt".into()],
            deps: (0..8).map(|i| format!("dep-{i}")).collect(),
        };
        assert_eq!(summarize_module(&module), "android_app · SystemUI · 3 源码 · 8 依赖");

        let unnamed = AndroidModule {
            kind: ModuleKind::Other,
            name: String::new(),
            srcs: Vec::new(),
            deps: Vec::new(),
        };
        assert_eq!(summarize_module(&unnamed), "other · <unnamed> · 0 源码 · 0 依赖");
    }
}
