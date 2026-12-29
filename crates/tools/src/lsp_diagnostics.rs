//! Pure-Rust parser and sanitizer for LSP `textDocument/publishDiagnostics` notifications.

use serde_json::Value;

/// Maximum number of diagnostic items retained from a single notification.
pub const MAX_DIAGNOSTICS: usize = 128;

/// Maximum UTF-8 byte length retained for a single diagnostic message.
pub const MAX_MESSAGE_BYTES: usize = 512;

const MAX_URI_BYTES: usize = 4096;
const MAX_METADATA_BYTES: usize = 128;

/// LSP diagnostic severity ordered from highest (`Error`) to lowest (`Hint`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

impl Severity {
    /// Map an LSP severity integer to [`Severity`]. Unknown values default to [`Severity::Information`].
    pub const fn from_lsp(value: u64) -> Self {
        match value {
            1 => Self::Error,
            2 => Self::Warning,
            3 => Self::Information,
            4 => Self::Hint,
            _ => Self::Information,
        }
    }

    /// Return the localized display label for this severity.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Error => "错误",
            Self::Warning => "警告",
            Self::Information => "提示",
            Self::Hint => "建议",
        }
    }
}

/// A sanitized, normalized diagnostic item parsed from an LSP notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticItem {
    pub start_line: u32,
    pub start_char: u32,
    pub end_line: u32,
    pub end_char: u32,
    pub severity: Severity,
    pub code: Option<String>,
    pub source: Option<String>,
    pub message: String,
}

/// A parsed `textDocument/publishDiagnostics` notification payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticBatch {
    pub uri: String,
    pub version: Option<i64>,
    pub items: Vec<DiagnosticItem>,
}

/// Parse and sanitize an LSP `textDocument/publishDiagnostics` `params` object.
///
/// Returns `None` if `params` is not an object, `uri` is missing/empty/oversized,
/// or `diagnostics` is missing or not an array. Malformed entries inside
/// `diagnostics` are skipped cleanly. Retained items are capped at
/// [`MAX_DIAGNOSTICS`] and sorted by `(start_line, start_char, severity)`.
pub fn parse_publish_diagnostics(params: &Value) -> Option<DiagnosticBatch> {
    let obj = params.as_object()?;
    let raw_uri = obj.get("uri")?.as_str()?;
    if raw_uri.len() > MAX_URI_BYTES {
        return None;
    }
    let uri = sanitize_text(raw_uri, MAX_URI_BYTES, false);
    if uri.is_empty() {
        return None;
    }

    let version = obj.get("version").and_then(Value::as_i64);
    let raw_items = obj.get("diagnostics")?.as_array()?;

    let mut items = Vec::with_capacity(raw_items.len().min(MAX_DIAGNOSTICS));
    for entry in raw_items {
        if items.len() >= MAX_DIAGNOSTICS {
            break;
        }
        if let Some(item) = parse_diagnostic(entry) {
            items.push(item);
        }
    }

    items.sort_by_key(|item| (item.start_line, item.start_char, item.severity));

    Some(DiagnosticBatch {
        uri,
        version,
        items,
    })
}

/// Count `(errors, warnings)` in a slice of diagnostic items.
pub fn summarize_counts(items: &[DiagnosticItem]) -> (usize, usize) {
    let mut errors = 0usize;
    let mut warnings = 0usize;
    for item in items {
        match item.severity {
            Severity::Error => errors += 1,
            Severity::Warning => warnings += 1,
            Severity::Information | Severity::Hint => {}
        }
    }
    (errors, warnings)
}

fn parse_diagnostic(entry: &Value) -> Option<DiagnosticItem> {
    let obj = entry.as_object()?;
    let range = obj.get("range")?.as_object()?;
    let (mut start_line, mut start_char) = parse_position(range.get("start")?)?;
    let (mut end_line, mut end_char) = parse_position(range.get("end")?)?;

    if start_line == end_line && end_char < start_char {
        std::mem::swap(&mut start_char, &mut end_char);
    } else if end_line < start_line {
        std::mem::swap(&mut start_line, &mut end_line);
        std::mem::swap(&mut start_char, &mut end_char);
    }

    let severity = obj
        .get("severity")
        .and_then(Value::as_u64)
        .map_or(Severity::Information, Severity::from_lsp);

    let code = obj.get("code").and_then(parse_code);
    let source = obj
        .get("source")
        .and_then(Value::as_str)
        .map(|s| sanitize_text(s, MAX_METADATA_BYTES, false))
        .filter(|s| !s.is_empty());

    let raw_message = obj.get("message")?.as_str()?;
    let message = sanitize_text(raw_message, MAX_MESSAGE_BYTES, true);
    if message.is_empty() {
        return None;
    }

    Some(DiagnosticItem {
        start_line,
        start_char,
        end_line,
        end_char,
        severity,
        code,
        source,
        message,
    })
}

fn parse_position(value: &Value) -> Option<(u32, u32)> {
    let obj = value.as_object()?;
    let line = u32::try_from(obj.get("line")?.as_u64()?).ok()?;
    let character = u32::try_from(obj.get("character")?.as_u64()?).ok()?;
    Some((line, character))
}

fn parse_code(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => {
            let clean = sanitize_text(s, MAX_METADATA_BYTES, false);
            (!clean.is_empty()).then_some(clean)
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i.to_string())
            } else {
                n.as_u64().map(|u| u.to_string())
            }
        }
        _ => None,
    }
}

fn is_bidi_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

fn is_line_break_or_tab(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}')
}

/// Strip ANSI escape sequences, control characters, and Unicode bidi controls,
/// enforcing `max_bytes` on a UTF-8 character boundary.
///
/// When `collapse_whitespace` is `true`, line breaks and tabs become single ASCII
/// spaces, consecutive ASCII spaces are collapsed, and outer ASCII spaces are trimmed.
fn sanitize_text(input: &str, max_bytes: usize, collapse_whitespace: bool) -> String {
    let mut out = String::with_capacity(input.len().min(max_bytes));
    let mut chars = input.chars().peekable();
    let mut pending_space = false;

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            skip_escape_sequence(&mut chars);
            continue;
        }
        if is_bidi_char(ch) {
            continue;
        }
        if collapse_whitespace && (ch == ' ' || is_line_break_or_tab(ch)) {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if ch.is_control() || is_line_break_or_tab(ch) {
            continue;
        }

        let needed = ch.len_utf8() + usize::from(pending_space);
        if out.len().saturating_add(needed) > max_bytes {
            break;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }

    out
}

fn skip_escape_sequence(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.peek().copied() {
        Some('[') => {
            chars.next();
            for ch in chars.by_ref() {
                if ('@'..='~').contains(&ch) {
                    break;
                }
            }
        }
        Some(']') => {
            chars.next();
            let mut prev_esc = false;
            for ch in chars.by_ref() {
                if ch == '\x07' || (prev_esc && ch == '\\') {
                    break;
                }
                prev_esc = ch == '\x1b';
            }
        }
        Some(ch) if ('@'..='_').contains(&ch) => {
            chars.next();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_valid_clangd_diagnostics_and_summarizes() {
        let params = json!({
            "uri": "file:///workspace/src/main.cpp",
            "version": 7,
            "diagnostics": [
                {
                    "range": {
                        "start": { "line": 12, "character": 4 },
                        "end": { "line": 12, "character": 15 }
                    },
                    "severity": 1,
                    "code": "undeclared_var_use",
                    "source": "clang",
                    "message": "use of undeclared identifier 'missing_var'"
                },
                {
                    "range": {
                        "start": { "line": 4, "character": 8 },
                        "end": { "line": 4, "character": 14 }
                    },
                    "severity": 2,
                    "code": "-Wunused-variable",
                    "source": "clang",
                    "message": "unused variable 'tmp'"
                },
                {
                    "range": {
                        "start": { "line": 4, "character": 8 },
                        "end": { "line": 4, "character": 14 }
                    },
                    "severity": 3,
                    "source": "clangd",
                    "message": "note: declared here"
                },
                {
                    "range": {
                        "start": { "line": 20, "character": 0 },
                        "end": { "line": 20, "character": 5 }
                    },
                    "severity": 4,
                    "code": 42,
                    "source": "clang-tidy",
                    "message": "consider using auto"
                }
            ]
        });

        let batch = parse_publish_diagnostics(&params).expect("valid batch");
        assert_eq!(batch.uri, "file:///workspace/src/main.cpp");
        assert_eq!(batch.version, Some(7));
        assert_eq!(batch.items.len(), 4);

        // Sorted by (start_line, start_char, severity)
        assert_eq!(batch.items[0].start_line, 4);
        assert_eq!(batch.items[0].severity, Severity::Warning);
        assert_eq!(batch.items[0].code.as_deref(), Some("-Wunused-variable"));
        assert_eq!(batch.items[0].source.as_deref(), Some("clang"));

        assert_eq!(batch.items[1].start_line, 4);
        assert_eq!(batch.items[1].severity, Severity::Information);
        assert_eq!(batch.items[1].code, None);

        assert_eq!(batch.items[2].start_line, 12);
        assert_eq!(batch.items[2].severity, Severity::Error);
        assert_eq!(batch.items[2].code.as_deref(), Some("undeclared_var_use"));

        assert_eq!(batch.items[3].start_line, 20);
        assert_eq!(batch.items[3].severity, Severity::Hint);
        assert_eq!(batch.items[3].code.as_deref(), Some("42"));

        assert_eq!(summarize_counts(&batch.items), (1, 1));
    }

    #[test]
    fn empty_diagnostics_array_clears_batch() {
        let params = json!({
            "uri": "file:///workspace/empty.c",
            "diagnostics": []
        });
        let batch = parse_publish_diagnostics(&params).expect("valid empty batch");
        assert_eq!(batch.version, None);
        assert!(batch.items.is_empty());
        assert_eq!(summarize_counts(&batch.items), (0, 0));
    }

    #[test]
    fn severity_mapping_ordering_and_labels() {
        assert_eq!(Severity::from_lsp(1), Severity::Error);
        assert_eq!(Severity::from_lsp(2), Severity::Warning);
        assert_eq!(Severity::from_lsp(3), Severity::Information);
        assert_eq!(Severity::from_lsp(4), Severity::Hint);
        assert_eq!(Severity::from_lsp(0), Severity::Information);
        assert_eq!(Severity::from_lsp(99), Severity::Information);

        assert!(Severity::Error < Severity::Warning);
        assert!(Severity::Warning < Severity::Information);
        assert!(Severity::Information < Severity::Hint);

        assert_eq!(Severity::Error.label(), "错误");
        assert_eq!(Severity::Warning.label(), "警告");
        assert_eq!(Severity::Information.label(), "提示");
        assert_eq!(Severity::Hint.label(), "建议");
    }

    #[test]
    fn supports_string_and_integer_codes_and_ignores_other_types() {
        let params = json!({
            "uri": "file:///a.rs",
            "diagnostics": [
                {
                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
                    "code": "E0308",
                    "message": "string code"
                },
                {
                    "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 1 } },
                    "code": -100,
                    "message": "negative int code"
                },
                {
                    "range": { "start": { "line": 2, "character": 0 }, "end": { "line": 2, "character": 1 } },
                    "code": 18446744073709551615u64,
                    "message": "u64 max code"
                },
                {
                    "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 1 } },
                    "code": 1.5,
                    "message": "float code ignored"
                },
                {
                    "range": { "start": { "line": 4, "character": 0 }, "end": { "line": 4, "character": 1 } },
                    "code": { "nested": true },
                    "message": "object code ignored"
                }
            ]
        });

        let batch = parse_publish_diagnostics(&params).expect("valid batch");
        assert_eq!(batch.items[0].code.as_deref(), Some("E0308"));
        assert_eq!(batch.items[1].code.as_deref(), Some("-100"));
        assert_eq!(batch.items[2].code.as_deref(), Some("18446744073709551615"));
        assert_eq!(batch.items[3].code, None);
        assert_eq!(batch.items[4].code, None);
        // Missing severity defaults to Information.
        assert!(
            batch
                .items
                .iter()
                .all(|d| d.severity == Severity::Information)
        );
    }

    #[test]
    fn enforces_max_diagnostics_after_skipping_malformed_entries() {
        let mut diagnostics = vec![
            json!("not-an-object"),
            json!({ "range": { "start": { "line": 0, "character": 0 } }, "message": "missing end" }),
        ];
        for i in 0..(MAX_DIAGNOSTICS + 25) {
            diagnostics.push(json!({
                "range": {
                    "start": { "line": i, "character": 0 },
                    "end": { "line": i, "character": 1 }
                },
                "severity": 1,
                "message": format!("err {i}")
            }));
        }

        let params = json!({
            "uri": "file:///many.cpp",
            "diagnostics": diagnostics
        });
        let batch = parse_publish_diagnostics(&params).expect("valid batch");
        assert_eq!(batch.items.len(), MAX_DIAGNOSTICS);
        assert_eq!(summarize_counts(&batch.items), (MAX_DIAGNOSTICS, 0));
    }

    #[test]
    fn enforces_max_message_bytes_on_utf8_boundary() {
        let ascii = "a".repeat(MAX_MESSAGE_BYTES + 100);
        let cjk = "错".repeat(MAX_MESSAGE_BYTES); // 3 bytes each

        let params = json!({
            "uri": "file:///utf8.cpp",
            "diagnostics": [
                {
                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
                    "message": ascii
                },
                {
                    "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 1 } },
                    "message": cjk
                }
            ]
        });

        let batch = parse_publish_diagnostics(&params).expect("valid batch");
        assert_eq!(batch.items[0].message.len(), MAX_MESSAGE_BYTES);
        assert!(batch.items[1].message.len() <= MAX_MESSAGE_BYTES);
        assert_eq!(batch.items[1].message.len() % 3, 0);
        assert!(batch.items[1].message.chars().all(|c| c == '错'));
    }

    #[test]
    fn normalizes_reversed_ranges() {
        let params = json!({
            "uri": "file:///range.cpp",
            "diagnostics": [
                {
                    "range": {
                        "start": { "line": 5, "character": 12 },
                        "end": { "line": 5, "character": 3 }
                    },
                    "message": "reversed on same line"
                },
                {
                    "range": {
                        "start": { "line": 9, "character": 4 },
                        "end": { "line": 7, "character": 2 }
                    },
                    "message": "reversed across lines"
                }
            ]
        });

        let batch = parse_publish_diagnostics(&params).expect("valid batch");
        assert_eq!(batch.items.len(), 2);

        assert_eq!(batch.items[0].start_line, 5);
        assert_eq!(batch.items[0].start_char, 3);
        assert_eq!(batch.items[0].end_line, 5);
        assert_eq!(batch.items[0].end_char, 12);

        assert_eq!(batch.items[1].start_line, 7);
        assert_eq!(batch.items[1].start_char, 2);
        assert_eq!(batch.items[1].end_line, 9);
        assert_eq!(batch.items[1].end_char, 4);
    }

    #[test]
    fn sanitizes_control_ansi_and_bidi_characters() {
        let params = json!({
            "uri": "file:///safe\x1b[31m\u{202E}/main.cpp\x00",
            "diagnostics": [
                {
                    "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 1 } },
                    "code": "W1\u{2066}\x07\n",
                    "source": "clang\x1b]0;title\x07\u{200F}",
                    "message": "  \x1b[31merror:\x1b[0m\tbad\r\n  value\u{202E}\u{2069}\x00!  "
                }
            ]
        });

        let batch = parse_publish_diagnostics(&params).expect("sanitized batch");
        assert_eq!(batch.uri, "file:///safe/main.cpp");
        let item = &batch.items[0];
        assert_eq!(item.code.as_deref(), Some("W1"));
        assert_eq!(item.source.as_deref(), Some("clang"));
        assert_eq!(item.message, "error: bad value!");
    }

    #[test]
    fn sorts_by_line_then_char_then_severity() {
        let params = json!({
            "uri": "file:///sort.cpp",
            "diagnostics": [
                {
                    "range": { "start": { "line": 2, "character": 0 }, "end": { "line": 2, "character": 1 } },
                    "severity": 1,
                    "message": "line2 error"
                },
                {
                    "range": { "start": { "line": 1, "character": 5 }, "end": { "line": 1, "character": 6 } },
                    "severity": 1,
                    "message": "line1 col5 error"
                },
                {
                    "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 3 } },
                    "severity": 4,
                    "message": "line1 col2 hint"
                },
                {
                    "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 3 } },
                    "severity": 1,
                    "message": "line1 col2 error"
                }
            ]
        });

        let batch = parse_publish_diagnostics(&params).expect("valid batch");
        let messages: Vec<&str> = batch.items.iter().map(|i| i.message.as_str()).collect();
        assert_eq!(
            messages,
            vec![
                "line1 col2 error",
                "line1 col2 hint",
                "line1 col5 error",
                "line2 error",
            ]
        );
    }

    #[test]
    fn rejects_malformed_top_level_and_skips_malformed_entries() {
        assert_eq!(parse_publish_diagnostics(&json!(null)), None);
        assert_eq!(parse_publish_diagnostics(&json!([])), None);
        assert_eq!(parse_publish_diagnostics(&json!({ "diagnostics": [] })), None);
        assert_eq!(
            parse_publish_diagnostics(&json!({ "uri": "", "diagnostics": [] })),
            None
        );
        assert_eq!(
            parse_publish_diagnostics(&json!({ "uri": "\x07\u{202E}", "diagnostics": [] })),
            None
        );
        assert_eq!(
            parse_publish_diagnostics(&json!({
                "uri": format!("file:///{}", "a".repeat(MAX_URI_BYTES)),
                "diagnostics": []
            })),
            None
        );
        assert_eq!(
            parse_publish_diagnostics(&json!({ "uri": "file:///a.c" })),
            None
        );
        assert_eq!(
            parse_publish_diagnostics(&json!({ "uri": "file:///a.c", "diagnostics": {} })),
            None
        );

        let params = json!({
            "uri": "file:///mixed.cpp",
            "version": "not-an-int",
            "diagnostics": [
                { "range": { "start": { "line": -1, "character": 0 }, "end": { "line": 0, "character": 1 } }, "message": "negative line" },
                { "range": { "start": { "line": 0, "character": 4294967296u64 }, "end": { "line": 0, "character": 1 } }, "message": "overflow char" },
                { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "message": "   \x1b[31m\x00  " },
                { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "message": 123 },
                { "range": { "start": { "line": 3, "character": 1 }, "end": { "line": 3, "character": 4 } }, "severity": 2, "message": "kept" }
            ]
        });

        let batch = parse_publish_diagnostics(&params).expect("valid batch");
        assert_eq!(batch.version, None);
        assert_eq!(batch.items.len(), 1);
        assert_eq!(batch.items[0].message, "kept");
        assert_eq!(summarize_counts(&batch.items), (0, 1));
    }
}
