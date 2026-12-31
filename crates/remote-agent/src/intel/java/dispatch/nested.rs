//! Same-file nested class, interface, object, and enum member resolution.

use super::lex::{
    extract_type_before_ident, has_java_method_terminator, is_java_ident_byte,
    strip_comments_and_strings,
};
use crate::intel::java::fallback;
use std::path::Path;

pub(super) fn find_nested_type_member(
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
                                "void"
                                    | "boolean"
                                    | "byte"
                                    | "short"
                                    | "int"
                                    | "long"
                                    | "float"
                                    | "double"
                                    | "char"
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
