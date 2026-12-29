//! Bounded, zero-build Java/Kotlin fast definition locator.
//!
//! Pure-Rust and dependency-free: strips comments, char literals, strings, and
//! triple-quoted text blocks/raw strings while preserving exact byte offsets so
//! returned column indices always point into the original UTF-8 lines.
//!
//! Conventions:
//! - `JavaMatch::line` is 1-based.
//! - `JavaMatch::col` is a 0-based UTF-8 byte offset within that line.

use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

const MAX_FILE_READS: usize = 64;
const MAX_SYMBOL_LEN: usize = 256;
const MAX_SIG_LOOKAHEAD_LINES: usize = 8;

const SCORE_SAME_FILE_TYPE: u16 = 100;
const SCORE_SAME_FILE_MEMBER: u16 = 95;
const SCORE_ROOT_SCAN_TYPE_STEM: u16 = 55;
const SCORE_ROOT_SCAN_TYPE: u16 = 45;
const SCORE_ROOT_SCAN: u16 = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchReason {
    SameFile,
    ImportedType,
    SamePackage,
    WildcardImport,
    RootScan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaMatch {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub reason: MatchReason,
    pub score: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeclKind {
    Type,
    Member,
}

/// Returns whether `b` can start an ASCII Java/Kotlin identifier (`[A-Za-z_$]`).
#[inline]
fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

/// Returns whether `b` can continue an ASCII Java/Kotlin identifier (`[A-Za-z0-9_$]`).
#[inline]
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn is_valid_symbol(symbol: &str) -> bool {
    !symbol.is_empty()
        && symbol.len() <= MAX_SYMBOL_LEN
        && is_ident_start(symbol.as_bytes()[0])
        && symbol.bytes().all(is_ident_byte)
}

fn is_kotlin_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("kt") || ext.eq_ignore_ascii_case("kts"))
}

fn is_safe_relative_path(rel: &str) -> bool {
    if rel.is_empty() {
        return false;
    }
    let path = Path::new(rel);
    if path.is_absolute() {
        return false;
    }
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

/// Extracts the ASCII Java/Kotlin identifier (including `$`) at byte offset `col`.
///
/// Returns `None` if `col` is out of bounds, falls inside a multi-byte UTF-8
/// character, points to a non-identifier byte, or hits a numeric literal.
pub fn extract_identifier_at(line: &str, col: usize) -> Option<&str> {
    let bytes = line.as_bytes();
    if col >= bytes.len() || !line.is_char_boundary(col) {
        return None;
    }
    if !is_ident_byte(bytes[col]) {
        return None;
    }
    let mut start = col;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = col + 1;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    if !is_ident_start(bytes[start]) {
        return None;
    }
    line.get(start..end)
}

/// Ranks matches descending by `score`, then ascending by `(path, line, col)`,
/// deduplicating entries that share the same `(path, line, col)` (keeping the
/// highest-scored occurrence).
pub fn rank_matches(mut matches: Vec<JavaMatch>) -> Vec<JavaMatch> {
    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.col.cmp(&b.col))
    });
    let mut seen: HashSet<(PathBuf, u32, u32)> = HashSet::with_capacity(matches.len());
    matches.retain(|m| seen.insert((m.path.clone(), m.line, m.col)));
    matches
}

/// Scans `source` for a Java/Kotlin `class`, `interface`, `enum`, `record`,
/// `object`, method, constructor, or `fun` declaration matching `symbol`,
/// ignoring comments and string/char literals.
pub fn find_same_file_match(source: &str, symbol: &str, path: &Path) -> Option<JavaMatch> {
    let (line, col, kind) = find_declaration(source, symbol, path)?;
    let score = match kind {
        DeclKind::Type => SCORE_SAME_FILE_TYPE,
        DeclKind::Member => SCORE_SAME_FILE_MEMBER,
    };
    Some(JavaMatch {
        path: path.to_path_buf(),
        line,
        col,
        reason: MatchReason::SameFile,
        score,
    })
}

/// Resolves `symbol` across `(rel_paths, roots)` under a strict budget of at
/// most 64 file reads, checking `cancelled()` before every read and returning
/// ranked matches with exact `(line, col)` locations.
pub fn resolve_via_candidates(
    symbol: &str,
    rel_paths: &[String],
    roots: &[PathBuf],
    read_file: impl Fn(&Path) -> Option<String>,
    cancelled: impl Fn() -> bool,
) -> Vec<JavaMatch> {
    if !is_valid_symbol(symbol) {
        return Vec::new();
    }

    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut results: Vec<JavaMatch> = Vec::new();
    let mut reads = 0usize;

    'outer: for rel in rel_paths {
        if !is_safe_relative_path(rel) {
            continue;
        }
        for root in roots {
            if cancelled() || reads >= MAX_FILE_READS {
                break 'outer;
            }
            let candidate = root.join(rel);
            if !seen_paths.insert(candidate.clone()) {
                continue;
            }
            reads += 1;
            let Some(source) = read_file(&candidate) else {
                continue;
            };
            if let Some((line, col, kind)) = find_declaration(&source, symbol, &candidate) {
                let stem_matches = candidate
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|stem| stem == symbol);
                let score = match (kind, stem_matches) {
                    (DeclKind::Type, true) => SCORE_ROOT_SCAN_TYPE_STEM,
                    (DeclKind::Type, false) => SCORE_ROOT_SCAN_TYPE,
                    (DeclKind::Member, _) => SCORE_ROOT_SCAN,
                };
                results.push(JavaMatch {
                    path: candidate,
                    line,
                    col,
                    reason: MatchReason::RootScan,
                    score,
                });
            }
        }
    }

    rank_matches(results)
}

fn find_declaration(source: &str, symbol: &str, path: &Path) -> Option<(u32, u32, DeclKind)> {
    if !is_valid_symbol(symbol) {
        return None;
    }
    let is_kotlin = is_kotlin_path(path);
    let lines = strip_comments_and_strings(source, is_kotlin);
    let sym = symbol.as_bytes();

    let mut best: Option<(u32, u32, DeclKind)> = None;
    for (idx, line) in lines.iter().enumerate() {
        let mut offset = 0usize;
        while offset + sym.len() <= line.len() {
            let Some(rel) = find_subslice(&line[offset..], sym) else {
                break;
            };
            let pos = offset + rel;
            let end = pos + sym.len();
            offset = pos + 1;

            let left_ok = pos == 0 || !is_ident_byte(line[pos - 1]);
            let right_ok = end == line.len() || !is_ident_byte(line[end]);
            if !left_ok || !right_ok {
                continue;
            }

            if let Some(kind) = classify_occurrence(&lines, idx, pos, end, symbol, is_kotlin) {
                let candidate = (idx as u32 + 1, pos as u32, kind);
                let replace = match best {
                    None => true,
                    Some((_, _, DeclKind::Member)) if kind == DeclKind::Type => true,
                    _ => false,
                };
                if replace {
                    best = Some(candidate);
                    if kind == DeclKind::Type {
                        return best;
                    }
                }
            }
        }
    }

    best
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Replaces comments, char literals, string literals, and `"""..."""` blocks
/// with ASCII spaces while keeping each line's exact byte length intact.
fn strip_comments_and_strings(source: &str, is_kotlin: bool) -> Vec<Vec<u8>> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Code,
        BlockComment(usize),
        StringLiteral,
        CharLiteral,
        TextBlock,
    }

    let mut state = State::Code;
    let mut out = Vec::new();

    for raw_line in source.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line).as_bytes();
        let mut buf = vec![b' '; line.len()];
        let mut i = 0usize;

        while i < line.len() {
            match state {
                State::Code => {
                    if line[i] == b'/' && line.get(i + 1) == Some(&b'/') {
                        break;
                    }
                    if line[i] == b'/' && line.get(i + 1) == Some(&b'*') {
                        state = State::BlockComment(1);
                        i += 2;
                        continue;
                    }
                    if line[i..].starts_with(b"\"\"\"") {
                        state = State::TextBlock;
                        i += 3;
                        continue;
                    }
                    if line[i] == b'"' {
                        state = State::StringLiteral;
                        i += 1;
                        continue;
                    }
                    if line[i] == b'\'' {
                        state = State::CharLiteral;
                        i += 1;
                        continue;
                    }
                    buf[i] = line[i];
                    i += 1;
                }
                State::BlockComment(depth) => {
                    if is_kotlin && line[i] == b'/' && line.get(i + 1) == Some(&b'*') {
                        state = State::BlockComment(depth + 1);
                        i += 2;
                    } else if line[i] == b'*' && line.get(i + 1) == Some(&b'/') {
                        if depth <= 1 {
                            state = State::Code;
                        } else {
                            state = State::BlockComment(depth - 1);
                        }
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                State::StringLiteral => {
                    if line[i] == b'\\' {
                        i = (i + 2).min(line.len());
                    } else if line[i] == b'"' {
                        state = State::Code;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                State::CharLiteral => {
                    if line[i] == b'\\' {
                        i = (i + 2).min(line.len());
                    } else if line[i] == b'\'' {
                        state = State::Code;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                State::TextBlock => {
                    if !is_kotlin && line[i] == b'\\' {
                        i = (i + 2).min(line.len());
                    } else if line[i..].starts_with(b"\"\"\"") {
                        state = State::Code;
                        i += 3;
                    } else {
                        i += 1;
                    }
                }
            }
        }

        // Single-line strings/chars do not survive unclosed across a newline.
        if matches!(state, State::StringLiteral | State::CharLiteral) {
            state = State::Code;
        }
        out.push(buf);
    }

    out
}

fn classify_occurrence(
    lines: &[Vec<u8>],
    idx: usize,
    pos: usize,
    end: usize,
    symbol: &str,
    is_kotlin: bool,
) -> Option<DeclKind> {
    let line = &lines[idx];
    let prefix = trim_end_ws(&line[..pos]);
    let prev_tok = last_ident(prefix);

    // Type declarations: class / interface / @interface / enum / record / object
    if matches!(
        prev_tok,
        Some(b"class" | b"interface" | b"enum" | b"record" | b"object")
    ) {
        return Some(DeclKind::Type);
    }

    // Kotlin `fun` declarations, including generic and extension functions.
    if is_kotlin {
        if is_kotlin_fun_prefix(prefix, prev_tok) && followed_by_fun_params(lines, idx, end) {
            return Some(DeclKind::Member);
        }
        return None;
    }

    // Java method or constructor declarations.
    if is_java_control_keyword(symbol.as_bytes()) {
        return None;
    }
    if prefix.ends_with(b".") || prefix.ends_with(b"::") {
        return None;
    }

    let suffix = trim_start_ws(&line[end..]);
    if !suffix.starts_with(b"(") {
        return None;
    }
    let open_paren_col = end + (line[end..].len() - suffix.len());
    let terminator = scan_method_terminator(lines, idx, open_paren_col)?;

    if is_valid_java_method_prefix(prefix, prev_tok, symbol, terminator, lines, idx) {
        Some(DeclKind::Member)
    } else {
        None
    }
}

fn followed_by_fun_params(lines: &[Vec<u8>], idx: usize, end: usize) -> bool {
    let rest = trim_start_ws(&lines[idx][end..]);
    if rest.starts_with(b"(") {
        return true;
    }
    if !rest.starts_with(b"<") {
        return false;
    }
    // Skip balanced generic parameter list `<...>` across the same line.
    let mut angle = 0usize;
    for (offset, &b) in rest.iter().enumerate() {
        match b {
            b'<' => angle += 1,
            b'>' => {
                angle = angle.saturating_sub(1);
                if angle == 0 {
                    return trim_start_ws(&rest[offset + 1..]).starts_with(b"(");
                }
            }
            _ => {}
        }
    }
    false
}

fn is_kotlin_fun_prefix(prefix: &[u8], prev_tok: Option<&[u8]>) -> bool {
    if prev_tok == Some(b"fun") {
        return true;
    }
    if is_kotlin_extension_fun(prefix) {
        return true;
    }
    // Generic function: `fun <T : Any> name(...)`
    if prefix.ends_with(b">") {
        let mut depth = 0usize;
        for i in (0..prefix.len()).rev() {
            match prefix[i] {
                b'>' => depth += 1,
                b'<' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return last_ident(&prefix[..i]) == Some(b"fun");
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn is_kotlin_extension_fun(prefix: &[u8]) -> bool {
    if !prefix.ends_with(b".") {
        return false;
    }
    let before_dot = trim_end_ws(&prefix[..prefix.len() - 1]);
    // Search backwards for `fun` within the same declaration header (no `{ } ; = ( )`).
    let mut i = before_dot.len();
    while i > 0 {
        let b = before_dot[i - 1];
        if matches!(b, b'{' | b'}' | b';' | b'=' | b'(' | b')') {
            return false;
        }
        if is_ident_byte(b) {
            let end = i;
            while i > 0 && is_ident_byte(before_dot[i - 1]) {
                i -= 1;
            }
            if &before_dot[i..end] == b"fun" {
                return true;
            }
            continue;
        }
        i -= 1;
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MethodEnd {
    Brace,
    Throws,
    Semicolon,
    Default,
}

fn scan_method_terminator(lines: &[Vec<u8>], start_idx: usize, open_paren: usize) -> Option<MethodEnd> {
    let mut depth = 0usize;
    let mut closed = false;
    let last_idx = (start_idx + MAX_SIG_LOOKAHEAD_LINES).min(lines.len());

    for (line_idx, line) in lines.iter().enumerate().take(last_idx).skip(start_idx) {
        let mut i = if line_idx == start_idx { open_paren } else { 0 };
        while i < line.len() {
            let b = line[i];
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
            return match b {
                b'{' => Some(MethodEnd::Brace),
                b';' => Some(MethodEnd::Semicolon),
                _ => {
                    let tail = &line[i..];
                    if starts_with_keyword(tail, b"throws") {
                        Some(MethodEnd::Throws)
                    } else if starts_with_keyword(tail, b"default") {
                        Some(MethodEnd::Default)
                    } else {
                        None
                    }
                }
            };
        }
    }
    None
}

fn is_valid_java_method_prefix(
    prefix: &[u8],
    prev_tok: Option<&[u8]>,
    symbol: &str,
    terminator: MethodEnd,
    lines: &[Vec<u8>],
    idx: usize,
) -> bool {
    if prefix.is_empty() {
        if let Some(prev_line) = prev_non_empty_line(lines, idx) {
            let p = trim_end_ws(prev_line);
            if p.ends_with(b">") || p.ends_with(b"]") || is_java_return_or_modifier(last_ident(p)) {
                return true;
            }
        }
        // Package-private constructor such as `MyClass(int x) {`
        return matches!(terminator, MethodEnd::Brace | MethodEnd::Throws)
            && symbol.as_bytes().first().is_some_and(u8::is_ascii_uppercase);
    }

    if is_java_return_or_modifier(prev_tok) {
        return true;
    }

    prefix.ends_with(b">") || prefix.ends_with(b"]")
}

fn is_java_return_or_modifier(tok: Option<&[u8]>) -> bool {
    let Some(t) = tok else {
        return false;
    };
    if is_java_disallowed_prefix_keyword(t) {
        return false;
    }
    is_ident_start(t[0])
}

fn is_java_disallowed_prefix_keyword(tok: &[u8]) -> bool {
    matches!(
        tok,
        b"new"
            | b"return"
            | b"throw"
            | b"throws"
            | b"case"
            | b"else"
            | b"if"
            | b"for"
            | b"while"
            | b"do"
            | b"switch"
            | b"catch"
            | b"try"
            | b"assert"
            | b"instanceof"
            | b"super"
            | b"this"
            | b"yield"
            | b"extends"
            | b"implements"
            | b"permits"
            | b"import"
            | b"package"
    )
}

fn is_java_control_keyword(tok: &[u8]) -> bool {
    matches!(
        tok,
        b"if" | b"for"
            | b"while"
            | b"switch"
            | b"catch"
            | b"synchronized"
            | b"try"
            | b"return"
            | b"throw"
            | b"assert"
            | b"new"
            | b"super"
            | b"this"
            | b"record"
            | b"yield"
    )
}

fn prev_non_empty_line(lines: &[Vec<u8>], idx: usize) -> Option<&[u8]> {
    let mut cur = idx;
    for _ in 0..2 {
        if cur == 0 {
            return None;
        }
        cur -= 1;
        let trimmed = trim_end_ws(&lines[cur]);
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

fn last_ident(bytes: &[u8]) -> Option<&[u8]> {
    let trimmed = trim_end_ws(bytes);
    let end = trimmed.len();
    if end == 0 || !is_ident_byte(trimmed[end - 1]) {
        return None;
    }
    let mut start = end - 1;
    while start > 0 && is_ident_byte(trimmed[start - 1]) {
        start -= 1;
    }
    is_ident_start(trimmed[start]).then_some(&trimmed[start..end])
}

fn starts_with_keyword(bytes: &[u8], kw: &[u8]) -> bool {
    bytes.starts_with(kw)
        && bytes
            .get(kw.len())
            .is_none_or(|b| !is_ident_byte(*b))
}

fn trim_start_ws(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

fn trim_end_ws(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(0, |i| i + 1);
    &bytes[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn extract_identifier_handles_ascii_dollar_and_utf8() {
        assert_eq!(extract_identifier_at("class Outer$Inner {}", 6), Some("Outer$Inner"));
        assert_eq!(extract_identifier_at("class Outer$Inner {}", 11), Some("Outer$Inner"));
        assert_eq!(extract_identifier_at("class Outer$Inner {}", 16), Some("Outer$Inner"));
        assert_eq!(extract_identifier_at("class Outer$Inner {}", 17), None);
        assert_eq!(extract_identifier_at("$helper(1)", 0), Some("$helper"));
        assert_eq!(extract_identifier_at("val x = 123abc", 8), None);
        assert_eq!(extract_identifier_at("val x = 123abc", 11), None);
        assert_eq!(extract_identifier_at("", 0), None);
        assert_eq!(extract_identifier_at("Foo", 3), None);

        let line = "/* 中文 */ public class FooBar {}";
        // Mid-character byte inside '中' (bytes 3..6)
        assert!(!line.is_char_boundary(4));
        assert_eq!(extract_identifier_at(line, 4), None);
        let col = line.find("FooBar").unwrap();
        assert_eq!(extract_identifier_at(line, col), Some("FooBar"));
        assert_eq!(extract_identifier_at(line, col + 5), Some("FooBar"));
    }

    #[test]
    fn rank_matches_sorts_and_deduplicates_keeping_highest_score() {
        let matches = vec![
            JavaMatch {
                path: PathBuf::from("b/Foo.java"),
                line: 10,
                col: 4,
                reason: MatchReason::RootScan,
                score: 40,
            },
            JavaMatch {
                path: PathBuf::from("a/Foo.java"),
                line: 5,
                col: 13,
                reason: MatchReason::WildcardImport,
                score: 60,
            },
            JavaMatch {
                path: PathBuf::from("a/Foo.java"),
                line: 5,
                col: 13,
                reason: MatchReason::ImportedType,
                score: 80,
            },
            JavaMatch {
                path: PathBuf::from("a/Foo.java"),
                line: 2,
                col: 1,
                reason: MatchReason::SamePackage,
                score: 80,
            },
            JavaMatch {
                path: PathBuf::from("a/Foo.java"),
                line: 1,
                col: 1,
                reason: MatchReason::RootScan,
                score: 80,
            },
        ];

        let ranked = rank_matches(matches);
        assert_eq!(ranked.len(), 4);
        assert_eq!((ranked[0].path.as_path(), ranked[0].line, ranked[0].score), (Path::new("a/Foo.java"), 1, 80));
        assert_eq!((ranked[1].path.as_path(), ranked[1].line, ranked[1].score), (Path::new("a/Foo.java"), 2, 80));
        assert_eq!((ranked[2].path.as_path(), ranked[2].line, ranked[2].score), (Path::new("a/Foo.java"), 5, 80));
        assert_eq!(ranked[2].reason, MatchReason::ImportedType);
        assert_eq!((ranked[3].path.as_path(), ranked[3].line, ranked[3].score), (Path::new("b/Foo.java"), 10, 40));
    }

    #[test]
    fn find_same_file_java_types_and_skips_comments_strings() {
        let src = r#"
// class Target {}
/*
 * interface Target {}
 */
class Holder {
    String s = "record Target() {}";
    String t = """
        enum Target { A }
        """;
    char quote = '"';
    public @interface Target {}
}
"#;
        let path = Path::new("src/Holder.java");
        let m = find_same_file_match(src, "Target", path).expect("should match annotation type");
        assert_eq!(m.line, 12);
        let line_text = src.lines().nth(11).unwrap();
        assert_eq!(&line_text[m.col as usize..m.col as usize + "Target".len()], "Target");
        assert_eq!(m.reason, MatchReason::SameFile);
        assert_eq!(m.score, SCORE_SAME_FILE_TYPE);

        // Word boundary & `$` support
        let inner = "public final class Outer$Inner {}";
        assert!(find_same_file_match(inner, "Outer", path).is_none());
        let hit = find_same_file_match(inner, "Outer$Inner", path).unwrap();
        assert_eq!(hit.line, 1);
        assert_eq!(hit.col, 19);
    }

    #[test]
    fn find_same_file_java_record_enum_interface_methods_and_constructors() {
        let src = r#"package demo;
public record Point(int x, int y) {
    public Point(int v) { this(v, v); }
    private static <T> List<T> filterItems(List<T> items) throws IOException {
        return filterItems(items);
    }
    void runTask() {
        obj.filterItems(items);
        new Point(1);
    }
    String[] splitValues(String s);
    Point(int x, int y, int z) {
        this(x, y);
    }
}
"#;
        let path = Path::new("demo/Point.java");
        let rec = find_same_file_match(src, "Point", path).unwrap();
        assert_eq!((rec.line, rec.score), (2, SCORE_SAME_FILE_TYPE));

        let m = find_same_file_match(src, "filterItems", path).unwrap();
        assert_eq!((m.line, m.score), (4, SCORE_SAME_FILE_MEMBER));

        let iface_m = find_same_file_match(src, "splitValues", path).unwrap();
        assert_eq!(iface_m.line, 11);

        // Calls must not match as declarations.
        assert!(find_same_file_match("class A { void f() { foo(); return bar(); } }", "foo", path).is_none());
        assert!(find_same_file_match("class A { void f() { var x = bar(); } }", "bar", path).is_none());
        assert!(find_same_file_match("class A { void f() { new Helper(); } }", "Helper", path).is_none());
        assert!(find_same_file_match("class A { void f() { if (check()) {} } }", "check", path).is_none());
    }

    #[test]
    fn find_same_file_kotlin_declarations_and_nested_comments() {
        let src = r#"
/* outer /* inner */ still comment
object Target {}
*/
val raw = """
    trailing backslash \"""
class RealObject {}
sealed interface Service
object Singleton
data class User(val id: Long)
private suspend fun <T : Any> fetch(id: String): T? = null
fun String.trimAndUpper(): String = this.trim().uppercase()
fun <T> List<T>.secondOrNull(): T? = getOrNull(1)
fun other() { obj.ghost() }
"#;
        let path = Path::new("src/App.kt");
        assert!(find_same_file_match(src, "Target", path).is_none());
        assert!(find_same_file_match(src, "ghost", path).is_none());
        assert_eq!(find_same_file_match(src, "RealObject", path).unwrap().line, 7);
        assert_eq!(find_same_file_match(src, "Service", path).unwrap().line, 8);
        assert_eq!(find_same_file_match(src, "Singleton", path).unwrap().line, 9);
        assert_eq!(find_same_file_match(src, "User", path).unwrap().line, 10);
        assert_eq!(find_same_file_match(src, "fetch", path).unwrap().line, 11);
        assert_eq!(find_same_file_match(src, "trimAndUpper", path).unwrap().line, 12);
        assert_eq!(find_same_file_match(src, "secondOrNull", path).unwrap().line, 13);
    }

    #[test]
    fn resolve_via_candidates_respects_budget_and_cancellation() {
        let rel_paths: Vec<String> = (0..100).map(|i| format!("pkg/Type{i}.java")).collect();
        let roots = vec![PathBuf::from("src/main/java")];

        let read_count = Cell::new(0usize);
        let hits = resolve_via_candidates(
            "Type99",
            &rel_paths,
            &roots,
            |_| {
                read_count.set(read_count.get() + 1);
                Some("public class Type99 {}".to_owned())
            },
            || false,
        );
        assert_eq!(read_count.get(), MAX_FILE_READS);
        assert_eq!(hits.len(), MAX_FILE_READS);
        assert_eq!(hits[0].path, PathBuf::from("src/main/java/pkg/Type0.java"));
        assert_eq!(hits[0].reason, MatchReason::RootScan);
        assert_eq!(hits[0].line, 1);
        assert_eq!(hits[0].col, 13);
        assert_eq!(hits[0].score, SCORE_ROOT_SCAN_TYPE);

        // Cancellation stops between reads.
        let cancel_reads = Cell::new(0usize);
        let cancelled_hits = resolve_via_candidates(
            "Foo",
            &["a/Foo.java".to_owned(), "b/Foo.java".to_owned(), "c/Foo.java".to_owned()],
            &roots,
            |p| {
                cancel_reads.set(cancel_reads.get() + 1);
                if p.ends_with("b/Foo.java") {
                    Some("public class Foo {}".to_owned())
                } else {
                    None
                }
            },
            || cancel_reads.get() >= 2,
        );
        assert_eq!(cancel_reads.get(), 2);
        assert_eq!(cancelled_hits.len(), 1);
        assert_eq!(cancelled_hits[0].path, PathBuf::from("src/main/java/b/Foo.java"));
        assert_eq!(cancelled_hits[0].score, SCORE_ROOT_SCAN_TYPE_STEM);
    }

    #[test]
    fn resolve_via_candidates_rejects_traversal_and_deduplicates_reads() {
        let reads = Cell::new(0usize);
        let rel_paths = vec![
            "../secret/Foo.java".to_owned(),
            "/abs/Foo.java".to_owned(),
            "pkg/Foo.java".to_owned(),
            "pkg/Foo.java".to_owned(),
        ];
        let roots = vec![PathBuf::from("src")];
        let hits = resolve_via_candidates(
            "Foo",
            &rel_paths,
            &roots,
            |p| {
                reads.set(reads.get() + 1);
                assert_eq!(p, Path::new("src/pkg/Foo.java"));
                Some("/* 中文 */ public class Foo {}".to_owned())
            },
            || false,
        );
        assert_eq!(reads.get(), 1);
        assert_eq!(hits.len(), 1);
        let line = "/* 中文 */ public class Foo {}";
        assert_eq!(hits[0].col as usize, line.find("Foo").unwrap());
    }
}
