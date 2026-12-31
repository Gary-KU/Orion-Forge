//! Read-only terminal session diagnostics snapshot and text reader.
use super::*;
use serde_json::json;
use unicode_width::UnicodeWidthStr;

const DEFAULT_READ_LINES: usize = 80;
const MAX_READ_LINES: usize = 500;
const MAX_READ_BYTES: usize = 64 * 1024;

const AUTH_PREFIX: &[u8] = b"authorization:";
const AUTH_SCHEMES: &[&[u8]] = &[b"bearer", b"basic"];
const GH_TOKEN_PREFIXES: &[&[u8]] = &[b"ghp_", b"gho_", b"ghu_", b"ghs_", b"ghr_"];
const EQ_SECRET_KEYS: &[&[u8]] = &[b"password", b"passwd", b"secret"];

// `forge_terminal::Terminal` does not expose a grid-size getter (`current_grid()`
// lives on `RemoteOutput` only), so derive `[cols, rows]` from the cached frame.
fn frame_grid(frame: &Frame) -> [u16; 2] {
    let rows = frame.lines.len();
    let cols = frame
        .lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|run| UnicodeWidthStr::width(run.text.as_str()))
                .sum::<usize>()
        })
        .max()
        .unwrap_or(0);
    [
        u16::try_from(cols).unwrap_or(u16::MAX),
        u16::try_from(rows).unwrap_or(u16::MAX),
    ]
}

fn cwd_tail(path: &str) -> String {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return if path.starts_with('/') {
            "/".into()
        } else {
            String::new()
        };
    }
    let start = parts.len().saturating_sub(2);
    parts[start..].join("/")
}

fn parse_tab_index(params: &Value, default_index: usize) -> Result<(usize, bool), String> {
    match params.get("tab_index") {
        None | Some(Value::Null) => Ok((default_index, false)),
        Some(value) => {
            let raw = value
                .as_u64()
                .ok_or_else(|| "参数 tab_index 必须为非负整数".to_owned())?;
            let index = usize::try_from(raw).map_err(|_| format!("无效标签索引：{raw}"))?;
            Ok((index, true))
        }
    }
}

fn parse_read_lines(params: &Value) -> Result<usize, String> {
    match params.get("lines") {
        None | Some(Value::Null) => Ok(DEFAULT_READ_LINES),
        Some(value) => {
            let raw = value
                .as_u64()
                .ok_or_else(|| "参数 lines 必须为整数".to_owned())?;
            if !(1..=MAX_READ_LINES as u64).contains(&raw) {
                return Err(format!("参数 lines 超出范围（1..={MAX_READ_LINES}）：{raw}"));
            }
            Ok(raw as usize)
        }
    }
}

fn parse_redact(params: &Value) -> Result<bool, String> {
    match params.get("redact") {
        None | Some(Value::Null) => Ok(true),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| "参数 redact 必须为布尔值".to_owned()),
    }
}

fn extract_frame_lines(frame: &Frame, max_lines: usize) -> Vec<String> {
    let start = frame.lines.len().saturating_sub(max_lines);
    frame.lines[start..]
        .iter()
        .map(|runs| {
            let mut line = String::new();
            for run in runs {
                line.push_str(run.text.as_str());
            }
            line.trim_end().to_owned()
        })
        .collect()
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn cap_lines_to_bytes(lines: Vec<String>, max_bytes: usize) -> (Vec<String>, bool) {
    let total = lines
        .iter()
        .map(String::len)
        .sum::<usize>()
        .saturating_add(lines.len().saturating_sub(1));
    if total <= max_bytes {
        return (lines, false);
    }
    if max_bytes == 0 {
        return (vec![String::new()], true);
    }

    let mut kept = Vec::new();
    let mut used = 0usize;
    for line in lines.into_iter().rev() {
        let sep = usize::from(!kept.is_empty());
        let cost = line.len().saturating_add(sep);
        if used.saturating_add(cost) <= max_bytes {
            used += cost;
            kept.push(line);
        } else {
            if kept.is_empty() {
                kept.push(truncate_utf8_bytes(&line, max_bytes).to_owned());
            }
            break;
        }
    }
    kept.reverse();
    (kept, true)
}

fn starts_with_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

fn is_horizontal_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

fn is_secret_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'&' | b';' | b',' | b')' | b']' | b'}' | b'>' | b'|' | b'"' | b'\''
        )
}

fn match_auth_header(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
    let rest = &bytes[idx..];
    if !starts_with_ignore_ascii_case(rest, AUTH_PREFIX) {
        return None;
    }
    let mut cur = idx + AUTH_PREFIX.len();
    while cur < bytes.len() && is_horizontal_space(bytes[cur]) {
        cur += 1;
    }
    let scheme = AUTH_SCHEMES
        .iter()
        .copied()
        .find(|s| starts_with_ignore_ascii_case(&bytes[cur..], s))?;
    cur += scheme.len();
    let space_start = cur;
    while cur < bytes.len() && is_horizontal_space(bytes[cur]) {
        cur += 1;
    }
    if cur == space_start || cur >= bytes.len() {
        return None;
    }
    let val_start = cur;
    while cur < bytes.len() && !is_secret_delimiter(bytes[cur]) {
        cur += 1;
    }
    (cur > val_start).then_some((val_start, cur))
}

fn match_sk_token(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
    if idx > 0 && bytes[idx - 1].is_ascii_alphanumeric() {
        return None;
    }
    if !bytes[idx..].starts_with(b"sk-") {
        return None;
    }
    let val_start = idx + 3;
    let mut cur = val_start;
    let mut has_digit = false;
    while cur < bytes.len()
        && (bytes[cur].is_ascii_alphanumeric() || matches!(bytes[cur], b'-' | b'_'))
    {
        if bytes[cur].is_ascii_digit() {
            has_digit = true;
        }
        cur += 1;
    }
    let len = cur - val_start;
    (len >= 8 && (has_digit || len >= 16)).then_some((val_start, cur))
}

fn match_gh_token(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
    if idx > 0 && bytes[idx - 1].is_ascii_alphanumeric() {
        return None;
    }
    let prefix = GH_TOKEN_PREFIXES
        .iter()
        .copied()
        .find(|p| bytes[idx..].starts_with(p))?;
    let val_start = idx + prefix.len();
    let mut cur = val_start;
    while cur < bytes.len() && (bytes[cur].is_ascii_alphanumeric() || bytes[cur] == b'_') {
        cur += 1;
    }
    (cur - val_start >= 8).then_some((val_start, cur))
}

fn match_eq_secret(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
    if idx > 0 && bytes[idx - 1].is_ascii_alphanumeric() {
        return None;
    }
    let key = EQ_SECRET_KEYS
        .iter()
        .copied()
        .find(|k| starts_with_ignore_ascii_case(&bytes[idx..], k))?;
    let mut cur = idx + key.len();
    while cur < bytes.len() && is_horizontal_space(bytes[cur]) {
        cur += 1;
    }
    if cur >= bytes.len() || bytes[cur] != b'=' {
        return None;
    }
    cur += 1;
    if cur < bytes.len() && matches!(bytes[cur], b'=' | b'>') {
        return None;
    }
    let eq_space_start = cur;
    while cur < bytes.len() && is_horizontal_space(bytes[cur]) {
        cur += 1;
    }
    let had_space_after_eq = cur > eq_space_start;
    if cur >= bytes.len() {
        return None;
    }
    let first = bytes[cur];
    if first == b'"' || first == b'\'' {
        let val_start = cur + 1;
        let mut end = val_start;
        while end < bytes.len() {
            if bytes[end] == b'\\' && end + 1 < bytes.len() {
                end += 2;
                continue;
            }
            if bytes[end] == first {
                break;
            }
            end += 1;
        }
        return (end > val_start).then_some((val_start, end));
    }
    let val_start = cur;
    while cur < bytes.len() && !is_secret_delimiter(bytes[cur]) {
        cur += 1;
    }
    if had_space_after_eq && bytes[val_start..cur].contains(&b'=') {
        return None;
    }
    (cur > val_start).then_some((val_start, cur))
}

fn redact_terminal_line(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;

    while idx < bytes.len() {
        if let Some((val_start, val_end)) = match_auth_header(bytes, idx)
            .or_else(|| match_sk_token(bytes, idx))
            .or_else(|| match_gh_token(bytes, idx))
            .or_else(|| match_eq_secret(bytes, idx))
        {
            out.push_str(&input[idx..val_start]);
            out.push_str("[REDACTED]");
            idx = val_end;
            continue;
        }

        if let Some(ch) = input[idx..].chars().next() {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

impl Workspace {
    pub(crate) fn diag_terminal_read(&self, params: &Value) -> Result<Value, String> {
        let (tab_index, explicit) = parse_tab_index(params, self.active)?;
        let max_lines = parse_read_lines(params)?;
        let redact = parse_redact(params)?;

        let tab = self.tabs.get(tab_index).ok_or_else(|| {
            if explicit {
                format!(
                    "标签索引超出范围：{tab_index}（当前共 {} 个标签）",
                    self.tabs.len()
                )
            } else {
                "当前标签不是终端会话".to_owned()
            }
        })?;
        let Content::Shell(sh) = &tab.content else {
            return Err(if explicit {
                format!("标签 {tab_index} 不是终端会话")
            } else {
                "当前标签不是终端会话".to_owned()
            });
        };

        let lines = extract_frame_lines(&sh.frame, max_lines);
        let (mut lines, mut truncated) = cap_lines_to_bytes(lines, MAX_READ_BYTES);
        if redact {
            for line in &mut lines {
                *line = redact_terminal_line(line);
            }
            let (recapped, post_truncated) = cap_lines_to_bytes(lines, MAX_READ_BYTES);
            lines = recapped;
            truncated |= post_truncated;
        }
        let returned_lines = lines.len();
        let text = lines.join("\n");
        let (scroll_top, scroll_total) = sh.term.scroll_position();

        Ok(json!({
            "tab_index": tab_index,
            "name": tab.name,
            "host": sh.desk.as_ref().map(|d| d.host.clone()),
            "exited": sh.term.exited(),
            "alternate_screen": sh.term.alternate_screen(),
            "remote_cwd": sh.term.working_directory(),
            "source": "frame",
            "scroll_position": [scroll_top, scroll_total],
            "returned_lines": returned_lines,
            "truncated": truncated,
            "redacted": redact,
            "text": text,
            "lines": lines,
        }))
    }

    pub(crate) fn diag_terminal_snapshot(&self) -> Value {
        let sessions: Vec<Value> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(tab_index, tab)| {
                let Content::Shell(sh) = &tab.content else {
                    return None;
                };
                let (scroll_top, scroll_total) = sh.term.scroll_position();
                let remote_cwd = sh.term.working_directory();
                Some(json!({
                    "tab_index": tab_index,
                    "active": tab_index == self.active,
                    "name": tab.name,
                    "term_grid": frame_grid(&sh.frame),
                    "frame_rows": sh.frame.lines.len(),
                    "cursor": sh.frame.cursor,
                    "alternate_screen": sh.term.alternate_screen(),
                    "exited": sh.term.exited(),
                    "serial_timestamps": sh.term.serial_timestamps(),
                    "is_serial": sh.term.serial_state().is_some(),
                    "has_desk": sh.desk.is_some(),
                    "host": sh.desk.as_ref().map(|d| d.host.clone()),
                    "ft_seen": sh.desk.as_ref().is_some_and(|d| d.ft_seen),
                    "scope_root": sh
                        .desk
                        .as_ref()
                        .and_then(|d| d.scope.as_ref().map(|s| s.root().to_owned())),
                    "follow_enabled": sh
                        .desk
                        .as_ref()
                        .and_then(|d| d.scope.as_ref().map(|s| s.enabled)),
                    "scroll_position": [scroll_top, scroll_total],
                    "line_number_digits": sh.term.line_number_digits(),
                    "has_remote_cwd": remote_cwd.is_some(),
                    "remote_cwd_tail": remote_cwd.as_deref().map(cwd_tail),
                }))
            })
            .collect();

        json!({
            "workspace_grid": [self.grid.0, self.grid.1],
            "default_timestamps": self.prefs.terminal_timestamps,
            "default_line_numbers": self.prefs.terminal_numbers,
            "history_limit": self.prefs.history,
            "sessions": sessions,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_READ_BYTES, cap_lines_to_bytes, cwd_tail, extract_frame_lines, frame_grid,
        redact_terminal_line, truncate_utf8_bytes,
    };
    use forge_terminal::{Frame, Run};

    #[test]
    fn cwd_tail_keeps_at_most_last_two_components() {
        assert_eq!(cwd_tail("/home/user/projects/app"), "projects/app");
        assert_eq!(cwd_tail("/home/user/projects/app/"), "projects/app");
        assert_eq!(cwd_tail("/root"), "root");
        assert_eq!(cwd_tail("/"), "/");
        assert_eq!(cwd_tail(""), "");
        assert_eq!(cwd_tail(r"C:\Users\dev\repo"), "dev/repo");
    }

    #[test]
    fn frame_grid_measures_rows_and_display_width() {
        let mut frame = Frame::default();
        assert_eq!(frame_grid(&frame), [0, 0]);
        frame.lines = vec![
            vec![Run {
                text: "ab".into(),
                ..Run::default()
            }],
            vec![
                Run {
                    text: "中".into(),
                    ..Run::default()
                },
                Run {
                    text: "  ".into(),
                    ..Run::default()
                },
            ],
        ];
        assert_eq!(frame_grid(&frame), [4, 2]);
    }

    #[test]
    fn extract_frame_lines_trims_trailing_spaces_and_preserves_empty_lines() {
        let frame = Frame {
            lines: vec![
                vec![
                    Run {
                        text: "  indented".into(),
                        ..Run::default()
                    },
                    Run {
                        text: "   ".into(),
                        ..Run::default()
                    },
                ],
                vec![Run {
                    text: "    ".into(),
                    ..Run::default()
                }],
                vec![Run {
                    text: "last line\t  ".into(),
                    ..Run::default()
                }],
            ],
            ..Frame::default()
        };
        assert_eq!(
            extract_frame_lines(&frame, 80),
            vec!["  indented", "", "last line"]
        );
        assert_eq!(extract_frame_lines(&frame, 2), vec!["", "last line"]);
        assert!(extract_frame_lines(&Frame::default(), 80).is_empty());
    }

    #[test]
    fn redact_terminal_line_masks_secrets_and_preserves_logs() {
        assert_eq!(
            redact_terminal_line(
                "curl -H \"Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.abc\" https://api.test"
            ),
            "curl -H \"Authorization: Bearer [REDACTED]\" https://api.test"
        );
        assert_eq!(
            redact_terminal_line("OPENAI_API_KEY=sk-proj-1234567890abcdef"),
            "OPENAI_API_KEY=sk-[REDACTED]"
        );
        assert_eq!(
            redact_terminal_line("export TOKEN=ghp_1234567890abcdef123456"),
            "export TOKEN=ghp_[REDACTED]"
        );
        assert_eq!(
            redact_terminal_line(
                "password=hunter2 PASSWD=\"my \\\"p\\\" word\" db_secret='topsecret!' ok=1"
            ),
            "password=[REDACTED] PASSWD=\"[REDACTED]\" db_secret='[REDACTED]' ok=1"
        );
        assert_eq!(
            redact_terminal_line("密码=12345 password=abcd"),
            "密码=12345 password=[REDACTED]"
        );

        for safe in [
            "Compiling forgeterm v0.14.58 (C:\\Users\\dev\\repo\\crates\\app)",
            "error[E0308]: mismatched types in src/main.rs:42",
            "if password == expected { return Ok(()); }",
            "match kind { \"secret\" => handle(), }",
            "disk-12345678 task-98765432 sk-layout-test",
            "password= passwd=\"\"",
        ] {
            assert_eq!(redact_terminal_line(safe), safe);
        }
    }

    #[test]
    fn cap_lines_to_bytes_truncates_safely_on_utf8_boundaries() {
        assert_eq!(truncate_utf8_bytes("你好世界", 10), "你好世");
        assert_eq!(truncate_utf8_bytes("你好世界", 2), "");
        assert_eq!(truncate_utf8_bytes("abc", 10), "abc");

        let (kept, truncated) = cap_lines_to_bytes(
            vec!["old-1".into(), "mid-2".into(), "new-3".into()],
            12,
        );
        assert!(truncated);
        assert_eq!(kept, vec!["mid-2", "new-3"]);
        assert!(kept.join("\n").len() <= 12);

        let huge_utf8 = "你".repeat(MAX_READ_BYTES);
        let (kept, truncated) = cap_lines_to_bytes(vec![huge_utf8], MAX_READ_BYTES);
        assert!(truncated);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].len() <= MAX_READ_BYTES);
        assert_eq!(kept[0].len() % 3, 0);

        let short = vec!["hello".into(), "world".into()];
        let (kept, truncated) = cap_lines_to_bytes(short.clone(), MAX_READ_BYTES);
        assert!(!truncated);
        assert_eq!(kept, short);
    }
}
