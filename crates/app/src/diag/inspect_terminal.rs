//! Read-only terminal session diagnostics snapshot.
use super::*;
use serde_json::json;
use unicode_width::UnicodeWidthStr;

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

impl Workspace {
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
    use super::{cwd_tail, frame_grid};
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
}
