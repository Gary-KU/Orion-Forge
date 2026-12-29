//! Android AIDL and HIDL interface reference parsing, source path resolution,
//! and declaration lookup. Prefers real `.aidl` / `.hal` interface definitions
//! over generated stub directories such as `out/soong/.intermediates/`.

use std::path::Path;

/// Kind of Android IPC interface definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterfaceKind {
    Aidl,
    Hidl,
}

/// Parsed reference to an AIDL or HIDL interface (or one of its generated stub
/// types/helpers or declared members).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceRef {
    pub kind: InterfaceKind,
    pub package: Option<String>,
    pub name: String,
    pub member: Option<String>,
    pub is_generated_stub: bool,
}

const STUB_TYPES: &[&str] = &["Stub", "Proxy", "Default"];
const STUB_HELPERS: &[&str] = &["asInterface"];

const GENERATED_STUB_PATH_SEQS: &[&str] = &[
    "out/soong/.intermediates",
    "build/generated/aidl_source_output_dir",
    "build/generated/source/aidl",
    "out/target/common/obj",
];

const EXCLUDED_PACKAGE_PREFIXES: &[&str] = &["java.", "javax.", "kotlin."];

const DECL_KEYWORDS: &[&str] = &["interface", "parcelable", "enum", "union", "struct"];

/// Parse a Java/Kotlin symbol referencing an AIDL or HIDL interface, using
/// file `imports` to resolve unqualified names and stub types.
///
/// Recognizes generated stub suffixes (`.Stub`, `.Proxy`, `.Default`,
/// `.asInterface`) and strips them while setting `is_generated_stub = true`.
/// Packages containing a HIDL version segment such as `V1_0` are classified
/// as [`InterfaceKind::Hidl`]; other recognized interface references default
/// to [`InterfaceKind::Aidl`].
pub fn parse_interface_ref(symbol: &str, imports: &[String]) -> Option<InterfaceRef> {
    let trimmed = symbol.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw_parts: Vec<&str> = trimmed.split('.').collect();
    if raw_parts.iter().any(|part| !is_java_ident(part)) {
        return None;
    }

    let parsed_imports: Vec<ParsedImport> = imports
        .iter()
        .filter_map(|imp| parse_import(imp))
        .collect();

    // Expand an unqualified leading identifier via exact (or static) imports.
    let (segments, resolved_from_import): (Vec<String>, bool) = if raw_parts.len() == 1
        || !raw_parts[0]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase())
    {
        if let Some(expanded) = expand_from_exact_import(&raw_parts, &parsed_imports) {
            (expanded, true)
        } else {
            (
                raw_parts.iter().map(|s| (*s).to_owned()).collect(),
                false,
            )
        }
    } else if raw_parts.len() >= 2 && is_stub_marker(raw_parts[1]) {
        (
            raw_parts.iter().map(|s| (*s).to_owned()).collect(),
            false,
        )
    } else if let Some(expanded) = expand_from_exact_import(&raw_parts, &parsed_imports) {
        (expanded, true)
    } else {
        (
            raw_parts.iter().map(|s| (*s).to_owned()).collect(),
            false,
        )
    };

    let stub_idx = segments.iter().position(|seg| is_stub_marker(seg));

    let (pkg_segs, name, member, is_generated_stub) = if let Some(idx) = stub_idx {
        // Need a Java type segment immediately before the first stub marker.
        if idx == 0 {
            return None;
        }
        let iface_idx = idx - 1;
        let name = segments[iface_idx].clone();
        if !is_java_type_name(&name) {
            return None;
        }
        let pkg_segs = &segments[..iface_idx];

        // Consume consecutive stub markers (`Stub`, `Proxy`, `Default`, `asInterface`).
        let mut after = idx;
        while after < segments.len() && is_stub_marker(&segments[after]) {
            after += 1;
        }
        let member = match segments.get(after..) {
            Some([single]) => Some(single.clone()),
            Some([]) | None => None,
            Some(_) => return None,
        };
        (pkg_segs, name, member, true)
    } else {
        let hidl_ver_idx = segments
            .iter()
            .position(|seg| is_hidl_version_segment(seg));

        if let Some(ver_idx) = hidl_ver_idx {
            // Standard HIDL form: `<pkg>.V1_0.<Type>[.<member>]`.
            let iface_idx = ver_idx + 1;
            if iface_idx >= segments.len() {
                return None;
            }
            let type_name = &segments[iface_idx];
            if !is_java_type_name(type_name) {
                return None;
            }
            let member = match segments.get(iface_idx + 1..) {
                Some([single]) => Some(single.clone()),
                Some([]) | None => None,
                Some(_) => return None,
            };
            (&segments[..iface_idx], type_name.clone(), member, false)
        } else {
            let iface_idx = find_interface_segment(&segments)?;
            let pkg_segs = &segments[..iface_idx];
            let type_name = segments[iface_idx].clone();
            let member = match segments.get(iface_idx + 1..) {
                Some([single]) => Some(single.clone()),
                Some([]) | None => None,
                Some(_) => return None,
            };
            let is_qualified = !pkg_segs.is_empty();
            if !is_qualified && !resolved_from_import && member.is_none() {
                // Avoid classifying bare Java names (e.g. `IOException`, `Integer`)
                // as AIDL interfaces without an import or stub suffix.
                return None;
            }
            if pkg_segs.is_empty() && !looks_like_interface_name(&type_name) {
                return None;
            }
            (pkg_segs, type_name, member, false)
        }
    };

    let package = if pkg_segs.is_empty() {
        None
    } else {
        Some(pkg_segs.join("."))
    };

    if let Some(pkg) = package.as_deref()
        && is_excluded_package(pkg)
    {
        return None;
    }

    let kind = if package
        .as_deref()
        .is_some_and(|pkg| pkg.split('.').any(is_hidl_version_segment))
    {
        InterfaceKind::Hidl
    } else {
        InterfaceKind::Aidl
    };

    Some(InterfaceRef {
        kind,
        package,
        name,
        member,
        is_generated_stub,
    })
}

/// Build candidate relative `.aidl` or `.hal` source paths for `iref`.
///
/// - AIDL: `pkg/IFoo.aidl` (or `IFoo.aidl` when `package` is `None`).
/// - HIDL: `pkg_without_version/1.0/IPower.hal` (converting `V1_0` -> `1.0`).
///
/// Callers can join these relative paths against source roots such as `src/`,
/// `aidl/`, or `hardware/interfaces/`.
pub fn candidate_interface_paths(iref: &InterfaceRef) -> Vec<String> {
    if !is_safe_path_segment(&iref.name) {
        return Vec::new();
    }

    let mut dir_parts: Vec<String> = Vec::new();
    if let Some(pkg) = iref.package.as_deref() {
        let pkg = pkg.trim();
        if !pkg.is_empty() {
            for seg in pkg.split('.') {
                if !is_safe_path_segment(seg) {
                    return Vec::new();
                }
                match iref.kind {
                    InterfaceKind::Aidl => dir_parts.push(seg.to_owned()),
                    InterfaceKind::Hidl => {
                        if let Some(ver) = hidl_version_to_dir(seg) {
                            dir_parts.push(ver);
                        } else {
                            dir_parts.push(seg.to_owned());
                        }
                    }
                }
            }
        }
    }

    let ext = match iref.kind {
        InterfaceKind::Aidl => "aidl",
        InterfaceKind::Hidl => "hal",
    };

    let filename = format!("{}.{ext}", iref.name);
    if dir_parts.is_empty() {
        vec![filename]
    } else {
        vec![format!("{}/{filename}", dir_parts.join("/"))]
    }
}

/// Find the 1-based `(line, col)` location of an interface/type declaration or
/// member declaration inside `.aidl` / `.hal` `source`, skipping line and block
/// comments and string/char literals.
///
/// When `member` is `None`, searches for declarations such as `interface IFoo`,
/// `oneway interface IFoo`, `parcelable Foo`, `enum Foo`, `union Foo`, or
/// `struct Foo`.
///
/// When `member` is `Some(m)`, searches inside the body of `name` and prefers
/// method declarations (`m(...)`) over fields, constants, or enum entries.
/// Returns 1-based `(line, col)` coordinates measured in characters.
pub fn find_declaration_in_interface(
    source: &str,
    name: &str,
    member: Option<&str>,
) -> Option<(u32, u32)> {
    if name.is_empty() || !is_java_ident(name) {
        return None;
    }
    if let Some(m) = member
        && (m.is_empty() || !is_java_ident(m))
    {
        return None;
    }

    let cleaned = strip_comments_and_strings(source);
    let tokens = tokenize(&cleaned);

    let decl = find_type_decl(&tokens, name)?;
    let Some(member_name) = member else {
        return Some((decl.line, decl.col));
    };

    let open_brace = decl.open_brace_idx?;
    let close_brace = find_matching_brace(&tokens, open_brace)?;
    let body = &tokens[open_brace + 1..close_brace];

    find_member_in_body(body, member_name)
}

/// Returns `true` if `path` points into a generated Android AIDL/HIDL stub
/// output directory such as `out/soong/.intermediates/` or
/// `build/generated/aidl_source_output_dir/`.
pub fn is_generated_stub_path(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('\\', "/");
    GENERATED_STUB_PATH_SEQS
        .iter()
        .any(|seq| contains_path_segment_seq(&normalized, seq))
}

fn contains_path_segment_seq(normalized_path: &str, seq: &str) -> bool {
    let bytes = normalized_path.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = normalized_path[offset..].find(seq) {
        let start = offset + rel;
        let end = start + seq.len();
        let left_ok = start == 0 || bytes.get(start - 1) == Some(&b'/');
        let right_ok = end == bytes.len() || bytes.get(end) == Some(&b'/');
        if left_ok && right_ok {
            return true;
        }
        offset = start + seq.len();
    }
    false
}

#[derive(Clone, Debug)]
struct ParsedImport {
    is_wildcard: bool,
    segments: Vec<String>,
}

fn parse_import(raw: &str) -> Option<ParsedImport> {
    let s = raw.trim();
    let s = s.strip_prefix("import ").map(str::trim_start).unwrap_or(s);
    let s = s.strip_prefix("static ").map(str::trim_start).unwrap_or(s);
    let s = s.strip_suffix(';').map(str::trim_end).unwrap_or(s);
    if s.is_empty() {
        return None;
    }

    let (body, is_wildcard) = match s.strip_suffix(".*") {
        Some(prefix) => (prefix, true),
        None => (s, false),
    };
    let segments: Vec<String> = body.split('.').map(str::to_owned).collect();
    if segments.is_empty() || segments.iter().any(|seg| !is_java_ident(seg)) {
        return None;
    }
    Some(ParsedImport {
        is_wildcard,
        segments,
    })
}

fn expand_from_exact_import(raw_parts: &[&str], imports: &[ParsedImport]) -> Option<Vec<String>> {
    let head = *raw_parts.first()?;
    for imp in imports {
        if imp.is_wildcard {
            continue;
        }
        if imp.segments.last().map(String::as_str) == Some(head) {
            let mut full = imp.segments.clone();
            for part in &raw_parts[1..] {
                full.push((*part).to_owned());
            }
            return Some(full);
        }
        // Also match e.g. `IFoo.Stub` against `import com.example.IFoo.Stub;`.
        if raw_parts.len() >= 2
            && imp.segments.len() >= raw_parts.len()
            && is_java_type_name(head)
        {
            let tail_start = imp.segments.len() - raw_parts.len();
            let matches_tail = imp.segments[tail_start..]
                .iter()
                .zip(raw_parts.iter())
                .all(|(a, b)| a == b);
            if matches_tail {
                return Some(imp.segments.clone());
            }
        }
    }
    None
}

fn is_stub_marker(seg: &str) -> bool {
    STUB_TYPES.contains(&seg) || STUB_HELPERS.contains(&seg)
}

fn is_java_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
}

fn is_java_type_name(s: &str) -> bool {
    is_java_ident(s) && s.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
}

fn looks_like_interface_name(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0] == b'I'
        && bytes[1].is_ascii_uppercase()
        && is_java_ident(s)
        && !s.ends_with("Exception")
        && !s.ends_with("Error")
}

fn find_interface_segment(segments: &[String]) -> Option<usize> {
    segments.iter().enumerate().find_map(|(i, seg)| {
        let is_iface = looks_like_interface_name(seg);
        let prev_is_pkg = i == 0 || !is_java_type_name(&segments[i - 1]);
        (is_iface && prev_is_pkg).then_some(i)
    })
}

fn is_hidl_version_segment(seg: &str) -> bool {
    hidl_version_to_dir(seg).is_some()
}

fn hidl_version_to_dir(seg: &str) -> Option<String> {
    let rest = seg.strip_prefix('V')?;
    let (major, minor) = rest.split_once('_')?;
    if !major.is_empty()
        && !minor.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && minor.bytes().all(|b| b.is_ascii_digit())
    {
        Some(format!("{major}.{minor}"))
    } else {
        None
    }
}

fn is_excluded_package(pkg: &str) -> bool {
    EXCLUDED_PACKAGE_PREFIXES.iter().any(|prefix| {
        pkg.starts_with(prefix) || pkg == prefix.trim_end_matches('.')
    })
}

fn is_safe_path_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg.contains('\0')
}

/// Replace comments (`//...`, `/*...*/`) and string/char literal contents with
/// spaces while preserving newlines and 1:1 character column positions.
fn strip_comments_and_strings(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let chars: Vec<char> = source.chars().collect();
    let mut i = 0usize;
    let mut in_block_comment = false;
    let mut in_line_comment = false;
    let mut in_quote: Option<char> = None;

    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        if in_line_comment {
            if ch == '\n' {
                in_line_comment = false;
                out.push('\n');
            } else if ch == '\r' {
                out.push('\r');
            } else {
                out.push(' ');
            }
            i += 1;
            continue;
        }

        if in_block_comment {
            if ch == '*' && next == Some('/') {
                in_block_comment = false;
                out.push(' ');
                out.push(' ');
                i += 2;
            } else if ch == '\n' || ch == '\r' {
                out.push(ch);
                i += 1;
            } else {
                out.push(' ');
                i += 1;
            }
            continue;
        }

        if let Some(q) = in_quote {
            if ch == '\\' && next.is_some() {
                out.push(' ');
                let escaped = next.unwrap_or(' ');
                if escaped == '\n' || escaped == '\r' {
                    out.push(escaped);
                } else {
                    out.push(' ');
                }
                i += 2;
            } else if ch == q {
                in_quote = None;
                out.push(' ');
                i += 1;
            } else if ch == '\n' || ch == '\r' {
                out.push(ch);
                i += 1;
            } else {
                out.push(' ');
                i += 1;
            }
            continue;
        }

        if ch == '/' && next == Some('/') {
            in_line_comment = true;
            out.push(' ');
            out.push(' ');
            i += 2;
            continue;
        }
        if ch == '/' && next == Some('*') {
            in_block_comment = true;
            out.push(' ');
            out.push(' ');
            i += 2;
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            out.push(' ');
            i += 1;
            continue;
        }

        out.push(ch);
        i += 1;
    }

    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Ident,
    Punct(char),
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokKind,
    text: String,
    line: u32,
    col: u32,
}

fn tokenize(cleaned: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = cleaned.chars().peekable();
    let mut line = 1u32;
    let mut col = 1u32;

    while let Some(&ch) = chars.peek() {
        if ch == '\n' {
            chars.next();
            line = line.saturating_add(1);
            col = 1;
            continue;
        }
        if ch.is_whitespace() {
            chars.next();
            col = col.saturating_add(1);
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let start_col = col;
            let mut text = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
                    text.push(c);
                    chars.next();
                    col = col.saturating_add(1);
                } else {
                    break;
                }
            }
            tokens.push(Token {
                kind: TokKind::Ident,
                text,
                line,
                col: start_col,
            });
            continue;
        }
        chars.next();
        tokens.push(Token {
            kind: TokKind::Punct(ch),
            text: ch.to_string(),
            line,
            col,
        });
        col = col.saturating_add(1);
    }

    tokens
}

struct TypeDecl {
    line: u32,
    col: u32,
    open_brace_idx: Option<usize>,
}

fn find_type_decl(tokens: &[Token], name: &str) -> Option<TypeDecl> {
    let mut paren_depth = 0usize;

    for i in 0..tokens.len() {
        match tokens[i].kind {
            TokKind::Punct('(') => {
                paren_depth += 1;
                continue;
            }
            TokKind::Punct(')') => {
                paren_depth = paren_depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if paren_depth != 0 {
            continue;
        }
        if tokens[i].kind != TokKind::Ident || !DECL_KEYWORDS.contains(&tokens[i].text.as_str()) {
            continue;
        }
        // Skip annotation usages such as `@interface` or dot-accessed identifiers.
        if i > 0
            && matches!(
                tokens[i - 1].kind,
                TokKind::Punct('@') | TokKind::Punct('.')
            )
        {
            continue;
        }
        let Some(name_tok) = tokens.get(i + 1) else {
            continue;
        };
        if name_tok.kind != TokKind::Ident || name_tok.text != name {
            continue;
        }

        // Scan forward until `{` or `;` to locate an optional body block.
        let mut open_brace_idx = None;
        for (j, tok) in tokens.iter().enumerate().skip(i + 2) {
            match tok.kind {
                TokKind::Punct('{') => {
                    open_brace_idx = Some(j);
                    break;
                }
                TokKind::Punct(';') => break,
                _ => {}
            }
        }

        return Some(TypeDecl {
            line: name_tok.line,
            col: name_tok.col,
            open_brace_idx,
        });
    }

    None
}

fn find_matching_brace(tokens: &[Token], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx) {
        match tok.kind {
            TokKind::Punct('{') => depth += 1,
            TokKind::Punct('}') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_member_in_body(body: &[Token], member_name: &str) -> Option<(u32, u32)> {
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;

    let mut top_method: Option<(u32, u32)> = None;
    let mut top_other: Option<(u32, u32)> = None;
    let mut nested_method: Option<(u32, u32)> = None;
    let mut nested_other: Option<(u32, u32)> = None;

    for i in 0..body.len() {
        let tok = &body[i];
        match tok.kind {
            TokKind::Punct('{') => {
                brace_depth += 1;
                continue;
            }
            TokKind::Punct('}') => {
                brace_depth = brace_depth.saturating_sub(1);
                continue;
            }
            TokKind::Punct('(') => {
                paren_depth += 1;
                continue;
            }
            TokKind::Punct(')') => {
                paren_depth = paren_depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }

        if paren_depth != 0 || tok.kind != TokKind::Ident || tok.text != member_name {
            continue;
        }

        let prev = if i > 0 { Some(&body[i - 1]) } else { None };
        let next = body.get(i + 1);

        // Skip annotations (`@Foo`), dot-qualified references (`pkg.Foo`), and
        // `generates (...)` return clauses in HIDL.
        if prev.is_some_and(|p| matches!(p.kind, TokKind::Punct('@') | TokKind::Punct('.'))) {
            continue;
        }
        if member_name == "generates" && prev.is_some_and(|p| p.kind == TokKind::Punct(')')) {
            continue;
        }

        // Method declaration: `member(...)`.
        if next.is_some_and(|n| n.kind == TokKind::Punct('(')) {
            if brace_depth == 0 {
                if top_method.is_none() {
                    top_method = Some((tok.line, tok.col));
                }
            } else if nested_method.is_none() {
                nested_method = Some((tok.line, tok.col));
            }
            continue;
        }

        // Nested type declaration (`struct Foo`, `enum Foo`, `union Foo`, `parcelable Foo`).
        let is_type_decl = prev.is_some_and(|p| {
            p.kind == TokKind::Ident && DECL_KEYWORDS.contains(&p.text.as_str())
        });
        // Field, constant, or enum/union member (`Foo = ...`, `Foo;`, `Foo,`).
        let is_value_or_field =
            next.is_some_and(|n| matches!(n.kind, TokKind::Punct('=') | TokKind::Punct(';') | TokKind::Punct(',')));

        if is_type_decl || is_value_or_field {
            if brace_depth == 0 {
                if top_other.is_none() {
                    top_other = Some((tok.line, tok.col));
                }
            } else if nested_other.is_none() {
                nested_other = Some((tok.line, tok.col));
            }
        }
    }

    top_method
        .or(top_other)
        .or(nested_method)
        .or(nested_other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unqualified_stub_and_helper_refs() {
        for (sym, expected_member) in [
            ("IFoo.Stub", None),
            ("IFoo.Proxy", None),
            ("IFoo.Default", None),
            ("IFoo.asInterface", None),
            ("IFoo.Stub.asInterface", None),
            ("IFoo.Stub.Proxy", None),
            ("IFoo.Stub.Default", None),
            ("IFoo.Stub.doWork", Some("doWork")),
            ("IFoo.Proxy.doWork", Some("doWork")),
            ("IFoo.Default.doWork", Some("doWork")),
        ] {
            let parsed = parse_interface_ref(sym, &[]).unwrap_or_else(|| {
                panic!("expected Some for {sym}");
            });
            assert_eq!(
                parsed,
                InterfaceRef {
                    kind: InterfaceKind::Aidl,
                    package: None,
                    name: "IFoo".into(),
                    member: expected_member.map(str::to_owned),
                    is_generated_stub: true,
                },
                "mismatch for {sym}"
            );
        }
    }

    #[test]
    fn resolves_stub_refs_with_imports() {
        let imports = vec![
            "import android.os.IInterface;".into(),
            "import com.example.service.IFoo;".into(),
            "import android.hardware.power.V1_0.IPower;".into(),
        ];

        assert_eq!(
            parse_interface_ref("IFoo.Stub", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("com.example.service".into()),
                name: "IFoo".into(),
                member: None,
                is_generated_stub: true,
            })
        );
        assert_eq!(
            parse_interface_ref("IFoo.asInterface", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("com.example.service".into()),
                name: "IFoo".into(),
                member: None,
                is_generated_stub: true,
            })
        );
        assert_eq!(
            parse_interface_ref("IPower", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Hidl,
                package: Some("android.hardware.power.V1_0".into()),
                name: "IPower".into(),
                member: None,
                is_generated_stub: false,
            })
        );
        assert_eq!(
            parse_interface_ref("IPower.setMode", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Hidl,
                package: Some("android.hardware.power.V1_0".into()),
                name: "IPower".into(),
                member: Some("setMode".into()),
                is_generated_stub: false,
            })
        );
    }

    #[test]
    fn resolves_static_and_nested_stub_imports() {
        let imports = vec![
            "import com.example.IFoo.Stub;".into(),
            "import static com.example.IBar.Stub.asInterface;".into(),
        ];

        assert_eq!(
            parse_interface_ref("IFoo.Stub", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("com.example".into()),
                name: "IFoo".into(),
                member: None,
                is_generated_stub: true,
            })
        );
        assert_eq!(
            parse_interface_ref("Stub", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("com.example".into()),
                name: "IFoo".into(),
                member: None,
                is_generated_stub: true,
            })
        );
        assert_eq!(
            parse_interface_ref("Stub.Proxy", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("com.example".into()),
                name: "IFoo".into(),
                member: None,
                is_generated_stub: true,
            })
        );
        assert_eq!(
            parse_interface_ref("asInterface", &imports),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("com.example".into()),
                name: "IBar".into(),
                member: None,
                is_generated_stub: true,
            })
        );
    }

    #[test]
    fn parses_qualified_hidl_and_aidl_vendor_interfaces() {
        assert_eq!(
            parse_interface_ref("android.hardware.power.V1_0.IPower", &[]),
            Some(InterfaceRef {
                kind: InterfaceKind::Hidl,
                package: Some("android.hardware.power.V1_0".into()),
                name: "IPower".into(),
                member: None,
                is_generated_stub: false,
            })
        );
        assert_eq!(
            parse_interface_ref("android.hardware.power.V1_0.IPower.setMode", &[]),
            Some(InterfaceRef {
                kind: InterfaceKind::Hidl,
                package: Some("android.hardware.power.V1_0".into()),
                name: "IPower".into(),
                member: Some("setMode".into()),
                is_generated_stub: false,
            })
        );
        assert_eq!(
            parse_interface_ref("vendor.mediatek.hardware.mtkpower.IMtkPower", &[]),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("vendor.mediatek.hardware.mtkpower".into()),
                name: "IMtkPower".into(),
                member: None,
                is_generated_stub: false,
            })
        );
        assert_eq!(
            parse_interface_ref("vendor.mediatek.hardware.mtkpower.V1_2.IMtkPower.mtkPowerHint", &[]),
            Some(InterfaceRef {
                kind: InterfaceKind::Hidl,
                package: Some("vendor.mediatek.hardware.mtkpower.V1_2".into()),
                name: "IMtkPower".into(),
                member: Some("mtkPowerHint".into()),
                is_generated_stub: false,
            })
        );
        assert_eq!(
            parse_interface_ref("com.example.proxy.IFoo.Stub.asInterface", &[]),
            Some(InterfaceRef {
                kind: InterfaceKind::Aidl,
                package: Some("com.example.proxy".into()),
                name: "IFoo".into(),
                member: None,
                is_generated_stub: true,
            })
        );
    }

    #[test]
    fn rejects_non_interface_symbols() {
        assert_eq!(parse_interface_ref("", &[]), None);
        assert_eq!(parse_interface_ref("Integer", &[]), None);
        assert_eq!(parse_interface_ref("IOException", &[]), None);
        assert_eq!(parse_interface_ref("java.io.IOException", &[]), None);
        assert_eq!(parse_interface_ref("java.util.Iterator", &[]), None);
        assert_eq!(parse_interface_ref("String.valueOf", &[]), None);
        assert_eq!(parse_interface_ref("android.hardware.power.V1_0", &[]), None);
        assert_eq!(parse_interface_ref("IFoo", &[]), None);
        assert_eq!(parse_interface_ref("foo..bar", &[]), None);
        assert_eq!(parse_interface_ref("foo.asInterface", &[]), None);
    }

    #[test]
    fn generates_candidate_aidl_and_hidl_paths() {
        let aidl = parse_interface_ref("vendor.mediatek.hardware.mtkpower.IMtkPower", &[]).unwrap();
        assert_eq!(
            candidate_interface_paths(&aidl),
            vec!["vendor/mediatek/hardware/mtkpower/IMtkPower.aidl"]
        );

        let aidl_no_pkg = parse_interface_ref("IFoo.Stub", &[]).unwrap();
        assert_eq!(candidate_interface_paths(&aidl_no_pkg), vec!["IFoo.aidl"]);

        let hidl = parse_interface_ref("android.hardware.power.V1_0.IPower", &[]).unwrap();
        assert_eq!(
            candidate_interface_paths(&hidl),
            vec!["android/hardware/power/1.0/IPower.hal"]
        );

        let hidl_v2 = parse_interface_ref("android.hardware.radio.V2_10.IRadio", &[]).unwrap();
        assert_eq!(
            candidate_interface_paths(&hidl_v2),
            vec!["android/hardware/radio/2.10/IRadio.hal"]
        );

        let bad = InterfaceRef {
            kind: InterfaceKind::Aidl,
            package: Some("com..evil".into()),
            name: "IFoo".into(),
            member: None,
            is_generated_stub: false,
        };
        assert!(candidate_interface_paths(&bad).is_empty());
    }

    #[test]
    fn finds_aidl_interface_oneway_parcelable_and_methods_skipping_comments() {
        let aidl = concat!(
            "package com.example;\n",
            "// interface IFoo {\n",
            "/*\n",
            " * oneway interface IFoo {\n",
            " *   void doWork();\n",
            " */\n",
            "@VintfStability\n",
            "oneway interface IFoo extends IBase {\n",
            "    // void doWork();\n",
            "    /* int getCount(); */\n",
            "    const String TAG = \"void doWork()\";\n",
            "    void doWork(in int count);\n",
            "    @nullable String getName(\n",
            "        in int doWork\n",
            "    ) = 2;\n",
            "}\n",
        );

        assert_eq!(find_declaration_in_interface(aidl, "IFoo", None), Some((8, 18)));
        assert_eq!(find_declaration_in_interface(aidl, "IBase", None), None);
        assert_eq!(
            find_declaration_in_interface(aidl, "IFoo", Some("doWork")),
            Some((12, 10))
        );
        assert_eq!(
            find_declaration_in_interface(aidl, "IFoo", Some("getName")),
            Some((13, 22))
        );
        assert_eq!(
            find_declaration_in_interface(aidl, "IFoo", Some("TAG")),
            Some((11, 18))
        );
        assert_eq!(
            find_declaration_in_interface(aidl, "IFoo", Some("count")),
            None
        );
        assert_eq!(
            find_declaration_in_interface(aidl, "IFoo", Some("missing")),
            None
        );

        let parcelable = concat!(
            "package com.example;\n",
            "/* parcelable Foo; */\n",
            "parcelable Foo {\n",
            "    String label;\n",
            "    int count = 0;\n",
            "}\n",
        );
        assert_eq!(
            find_declaration_in_interface(parcelable, "Foo", None),
            Some((3, 12))
        );
        assert_eq!(
            find_declaration_in_interface(parcelable, "Foo", Some("label")),
            Some((4, 12))
        );
        assert_eq!(
            find_declaration_in_interface(parcelable, "Foo", Some("count")),
            Some((5, 9))
        );

        let fwd_parcelable = "parcelable Bar cpp_header \"bar.h\";\n";
        assert_eq!(
            find_declaration_in_interface(fwd_parcelable, "Bar", None),
            Some((1, 12))
        );
    }

    #[test]
    fn finds_hidl_interface_and_methods_with_generates_and_nested_types() {
        let hal = concat!(
            "package android.hardware.power@1.0;\n",
            "interface IPower {\n",
            "    struct State {\n",
            "        int32_t level;\n",
            "    };\n",
            "    oneway setMode(Mode mode, bool enabled);\n",
            "    getFeature(Feature feature) generates (bool enabled);\n",
            "};\n",
        );

        assert_eq!(find_declaration_in_interface(hal, "IPower", None), Some((2, 11)));
        assert_eq!(
            find_declaration_in_interface(hal, "IPower", Some("State")),
            Some((3, 12))
        );
        assert_eq!(
            find_declaration_in_interface(hal, "IPower", Some("setMode")),
            Some((6, 12))
        );
        assert_eq!(
            find_declaration_in_interface(hal, "IPower", Some("getFeature")),
            Some((7, 5))
        );
        assert_eq!(
            find_declaration_in_interface(hal, "IPower", Some("generates")),
            None
        );
        assert_eq!(
            find_declaration_in_interface(hal, "IPower", Some("enabled")),
            None
        );
    }

    #[test]
    fn detects_generated_stub_paths_across_separators() {
        assert!(is_generated_stub_path(Path::new(
            "out/soong/.intermediates/frameworks/base/framework/android_common/gen/aidl/android/os/IFoo.java"
        )));
        assert!(is_generated_stub_path(Path::new(
            "/aosp/out/soong/.intermediates/foo/IFoo.java"
        )));
        assert!(is_generated_stub_path(Path::new(
            r"C:\proj\out\soong\.intermediates\foo\IFoo.java"
        )));
        assert!(is_generated_stub_path(Path::new(
            "app/build/generated/aidl_source_output_dir/debug/out/com/example/IFoo.java"
        )));
        assert!(is_generated_stub_path(Path::new(
            r"app\build\generated\aidl_source_output_dir\debug\out\com\example\IFoo.java"
        )));
        assert!(is_generated_stub_path(Path::new(
            "out/target/common/obj/JAVA_LIBRARIES/framework_intermediates/src/IFoo.java"
        )));
        assert!(is_generated_stub_path(Path::new(
            "app/build/generated/source/aidl/debug/com/example/IFoo.java"
        )));

        assert!(!is_generated_stub_path(Path::new(
            "frameworks/base/core/java/android/os/IFoo.aidl"
        )));
        assert!(!is_generated_stub_path(Path::new(
            "hardware/interfaces/power/1.0/IPower.hal"
        )));
        assert!(!is_generated_stub_path(Path::new(
            "about/soong/.intermediates/foo/IFoo.java"
        )));
        assert!(!is_generated_stub_path(Path::new(
            "out/soong/.intermediates_bak/foo/IFoo.java"
        )));
        assert!(!is_generated_stub_path(Path::new(
            "rebuild/generated/aidl_source_output_dir/debug/IFoo.java"
        )));
    }
}
