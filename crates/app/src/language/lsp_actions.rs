//! Workspace actions for LSP diagnostics navigation, hover card lifecycle,
//! and cross-file jump history fallback.

use super::diagnostics::DiagSeverity;
use super::jump_history::JumpTarget;
use super::*;

const MAX_DIAG_SUMMARY_CHARS: usize = 96;
const EMPTY_DIAGNOSTICS_STATUS: &str = "当前文件无诊断信息";
const NO_JUMP_HISTORY_STATUS: &str = "没有更多有效跳转位置";

fn severity_label(severity: DiagSeverity) -> &'static str {
    match severity {
        DiagSeverity::Error => "错误",
        DiagSeverity::Warning => "警告",
        DiagSeverity::Info => "提示",
        DiagSeverity::Hint => "建议",
    }
}

fn compact_diag_message(message: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let normalized = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return String::new();
    }
    let mut chars = normalized.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

impl Workspace {
    /// Returns the diagnostics store for the active tab, creating it on demand.
    pub(crate) fn active_diagnostics_mut(&mut self) -> &mut super::diagnostics::BufferDiagnostics {
        self.interaction.diagnostics.entry(self.active).or_default()
    }

    /// Removes stored diagnostics for the given tab index.
    pub(crate) fn clear_tab_diagnostics(&mut self, tab_index: usize) {
        self.interaction.diagnostics.remove(&tab_index);
    }

    /// Jumps the caret to the next (`F8`) or previous (`Shift+F8`) diagnostic in
    /// the active code buffer and summarizes it in the status line.
    pub(crate) fn jump_diagnostic(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get(self.active)
        else {
            return;
        };
        let (cur_line, cur_col) = e.doc.cursor();
        let target = self
            .interaction
            .diagnostics
            .get(&self.active)
            .and_then(|store| {
                if forward {
                    store.next_after(cur_line, cur_col)
                } else {
                    store.prev_before(cur_line, cur_col)
                }
            })
            .map(|entry| {
                (
                    entry.line,
                    entry.start_col,
                    severity_label(entry.severity),
                    compact_diag_message(&entry.message, MAX_DIAG_SUMMARY_CHARS),
                )
            });

        let Some((line, start_col, label, summary)) = target else {
            self.status = EMPTY_DIAGNOSTICS_STATUS.into();
            cx.notify();
            return;
        };

        if let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get_mut(self.active)
        {
            e.doc.set_cursor(line, start_col);
            e.reveal(self.grid, &self.prefs);
        }
        self.status = if summary.is_empty() {
            format!("[{label}] 行 {}", line + 1)
        } else {
            format!("[{label}] 行 {}: {summary}", line + 1)
        };
        cx.notify();
    }

    /// Toggles whether the active hover card stays open across caret movement.
    pub(crate) fn toggle_hover_pin(&mut self, cx: &mut Context<Self>) {
        self.interaction.hover.toggle_pin();
        cx.notify();
    }

    /// Dismisses the active hover card (even if pinned) and invalidates in-flight requests.
    pub(crate) fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        self.interaction.hover.clear();
        cx.notify();
    }

    /// Dismisses the active hover card unless the user pinned it.
    pub(crate) fn dismiss_hover_if_unpinned(&mut self) {
        self.interaction.hover.dismiss_if_unpinned();
    }

    /// Installs a hover card via a fresh request token and schedules a repaint.
    pub(crate) fn show_hover_card(&mut self, card: super::hover::HoverCard, cx: &mut Context<Self>) {
        let request_id = self.interaction.hover.begin_request();
        self.interaction.hover.install(request_id, card);
        cx.notify();
    }

    /// Navigates backward or forward across live tab history first, falling back
    /// to cross-file remote/local `jump_history` entries for currently open tabs.
    pub(crate) fn jump_history_travel(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.can_navigate(forward) {
            self.travel(forward);
            self.reveal_active_file_if_enabled(cx);
            cx.notify();
            return;
        }

        let destination = if forward {
            if !self.interaction.jump_history.can_go_forward() {
                self.status = NO_JUMP_HISTORY_STATUS.into();
                cx.notify();
                return;
            }
            let mut found = None;
            while let Some(point) = self.interaction.jump_history.go_forward() {
                if let Some(index) = self.find_tab_for_target(&point.target) {
                    found = Some((index, point));
                    break;
                }
            }
            found
        } else {
            if !self.interaction.jump_history.can_go_back() {
                self.status = NO_JUMP_HISTORY_STATUS.into();
                cx.notify();
                return;
            }
            let Some(current) = self.current_jump_point() else {
                self.status = NO_JUMP_HISTORY_STATUS.into();
                cx.notify();
                return;
            };
            let mut found = None;
            while let Some(point) = self.interaction.jump_history.go_back(current.clone()) {
                if let Some(index) = self.find_tab_for_target(&point.target) {
                    found = Some((index, point));
                    break;
                }
            }
            found
        };

        let Some((index, point)) = destination else {
            self.status = NO_JUMP_HISTORY_STATUS.into();
            cx.notify();
            return;
        };

        self.select(index);
        if let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get_mut(index)
        {
            e.doc.set_cursor(point.line, point.col);
            e.reveal(self.grid, &self.prefs);
        }
        self.reveal_active_file_if_enabled(cx);
        cx.notify();
    }

    fn find_tab_for_target(&self, target: &JumpTarget) -> Option<usize> {
        match target {
            JumpTarget::Remote { host, path } => {
                self.tabs.iter().position(|tab| match &tab.content {
                    Content::Code(e) => match &e.origin {
                        Origin::Remote { file, .. } | Origin::Log { file, .. } => {
                            file.host == *host && file.path == *path
                        }
                        Origin::Local(_) => false,
                    },
                    _ => false,
                })
            }
            JumpTarget::Local { path } => {
                let key = layout::local_key(path);
                self.tabs
                    .iter()
                    .position(|tab| tab.local_key().as_ref() == Some(&key))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DiagSeverity, compact_diag_message, severity_label};

    #[test]
    fn severity_labels_match_ui_terms() {
        assert_eq!(severity_label(DiagSeverity::Error), "错误");
        assert_eq!(severity_label(DiagSeverity::Warning), "警告");
        assert_eq!(severity_label(DiagSeverity::Info), "提示");
        assert_eq!(severity_label(DiagSeverity::Hint), "建议");
    }

    #[test]
    fn compact_diag_message_normalizes_and_truncates_utf8_safely() {
        assert_eq!(compact_diag_message("  \n\t  ", 20), "");
        assert_eq!(compact_diag_message("foo", 0), "");
        assert_eq!(
            compact_diag_message("undeclared\n  identifier\t'foo'", 40),
            "undeclared identifier 'foo'"
        );
        assert_eq!(compact_diag_message("未定义标识符 abcdef", 6), "未定义标识符…");
    }
}
