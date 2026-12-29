//! Per-buffer diagnostics store for squiggles, status-bar counts, and F8 navigation.

const MAX_DIAGNOSTICS: usize = 128;

/// Diagnostic urgency ordered from most severe (`Error`) to least severe (`Hint`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

/// A single diagnostic span attached to a buffer line and column range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagEntry {
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub severity: DiagSeverity,
    pub code: Option<String>,
    pub message: String,
}

/// Sorted, version-guarded diagnostics for a single open document buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BufferDiagnostics {
    pub doc_version: u64,
    pub items: Vec<DiagEntry>,
}

impl BufferDiagnostics {
    /// Replaces stored diagnostics unless `doc_version` is older than the current version.
    ///
    /// Entries are sorted by `(line, start_col, severity)` and capped at 128 items.
    pub fn replace(&mut self, doc_version: u64, mut items: Vec<DiagEntry>) {
        if doc_version < self.doc_version {
            return;
        }
        items.sort_by_key(|entry| (entry.line, entry.start_col, entry.severity));
        items.truncate(MAX_DIAGNOSTICS);
        self.doc_version = doc_version;
        self.items = items;
    }

    /// Removes all diagnostics while keeping `doc_version` to reject stale updates.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Returns `(errors, warnings)`, excluding `Info` and `Hint`.
    pub fn counts(&self) -> (usize, usize) {
        let mut errors = 0usize;
        let mut warnings = 0usize;
        for entry in &self.items {
            match entry.severity {
                DiagSeverity::Error => errors += 1,
                DiagSeverity::Warning => warnings += 1,
                DiagSeverity::Info | DiagSeverity::Hint => {}
            }
        }
        (errors, warnings)
    }

    /// Iterates over diagnostics anchored on `line`.
    pub fn for_line(&self, line: usize) -> impl Iterator<Item = &DiagEntry> {
        self.items.iter().filter(move |entry| entry.line == line)
    }

    /// Returns the most severe diagnostic level on `line`, if any.
    pub fn worst_on_line(&self, line: usize) -> Option<DiagSeverity> {
        self.for_line(line).map(|entry| entry.severity).min()
    }

    /// Returns the next diagnostic strictly after `(line, col)`, wrapping to the first (`F8`).
    pub fn next_after(&self, line: usize, col: usize) -> Option<&DiagEntry> {
        self.items
            .iter()
            .find(|entry| (entry.line, entry.start_col) > (line, col))
            .or_else(|| self.items.first())
    }

    /// Returns the previous diagnostic strictly before `(line, col)`, wrapping to the last (`Shift+F8`).
    pub fn prev_before(&self, line: usize, col: usize) -> Option<&DiagEntry> {
        let target = self
            .items
            .iter()
            .rev()
            .find(|entry| (entry.line, entry.start_col) < (line, col))
            .or_else(|| self.items.last())?;
        let pos = (target.line, target.start_col);
        // When multiple diagnostics share a position, land on the highest-severity (first sorted) entry.
        self.items
            .iter()
            .find(|entry| (entry.line, entry.start_col) == pos)
    }
}

#[cfg(test)]
mod tests {
    use super::{BufferDiagnostics, DiagEntry, DiagSeverity, MAX_DIAGNOSTICS};

    fn entry(line: usize, start_col: usize, severity: DiagSeverity, msg: &str) -> DiagEntry {
        DiagEntry {
            line,
            start_col,
            end_col: start_col + 1,
            severity,
            code: None,
            message: msg.to_owned(),
        }
    }

    #[test]
    fn default_buffer_is_empty() {
        let store = BufferDiagnostics::default();
        assert_eq!(store.doc_version, 0);
        assert!(store.items.is_empty());
        assert_eq!(store.counts(), (0, 0));
        assert_eq!(store.worst_on_line(0), None);
        assert_eq!(store.for_line(0).next(), None);
        assert_eq!(store.next_after(0, 0), None);
        assert_eq!(store.prev_before(0, 0), None);
    }

    #[test]
    fn replace_accepts_initial_equal_and_newer_versions_and_rejects_stale() {
        let mut store = BufferDiagnostics::default();
        store.replace(0, vec![entry(0, 0, DiagSeverity::Hint, "v0")]);
        assert_eq!(store.doc_version, 0);
        assert_eq!(store.items.len(), 1);

        store.replace(3, vec![entry(1, 2, DiagSeverity::Error, "v3")]);
        assert_eq!(store.doc_version, 3);
        assert_eq!(store.items[0].message, "v3");

        // Equal version replaces (same-version refresh).
        store.replace(3, vec![entry(1, 2, DiagSeverity::Warning, "v3-refresh")]);
        assert_eq!(store.doc_version, 3);
        assert_eq!(store.items[0].message, "v3-refresh");

        // Strictly older version is ignored.
        store.replace(2, vec![entry(9, 9, DiagSeverity::Error, "stale")]);
        assert_eq!(store.doc_version, 3);
        assert_eq!(store.items.len(), 1);
        assert_eq!(store.items[0].message, "v3-refresh");
    }

    #[test]
    fn replace_sorts_by_line_col_and_severity() {
        let mut store = BufferDiagnostics::default();
        store.replace(
            1,
            vec![
                entry(2, 5, DiagSeverity::Hint, "l2-c5-hint"),
                entry(2, 5, DiagSeverity::Error, "l2-c5-err"),
                entry(2, 5, DiagSeverity::Info, "l2-c5-info"),
                entry(2, 5, DiagSeverity::Warning, "l2-c5-warn"),
                entry(2, 1, DiagSeverity::Info, "l2-c1-info"),
                entry(0, 10, DiagSeverity::Hint, "l0-c10-hint"),
            ],
        );

        let messages: Vec<&str> = store.items.iter().map(|e| e.message.as_str()).collect();
        assert_eq!(
            messages,
            vec![
                "l0-c10-hint",
                "l2-c1-info",
                "l2-c5-err",
                "l2-c5-warn",
                "l2-c5-info",
                "l2-c5-hint",
            ]
        );
    }

    #[test]
    fn replace_caps_at_128_after_sorting() {
        let mut store = BufferDiagnostics::default();
        let items: Vec<DiagEntry> = (0..200)
            .rev()
            .map(|line| entry(line, 0, DiagSeverity::Warning, "diag"))
            .collect();
        store.replace(1, items);

        assert_eq!(store.items.len(), MAX_DIAGNOSTICS);
        assert_eq!(store.items.len(), 128);
        assert_eq!(store.items.first().map(|e| e.line), Some(0));
        assert_eq!(store.items.last().map(|e| e.line), Some(127));
    }

    #[test]
    fn clear_empties_items_but_preserves_version_guard() {
        let mut store = BufferDiagnostics::default();
        store.replace(5, vec![entry(0, 0, DiagSeverity::Error, "err")]);
        store.clear();

        assert!(store.items.is_empty());
        assert_eq!(store.doc_version, 5);
        assert_eq!(store.counts(), (0, 0));

        store.replace(4, vec![entry(0, 0, DiagSeverity::Error, "stale")]);
        assert!(store.items.is_empty());
        assert_eq!(store.doc_version, 5);
    }

    #[test]
    fn counts_only_errors_and_warnings() {
        let mut store = BufferDiagnostics::default();
        store.replace(
            1,
            vec![
                entry(0, 0, DiagSeverity::Error, "e1"),
                entry(1, 0, DiagSeverity::Warning, "w1"),
                entry(2, 0, DiagSeverity::Info, "i1"),
                entry(3, 0, DiagSeverity::Hint, "h1"),
                entry(4, 0, DiagSeverity::Error, "e2"),
                entry(5, 0, DiagSeverity::Warning, "w2"),
                entry(6, 0, DiagSeverity::Warning, "w3"),
            ],
        );
        assert_eq!(store.counts(), (2, 3));
    }

    #[test]
    fn for_line_and_worst_on_line() {
        let mut store = BufferDiagnostics::default();
        store.replace(
            1,
            vec![
                entry(1, 4, DiagSeverity::Hint, "h"),
                entry(1, 2, DiagSeverity::Info, "i"),
                entry(3, 0, DiagSeverity::Warning, "w"),
                entry(3, 5, DiagSeverity::Hint, "h2"),
                entry(5, 1, DiagSeverity::Warning, "w2"),
                entry(5, 1, DiagSeverity::Error, "e"),
            ],
        );

        let line1: Vec<&str> = store.for_line(1).map(|e| e.message.as_str()).collect();
        assert_eq!(line1, vec!["i", "h"]);
        assert_eq!(store.for_line(2).next(), None);

        assert_eq!(store.worst_on_line(0), None);
        assert_eq!(store.worst_on_line(1), Some(DiagSeverity::Info));
        assert_eq!(store.worst_on_line(2), None);
        assert_eq!(store.worst_on_line(3), Some(DiagSeverity::Warning));
        assert_eq!(store.worst_on_line(5), Some(DiagSeverity::Error));
    }

    #[test]
    fn severity_ordering_matches_urgency() {
        assert!(DiagSeverity::Error < DiagSeverity::Warning);
        assert!(DiagSeverity::Warning < DiagSeverity::Info);
        assert!(DiagSeverity::Info < DiagSeverity::Hint);
    }

    #[test]
    fn next_after_and_prev_before_navigate_and_wrap() {
        let mut store = BufferDiagnostics::default();
        store.replace(
            1,
            vec![
                entry(2, 3, DiagSeverity::Warning, "a"),
                entry(2, 8, DiagSeverity::Info, "b"),
                entry(5, 1, DiagSeverity::Warning, "c-warn"),
                entry(5, 1, DiagSeverity::Error, "c-err"),
                entry(9, 4, DiagSeverity::Hint, "d"),
            ],
        );

        // Forward (F8): before first, mid-line, across lines, skipping same position, and wrap-around.
        assert_eq!(store.next_after(0, 0).map(|e| e.message.as_str()), Some("a"));
        assert_eq!(store.next_after(2, 2).map(|e| e.message.as_str()), Some("a"));
        assert_eq!(store.next_after(2, 3).map(|e| e.message.as_str()), Some("b"));
        assert_eq!(
            store.next_after(2, 8).map(|e| e.message.as_str()),
            Some("c-err")
        );
        assert_eq!(store.next_after(5, 1).map(|e| e.message.as_str()), Some("d"));
        assert_eq!(store.next_after(9, 4).map(|e| e.message.as_str()), Some("a"));
        assert_eq!(
            store.next_after(20, 0).map(|e| e.message.as_str()),
            Some("a")
        );

        // Backward (Shift+F8): after last, exact positions, same-position worst-severity tie, and wrap-around.
        assert_eq!(
            store.prev_before(20, 0).map(|e| e.message.as_str()),
            Some("d")
        );
        assert_eq!(
            store.prev_before(9, 4).map(|e| e.message.as_str()),
            Some("c-err")
        );
        assert_eq!(
            store.prev_before(5, 1).map(|e| e.message.as_str()),
            Some("b")
        );
        assert_eq!(
            store.prev_before(2, 8).map(|e| e.message.as_str()),
            Some("a")
        );
        assert_eq!(
            store.prev_before(2, 3).map(|e| e.message.as_str()),
            Some("d")
        );
        assert_eq!(
            store.prev_before(0, 0).map(|e| e.message.as_str()),
            Some("d")
        );
    }

    #[test]
    fn single_entry_wraps_to_itself() {
        let mut store = BufferDiagnostics::default();
        store.replace(1, vec![entry(4, 2, DiagSeverity::Error, "only")]);

        assert_eq!(
            store.next_after(4, 2).map(|e| e.message.as_str()),
            Some("only")
        );
        assert_eq!(
            store.prev_before(4, 2).map(|e| e.message.as_str()),
            Some("only")
        );
    }
}
