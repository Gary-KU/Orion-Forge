//! Pure-Rust parser for LSP `textDocument/hover` responses, tailored for `clangd`.

use serde_json::Value;

const MAX_RAW_MARKDOWN_BYTES: usize = 8 * 1024;
const MAX_DOC_BYTES: usize = 2 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverInfo {
    pub signature: Option<String>,
    pub doc: String,
    pub macro_value: Option<String>,
    pub raw_markdown: String,
    pub start_line: Option<u32>,
    pub start_char: Option<u32>,
    pub end_line: Option<u32>,
    pub end_char: Option<u32>,
}

/// Parse an LSP `textDocument/hover` JSON result into structured hover metadata.
///
/// Supports `MarkupContent`, `MarkedString` (string or `{ language, value }`),
/// `MarkedString[]`, and the optional `range` field.
pub fn parse_hover(value: &Value) -> Option<HoverInfo> {
    let obj = value.as_object()?;
    let contents = obj.get("contents")?;
    let (raw_text, is_markdown) = extract_contents(contents)?;

    let sanitized = sanitize_text(&raw_text);
    if sanitized.trim().is_empty() {
        return None;
    }

    let (signature, macro_value, doc_body) = if is_markdown {
        split_markdown(&sanitized)
    } else {
        let (macro_value, remaining) = extract_macro_from_plain(&sanitized, true);
        (None, macro_value, remaining)
    };

    let raw_markdown = truncate_utf8(&sanitized, MAX_RAW_MARKDOWN_BYTES);
    let doc = truncate_utf8(&doc_body, MAX_DOC_BYTES);

    let (start_line, start_char, end_line, end_char) = parse_range(obj.get("range"));

    Some(HoverInfo {
        signature,
        doc,
        macro_value,
        raw_markdown,
        start_line,
        start_char,
        end_line,
        end_char,
    })
}

fn extract_contents(contents: &Value) -> Option<(String, bool)> {
    match contents {
        Value::String(s) => Some((s.clone(), true)),
        Value::Object(map) => {
            if let Some(kind) = map.get("kind").and_then(Value::as_str) {
                let text = map.get("value").and_then(Value::as_str)?;
                let is_markdown = match kind {
                    "markdown" => true,
                    "plaintext" => false,
                    _ => return None,
                };
                Some((text.to_owned(), is_markdown))
            } else if let Some(text) = map.get("value").and_then(Value::as_str) {
                if sanitize_text(text).trim().is_empty() {
                    return None;
                }
                let lang = map.get("language").and_then(Value::as_str).unwrap_or("");
                Some((format_marked_string(lang, text), true))
            } else {
                None
            }
        }
        Value::Array(items) => {
            let mut parts = Vec::new();
            for item in items {
                let rendered = match item {
                    Value::String(s) => {
                        if sanitize_text(s).trim().is_empty() {
                            continue;
                        }
                        s.clone()
                    }
                    Value::Object(map) => {
                        let Some(text) = map.get("value").and_then(Value::as_str) else {
                            continue;
                        };
                        if sanitize_text(text).trim().is_empty() {
                            continue;
                        }
                        let lang = map.get("language").and_then(Value::as_str).unwrap_or("");
                        format_marked_string(lang, text)
                    }
                    _ => continue,
                };
                parts.push(rendered);
            }
            if parts.is_empty() {
                None
            } else {
                Some((parts.join("\n\n"), true))
            }
        }
        _ => None,
    }
}

fn format_marked_string(language: &str, value: &str) -> String {
    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    let fence_len = max_backtick_run(&normalized).saturating_add(1).max(3);
    let fence: String = std::iter::repeat_n('`', fence_len).collect();
    let lang = language.trim();
    let body = normalized.trim_end_matches('\n');
    format!("{fence}{lang}\n{body}\n{fence}")
}

fn max_backtick_run(s: &str) -> usize {
    let mut best = 0usize;
    let mut current = 0usize;
    for ch in s.chars() {
        if ch == '`' {
            current = current.saturating_add(1);
            if current > best {
                best = current;
            }
        } else {
            current = 0;
        }
    }
    best
}

fn parse_range(range: Option<&Value>) -> (Option<u32>, Option<u32>, Option<u32>, Option<u32>) {
    let Some(obj) = range.and_then(Value::as_object) else {
        return (None, None, None, None);
    };
    let (start_line, start_char) = parse_position(obj.get("start"));
    let (end_line, end_char) = parse_position(obj.get("end"));
    (start_line, start_char, end_line, end_char)
}

fn parse_position(pos: Option<&Value>) -> (Option<u32>, Option<u32>) {
    let Some(obj) = pos.and_then(Value::as_object) else {
        return (None, None);
    };
    let line = obj
        .get("line")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    let character = obj
        .get("character")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    (line, character)
}

fn is_bidi_or_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

fn sanitize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_cr = false;
    for ch in input.chars() {
        match ch {
            '\r' => {
                out.push('\n');
                prev_cr = true;
            }
            '\n' if prev_cr => {
                prev_cr = false;
            }
            '\n' | '\t' => {
                out.push(ch);
                prev_cr = false;
            }
            c if c.is_control() || is_bidi_or_format(c) => {
                prev_cr = false;
            }
            c => {
                out.push(c);
                prev_cr = false;
            }
        }
    }
    out
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

struct FenceOpener {
    marker: char,
    len: usize,
    lang: String,
}

fn parse_fence_opener(line: &str) -> Option<FenceOpener> {
    let leading_spaces = line.bytes().take_while(|b| *b == b' ').count();
    if leading_spaces > 3 {
        return None;
    }
    let rest = &line[leading_spaces..];
    let marker = rest.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = rest.chars().take_while(|c| *c == marker).count();
    if len < 3 {
        return None;
    }
    let info = rest[len..].trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    let lang = info
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    Some(FenceOpener { marker, len, lang })
}

fn is_fence_closer(line: &str, marker: char, min_len: usize) -> bool {
    let leading_spaces = line.bytes().take_while(|b| *b == b' ').count();
    if leading_spaces > 3 {
        return false;
    }
    let rest = &line[leading_spaces..];
    let len = rest.chars().take_while(|c| *c == marker).count();
    len >= min_len && rest[len..].trim().is_empty()
}

fn is_c_cpp_lang(lang: &str) -> bool {
    matches!(
        lang,
        "c" | "cpp" | "c++" | "cc" | "cxx" | "h" | "hpp" | "hxx" | "objc" | "objcpp"
    )
}

fn is_horizontal_rule(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.len() < 3 {
        return false;
    }
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch == ' ' || ch == '\t' {
            continue;
        }
        if matches!(ch, '-' | '*' | '_') {
            if let Some(m) = marker {
                if ch != m {
                    return false;
                }
            } else {
                marker = Some(ch);
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn split_markdown(markdown: &str) -> (Option<String>, Option<String>, String) {
    let mut signature: Option<String> = None;
    let mut expansion_macro: Option<String> = None;
    let mut define_macro: Option<String> = None;
    let mut doc_lines: Vec<String> = Vec::new();

    let mut active_fence: Option<FenceOpener> = None;
    let mut block_lines: Vec<&str> = Vec::new();

    for line in markdown.lines() {
        if let Some(fence) = &active_fence {
            if is_fence_closer(line, fence.marker, fence.len) {
                let lang = fence.lang.clone();
                active_fence = None;
                process_code_block(
                    &lang,
                    &block_lines,
                    &mut signature,
                    &mut expansion_macro,
                    &mut define_macro,
                    &mut doc_lines,
                );
                block_lines.clear();
            } else {
                block_lines.push(line);
            }
            continue;
        }

        if let Some(opener) = parse_fence_opener(line) {
            active_fence = Some(opener);
            block_lines.clear();
            continue;
        }

        if is_horizontal_rule(line) {
            if !doc_lines.is_empty() && doc_lines.last().is_some_and(|l| !l.is_empty()) {
                doc_lines.push(String::new());
            }
            continue;
        }

        doc_lines.push(line.to_owned());
    }

    // Handle an unclosed trailing code fence gracefully.
    if let Some(fence) = active_fence {
        process_code_block(
            &fence.lang,
            &block_lines,
            &mut signature,
            &mut expansion_macro,
            &mut define_macro,
            &mut doc_lines,
        );
    }

    let doc_joined = doc_lines.join("\n");
    let (plain_macro, doc_cleaned) = if expansion_macro.is_none() {
        let (found, remaining) = extract_macro_from_plain(&doc_joined, define_macro.is_none());
        if found.is_some() {
            (found, remaining)
        } else {
            (None, collapse_doc(&doc_joined))
        }
    } else {
        (None, collapse_doc(&doc_joined))
    };

    let mut plain_macro = plain_macro;
    let macro_value = expansion_macro
        .or_else(|| plain_macro.take_if(|m| m.starts_with("// In expansion of")))
        .or(define_macro)
        .or(plain_macro);

    (signature, macro_value, doc_cleaned)
}

fn process_code_block(
    lang: &str,
    lines: &[&str],
    signature: &mut Option<String>,
    expansion_macro: &mut Option<String>,
    define_macro: &mut Option<String>,
    doc_lines: &mut Vec<String>,
) {
    let body = lines.join("\n");
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return;
    }

    let block_expansion = find_expansion_in_lines(lines);
    let block_define = find_define_in_lines(lines);
    let is_c_cpp = is_c_cpp_lang(lang);
    let used_as_signature = is_c_cpp && signature.is_none();

    if used_as_signature {
        *signature = Some(trimmed.to_owned());
    }

    let used_as_macro = block_expansion.is_some() || block_define.is_some();
    if expansion_macro.is_none()
        && let Some(exp) = block_expansion
    {
        *expansion_macro = Some(exp);
    }
    if define_macro.is_none()
        && let Some(def) = block_define
    {
        *define_macro = Some(def);
    }

    // Keep unrelated (non-signature, non-macro) code blocks in the doc body without fences.
    if !used_as_signature && !used_as_macro {
        if !doc_lines.is_empty() && doc_lines.last().is_some_and(|l| !l.is_empty()) {
            doc_lines.push(String::new());
        }
        doc_lines.push(trimmed.to_owned());
        doc_lines.push(String::new());
    }
}

fn find_expansion_in_lines(lines: &[&str]) -> Option<String> {
    let idx = lines
        .iter()
        .position(|line| line.trim_start().starts_with("// In expansion of"))?;
    let snippet = lines[idx..].join("\n");
    let trimmed = snippet.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn find_define_in_lines(lines: &[&str]) -> Option<String> {
    let idx = lines
        .iter()
        .position(|line| line.trim_start().starts_with("#define "))?;
    let mut collected = Vec::new();
    for line in &lines[idx..] {
        collected.push(*line);
        if !line.trim_end().ends_with('\\') {
            break;
        }
    }
    let snippet = collected.join("\n");
    let trimmed = snippet.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn extract_macro_from_plain(text: &str, allow_define: bool) -> (Option<String>, String) {
    let lines: Vec<&str> = text.lines().collect();

    if let Some(idx) = lines
        .iter()
        .position(|line| line.trim_start().starts_with("// In expansion of"))
    {
        let mut end = idx + 1;
        while end < lines.len() && !lines[end].trim().is_empty() {
            end += 1;
        }
        let macro_val = lines[idx..end].join("\n").trim().to_owned();
        let mut remaining = Vec::with_capacity(lines.len());
        remaining.extend_from_slice(&lines[..idx]);
        remaining.extend_from_slice(&lines[end..]);
        let doc = collapse_doc(&remaining.join("\n"));
        return (Some(macro_val), doc);
    }

    if allow_define
        && let Some(idx) = lines
            .iter()
            .position(|line| line.trim_start().starts_with("#define "))
    {
        let mut end = idx + 1;
        while end < lines.len() && lines[end - 1].trim_end().ends_with('\\') {
            end += 1;
        }
        let macro_val = lines[idx..end].join("\n").trim().to_owned();
        let mut remaining = Vec::with_capacity(lines.len());
        remaining.extend_from_slice(&lines[..idx]);
        remaining.extend_from_slice(&lines[end..]);
        let doc = collapse_doc(&remaining.join("\n"));
        return (Some(macro_val), doc);
    }

    (None, collapse_doc(text))
}

fn collapse_doc(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut prev_blank = true;
    for line in text.lines() {
        let trimmed_end = line.trim_end();
        if trimmed_end.trim().is_empty() {
            if !prev_blank {
                out.push("");
                prev_blank = true;
            }
        } else {
            out.push(trimmed_end);
            prev_blank = false;
        }
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clangd_markdown_signature_and_doc() {
        let val = json!({
            "contents": {
                "kind": "markdown",
                "value": "### function `compute`\n\n---\nAdds two values.\n\n---\n```cpp\nint compute(int a, int b)\n```"
            }
        });
        let info = parse_hover(&val);
        let Some(info) = info else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("int compute(int a, int b)"));
        assert_eq!(info.macro_value, None);
        assert_eq!(info.doc, "### function `compute`\n\nAdds two values.");
        assert!(info.raw_markdown.contains("```cpp\nint compute(int a, int b)\n```"));
        assert_eq!(info.start_line, None);
        assert_eq!(info.start_char, None);
        assert_eq!(info.end_line, None);
        assert_eq!(info.end_char, None);
    }

    #[test]
    fn clangd_c_code_block_signature() {
        let val = json!({
            "contents": {
                "kind": "markdown",
                "value": "```c\nsize_t strlen(const char *s)\n```\nReturns string length."
            }
        });
        let Some(info) = parse_hover(&val) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("size_t strlen(const char *s)"));
        assert_eq!(info.doc, "Returns string length.");
        assert_eq!(info.macro_value, None);
    }

    #[test]
    fn macro_define_hover() {
        let val = json!({
            "contents": {
                "kind": "markdown",
                "value": "### macro `BUF_SIZE`\n\n---\n```cpp\n#define BUF_SIZE 4096\n```\nBuffer capacity in bytes."
            }
        });
        let Some(info) = parse_hover(&val) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("#define BUF_SIZE 4096"));
        assert_eq!(info.macro_value.as_deref(), Some("#define BUF_SIZE 4096"));
        assert_eq!(info.doc, "### macro `BUF_SIZE`\n\nBuffer capacity in bytes.");
    }

    #[test]
    fn macro_expansion_hover_separate_block() {
        let val = json!({
            "contents": {
                "kind": "markdown",
                "value": "```cpp\nint x = FOO;\n```\n\n```cpp\n// In expansion of FOO\n123\n```\n\nConstant value."
            }
        });
        let Some(info) = parse_hover(&val) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("int x = FOO;"));
        assert_eq!(
            info.macro_value.as_deref(),
            Some("// In expansion of FOO\n123")
        );
        assert_eq!(info.doc, "Constant value.");
    }

    #[test]
    fn macro_expansion_in_single_block_and_multiline_define() {
        let expansion = json!({
            "contents": {
                "kind": "markdown",
                "value": "```cpp\n#define FOO 123\n// In expansion of FOO\n123\n```"
            }
        });
        let Some(info) = parse_hover(&expansion) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(
            info.macro_value.as_deref(),
            Some("// In expansion of FOO\n123")
        );

        let multiline = json!({
            "contents": {
                "kind": "markdown",
                "value": "```cpp\n#define ADD(a, b) \\\n    ((a) + (b))\n```"
            }
        });
        let Some(info) = parse_hover(&multiline) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(
            info.macro_value.as_deref(),
            Some("#define ADD(a, b) \\\n    ((a) + (b))")
        );
    }

    #[test]
    fn plain_string_and_plaintext_markup_content() {
        let bare = json!({ "contents": "Simple hover summary." });
        let Some(info) = parse_hover(&bare) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature, None);
        assert_eq!(info.macro_value, None);
        assert_eq!(info.doc, "Simple hover summary.");
        assert_eq!(info.raw_markdown, "Simple hover summary.");

        let plaintext = json!({
            "contents": {
                "kind": "plaintext",
                "value": "```cpp\nliteral text\n```"
            }
        });
        let Some(info) = parse_hover(&plaintext) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature, None);
        assert_eq!(info.doc, "```cpp\nliteral text\n```");
    }

    #[test]
    fn marked_string_object_and_array() {
        let single_obj = json!({
            "contents": {
                "language": "cpp",
                "value": "class Widget;"
            }
        });
        let Some(info) = parse_hover(&single_obj) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("class Widget;"));
        assert_eq!(info.doc, "");

        let array = json!({
            "contents": [
                "",
                { "language": "cpp", "value": "void reset(void);" },
                "Resets internal state.",
                { "language": "text", "value": "Thread-safe." }
            ]
        });
        let Some(info) = parse_hover(&array) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("void reset(void);"));
        assert_eq!(info.doc, "Resets internal state.\n\nThread-safe.");
        assert!(info.raw_markdown.contains("```cpp\nvoid reset(void);\n```"));
    }

    #[test]
    fn null_empty_and_invalid_responses() {
        assert_eq!(parse_hover(&Value::Null), None);
        assert_eq!(parse_hover(&json!({})), None);
        assert_eq!(parse_hover(&json!({ "contents": null })), None);
        assert_eq!(parse_hover(&json!({ "contents": "" })), None);
        assert_eq!(parse_hover(&json!({ "contents": "   \n\t  " })), None);
        assert_eq!(parse_hover(&json!({ "contents": [] })), None);
        assert_eq!(
            parse_hover(&json!({ "contents": { "kind": "markdown", "value": "" } })),
            None
        );
        assert_eq!(
            parse_hover(&json!({ "contents": { "kind": "html", "value": "<b>hi</b>" } })),
            None
        );
        assert_eq!(
            parse_hover(&json!({ "contents": "\u{202E}\u{0007}\u{2066}\u{2069}" })),
            None
        );
    }

    #[test]
    fn range_parsing() {
        let val = json!({
            "contents": "int count",
            "range": {
                "start": { "line": 12, "character": 4 },
                "end": { "line": 12, "character": 9 }
            }
        });
        let Some(info) = parse_hover(&val) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.start_line, Some(12));
        assert_eq!(info.start_char, Some(4));
        assert_eq!(info.end_line, Some(12));
        assert_eq!(info.end_char, Some(9));

        let partial = json!({
            "contents": "int count",
            "range": {
                "start": { "line": 3, "character": -1 },
                "end": { "line": 5000000000u64, "character": 2 }
            }
        });
        let Some(info) = parse_hover(&partial) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.start_line, Some(3));
        assert_eq!(info.start_char, None);
        assert_eq!(info.end_line, None);
        assert_eq!(info.end_char, Some(2));
    }

    #[test]
    fn bidi_and_control_sanitization() {
        let dirty = "```cpp\r\nint f\u{202E}\u{0000}oo\u{0007}();\r\n```\r\n\u{FEFF}Doc\u{2066} text\u{2069}\tkept\u{001B}[31m";
        let val = json!({
            "contents": {
                "kind": "markdown",
                "value": dirty
            }
        });
        let Some(info) = parse_hover(&val) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("int foo();"));
        assert_eq!(info.doc, "Doc text\tkept[31m");
        assert!(!info.raw_markdown.contains('\r'));
        assert!(!info.raw_markdown.contains('\u{202E}'));
        assert!(!info.raw_markdown.contains('\u{2066}'));
        assert!(!info.raw_markdown.contains('\u{2069}'));
        assert!(!info.raw_markdown.contains('\u{0000}'));
        assert!(!info.raw_markdown.contains('\u{0007}'));
        assert!(!info.raw_markdown.contains('\u{001B}'));
        assert!(!info.raw_markdown.contains('\u{FEFF}'));
    }

    #[test]
    fn utf8_truncation_caps() {
        // 3-byte UTF-8 char '中': repeat enough times to exceed 8 KiB.
        let unit = "中";
        let long_doc = unit.repeat(4000); // 12,000 bytes
        let val = json!({
            "contents": {
                "kind": "markdown",
                "value": long_doc
            }
        });
        let Some(info) = parse_hover(&val) else {
            panic!("expected Some(HoverInfo)");
        };
        assert!(info.raw_markdown.len() <= MAX_RAW_MARKDOWN_BYTES);
        assert!(info.raw_markdown.len() % unit.len() == 0);
        assert!(info.doc.len() <= MAX_DOC_BYTES);
        assert!(info.doc.len() % unit.len() == 0);

        // 4-byte UTF-8 char '🦀' straddling boundaries (2048 % 4 == 0, add 1-byte prefix).
        let emoji_doc = format!("a{}", "🦀".repeat(2500));
        let val2 = json!({
            "contents": {
                "kind": "plaintext",
                "value": emoji_doc
            }
        });
        let Some(info2) = parse_hover(&val2) else {
            panic!("expected Some(HoverInfo)");
        };
        assert!(info2.raw_markdown.len() <= MAX_RAW_MARKDOWN_BYTES);
        assert_eq!(info2.raw_markdown.len(), 8189); // 1 + 2047 * 4
        assert!(info2.doc.len() <= MAX_DOC_BYTES);
        assert_eq!(info2.doc.len(), 2045); // 1 + 511 * 4
    }

    #[test]
    fn unclosed_fence_and_plain_expansion() {
        let unclosed = json!({
            "contents": {
                "kind": "markdown",
                "value": "```cpp\nvoid tail()"
            }
        });
        let Some(info) = parse_hover(&unclosed) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(info.signature.as_deref(), Some("void tail()"));
        assert_eq!(info.doc, "");

        let plain_macro = json!({
            "contents": "Some intro\n\n// In expansion of FOO\n42\n\nTrailing doc."
        });
        let Some(info) = parse_hover(&plain_macro) else {
            panic!("expected Some(HoverInfo)");
        };
        assert_eq!(
            info.macro_value.as_deref(),
            Some("// In expansion of FOO\n42")
        );
        assert_eq!(info.doc, "Some intro\n\nTrailing doc.");
    }

    #[test]
    fn marked_string_with_embedded_backticks() {
        let val = json!({
            "contents": {
                "language": "cpp",
                "value": "/// Example:\n/// ```\n/// f();\n/// ```\nvoid f();"
            }
        });
        let Some(info) = parse_hover(&val) else {
            panic!("expected Some(HoverInfo)");
        };
        assert!(info.raw_markdown.starts_with("````cpp\n"));
        assert!(info.raw_markdown.ends_with("\n````"));
        assert_eq!(
            info.signature.as_deref(),
            Some("/// Example:\n/// ```\n/// f();\n/// ```\nvoid f();")
        );
    }
}
