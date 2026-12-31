use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::Line,
    term::cell::Flags,
};
use std::sync::atomic::Ordering;
use unicode_width::UnicodeWidthChar;

use crate::{
    MAX_HISTORY, Terminal,
    prompt::{extract_prompt_command, looks_like_prompt},
};

/// Result and remaining directions for a vertical viewport movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub raw: i32,
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollState {
    pub moved: bool,
    pub can_up: bool,
    pub can_down: bool,
}

impl Terminal {
    pub fn scroll(&mut self, lines: i32) {
        self.scroll_with_edges(lines);
    }

    /// Top row and last possible top row for a transient scrollback thumb.
    /// Match scroll_with_edges, including the locally cleared area.
    pub fn scroll_position(&self) -> (usize, usize) {
        let term = self.screen.term.lock();
        let anchor = self.screen.anchor(&term);
        let shown = self.screen.revealed.load(Ordering::Relaxed).min(anchor);
        let last = term.history_size() + anchor;
        (
            last.saturating_sub(term.grid().display_offset() + shown),
            last,
        )
    }

    /// Absolute scrollback row shown at the top of the viewport. Computed
    /// directly from `cut` and `display_offset` so it always matches
    /// `Frame::paint` even after `clear_view()` (`Ctrl+L`) or jump scrolling.
    pub fn viewport_top_row(&self) -> usize {
        let term = self.screen.term.lock();
        (term.history_size() + self.screen.cut(&term))
            .saturating_sub(term.grid().display_offset())
    }

    /// Text between two absolute `(row, column)` positions (see
    /// [`Self::viewport_top_row`]), spanning scrollback beyond one screen.
    /// Mirrors `Frame::selected_text`: wrapped rows join without a newline,
    /// unwrapped rows drop trailing padding, hidden cells mask to spaces, and
    /// wide-char spacers are skipped.
    pub fn scrollback_text(&self, from: (usize, usize), to: (usize, usize)) -> String {
        let (a, b) = (from.min(to), from.max(to));
        if a == b {
            return String::new();
        }
        let term = self.screen.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i64;
        let screen = term.screen_lines() as i64;
        let max_abs = (history + screen - 1).max(0) as usize;
        if a.0 > max_abs {
            return String::new();
        }
        let end_abs = b.0.min(max_abs);
        let mut text = String::new();
        for abs in a.0..=end_abs {
            let raw = abs as i64 - history;
            if raw < -history || raw >= screen {
                continue;
            }
            let row = &grid[Line(raw as i32)];
            let left = if abs == a.0 { a.1 } else { 0 };
            let right = if abs == b.0 { b.1 } else { usize::MAX };
            let start = text.len();
            let mut x = 0usize;
            let mut occupied = 0usize;
            let mut wrapped = false;
            for cell in row {
                if cell.flags.contains(Flags::WRAPLINE) {
                    wrapped = true;
                }
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let hidden = cell.flags.contains(Flags::HIDDEN);
                let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    cell.c.width().unwrap_or(1).max(1)
                };
                let selected = x < right && x + width > left;
                x += width;
                if !hidden && cell.c != ' ' {
                    occupied = x;
                }
                if selected {
                    if hidden {
                        for _ in 0..width {
                            text.push(' ');
                        }
                    } else {
                        text.push(cell.c);
                        if let Some(extra) = cell.zerowidth() {
                            text.extend(extra.iter().copied());
                        }
                    }
                }
            }
            if !wrapped {
                if right >= occupied {
                    text.truncate(start + text[start..].trim_end_matches(' ').len());
                }
                if abs < end_abs {
                    text.push_str("\r\n");
                }
            }
        }
        text
    }

    /// First 1-based terminal line and visible row count for the line-number
    /// gutter. Scrollback line numbers stay stable while scrolling; full-screen
    /// applications simply draw their own cells into the same numbered rows.
    pub fn line_number_range(&self) -> (usize, usize) {
        let term = self.screen.term.lock();
        let anchor = self.screen.anchor(&term);
        let shown = self.screen.revealed.load(Ordering::Relaxed).min(anchor);
        let last = term.history_size() + anchor;
        let top = last.saturating_sub(term.grid().display_offset() + shown);
        (top + 1, term.screen_lines())
    }

    /// Width in decimal digits for the current scrollback capacity.
    pub fn line_number_digits(&self) -> usize {
        let term = self.screen.term.lock();
        let anchor = self.screen.anchor(&term);
        (term.history_size() + anchor + term.screen_lines())
            .max(1)
            .to_string()
            .len()
            .clamp(3, 6)
    }

    /// Query with zero rows, or move and report the edges under the same
    /// lock. A cleared PTY still has rows between its projected and real top.
    pub fn scroll_with_edges(&mut self, lines: i32) -> ScrollState {
        let mut term = self.screen.term.lock();
        let offset = term.grid().display_offset();
        let anchor = self.screen.anchor(&term);
        let shown = self.screen.revealed.load(Ordering::Relaxed).min(anchor);
        if lines == 0 {
            return ScrollState {
                moved: false,
                can_up: shown < anchor || offset < term.history_size(),
                can_down: shown > 0 || offset > 0,
            };
        }
        let wanted = (offset + shown)
            .saturating_add_signed(lines.clamp(-(MAX_HISTORY as i32), MAX_HISTORY as i32) as isize)
            .min(term.history_size() + anchor);
        let delta = wanted.saturating_sub(anchor) as i32 - offset as i32;
        let mark = term.vi_mode_cursor.point;
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
        }
        if anchor > 0 {
            // scroll_display normally clamps the vi mark to the visible rows.
            term.vi_mode_cursor.point = mark;
            self.screen
                .revealed
                .store(wanted.min(anchor), Ordering::Relaxed);
        }
        let after = term.grid().display_offset();
        let revealed = wanted.min(anchor);
        let moved = offset != after || shown != revealed;
        if moved {
            self.screen.mark_changed();
        }
        ScrollState {
            moved,
            can_up: revealed < anchor || after < term.history_size(),
            can_down: revealed > 0 || after > 0,
        }
    }

    /// Scroll scrollback to the previous (`up == true`) or next shell prompt
    /// row using lightweight heuristics that require no remote shell integration.
    pub fn scroll_to_prompt(&mut self, up: bool) -> bool {
        let mut term = self.screen.term.lock();
        let (history, offset, target) = {
            let grid = term.grid();
            let history = grid.history_size() as i32;
            if history == 0 {
                return false;
            }
            let offset = grid.display_offset() as i32;
            let current_top = -offset;
            let is_prompt = |line: Line| -> bool {
                let mut s = String::new();
                for cell in &grid[line] {
                    if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                        continue;
                    }
                    s.push(cell.c);
                    if s.len() >= 120 {
                        break;
                    }
                }
                looks_like_prompt(s.trim_end())
            };
            let target = if up {
                (-history..current_top).rev().find(|&raw| is_prompt(Line(raw)))
            } else {
                let limit = term.screen_lines() as i32;
                ((current_top + 1)..limit)
                    .find(|&raw| is_prompt(Line(raw)))
                    .map(|raw| raw.min(0))
            };
            (history, offset, target)
        };
        let Some(row) = target else {
            return false;
        };
        let desired_offset = (-row).clamp(0, history);
        let delta = desired_offset - offset;
        if delta == 0 {
            return false;
        }
        let anchor = self.screen.anchor(&term);
        term.scroll_display(Scroll::Delta(delta));
        if anchor > 0 && term.grid().display_offset() > 0 {
            self.screen.revealed.store(anchor, Ordering::Relaxed);
        }
        self.screen.mark_changed();
        true
    }

    /// Scan scrollback from newest to oldest for prompt lines containing a
    /// non-empty command, returning `(raw_line_index, command_text)`.
    /// Works on every SSH / Linux / PowerShell host without remote setup.
    pub fn scan_commands(&self, limit: usize) -> Vec<(i32, String)> {
        let term = self.screen.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let screen = term.screen_lines() as i32;
        let mut out = Vec::new();
        let mut row_text = String::new();
        for raw in (-history..screen).rev() {
            row_text.clear();
            for cell in &grid[Line(raw)] {
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                row_text.push(cell.c);
                if row_text.len() >= 200 {
                    break;
                }
            }
            if let Some(cmd) = extract_prompt_command(row_text.trim_end()) {
                out.push((raw, cmd.to_owned()));
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// Scroll the terminal viewport so `raw` appears clearly inside the upper
    /// third of the screen (well below any floating search bar) and reveal
    /// locally cleared (`Ctrl+L`) lines when jumping to a match inside them.
    pub fn scroll_to_raw_line(&mut self, raw: i32) -> bool {
        let mut term = self.screen.term.lock();
        let (history, offset, screen) = {
            let grid = term.grid();
            (
                grid.history_size() as i32,
                grid.display_offset() as i32,
                term.screen_lines() as i32,
            )
        };
        let target_row = (screen / 3).clamp(4, 14).min((screen - 1).max(0));
        let desired_offset = (target_row - raw).clamp(0, history);
        let delta = desired_offset - offset;
        let anchor = self.screen.anchor(&term);
        let cut_before = self.screen.cut(&term);
        let need_reveal = anchor > 0 && cut_before > 0 && (desired_offset > 0 || raw < cut_before as i32);
        if delta == 0 && !need_reveal {
            return false;
        }
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
        }
        if need_reveal || (anchor > 0 && term.grid().display_offset() > 0) {
            self.screen.revealed.store(anchor, Ordering::Relaxed);
        }
        self.screen.repaint.store(true, Ordering::Release);
        self.screen.mark_changed();
        true
    }

    /// Map an Alacritty `raw` line index (`-history..screen`) to its current
    /// visible viewport row using the exact `display_offset - cut` projection
    /// of `Frame::paint`.
    pub fn raw_to_viewport_row(&self, raw: i32) -> Option<usize> {
        let term = self.screen.term.lock();
        let offset = term.grid().display_offset() as i32;
        let cut = self.screen.cut(&term) as i32;
        let row = raw.checked_add(offset)?.checked_sub(cut)?;
        let visible = usize::try_from(row).ok()?;
        (visible < term.screen_lines()).then_some(visible)
    }

    /// Search scrollback from newest to oldest for `query`, returning cell spans.
    pub fn search_scrollback(
        &self,
        query: &str,
        case_sensitive: bool,
        limit: usize,
    ) -> Vec<SearchHit> {
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let needle = if case_sensitive {
            query.to_owned()
        } else {
            query.to_lowercase()
        };
        let term = self.screen.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let screen = term.screen_lines() as i32;
        let mut out = Vec::new();
        let mut row_text = String::new();
        let mut cols = Vec::new();
        for raw in (-history..screen).rev() {
            row_text.clear();
            cols.clear();
            let mut x = 0usize;
            for cell in &grid[Line(raw)] {
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let w = cell.c.width().unwrap_or(1);
                cols.push((row_text.len(), x, w));
                row_text.push(cell.c);
                x += w;
            }
            let total_cols = x;
            let lower;
            let hay = if case_sensitive {
                row_text.as_str()
            } else {
                lower = row_text.to_lowercase();
                lower.as_str()
            };
            let mut from = 0;
            while from <= hay.len().saturating_sub(needle.len()) {
                let Some(rel) = hay[from..].find(&needle) else {
                    break;
                };
                let start_byte = from + rel;
                let end_byte = start_byte + needle.len();
                let sc = if case_sensitive {
                    cols.binary_search_by_key(&start_byte, |c| c.0)
                        .ok()
                        .map(|i| cols[i].1)
                } else {
                    let char_idx = hay[..start_byte].chars().count();
                    cols.get(char_idx).map(|c| c.1)
                };
                let ec = if case_sensitive {
                    if end_byte == row_text.len() {
                        Some(total_cols)
                    } else {
                        cols.binary_search_by_key(&end_byte, |c| c.0)
                            .ok()
                            .map(|i| cols[i].1)
                    }
                } else {
                    let char_idx = hay[..end_byte].chars().count();
                    cols.get(char_idx).map(|c| c.1).or(Some(total_cols))
                };
                if let (Some(start_col), Some(end_col)) = (sc, ec)
                    && end_col > start_col
                {
                    out.push(SearchHit {
                        raw,
                        start_col,
                        end_col,
                    });
                    if out.len() >= limit {
                        return out;
                    }
                }
                from = start_byte + needle.len().max(1);
            }
        }
        out
    }
}
