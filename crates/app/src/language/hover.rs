//! Desktop hover card model and request lifecycle for C/C++ editor tooltips.

/// Normalized hover tooltip payload anchored to a document position and stamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverCard {
    pub signature: Option<String>,
    pub doc: String,
    pub macro_value: Option<String>,
    pub line: usize,
    pub col: usize,
    pub anchor_stamp: u64,
    pub pinned: bool,
}

impl HoverCard {
    /// Builds a hover card from raw parts, returning `None` when every field is blank.
    pub fn from_parts(
        signature: Option<String>,
        doc: String,
        macro_value: Option<String>,
        line: usize,
        col: usize,
        anchor_stamp: u64,
    ) -> Option<Self> {
        let signature = clean_opt(signature);
        let macro_value = clean_opt(macro_value);
        let doc = clean_doc(&doc);
        if signature.is_none() && macro_value.is_none() && doc.is_empty() {
            return None;
        }
        Some(Self {
            signature,
            doc,
            macro_value,
            line,
            col,
            anchor_stamp,
            pinned: false,
        })
    }

    /// Returns `true` when the anchor no longer matches the current document or cursor stamp.
    pub fn is_stale(&self, anchor_stamp: u64) -> bool {
        self.anchor_stamp != anchor_stamp
    }

    /// Returns at most `max_lines` lines of `doc`, trimming any trailing blank lines.
    ///
    /// Line splitting uses [`str::lines`], so it is always UTF-8 safe and normalizes CRLF to LF.
    pub fn compact_doc(&self, max_lines: usize) -> String {
        if max_lines == 0 || self.doc.is_empty() {
            return String::new();
        }
        let mut lines: Vec<&str> = self.doc.lines().take(max_lines).collect();
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }
}

/// Tracks the visible hover card and the latest in-flight request identifier.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HoverState {
    pub card: Option<HoverCard>,
    pub pending_id: u64,
}

impl HoverState {
    /// Allocates and records a new monotonic non-zero hover request ID.
    pub fn begin_request(&mut self) -> u64 {
        let next = self.pending_id.wrapping_add(1);
        self.pending_id = if next == 0 { 1 } else { next };
        self.pending_id
    }

    /// Installs `card` only if `request_id` matches the latest pending request.
    ///
    /// Returns `false` for stale or out-of-order responses.
    pub fn install(&mut self, request_id: u64, card: HoverCard) -> bool {
        if request_id == 0 || request_id != self.pending_id {
            return false;
        }
        self.card = Some(card);
        true
    }

    /// Dismisses the active card unless it has been pinned by the user.
    pub fn dismiss_if_unpinned(&mut self) {
        if self.card.as_ref().is_some_and(|card| !card.pinned) {
            self.card = None;
        }
    }

    /// Toggles the pin state of the active card, if one is visible.
    pub fn toggle_pin(&mut self) {
        if let Some(card) = self.card.as_mut() {
            card.pinned = !card.pinned;
        }
    }

    /// Clears the active card (even if pinned) and invalidates any in-flight request.
    pub fn clear(&mut self) {
        self.card = None;
        let _ = self.begin_request();
    }
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn clean_doc(doc: &str) -> String {
    let mut lines: Vec<&str> = doc.lines().collect();
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{HoverCard, HoverState};

    fn sample_card(line: usize, col: usize, anchor_stamp: u64) -> HoverCard {
        HoverCard::from_parts(
            Some("int foo(int x)".into()),
            "Computes foo.\n\nDetails follow.".into(),
            None,
            line,
            col,
            anchor_stamp,
        )
        .expect("sample card must be non-empty")
    }

    #[test]
    fn from_parts_rejects_empty_and_whitespace_only_cards() {
        assert!(HoverCard::from_parts(None, String::new(), None, 0, 0, 1).is_none());
        assert!(
            HoverCard::from_parts(
                Some("   \t\n ".into()),
                "  \r\n\t\n  ".into(),
                Some("  ".into()),
                3,
                4,
                7,
            )
            .is_none()
        );
    }

    #[test]
    fn from_parts_accepts_single_non_empty_field_and_cleans_text() {
        let sig_only =
            HoverCard::from_parts(Some("  void bar()  ".into()), String::new(), None, 1, 2, 10)
                .unwrap();
        assert_eq!(sig_only.signature.as_deref(), Some("void bar()"));
        assert!(sig_only.doc.is_empty());
        assert!(sig_only.macro_value.is_none());
        assert_eq!((sig_only.line, sig_only.col, sig_only.anchor_stamp), (1, 2, 10));
        assert!(!sig_only.pinned);

        let macro_only = HoverCard::from_parts(
            None,
            String::new(),
            Some("  (1 << 4) \n".into()),
            5,
            8,
            11,
        )
        .unwrap();
        assert_eq!(macro_only.macro_value.as_deref(), Some("(1 << 4)"));

        let doc_only = HoverCard::from_parts(
            None,
            "\r\n  indented first\r\nsecond\r\n   \r\n".into(),
            None,
            0,
            0,
            12,
        )
        .unwrap();
        assert_eq!(doc_only.doc, "  indented first\nsecond");
    }

    #[test]
    fn is_stale_checks_anchor_stamp() {
        let card = sample_card(10, 4, 42);
        assert!(!card.is_stale(42));
        assert!(card.is_stale(43));
        assert!(card.is_stale(0));
    }

    #[test]
    fn compact_doc_caps_lines_and_trims_trailing_blanks() {
        let card = HoverCard::from_parts(
            None,
            "line 1\r\n\r\nline 3\r\nline 4\r\n\r\n   ".into(),
            None,
            0,
            0,
            1,
        )
        .unwrap();

        assert_eq!(card.compact_doc(0), "");
        assert_eq!(card.compact_doc(1), "line 1");
        // Cutting at line 2 leaves a trailing blank line, which must be trimmed.
        assert_eq!(card.compact_doc(2), "line 1");
        assert_eq!(card.compact_doc(3), "line 1\n\nline 3");
        assert_eq!(card.compact_doc(10), "line 1\n\nline 3\nline 4");
    }

    #[test]
    fn compact_doc_is_utf8_safe() {
        let card = HoverCard::from_parts(
            Some("void 处理(const char* 名称)".into()),
            "第一行：初始化 🚀\n第二行：café naïve résumé\n   \n第四行：日本語テスト".into(),
            None,
            2,
            6,
            99,
        )
        .unwrap();

        assert_eq!(card.compact_doc(1), "第一行：初始化 🚀");
        assert_eq!(
            card.compact_doc(3),
            "第一行：初始化 🚀\n第二行：café naïve résumé"
        );
        assert_eq!(
            card.compact_doc(4),
            "第一行：初始化 🚀\n第二行：café naïve résumé\n   \n第四行：日本語テスト"
        );
    }

    #[test]
    fn install_rejects_zero_and_stale_out_of_order_responses() {
        let mut state = HoverState::default();
        assert!(!state.install(0, sample_card(0, 0, 1)));
        assert!(state.card.is_none());

        let r1 = state.begin_request();
        let r2 = state.begin_request();
        assert!(r2 > r1);

        // Stale response arrives first and must be rejected.
        assert!(!state.install(r1, sample_card(1, 1, 1)));
        assert!(state.card.is_none());

        // Latest response succeeds.
        assert!(state.install(r2, sample_card(2, 2, 2)));
        assert_eq!(state.card.as_ref().unwrap().line, 2);

        // Late older response still cannot clobber the installed card.
        assert!(!state.install(r1, sample_card(99, 99, 99)));
        assert_eq!(state.card.as_ref().unwrap().line, 2);
    }

    #[test]
    fn begin_request_skips_zero_on_wraparound() {
        let mut state = HoverState {
            card: None,
            pending_id: u64::MAX,
        };
        let next = state.begin_request();
        assert_eq!(next, 1);
        assert!(state.install(next, sample_card(0, 0, 1)));
    }

    #[test]
    fn pin_unpin_dismiss_and_clear_lifecycle() {
        let mut state = HoverState::default();
        // Safe no-ops on empty state.
        state.toggle_pin();
        state.dismiss_if_unpinned();
        assert!(state.card.is_none());

        let r1 = state.begin_request();
        assert!(state.install(r1, sample_card(4, 5, 100)));
        assert!(!state.card.as_ref().unwrap().pinned);

        // Pinning protects against dismiss_if_unpinned.
        state.toggle_pin();
        assert!(state.card.as_ref().unwrap().pinned);
        state.dismiss_if_unpinned();
        assert!(state.card.is_some());

        // Unpinning allows dismiss_if_unpinned to clear the card.
        state.toggle_pin();
        assert!(!state.card.as_ref().unwrap().pinned);
        state.dismiss_if_unpinned();
        assert!(state.card.is_none());

        // clear() drops even pinned cards and invalidates in-flight requests.
        let r2 = state.begin_request();
        assert!(state.install(r2, sample_card(7, 8, 200)));
        state.toggle_pin();
        let r_inflight = state.begin_request();
        state.clear();
        assert!(state.card.is_none());
        assert!(!state.install(r_inflight, sample_card(9, 10, 300)));
        assert!(state.card.is_none());
    }
}
