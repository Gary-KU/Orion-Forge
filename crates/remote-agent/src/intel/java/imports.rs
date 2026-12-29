//! Pure-Rust Java and Kotlin package/import parser and relative path resolver.
//!
//! Parses the header block of a Java or Kotlin source file into structured
//! package and import entries, ignoring comments, string/character literals,
//! and anything following the start of top-level declarations. Resolved
//! candidate paths are deduplicated POSIX relative paths validated against path
//! traversal.

use std::collections::HashSet;

/// Parsed package and import header extracted from a Java or Kotlin source file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JavaImports {
    /// Declared package name without trailing semicolon (e.g. `com.android.server.power`).
    pub package: Option<String>,
    /// Single-type imports (e.g. `com.example.Foo`, `com.example.Outer.Inner`).
    pub single: Vec<String>,
    /// Wildcard import prefixes with trailing `.*` stripped (e.g. `com.example`).
    pub wildcard: Vec<String>,
    /// Static imports; wildcard static imports retain their trailing `.*`
    /// (e.g. `com.example.Foo.BAR`, `com.example.Foo.*`).
    pub statics: Vec<String>,
    /// Kotlin aliased imports stored as `(target_fqn, alias_name)`
    /// (e.g. `("com.example.Foo", "Bar")` for `import com.example.Foo as Bar`).
    pub aliases: Vec<(String, String)>,
}

/// Parses package and import statements from the header of a Java or Kotlin source file.
///
/// Handles:
/// - `package com.android.server.power;` (and Kotlin syntax without `;`)
/// - `import com.example.Foo;` and `import com.example.Outer.Inner;`
/// - `import com.example.*;`
/// - `import static com.example.Foo.BAR;` and `import static com.example.Foo.*;`
/// - Kotlin `import com.example.Foo as Bar`
///
/// Imports inside `//` or `/* ... */` comments (non-nested) and inside string,
/// text-block (`"""..."""`), or character literals are ignored. Scanning stops
/// as soon as a top-level declaration keyword (`class`, `interface`, `enum`,
/// `record`, `object`, `fun`) is encountered outside a `package`/`import`
/// statement or `.`/`:` member/class-reference expression.
pub fn parse_imports(source: &str) -> JavaImports {
    let mut imports = JavaImports::default();
    let mut seen_single = HashSet::new();
    let mut seen_wildcard = HashSet::new();
    let mut seen_statics = HashSet::new();
    let mut seen_aliases = HashSet::new();

    let mut scanner = Scanner::new(source);
    let mut prev_is_member_op = false;

    while let Some(tok) = scanner.next_token() {
        match tok.kind {
            TokenKind::Semi => {
                prev_is_member_op = false;
            }
            TokenKind::Dot | TokenKind::Colon => {
                prev_is_member_op = true;
            }
            TokenKind::Word(word) if !prev_is_member_op && is_top_level_decl_keyword(word) => {
                break;
            }
            TokenKind::Word("package") if !prev_is_member_op => {
                if let Some((path, is_wildcard)) = parse_qualified_name(&mut scanner) {
                    let ended_cleanly = finish_statement(&mut scanner);
                    if ended_cleanly
                        && !is_wildcard
                        && imports.package.is_none()
                        && is_safe_dotted_path(&path)
                    {
                        imports.package = Some(path);
                    }
                } else {
                    skip_to_statement_end(&mut scanner);
                }
                prev_is_member_op = false;
            }
            TokenKind::Word("import") if !prev_is_member_op => {
                parse_import_statement(
                    &mut scanner,
                    &mut imports,
                    &mut seen_single,
                    &mut seen_wildcard,
                    &mut seen_statics,
                    &mut seen_aliases,
                );
                prev_is_member_op = false;
            }
            _ => {
                prev_is_member_op = false;
            }
        }
    }

    imports
}

/// Resolves candidate POSIX relative source paths for `symbol` using `imports`.
///
/// Paths are returned deduplicated and ordered by confidence:
/// 1. Exact single import or Kotlin alias match (direct match before nested-root prefix match)
/// 2. Static import owner (specific static member match before wildcard static imports)
/// 3. Same package (or repository root when no package is declared)
/// 4. Wildcard imports
///
/// For nested classes such as `com.example.Outer.Inner`, outer class paths
/// (`com/example/Outer.java`, `com/example/Outer.kt`) are emitted before the
/// full segment path (`com/example/Outer/Inner.java`, `com/example/Outer/Inner.kt`).
///
/// Returns an empty `Vec` if `symbol` is empty, malformed, or contains path
/// traversal components (`..`, `/`, `\`, or control characters). Unsafe
/// entries inside `imports` are likewise skipped.
pub fn candidate_relative_paths(symbol: &str, imports: &JavaImports) -> Vec<String> {
    if !is_safe_dotted_path(symbol) {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let first_seg = symbol.split('.').next().unwrap_or(symbol);
    let is_nested = symbol.contains('.');

    // 1a. Exact alias match.
    for (target, alias) in &imports.aliases {
        if alias == symbol && is_safe_dotted_path(target) {
            push_fqn_paths(&mut out, &mut seen, target);
        }
    }

    // 1b. Exact single-import match (full FQN or segment-boundary suffix match).
    for single in &imports.single {
        if is_safe_dotted_path(single) && ends_with_segment_path(single, symbol) {
            push_fqn_paths(&mut out, &mut seen, single);
        }
    }

    // 1c. Nested reference whose root matches an alias or single import
    //     (e.g. `import com.example.Outer;` + symbol `Outer.Inner`).
    if is_nested {
        for (target, alias) in &imports.aliases {
            if alias == first_seg && is_safe_dotted_path(target) {
                push_fqn_paths(&mut out, &mut seen, target);
            }
        }
        for single in &imports.single {
            if is_safe_dotted_path(single) && ends_with_segment_path(single, first_seg) {
                push_fqn_paths(&mut out, &mut seen, single);
            }
        }
    }

    // 2a. Specific static import owner whose member matches `symbol` (or its root).
    for st in &imports.statics {
        if st.ends_with(".*") {
            continue;
        }
        if let Some((owner, member)) = st.rsplit_once('.')
            && is_safe_dotted_path(owner)
            && is_valid_ident(member)
            && (member == symbol || (is_nested && member == first_seg))
        {
            push_fqn_paths(&mut out, &mut seen, owner);
        }
    }

    // 2b. Wildcard static import owners (`import static com.example.Foo.*;`).
    for st in &imports.statics {
        if let Some(owner) = st.strip_suffix(".*")
            && is_safe_dotted_path(owner)
        {
            push_fqn_paths(&mut out, &mut seen, owner);
        }
    }

    // 3. Same package (or default root package if absent).
    match &imports.package {
        Some(pkg) if is_safe_dotted_path(pkg) => {
            let fqn = format!("{pkg}.{symbol}");
            push_fqn_paths(&mut out, &mut seen, &fqn);
        }
        None => {
            push_fqn_paths(&mut out, &mut seen, symbol);
        }
        Some(_) => {}
    }

    // 4. Wildcard imports (accepting prefixes with or without trailing `.*`).
    for wc in &imports.wildcard {
        let prefix = wc.strip_suffix(".*").unwrap_or(wc.as_str());
        if is_safe_dotted_path(prefix) {
            let fqn = format!("{prefix}.{symbol}");
            push_fqn_paths(&mut out, &mut seen, &fqn);
        }
    }

    out
}

fn is_top_level_decl_keyword(word: &str) -> bool {
    matches!(word, "class" | "interface" | "enum" | "record" | "object" | "fun")
}

fn parse_import_statement(
    scanner: &mut Scanner<'_>,
    imports: &mut JavaImports,
    seen_single: &mut HashSet<String>,
    seen_wildcard: &mut HashSet<String>,
    seen_statics: &mut HashSet<String>,
    seen_aliases: &mut HashSet<(String, String)>,
) {
    let is_static = if matches!(scanner.peek_token().map(|t| t.kind), Some(TokenKind::Word("static"))) {
        scanner.next_token();
        true
    } else {
        false
    };

    let Some((path, is_wildcard)) = parse_qualified_name(scanner) else {
        skip_to_statement_end(scanner);
        return;
    };

    let alias = if let Some(next) = scanner.peek_token()
        && !next.newline_before
        && matches!(next.kind, TokenKind::Word("as"))
    {
        scanner.next_token(); // consume `as`
        match scanner.peek_token() {
            Some(tok) if !tok.newline_before => {
                if let TokenKind::Word(name) = tok.kind {
                    scanner.next_token();
                    Some(name.to_string())
                } else {
                    skip_to_statement_end(scanner);
                    return;
                }
            }
            _ => {
                skip_to_statement_end(scanner);
                return;
            }
        }
    } else {
        None
    };

    if !finish_statement(scanner) {
        return;
    }

    if !is_safe_dotted_path(&path) {
        return;
    }

    if let Some(alias_name) = alias {
        if is_static || is_wildcard || !is_valid_ident(&alias_name) {
            return;
        }
        let pair = (path, alias_name);
        if seen_aliases.insert(pair.clone()) {
            imports.aliases.push(pair);
        }
        return;
    }

    if is_static {
        // Static imports require at least an owner type and member/wildcard (`Owner.member` / `Owner.*`).
        if !is_wildcard && !path.contains('.') {
            return;
        }
        let entry = if is_wildcard {
            format!("{path}.*")
        } else {
            path
        };
        if seen_statics.insert(entry.clone()) {
            imports.statics.push(entry);
        }
    } else if is_wildcard {
        if seen_wildcard.insert(path.clone()) {
            imports.wildcard.push(path);
        }
    } else if seen_single.insert(path.clone()) {
        imports.single.push(path);
    }
}

/// Parses `ident (. ident)* (.*)?`. Returns `(dotted_path, is_wildcard)`.
fn parse_qualified_name(scanner: &mut Scanner<'_>) -> Option<(String, bool)> {
    let first = match scanner.peek_token()?.kind {
        TokenKind::Word(w) => {
            scanner.next_token();
            w
        }
        _ => return None,
    };

    if !is_valid_ident(first) {
        return None;
    }

    let mut path = String::from(first);
    let mut is_wildcard = false;

    while matches!(scanner.peek_token().map(|t| t.kind), Some(TokenKind::Dot)) {
        scanner.next_token(); // consume `.`
        match scanner.peek_token().map(|t| t.kind) {
            Some(TokenKind::Star) => {
                scanner.next_token();
                is_wildcard = true;
                break;
            }
            Some(TokenKind::Word(seg)) if is_valid_ident(seg) => {
                scanner.next_token();
                path.push('.');
                path.push_str(seg);
            }
            _ => return None,
        }
    }

    Some((path, is_wildcard))
}

/// Consumes an optional trailing semicolon and verifies no unexpected tokens
/// remain on the same line. Returns `false` if the statement had trailing junk.
fn finish_statement(scanner: &mut Scanner<'_>) -> bool {
    match scanner.peek_token() {
        None => true,
        Some(tok) if tok.kind == TokenKind::Semi => {
            scanner.next_token();
            true
        }
        Some(tok) if tok.newline_before => true,
        Some(_) => {
            skip_to_statement_end(scanner);
            false
        }
    }
}

/// Discards tokens until a semicolon is consumed or the next line begins.
fn skip_to_statement_end(scanner: &mut Scanner<'_>) {
    while let Some(tok) = scanner.peek_token() {
        if tok.newline_before {
            break;
        }
        scanner.next_token();
        if tok.kind == TokenKind::Semi {
            break;
        }
    }
}

fn ends_with_segment_path(fqn: &str, suffix: &str) -> bool {
    if fqn == suffix {
        return true;
    }
    fqn.strip_suffix(suffix)
        .is_some_and(|prefix| prefix.ends_with('.'))
}

/// Appends `.java` and `.kt` relative paths for `fqn`.
///
/// If an intermediate segment starts with an ASCII uppercase letter (indicating
/// an enclosing type such as `Outer` in `com.example.Outer.Inner`), outer
/// class paths are emitted first from outermost to innermost, followed by the
/// full segment path.
fn push_fqn_paths(out: &mut Vec<String>, seen: &mut HashSet<String>, fqn: &str) {
    if !is_safe_dotted_path(fqn) {
        return;
    }

    let segments: Vec<&str> = fqn.split('.').collect();
    if segments.is_empty() {
        return;
    }

    let first_enclosing = segments[..segments.len() - 1]
        .iter()
        .position(|seg| seg.chars().next().is_some_and(|c| c.is_ascii_uppercase()));

    if let Some(start) = first_enclosing {
        for end in (start + 1)..=segments.len() {
            push_stem_extensions(out, seen, &segments[..end]);
        }
    } else {
        push_stem_extensions(out, seen, &segments);
    }
}

fn push_stem_extensions(out: &mut Vec<String>, seen: &mut HashSet<String>, segments: &[&str]) {
    let stem = segments.join("/");
    if !is_safe_relative_posix_stem(&stem) {
        return;
    }
    for ext in ["java", "kt"] {
        let candidate = format!("{stem}.{ext}");
        if seen.insert(candidate.clone()) {
            out.push(candidate);
        }
    }
}

fn is_safe_dotted_path(s: &str) -> bool {
    if s.is_empty()
        || s.contains('/')
        || s.contains('\\')
        || s.contains("..")
        || s.chars().any(char::is_control)
    {
        return false;
    }
    s.split('.').all(is_valid_ident)
}

fn is_safe_relative_posix_stem(stem: &str) -> bool {
    !stem.is_empty()
        && !stem.starts_with('/')
        && !stem.contains('\\')
        && !stem.chars().any(char::is_control)
        && stem
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn is_valid_ident(seg: &str) -> bool {
    let mut chars = seg.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind<'a> {
    Word(&'a str),
    Dot,
    Star,
    Semi,
    Colon,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Token<'a> {
    kind: TokenKind<'a>,
    newline_before: bool,
}

struct Scanner<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    peeked: Option<Option<Token<'a>>>,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            peeked: None,
        }
    }

    fn peek_token(&mut self) -> Option<Token<'a>> {
        if self.peeked.is_none() {
            self.peeked = Some(self.scan_next());
        }
        self.peeked.unwrap_or(None)
    }

    fn next_token(&mut self) -> Option<Token<'a>> {
        if let Some(tok) = self.peeked.take() {
            tok
        } else {
            self.scan_next()
        }
    }

    fn scan_next(&mut self) -> Option<Token<'a>> {
        let mut newline_before = false;

        // Skip whitespace and comments.
        loop {
            if self.pos >= self.bytes.len() {
                return None;
            }
            let b = self.bytes[self.pos];
            if b == b'\n' {
                newline_before = true;
                self.pos += 1;
            } else if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if b == b'/' && self.pos + 1 < self.bytes.len() {
                match self.bytes[self.pos + 1] {
                    b'/' => {
                        self.pos += 2;
                        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                            self.pos += 1;
                        }
                    }
                    b'*' => {
                        self.pos += 2;
                        while self.pos < self.bytes.len() {
                            if self.bytes[self.pos] == b'\n' {
                                newline_before = true;
                                self.pos += 1;
                            } else if self.bytes[self.pos] == b'*'
                                && self.pos + 1 < self.bytes.len()
                                && self.bytes[self.pos + 1] == b'/'
                            {
                                self.pos += 2;
                                break;
                            } else {
                                self.pos += 1;
                            }
                        }
                    }
                    _ => break,
                }
            } else {
                break;
            }
        }

        let b = self.bytes[self.pos];
        let kind = match b {
            b'.' => {
                self.pos += 1;
                TokenKind::Dot
            }
            b'*' => {
                self.pos += 1;
                TokenKind::Star
            }
            b';' => {
                self.pos += 1;
                TokenKind::Semi
            }
            b':' => {
                self.pos += 1;
                TokenKind::Colon
            }
            b'"' => {
                self.skip_string_literal();
                TokenKind::Other
            }
            b'\'' => {
                self.skip_char_literal();
                TokenKind::Other
            }
            _ => {
                let rest = &self.src[self.pos..];
                let ch = rest.chars().next()?;
                if ch.is_alphabetic() || ch == '_' || ch == '$' {
                    let start = self.pos;
                    self.pos += ch.len_utf8();
                    while self.pos < self.bytes.len() {
                        let next_ch = self.src[self.pos..].chars().next()?;
                        if next_ch.is_alphanumeric() || next_ch == '_' || next_ch == '$' {
                            self.pos += next_ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    TokenKind::Word(&self.src[start..self.pos])
                } else {
                    self.pos += ch.len_utf8();
                    TokenKind::Other
                }
            }
        };

        Some(Token {
            kind,
            newline_before,
        })
    }

    fn advance_char(&mut self) {
        if let Some(ch) = self.src[self.pos..].chars().next() {
            self.pos += ch.len_utf8();
        }
    }

    fn skip_string_literal(&mut self) {
        if self.bytes[self.pos..].starts_with(b"\"\"\"") {
            self.pos += 3;
            while self.pos < self.bytes.len() {
                if self.bytes[self.pos] == b'\\' {
                    self.pos += 1;
                    self.advance_char();
                } else if self.bytes[self.pos..].starts_with(b"\"\"\"") {
                    self.pos += 3;
                    break;
                } else {
                    self.advance_char();
                }
            }
            return;
        }

        self.pos += 1; // opening quote
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => {
                    self.pos += 1;
                    self.advance_char();
                }
                b'"' => {
                    self.pos += 1;
                    break;
                }
                b'\n' => break,
                _ => self.advance_char(),
            }
        }
    }

    fn skip_char_literal(&mut self) {
        self.pos += 1; // opening apostrophe
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => {
                    self.pos += 1;
                    self.advance_char();
                }
                b'\'' => {
                    self.pos += 1;
                    break;
                }
                b'\n' => break,
                _ => self.advance_char(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_java_package_and_all_import_forms() {
        let src = r#"
/*
 * License header
 * import com.fake.InHeader;
 */
package com.android.server.power;

import com.example.Foo;
import com.example.Outer.Inner;
import com.example.wild.*;
import static com.example.Foo.BAR;
import static com.example.Foo.*;
// Duplicate should be deduplicated
import com.example.Foo;

/** Javadoc mentioning import com.fake.InJavadoc; */
public final class PowerManagerService {
    String s = "import com.fake.InString;";
    // import com.fake.InLineComment;
    import com.fake.AfterClass;
}
"#;

        let imports = parse_imports(src);
        assert_eq!(imports.package.as_deref(), Some("com.android.server.power"));
        assert_eq!(
            imports.single,
            vec!["com.example.Foo", "com.example.Outer.Inner"]
        );
        assert_eq!(imports.wildcard, vec!["com.example.wild"]);
        assert_eq!(
            imports.statics,
            vec!["com.example.Foo.BAR", "com.example.Foo.*"]
        );
        assert!(imports.aliases.is_empty());
    }

    #[test]
    fn parses_kotlin_without_semicolons_and_with_aliases() {
        let src = r#"
@file:JvmName("PowerKt")
@file:Suppress("import com.fake.InAnnotation")

package com.example.kt

import com.example.Alpha
import com.example.Beta as AliasBeta
import com.example.Outer.Inner as AliasInner
import com.example.more.*

data class Holder(val b: AliasBeta)

import com.fake.AfterDataClass
"#;

        let imports = parse_imports(src);
        assert_eq!(imports.package.as_deref(), Some("com.example.kt"));
        assert_eq!(imports.single, vec!["com.example.Alpha"]);
        assert_eq!(imports.wildcard, vec!["com.example.more"]);
        assert_eq!(
            imports.aliases,
            vec![
                ("com.example.Beta".to_string(), "AliasBeta".to_string()),
                (
                    "com.example.Outer.Inner".to_string(),
                    "AliasInner".to_string()
                ),
            ]
        );
    }

    #[test]
    fn stops_at_all_top_level_declaration_keywords() {
        for decl in [
            "class A {}",
            "public interface B {}",
            "enum C { X }",
            "public record D(int x) {}",
            "internal object E {}",
            "private fun f() {}",
            "public @interface G {}",
        ] {
            let src = format!("package com.example;\nimport com.example.Ok;\n{decl}\nimport com.example.Bad;\n");
            let imports = parse_imports(&src);
            assert_eq!(imports.single, vec!["com.example.Ok"], "failed for: {decl}");
        }
    }

    #[test]
    fn ignores_class_literal_inside_annotation() {
        let src = r#"
@Suppress("unused")
@Ref(Foo.class)
@KRef(Bar::class)
package com.example;

import com.example.Real;

class Target {}
"#;
        let imports = parse_imports(src);
        assert_eq!(imports.package.as_deref(), Some("com.example"));
        assert_eq!(imports.single, vec!["com.example.Real"]);
    }

    #[test]
    fn ignores_imports_in_text_blocks_and_char_literals() {
        let src = "package com.example;\n\
            @Meta(\"\"\"\nimport com.fake.InTextBlock;\n\"\"\")\n\
            @Char('\"')\n\
            @Slash('/')\n\
            import com.example.Real;\n\
            // import com.fake.Line;\n\
            class End {}\n";
        let imports = parse_imports(src);
        assert_eq!(imports.single, vec!["com.example.Real"]);
    }

    #[test]
    fn resolves_single_line_multiple_statements_and_inline_comments() {
        let src = "package a.b; import /* c */ a.c.D; import static a.c.D.E; class F {}";
        let imports = parse_imports(src);
        assert_eq!(imports.package.as_deref(), Some("a.b"));
        assert_eq!(imports.single, vec!["a.c.D"]);
        assert_eq!(imports.statics, vec!["a.c.D.E"]);
    }

    #[test]
    fn rejects_malformed_imports_and_aliases() {
        let src = r#"
package com/bad/pkg;
package com.good.pkg;
import ../evil/Foo;
import com.example..Foo;
import com/example/Foo;
import com\example\Foo;
import com.example.Bad.* as Alias;
import static com.example.Foo.BAR as Baz;
import static OnlyOneSegment;
import com.example.Good;
import com.example.Good as;
import com.example.AsNextLine
as NotAnAlias;
class End {}
"#;
        let imports = parse_imports(src);
        assert_eq!(imports.package.as_deref(), Some("com.good.pkg"));
        // `as NotAnAlias` on the following line is not attached to the preceding Kotlin import.
        assert_eq!(
            imports.single,
            vec!["com.example.Good", "com.example.AsNextLine"]
        );
        assert!(imports.wildcard.is_empty());
        assert!(imports.statics.is_empty());
        assert!(imports.aliases.is_empty());
    }

    #[test]
    fn candidate_paths_follow_confidence_order_and_deduplicate() {
        let imports = JavaImports {
            package: Some("com.local".to_string()),
            single: vec!["com.single.Widget".to_string()],
            wildcard: vec!["com.wild".to_string(), "com.wild2.*".to_string()],
            statics: vec![
                "com.static_one.Widgets.Widget".to_string(),
                "com.static_wild.Helpers.*".to_string(),
            ],
            aliases: vec![("com.aliased.Widget".to_string(), "Widget".to_string())],
        };

        let paths = candidate_relative_paths("Widget", &imports);
        assert_eq!(
            paths,
            vec![
                "com/aliased/Widget.java",
                "com/aliased/Widget.kt",
                "com/single/Widget.java",
                "com/single/Widget.kt",
                "com/static_one/Widgets.java",
                "com/static_one/Widgets.kt",
                "com/static_wild/Helpers.java",
                "com/static_wild/Helpers.kt",
                "com/local/Widget.java",
                "com/local/Widget.kt",
                "com/wild/Widget.java",
                "com/wild/Widget.kt",
                "com/wild2/Widget.java",
                "com/wild2/Widget.kt",
            ]
        );
    }

    #[test]
    fn candidate_paths_resolve_nested_outer_classes() {
        let imports = JavaImports {
            package: Some("com.local".to_string()),
            single: vec!["com.example.Outer.Inner".to_string()],
            ..Default::default()
        };

        assert_eq!(
            candidate_relative_paths("Inner", &imports),
            vec![
                "com/example/Outer.java",
                "com/example/Outer.kt",
                "com/example/Outer/Inner.java",
                "com/example/Outer/Inner.kt",
                "com/local/Inner.java",
                "com/local/Inner.kt",
            ]
        );

        let outer_only = JavaImports {
            package: Some("com.example".to_string()),
            ..Default::default()
        };
        assert_eq!(
            candidate_relative_paths("Outer.Inner", &outer_only),
            vec![
                "com/example/Outer.java",
                "com/example/Outer.kt",
                "com/example/Outer/Inner.java",
                "com/example/Outer/Inner.kt",
            ]
        );
    }

    #[test]
    fn candidate_paths_match_nested_root_against_single_import_and_alias() {
        let imports = JavaImports {
            single: vec!["com.example.Outer".to_string()],
            aliases: vec![("com.other.RealOuter".to_string(), "AliasedOuter".to_string())],
            ..Default::default()
        };

        assert_eq!(
            candidate_relative_paths("Outer.Inner", &imports),
            vec![
                "com/example/Outer.java",
                "com/example/Outer.kt",
                "Outer.java",
                "Outer.kt",
                "Outer/Inner.java",
                "Outer/Inner.kt",
            ]
        );

        assert_eq!(
            candidate_relative_paths("AliasedOuter.Inner", &imports),
            vec![
                "com/other/RealOuter.java",
                "com/other/RealOuter.kt",
                "AliasedOuter.java",
                "AliasedOuter.kt",
                "AliasedOuter/Inner.java",
                "AliasedOuter/Inner.kt",
            ]
        );
    }

    #[test]
    fn candidate_paths_reject_traversal_and_control_chars() {
        let imports = JavaImports {
            package: Some("../escape".to_string()),
            single: vec![
                "com/example/Foo".to_string(),
                "com\\example\\Foo".to_string(),
                "com.example..Foo".to_string(),
                "com.example.Foo\0".to_string(),
                "com.example.Foo".to_string(),
            ],
            wildcard: vec!["/abs/pkg".to_string(), "bad\npkg".to_string()],
            statics: vec!["../secret.Foo".to_string(), "../secret.*".to_string()],
            aliases: vec![("../Evil".to_string(), "Foo".to_string())],
        };

        for bad in [
            "",
            ".",
            "..",
            "../Foo",
            "com/example/Foo",
            "com\\example\\Foo",
            "com.example..Foo",
            "Foo\0Bar",
            "Foo\nBar",
            "Foo\rBar",
            "Foo\tBar",
            "/Foo",
        ] {
            assert!(
                candidate_relative_paths(bad, &imports).is_empty(),
                "expected empty for unsafe symbol: {bad:?}"
            );
        }

        assert_eq!(
            candidate_relative_paths("Foo", &imports),
            vec!["com/example/Foo.java", "com/example/Foo.kt"]
        );
    }

    #[test]
    fn candidate_paths_deduplicate_same_package_and_wildcard() {
        let imports = JavaImports {
            package: Some("com.example".to_string()),
            wildcard: vec!["com.example".to_string()],
            ..Default::default()
        };

        assert_eq!(
            candidate_relative_paths("Foo", &imports),
            vec!["com/example/Foo.java", "com/example/Foo.kt"]
        );
    }

    #[test]
    fn handles_unterminated_comments_and_strings_without_panicking() {
        assert_eq!(parse_imports("/* unterminated"), JavaImports::default());
        assert_eq!(parse_imports("import \"unterminated"), JavaImports::default());
        assert_eq!(parse_imports("import \"\"\"unterminated"), JavaImports::default());
        assert_eq!(parse_imports("import '\\"), JavaImports::default());
        assert_eq!(parse_imports("import \"\\é\" import com.fake.No;"), JavaImports::default());
        assert_eq!(
            parse_imports("@Meta(\"\"\"\\\" import com.fake.No;\"\"\")\nimport com.example.Ok;\nclass C {}").single,
            vec!["com.example.Ok"]
        );
    }
}
