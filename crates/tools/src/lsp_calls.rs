//! Pure-Rust parser for LSP Call Hierarchy responses.

use serde_json::Value;

pub const MAX_CALL_ITEMS: usize = 64;
const MAX_CALL_SITES: usize = 256;
const MAX_TEXT_CHARS: usize = 240;
const MAX_URI_BYTES: usize = 4096;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CallDirection {
    Incoming,
    Outgoing,
}

#[derive(Clone, Debug)]
pub struct CallItem {
    pub name: String,
    pub kind: u64,
    pub detail: Option<String>,
    pub uri: String,
    pub line: u32,
    pub character: u32,
    pub selection_line: u32,
    pub selection_character: u32,
    pub call_sites: Vec<(u32, u32)>,
    pub raw_item: Value,
}

/// Parse a `textDocument/prepareCallHierarchy` result (`CallHierarchyItem[] | null`).
pub fn parse_prepare_call_hierarchy(value: &Value) -> Vec<CallItem> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries {
        if items.len() >= MAX_CALL_ITEMS {
            break;
        }
        if let Some(item) = parse_item(entry, Vec::new()) {
            items.push(item);
        }
    }
    items
}

/// Parse a `callHierarchy/incomingCalls` or `callHierarchy/outgoingCalls` result.
pub fn parse_call_hierarchy_calls(value: &Value, direction: CallDirection) -> Vec<CallItem> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let key = match direction {
        CallDirection::Incoming => "from",
        CallDirection::Outgoing => "to",
    };
    let mut items = Vec::new();
    for entry in entries {
        if items.len() >= MAX_CALL_ITEMS {
            break;
        }
        let Some(raw_item) = entry.get(key) else {
            continue;
        };
        let call_sites = parse_call_sites(entry);
        if let Some(item) = parse_item(raw_item, call_sites) {
            items.push(item);
        }
    }
    items
}

/// Return the last path segment of a URI or file path, stripping `file://`, query, and fragment.
pub fn file_basename(uri: &str) -> &str {
    let without_query = uri.split(['?', '#']).next().unwrap_or(uri);
    let path = without_query
        .get(..7)
        .filter(|prefix| prefix.eq_ignore_ascii_case("file://"))
        .and_then(|_| without_query.get(7..))
        .unwrap_or(without_query);
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return "";
    }
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200e}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

fn sanitize_text(raw: &str) -> String {
    let mut text = String::new();
    for (i, c) in raw.trim().chars().enumerate() {
        if i == MAX_TEXT_CHARS {
            text.push('…');
            break;
        }
        if is_unsafe_char(c) {
            text.push(' ');
        } else {
            text.push(c);
        }
    }
    text.trim().to_owned()
}

fn parse_u32(value: Option<&Value>) -> u32 {
    value
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

fn parse_position(pos: &Value) -> (u32, u32) {
    (parse_u32(pos.get("line")), parse_u32(pos.get("character")))
}

fn parse_call_sites(entry: &Value) -> Vec<(u32, u32)> {
    let Some(ranges) = entry.get("fromRanges").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut sites = Vec::new();
    for range in ranges {
        if sites.len() >= MAX_CALL_SITES {
            break;
        }
        let Some(start) = range.get("start").filter(|start| start.is_object()) else {
            continue;
        };
        sites.push(parse_position(start));
    }
    sites
}

fn parse_item(raw: &Value, call_sites: Vec<(u32, u32)>) -> Option<CallItem> {
    if !raw.is_object() {
        return None;
    }
    let name = sanitize_text(raw.get("name")?.as_str()?);
    if name.is_empty() {
        return None;
    }
    let uri = raw.get("uri")?.as_str()?;
    if uri.is_empty() || uri.len() > MAX_URI_BYTES || uri.chars().any(is_unsafe_char) {
        return None;
    }
    let kind = raw.get("kind").and_then(Value::as_u64).unwrap_or(0);
    let detail = raw
        .get("detail")
        .and_then(Value::as_str)
        .map(sanitize_text)
        .filter(|text| !text.is_empty());
    let (line, character) = raw
        .get("range")
        .and_then(|range| range.get("start"))
        .map(parse_position)
        .unwrap_or((0, 0));
    let (selection_line, selection_character) = raw
        .get("selectionRange")
        .and_then(|range| range.get("start"))
        .map(parse_position)
        .unwrap_or((line, character));

    Some(CallItem {
        name,
        kind,
        detail,
        uri: uri.to_owned(),
        line,
        character,
        selection_line,
        selection_character,
        call_sites,
        raw_item: raw.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_item(name: &str, uri: &str) -> Value {
        json!({
            "name": name,
            "kind": 12,
            "detail": "void()",
            "uri": uri,
            "range": {
                "start": { "line": 10, "character": 0 },
                "end": { "line": 20, "character": 1 }
            },
            "selectionRange": {
                "start": { "line": 10, "character": 5 },
                "end": { "line": 10, "character": 9 }
            },
            "data": { "usr": "c:@F@demo#" }
        })
    }

    #[test]
    fn parse_prepare_extracts_fields_and_preserves_raw_item() {
        let raw = sample_item("compute", "file:///src/engine.cpp");
        let items = parse_prepare_call_hierarchy(&json!([raw.clone()]));
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.name, "compute");
        assert_eq!(item.kind, 12);
        assert_eq!(item.detail.as_deref(), Some("void()"));
        assert_eq!(item.uri, "file:///src/engine.cpp");
        assert_eq!((item.line, item.character), (10, 0));
        assert_eq!((item.selection_line, item.selection_character), (10, 5));
        assert!(item.call_sites.is_empty());
        assert_eq!(item.raw_item, raw);
    }

    #[test]
    fn parse_prepare_fallbacks_when_optional_fields_missing() {
        let items = parse_prepare_call_hierarchy(&json!([
            {
                "name": "minimal",
                "uri": "file:///a.c",
                "range": { "start": { "line": 3, "character": 2 } }
            },
            {
                "name": "bare",
                "uri": "file:///b.c",
                "kind": "not-a-number"
            }
        ]));
        assert_eq!(items.len(), 2);

        assert_eq!(items[0].kind, 0);
        assert_eq!(items[0].detail, None);
        assert_eq!((items[0].line, items[0].character), (3, 2));
        assert_eq!(
            (items[0].selection_line, items[0].selection_character),
            (3, 2)
        );

        assert_eq!(items[1].kind, 0);
        assert_eq!((items[1].line, items[1].character), (0, 0));
        assert_eq!(
            (items[1].selection_line, items[1].selection_character),
            (0, 0)
        );
    }

    #[test]
    fn parse_incoming_calls_reads_from_and_call_sites() {
        let caller = sample_item("caller", "file:///src/main.cpp");
        let ignored_to = sample_item("ignored", "file:///src/other.cpp");
        let payload = json!([
            {
                "from": caller.clone(),
                "to": ignored_to,
                "fromRanges": [
                    { "start": { "line": 42, "character": 8 }, "end": { "line": 42, "character": 15 } },
                    { "start": "bad-start" },
                    { "start": { "line": 99, "character": 4 }, "end": { "line": 99, "character": 11 } }
                ]
            }
        ]);
        let items = parse_call_hierarchy_calls(&payload, CallDirection::Incoming);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "caller");
        assert_eq!(items[0].call_sites, vec![(42, 8), (99, 4)]);
        assert_eq!(items[0].raw_item, caller);
    }

    #[test]
    fn parse_outgoing_calls_reads_to_and_call_sites() {
        let ignored_from = sample_item("ignored", "file:///src/main.cpp");
        let callee = sample_item("callee", "file:///src/util.cpp");
        let payload = json!([
            {
                "from": ignored_from,
                "to": callee.clone(),
                "fromRanges": [
                    { "start": { "line": 12, "character": 2 }, "end": { "line": 12, "character": 8 } }
                ]
            }
        ]);
        let items = parse_call_hierarchy_calls(&payload, CallDirection::Outgoing);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "callee");
        assert_eq!(items[0].call_sites, vec![(12, 2)]);
        assert_eq!(items[0].raw_item, callee);
    }

    #[test]
    fn null_empty_and_malformed_inputs_return_empty_or_skip_invalid() {
        for bad in [json!(null), json!([]), json!({}), json!("text"), json!(7)] {
            assert!(parse_prepare_call_hierarchy(&bad).is_empty());
            assert!(parse_call_hierarchy_calls(&bad, CallDirection::Incoming).is_empty());
            assert!(parse_call_hierarchy_calls(&bad, CallDirection::Outgoing).is_empty());
        }

        let items = parse_prepare_call_hierarchy(&json!([
            null,
            { "uri": "file:///a.rs" },
            { "name": "no_uri" },
            { "name": "", "uri": "file:///a.rs" },
            { "name": "empty_uri", "uri": "" },
            { "name": "bad_uri", "uri": "file:///a\nb.rs" },
            {
                "name": "overflow_pos",
                "uri": "file:///ok.rs",
                "range": { "start": { "line": -1, "character": u64::MAX } },
                "selectionRange": { "start": { "line": "5", "character": 3 } }
            }
        ]));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "overflow_pos");
        assert_eq!((items[0].line, items[0].character), (0, 0));
        assert_eq!((items[0].selection_line, items[0].selection_character), (0, 3));

        // Incoming entry with `to` instead of `from` is skipped.
        let wrong_dir = json!([{ "to": sample_item("callee", "file:///b.rs") }]);
        assert!(parse_call_hierarchy_calls(&wrong_dir, CallDirection::Incoming).is_empty());
        assert_eq!(
            parse_call_hierarchy_calls(&wrong_dir, CallDirection::Outgoing).len(),
            1
        );
    }

    #[test]
    fn enforces_item_and_call_site_caps() {
        let many_prepare: Vec<Value> = (0..MAX_CALL_ITEMS + 10)
            .map(|i| sample_item(&format!("fn_{i}"), "file:///lib.rs"))
            .collect();
        let parsed = parse_prepare_call_hierarchy(&Value::Array(many_prepare));
        assert_eq!(parsed.len(), MAX_CALL_ITEMS);
        assert_eq!(parsed[0].name, "fn_0");
        assert_eq!(parsed[MAX_CALL_ITEMS - 1].name, format!("fn_{}", MAX_CALL_ITEMS - 1));

        let mut many_calls = vec![json!({ "wrong": true }), json!(null)];
        for i in 0..MAX_CALL_ITEMS + 5 {
            many_calls.push(json!({
                "from": sample_item(&format!("caller_{i}"), "file:///lib.rs"),
                "fromRanges": (0..MAX_CALL_SITES + 20)
                    .map(|line| json!({ "start": { "line": line, "character": 1 } }))
                    .collect::<Vec<_>>()
            }));
        }
        let incoming = parse_call_hierarchy_calls(&Value::Array(many_calls), CallDirection::Incoming);
        assert_eq!(incoming.len(), MAX_CALL_ITEMS);
        assert_eq!(incoming[0].name, "caller_0");
        assert_eq!(incoming[0].call_sites.len(), MAX_CALL_SITES);
        assert_eq!(incoming[0].call_sites[MAX_CALL_SITES - 1], ((MAX_CALL_SITES - 1) as u32, 1));
    }

    #[test]
    fn sanitizes_names_and_details_and_truncates_long_text() {
        let raw_name = "foo\nbar\u{202e}\x1b[31m";
        let raw_detail = "  \u{200f}int\t(void)\u{2066}\x07  ";
        let raw = json!({
            "name": raw_name,
            "kind": 12,
            "detail": raw_detail,
            "uri": "file:///src/main.c"
        });
        let items = parse_prepare_call_hierarchy(&json!([
            { "name": "\n\t\x07\u{202e}", "uri": "file:///skip.c" },
            { "name": "no_detail", "detail": "\r\n\u{061c}", "uri": "file:///ok.c" },
            raw.clone()
        ]));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].detail, None);
        assert_eq!(items[1].name, "foo bar  [31m");
        assert_eq!(items[1].detail.as_deref(), Some("int (void)"));
        assert_eq!(items[1].raw_item, raw);

        let exact_max = "a".repeat(MAX_TEXT_CHARS);
        let over_max = "b".repeat(MAX_TEXT_CHARS + 5);
        let capped = parse_prepare_call_hierarchy(&json!([
            { "name": exact_max, "detail": over_max, "uri": "file:///long.c" }
        ]));
        assert_eq!(capped.len(), 1);
        assert_eq!(capped[0].name.chars().count(), MAX_TEXT_CHARS);
        assert!(!capped[0].name.ends_with('…'));
        let detail = capped[0].detail.as_deref().unwrap_or("");
        assert_eq!(detail.chars().count(), MAX_TEXT_CHARS + 1);
        assert!(detail.ends_with('…'));
    }

    #[test]
    fn file_basename_handles_uris_windows_paths_and_edge_cases() {
        assert_eq!(file_basename("file:///src/main.cpp"), "main.cpp");
        assert_eq!(file_basename("file:///C:/Users/dev/app.rs"), "app.rs");
        assert_eq!(file_basename("file://localhost/home/user/lib.h"), "lib.h");
        assert_eq!(file_basename("FILE:///a/b/Main.java"), "Main.java");
        assert_eq!(file_basename("file:///a/b/dir/"), "dir");
        assert_eq!(file_basename("file:///a/b/foo.cpp?v=1#L10"), "foo.cpp");
        assert_eq!(file_basename("file:///single.c"), "single.c");
        assert_eq!(file_basename("file:///"), "");
        assert_eq!(file_basename("file://"), "");
        assert_eq!(file_basename(""), "");
        assert_eq!(file_basename("/usr/include/stdio.h"), "stdio.h");
        assert_eq!(file_basename(r"C:\src\foo.hpp"), "foo.hpp");
        assert_eq!(file_basename("bare.rs"), "bare.rs");
        assert_eq!(file_basename("file:///模块/文件.rs"), "文件.rs");
        assert_eq!(file_basename("€€€"), "€€€");
    }
}
