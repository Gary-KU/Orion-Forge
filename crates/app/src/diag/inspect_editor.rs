//! Read-only diagnostics snapshot of editor options, open code tabs, and
//! bounded editor content reads (`diag_editor_read`). Never emits full
//! local/remote home directory paths.
use crate::{Content, Origin, Workspace};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::path::{Component, Path};

const PATH_TAIL_COMPONENTS: usize = 3;
const DEFAULT_READ_LINES: usize = 200;
const MAX_READ_LINES: usize = 300;
const MAX_READ_BYTES: usize = 64 * 1024;

fn path_tail_remote(path: &str) -> String {
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let start = parts.len().saturating_sub(PATH_TAIL_COMPONENTS);
    parts[start..].join("/")
}

fn path_tail_local(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let start = parts.len().saturating_sub(PATH_TAIL_COMPONENTS);
    parts[start..].join("/")
}

fn file_name_remote(path: &str) -> String {
    path.split(['/', '\\'])
        .rfind(|s| !s.is_empty())
        .unwrap_or_default()
        .to_owned()
}

fn file_name_local(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

struct OriginMeta<'a> {
    kind: &'static str,
    host: Option<&'a str>,
    path_tail: String,
    file_name: String,
    raw_path: Cow<'a, str>,
}

fn origin_meta(origin: &Origin) -> OriginMeta<'_> {
    match origin {
        Origin::Remote { file, .. } => OriginMeta {
            kind: "remote",
            host: Some(file.host.as_str()),
            path_tail: path_tail_remote(&file.path),
            file_name: file_name_remote(&file.path),
            raw_path: Cow::Borrowed(file.path.as_str()),
        },
        Origin::Local(path) => OriginMeta {
            kind: "local",
            host: None,
            path_tail: path_tail_local(path),
            file_name: file_name_local(path),
            raw_path: path.to_string_lossy(),
        },
        Origin::Log { file, .. } => OriginMeta {
            kind: "log",
            host: Some(file.host.as_str()),
            path_tail: path_tail_remote(&file.path),
            file_name: file_name_remote(&file.path),
            raw_path: Cow::Borrowed(file.path.as_str()),
        },
    }
}

fn parse_optional_usize(params: &Value, key: &str) -> Result<Option<usize>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("参数 {key} 必须为非负整数")),
    }
}

/// Clamp a requested 1-indexed inclusive line range to `[1, total_lines]`
/// and enforce `MAX_READ_LINES` per call.
/// Returns `(start_line, end_line, range_truncated)`. For an empty document,
/// returns `(0, 0, false)`.
fn clamp_line_range(
    total_lines: usize,
    requested_start: Option<usize>,
    requested_end: Option<usize>,
) -> (usize, usize, bool) {
    if total_lines == 0 {
        return (0, 0, false);
    }
    let start = requested_start.unwrap_or(1).max(1).min(total_lines);
    let default_end = start.saturating_add(DEFAULT_READ_LINES - 1);
    let raw_end = requested_end.unwrap_or(default_end).max(start);
    let clamped_requested_end = raw_end.min(total_lines);
    let end = clamped_requested_end.min(start.saturating_add(MAX_READ_LINES - 1));
    let range_truncated = end < clamped_requested_end;
    (start, end, range_truncated)
}

/// Read lines `[start_line, end_line]` (1-indexed inclusive) from a 0-indexed
/// `line_chars(row)` source, enforcing a hard UTF-8 char-boundary safe byte cap.
/// Returns `(lines_json, joined_text, actual_end_line, byte_truncated)`.
fn read_lines_bounded<I, F>(
    start_line: usize,
    end_line: usize,
    max_bytes: usize,
    mut line_chars: F,
) -> (Vec<Value>, String, usize, bool)
where
    I: Iterator<Item = char>,
    F: FnMut(usize) -> I,
{
    if start_line == 0 || end_line < start_line {
        return (Vec::new(), String::new(), 0, false);
    }
    let mut lines = Vec::new();
    let mut joined = String::new();
    let mut used_bytes = 0usize;
    let mut actual_end_line = 0usize;
    let mut byte_truncated = false;

    for line_no in start_line..=end_line {
        let row = line_no.saturating_sub(1);
        let has_line = !lines.is_empty();
        let sep_len = usize::from(has_line);
        if used_bytes.saturating_add(sep_len) > max_bytes {
            byte_truncated = true;
            break;
        }
        let line_budget = max_bytes - used_bytes - sep_len;
        let mut line_text = String::new();
        let mut line_truncated = false;
        for ch in line_chars(row) {
            let ch_len = ch.len_utf8();
            if line_text.len().saturating_add(ch_len) > line_budget {
                line_truncated = true;
                break;
            }
            line_text.push(ch);
        }
        if line_truncated && line_text.is_empty() {
            byte_truncated = true;
            break;
        }
        if has_line {
            joined.push('\n');
        }
        joined.push_str(&line_text);
        used_bytes += sep_len + line_text.len();
        actual_end_line = line_no;
        lines.push(json!({
            "line": line_no,
            "text": line_text,
        }));
        if line_truncated {
            byte_truncated = true;
            break;
        }
    }

    (lines, joined, actual_end_line, byte_truncated)
}

impl Workspace {
    pub(crate) fn diag_editor_snapshot(&self) -> Value {
        let p = &self.prefs;
        let ty = &p.ty;
        let editors: Vec<Value> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(tab_index, tab)| {
                let Content::Code(ed) = &tab.content else {
                    return None;
                };
                let meta = origin_meta(&ed.origin);
                let folded_regions = if ed.folding.state.is_empty() {
                    0
                } else {
                    ed.folding
                        .report
                        .ranges
                        .iter()
                        .filter(|r| ed.folding.state.is_collapsed(r.start))
                        .count()
                };
                let read_only = ed.doc.page().is_some() || matches!(ed.origin, Origin::Log { .. });
                Some(json!({
                    "tab_index": tab_index,
                    "active": tab_index == self.active,
                    "name": tab.name,
                    "origin_kind": meta.kind,
                    "host": meta.host,
                    "path_tail": meta.path_tail,
                    "dirty": ed.doc.dirty(),
                    "line_count": ed.doc.line_count(),
                    "cursor": ed.doc.cursor(),
                    "selection": ed.doc.selection(),
                    "folded_regions": folded_regions,
                    "top_row": ed.top,
                    "wrap_start": ed.wrap_start,
                    "read_only": read_only,
                    "syntax_len_ok": ed.doc.syntax_input().is_some(),
                }))
            })
            .collect();

        json!({
            "options": {
                "minimap": p.minimap,
                "code_folding": p.code_folding,
                "indent_guides": p.indent_guides,
                "rainbow_brackets": p.rainbow_brackets,
                "wrap": p.wrap,
                "crlf": p.crlf,
                "line_numbers": ty.numbers,
                "tab_width": ty.tab_width,
                "spaces": ty.spaces,
                "auto_indent": ty.auto_indent,
                "fast_save": p.fast_save,
                "ft_tab": p.ft_tab,
            },
            "minimap_hidden": self.minimap.hidden,
            "editors": editors,
        })
    }

    pub(crate) fn diag_editor_read(&self, params: &Value) -> Result<Value, String> {
        let requested_tab = parse_optional_usize(params, "tab_index")?;
        let requested_start = parse_optional_usize(params, "start_line")?;
        let requested_end = parse_optional_usize(params, "end_line")?;

        let tab_index = match requested_tab {
            Some(idx) => {
                let tab = self
                    .tabs
                    .get(idx)
                    .ok_or_else(|| format!("标签页 {idx} 不存在"))?;
                if !matches!(tab.content, Content::Code(_)) {
                    return Err(format!("标签页 {idx} 不是编辑器标签"));
                }
                idx
            }
            None => {
                if self
                    .tabs
                    .get(self.active)
                    .is_some_and(|tab| matches!(tab.content, Content::Code(_)))
                {
                    self.active
                } else {
                    self.tabs
                        .iter()
                        .position(|tab| matches!(tab.content, Content::Code(_)))
                        .ok_or_else(|| "当前没有打开的编辑器标签".to_owned())?
                }
            }
        };

        let tab = self
            .tabs
            .get(tab_index)
            .ok_or_else(|| "当前没有打开的编辑器标签".to_owned())?;
        let Content::Code(ed) = &tab.content else {
            return Err("当前没有打开的编辑器标签".to_owned());
        };

        let total_lines = ed.doc.line_count();
        let (start_line, clamped_end_line, range_truncated) =
            clamp_line_range(total_lines, requested_start, requested_end);
        let (lines, text, actual_end_line, byte_truncated) =
            read_lines_bounded(start_line, clamped_end_line, MAX_READ_BYTES, |row| {
                ed.doc.line_chars(row)
            });

        let meta = origin_meta(&ed.origin);
        let platform_hint = crate::platform_atlas::describe_path(&meta.raw_path).map(|hint| {
            json!({
                "platform": hint.platform,
                "badge": hint.badge,
                "summary": hint.summary,
                "chip": hint.chip_text(),
            })
        });
        let page = ed.doc.page();
        let read_only = page.is_some() || matches!(ed.origin, Origin::Log { .. });

        let mut out = json!({
            "tab_index": tab_index,
            "active": tab_index == self.active,
            "name": tab.name,
            "file_name": meta.file_name,
            "origin_kind": meta.kind,
            "host": meta.host,
            "path_tail": meta.path_tail,
            "dirty": ed.doc.dirty(),
            "read_only": read_only,
            "total_lines": total_lines,
            "start_line": start_line,
            "end_line": actual_end_line,
            "cursor": ed.doc.cursor(),
            "selection": ed.doc.selection(),
            "truncated": range_truncated || byte_truncated,
            "platform_hint": platform_hint,
            "lines": lines,
            "text": text,
        });
        if let Some((index, count)) = page {
            out["page"] = json!({ "index": index, "count": count });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_tail_keeps_at_most_three_components() {
        assert_eq!(
            path_tail_remote("/home/alice/kernel/drivers/i2c.c"),
            "kernel/drivers/i2c.c"
        );
        assert_eq!(path_tail_remote("/etc/hosts"), "etc/hosts");
        assert_eq!(path_tail_remote("demo.rs"), "demo.rs");
        assert_eq!(
            path_tail_local(Path::new("/home/alice/work/repo/src/lib.rs")),
            "repo/src/lib.rs"
        );
        assert_eq!(path_tail_local(Path::new("lib.rs")), "lib.rs");
    }

    #[test]
    fn file_name_extracts_leaf_safely() {
        assert_eq!(file_name_remote("/home/alice/config/ICON_T7.mk"), "ICON_T7.mk");
        assert_eq!(file_name_remote("/home/alice/dir/"), "dir");
        assert_eq!(file_name_remote("demo.rs"), "demo.rs");
        assert_eq!(file_name_local(Path::new("/a/b/c.txt")), "c.txt");
        assert_eq!(file_name_local(Path::new("c.txt")), "c.txt");
    }

    #[test]
    fn clamp_line_range_handles_defaults_bounds_and_max_span() {
        assert_eq!(clamp_line_range(0, None, None), (0, 0, false));
        assert_eq!(clamp_line_range(500, None, None), (1, 200, false));
        assert_eq!(clamp_line_range(500, Some(0), None), (1, 200, false));
        assert_eq!(clamp_line_range(500, Some(1), Some(300)), (1, 300, false));
        assert_eq!(clamp_line_range(500, Some(1), Some(301)), (1, 300, true));
        assert_eq!(clamp_line_range(100, Some(1), Some(500)), (1, 100, false));
        assert_eq!(clamp_line_range(100, Some(200), Some(300)), (100, 100, false));
        assert_eq!(clamp_line_range(500, Some(25), Some(10)), (25, 25, false));
        assert_eq!(
            clamp_line_range(500, Some(450), None),
            (450, 500, false)
        );
    }

    #[test]
    fn read_lines_bounded_maps_one_indexed_lines_and_joins_raw_text() {
        let doc = ["alpha", "", "BOOT_LOGO=wsvganll", "omega"];
        let (lines, text, end_line, truncated) =
            read_lines_bounded(2, 4, MAX_READ_BYTES, |row| doc[row].chars());

        assert!(!truncated);
        assert_eq!(end_line, 4);
        assert_eq!(text, "\nBOOT_LOGO=wsvganll\nomega");
        assert_eq!(
            lines,
            vec![
                json!({ "line": 2, "text": "" }),
                json!({ "line": 3, "text": "BOOT_LOGO=wsvganll" }),
                json!({ "line": 4, "text": "omega" }),
            ]
        );
    }

    #[test]
    fn read_lines_bounded_truncates_on_utf8_char_boundary() {
        let doc = ["a中文测试", "第二行"];
        // "a" (1) + "中" (3) = 4 bytes; next "文" (3) would exceed 5 bytes.
        let (lines, text, end_line, truncated) =
            read_lines_bounded(1, 2, 5, |row| doc[row].chars());

        assert!(truncated);
        assert_eq!(end_line, 1);
        assert_eq!(text, "a中");
        assert!(text.len() <= 5);
        assert_eq!(lines, vec![json!({ "line": 1, "text": "a中" })]);

        // Byte cap fits line 1 ("ab" = 2) + "\n" (1) = 3, leaving 0 bytes for line 2 ("中").
        let doc2 = ["ab", "中"];
        let (lines2, text2, end_line2, truncated2) =
            read_lines_bounded(1, 2, 3, |row| doc2[row].chars());

        assert!(truncated2);
        assert_eq!(end_line2, 1);
        assert_eq!(text2, "ab");
        assert_eq!(lines2, vec![json!({ "line": 1, "text": "ab" })]);

        // Byte cap cannot fit even the first multi-byte char on line 1.
        let doc3 = ["中"];
        let (lines3, text3, end_line3, truncated3) =
            read_lines_bounded(1, 1, 2, |row| doc3[row].chars());

        assert!(truncated3);
        assert_eq!(end_line3, 0);
        assert!(text3.is_empty());
        assert!(lines3.is_empty());
    }

    #[test]
    fn read_lines_bounded_respects_default_cap_and_separator_budget() {
        let doc = ["abcd", "efgh"];
        // Exactly fits "abcd\nefgh" (9 bytes).
        let (lines, text, end_line, truncated) =
            read_lines_bounded(1, 2, 9, |row| doc[row].chars());
        assert!(!truncated);
        assert_eq!(end_line, 2);
        assert_eq!(text, "abcd\nefgh");
        assert_eq!(lines.len(), 2);

        // One byte smaller than "abcd" + "\n" (4 bytes): stops cleanly after line 1.
        let (lines2, text2, end_line2, truncated2) =
            read_lines_bounded(1, 2, 4, |row| doc[row].chars());
        assert!(truncated2);
        assert_eq!(end_line2, 1);
        assert_eq!(text2, "abcd");
        assert_eq!(lines2.len(), 1);
    }
}
