//! Line-number gutter, breakpoint dot, git diff bar, and fold/wrap chevron slot.
use crate::theme::Palette;
use forge_editor::diff::Mark;
use forge_terminal::Run;

pub(super) struct GutterRow {
    pub(super) line_index: usize,
    pub(super) continuation: bool,
    pub(super) highlighted: bool,
    pub(super) marked: bool,
    pub(super) diff: Option<Mark>,
}

pub(super) fn push_gutter(runs: &mut Vec<Run>, row: GutterRow, skin: Palette) {
    let n = row.line_index;
    let label_idx = runs.len();
    runs.push(Run {
        text: if row.continuation {
            "       ".into()
        } else if n < 99_999 {
            format!("{:>5}{} ", n + 1, if row.marked { '●' } else { ' ' })
        } else if n < 999_999 {
            // Keep the fixed gutter width when line numbers grow.
            format!("{:>6}{}", n + 1, if row.marked { '●' } else { ' ' })
        } else if n < 9_999_999 {
            (n + 1).to_string()
        } else {
            format!("…{:06}", (n + 1) % 1_000_000)
        },
        fg: if row.marked {
            skin.error
        } else if row.highlighted {
            skin.accent
        } else {
            skin.muted
        },
        bg: skin.canvas,
    });
    if let Some(mark) = row.diff {
        // Reserve the final gutter cell, leaving breakpoint and
        // source column coordinates stable during asynchronous work.
        let label = &mut runs[label_idx].text;
        if n < 99_999 {
            label.pop();
        } else if n < 999_999 {
            *label = (n + 1).to_string();
        } else {
            *label = format!("…{:05}", (n + 1) % 100_000);
        }
        runs.push(Run {
            text: "▎".into(),
            fg: match mark {
                Mark::Added => skin.ok,
                Mark::Changed => skin.warn,
                Mark::Deleted => skin.error,
            },
            bg: skin.canvas,
        });
    }
    // Dedicated 2-cell fold chevron slot (cols 7..9), or muted continuation mark on wrapped rows.
    runs.push(Run {
        text: if row.continuation {
            "↪ ".into()
        } else {
            "  ".into()
        },
        fg: skin.muted,
        bg: skin.canvas,
    });
}
