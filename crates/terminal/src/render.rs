use super::Keywords;
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::Line,
    term::{TermDamage, cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Frame {
    #[cfg(windows)]
    pub line_hashes: Vec<u64>,
    #[cfg(windows)]
    pub timing: Option<crate::FrameTiming>,
    pub lines: Vec<Vec<Run>>,
    /// Optional UART gutter metadata in UTC epoch milliseconds. Never part of
    /// terminal text, grid columns, selection or clipboard contents.
    pub serial_timestamps: Vec<Option<u64>>,
    /// Zero for a hard break. For soft wraps, the number of content cells
    /// before the break, excluding a placeholder for a wide glyph below.
    pub wrap_columns: Vec<usize>,
    pub cursor: Option<(usize, usize)>,
    pub exited: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub fg: u32,
    pub bg: u32,
}

/// Only a cache hint. Consumers also compare the full row on every hit.
#[cfg(windows)]
pub fn line_fingerprint(runs: &[Run], stamp: Option<u64>) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    stamp.hash(&mut h);
    for r in runs {
        h.write_u64((u64::from(r.fg) << 32) | u64::from(r.bg));
        r.text.hash(&mut h);
    }
    h.finish()
}

/// The active default colors; OSC overrides and explicit RGB are resolved first.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Palette {
    pub foreground: u32,
    pub background: u32,
    pub ansi: [u32; 16],
}
impl Default for Palette {
    fn default() -> Self {
        const ANSI: [u32; 16] = [
            0x64615f, 0xc8645b, 0x739e82, 0xc99652, 0x7493b0, 0xab8499, 0x689c9c, 0xe0ddd6,
            0x85817b, 0xd5847b, 0x92b59a, 0xd9b277, 0x92adc7, 0xc29fb1, 0x8ab6b2, 0xf1ece4,
        ];
        Self {
            foreground: 0xe6e3dc,
            background: 0x131314,
            ansi: ANSI,
        }
    }
}
impl Palette {
    pub(super) fn color(&self, idx: usize) -> u32 {
        match idx {
            0..=15 => self.ansi[idx],
            16..=231 => {
                let n = idx - 16;
                let c = |i: usize| [0, 95, 135, 175, 215, 255][i % 6];
                c(n / 36) << 16 | c(n / 6) << 8 | c(n)
            }
            232..=255 => (8 + 10 * (idx as u32 - 232)) * 0x010101,
            257 => self.background,
            259..=266 => dim(self.ansi[idx - 259]),
            267 => self.ansi[15],
            268 => dim(self.foreground),
            _ => self.foreground,
        }
    }
}
fn dim(rgb: u32) -> u32 {
    (rgb >> 1 & 0x7f7f7f) + (rgb >> 2 & 0x3f3f3f)
}
fn pack(Rgb { r, g, b }: Rgb) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}
fn resolve(color: Color, colors: &Colors, palette: &Palette) -> u32 {
    let index = match color {
        Color::Spec(rgb) => return pack(rgb),
        Color::Named(name) => name as usize,
        Color::Indexed(idx) => idx.into(),
    };
    colors[index]
        .map(pack)
        .unwrap_or_else(|| palette.color(index))
}

impl Frame {
    /// Copy a half-open range of viewport cells from the displayed snapshot.
    /// A live terminal may already have scrolled past this selection.
    pub fn selected_text(&self, from: (usize, usize), to: (usize, usize)) -> String {
        let (a, b) = (from.min(to), from.max(to));
        if a == b {
            return String::new();
        }
        let mut text = String::new();
        let end = b.0.saturating_add(1).min(self.lines.len());
        for i in a.0..end {
            let wrap = self.wrap_columns.get(i).copied().unwrap_or(0);
            let left = if i == a.0 { a.1 } else { 0 };
            let mut right = if i == b.0 { b.1 } else { usize::MAX };
            if wrap != 0 {
                right = right.min(wrap);
            }
            let start = text.len();
            let mut x = 0;
            let mut occupied = 0;
            let mut selected = false;
            for ch in self.lines[i].iter().flat_map(|run| run.text.chars()) {
                let width = ch.width().unwrap_or(1);
                if width != 0 {
                    // Either half selects a wide glyph. Combining marks
                    // follow the base cell even on the selection boundary.
                    selected = x < right && x + width > left;
                    x += width;
                }
                if ch != ' ' {
                    occupied = x;
                }
                if selected {
                    text.push(ch);
                }
            }
            if wrap == 0 {
                if right >= occupied {
                    text.truncate(start + text[start..].trim_end_matches(' ').len());
                }
                if i + 1 < end {
                    text.push_str("\r\n");
                }
            }
        }
        text
    }

    /// Return the viewport cell span of the word (or whitespace/symbol run)
    /// at `(row, col)` for terminal double-click selection.
    pub fn word_bounds(&self, row: usize, col: usize) -> Option<((usize, usize), (usize, usize))> {
        let runs = self.lines.get(row)?;
        let mut cells: Vec<(char, usize, usize)> = Vec::new();
        let mut x = 0usize;
        for ch in runs.iter().flat_map(|run| run.text.chars()) {
            let width = ch.width().unwrap_or(1);
            if width == 0 {
                continue;
            }
            cells.push((ch, x, x + width));
            x += width;
        }
        let target = cells
            .iter()
            .position(|&(_, start, end)| start <= col && col < end)?;
        let class = |ch: char| {
            if ch.is_alphanumeric() || ch == '_' {
                1u8
            } else if ch.is_whitespace() {
                2u8
            } else {
                3u8
            }
        };
        let kind = class(cells[target].0);
        let mut left = target;
        while left > 0 && class(cells[left - 1].0) == kind {
            left -= 1;
        }
        let mut right = target + 1;
        while right < cells.len() && class(cells[right].0) == kind {
            right += 1;
        }
        Some(((row, cells[left].1), (row, cells[right - 1].2)))
    }

    /// Return the viewport cell span covering all non-trailing-space content
    /// on `row` for terminal triple-click selection.
    pub fn line_bounds(&self, row: usize) -> Option<((usize, usize), (usize, usize))> {
        let runs = self.lines.get(row)?;
        let mut x = 0usize;
        let mut occupied = 0usize;
        for ch in runs.iter().flat_map(|run| run.text.chars()) {
            let width = ch.width().unwrap_or(1);
            if width != 0 {
                x += width;
                if ch != ' ' {
                    occupied = x;
                }
            }
        }
        (occupied > 0).then_some(((row, 0), (row, occupied)))
    }

    /// Find all visible occurrences of `query` as `(row, start_col, end_col)`
    /// cell spans for smart match highlighting. Caps output at 200 matches.
    pub fn match_spans(&self, query: &str) -> Vec<(usize, usize, usize)> {
        self.match_spans_with(query, true)
    }

    pub fn match_spans_with(
        &self,
        query: &str,
        case_sensitive: bool,
    ) -> Vec<(usize, usize, usize)> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle = if case_sensitive {
            query.to_owned()
        } else {
            query.to_lowercase()
        };
        let mut out = Vec::new();
        let mut text = String::new();
        let mut cols = Vec::new();
        for (row, runs) in self.lines.iter().enumerate() {
            text.clear();
            cols.clear();
            let mut x = 0usize;
            for ch in runs.iter().flat_map(|r| r.text.chars()) {
                let w = ch.width().unwrap_or(1);
                cols.push((text.len(), x, w));
                text.push(ch);
                x += w;
            }
            let total_cols = x;
            let lower;
            let hay = if case_sensitive {
                text.as_str()
            } else {
                lower = text.to_lowercase();
                lower.as_str()
            };
            let mut from = 0;
            while from <= hay.len().saturating_sub(needle.len()) {
                let Some(rel) = hay[from..].find(&needle) else {
                    break;
                };
                let start_byte = from + rel;
                let end_byte = start_byte + needle.len();
                let start_col = if case_sensitive {
                    cols.binary_search_by_key(&start_byte, |c| c.0)
                        .ok()
                        .map(|i| cols[i].1)
                } else {
                    let ci = hay[..start_byte].chars().count();
                    cols.get(ci).map(|c| c.1)
                };
                let end_col = if case_sensitive {
                    if end_byte == text.len() {
                        Some(total_cols)
                    } else {
                        cols.binary_search_by_key(&end_byte, |c| c.0)
                            .ok()
                            .map(|i| cols[i].1)
                    }
                } else {
                    let ci = hay[..end_byte].chars().count();
                    cols.get(ci).map(|c| c.1).or(Some(total_cols))
                };
                if let (Some(sc), Some(ec)) = (start_col, end_col)
                    && ec > sc
                {
                    out.push((row, sc, ec));
                    if out.len() >= 200 {
                        return out;
                    }
                }
                let advance = hay[start_byte..].chars().next().map_or(1, char::len_utf8);
                from = start_byte + advance.max(needle.len());
            }
        }
        out
    }

    /// Read all visible rows without changing the terminal's damage history.
    pub fn capture<T: EventListener>(term: &Term<T>, exited: bool) -> Self {
        let mut frame = Self::default();
        frame.paint(term, exited, None, &Palette::default(), 0, None);
        frame
    }

    /// Consume damage using the last output of this same terminal.
    pub fn refresh<T: EventListener>(&mut self, term: &mut Term<T>, exited: bool) {
        self.refresh_with(term, exited, &Palette::default());
    }
    pub(super) fn refresh_with<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        exited: bool,
        palette: &Palette,
    ) {
        self.refresh_shifted(term, exited, palette, 0, None);
    }
    pub(super) fn refresh_shifted<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        exited: bool,
        palette: &Palette,
        cut: usize,
        keywords: Option<&Keywords>,
    ) {
        // Alacritty reports viewport-relative row indices, including scroll offset.
        // Keep a small stack buffer so the common case needs no heap allocation.
        let mut rows = [false; 256];
        let partial = self.lines.len() == term.screen_lines() && self.lines.len() <= rows.len();
        let changed = match term.damage() {
            TermDamage::Partial(damage) if partial => {
                for bounds in damage {
                    rows[bounds.line] = true;
                }
                Some(&rows[..])
            }
            _ => None,
        };
        self.paint(term, exited, changed, palette, cut, keywords);
        term.reset_damage();
    }

    pub(super) fn paint<T: EventListener>(
        &mut self,
        term: &Term<T>,
        exited: bool,
        changed: Option<&[bool]>,
        palette: &Palette,
        cut: usize,
        keywords: Option<&Keywords>,
    ) {
        let view = term.renderable_content();
        let point = view.cursor.point;
        let row = point.line.0 + view.display_offset as i32 - cut as i32;
        self.cursor = (!exited
            && view.cursor.shape != CursorShape::Hidden
            && (row as usize) < term.screen_lines())
        .then_some((point.column.0, row as usize));
        self.exited = exited;
        self.lines.resize_with(term.screen_lines(), Vec::new);
        self.wrap_columns.resize(term.screen_lines(), 0);
        #[cfg(windows)]
        self.line_hashes.resize(term.screen_lines(), 0);
        for (visible, line) in self.lines.iter_mut().enumerate() {
            let y = visible + cut;
            if y >= term.screen_lines() {
                line.clear();
                self.wrap_columns[visible] = 0;
                #[cfg(windows)]
                {
                    self.line_hashes[visible] = line_fingerprint(&[], None);
                }
                continue;
            }
            if changed.is_some_and(|rows| !rows[y]) {
                continue;
            }
            let index = Line(y as i32 - view.display_offset as i32);
            // Read the physical last cell even when painting skips a wide spacer.
            let flags = term.grid()[index][term.last_column()].flags;
            self.wrap_columns[visible] = if flags.contains(Flags::WRAPLINE) {
                term.columns() - usize::from(flags.contains(Flags::LEADING_WIDE_CHAR_SPACER))
            } else {
                0
            };
            let mut used = 0;
            let mut plain = false;
            for cell in &term.grid()[index] {
                let flags = cell.flags;
                if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let mut fg = resolve(cell.fg, view.colors, palette);
                let mut bg = resolve(cell.bg, view.colors, palette);
                if flags.contains(Flags::DIM) {
                    fg = dim(fg);
                }
                if flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                // Compare VT attributes before resolving RGB: even an explicit
                // colour identical to the theme's default belongs to the app.
                let next = keywords.is_some()
                    && cell.fg == Color::Named(NamedColor::Foreground)
                    && cell.bg == Color::Named(NamedColor::Background)
                    && !flags.intersects(Flags::INVERSE | Flags::DIM | Flags::HIDDEN)
                    && view.colors[NamedColor::Foreground as usize].is_none()
                    && view.colors[NamedColor::Background as usize].is_none();
                if used == 0 || line[used - 1].fg != fg || line[used - 1].bg != bg || next != plain
                {
                    if plain && let Some(rules) = keywords {
                        rules.decorate(line, &mut used, palette);
                    }
                    plain = next;
                    if used == line.len() {
                        line.push(Run::default());
                    }
                    let run = &mut line[used];
                    run.text.clear();
                    run.fg = fg;
                    run.bg = bg;
                    used += 1;
                }
                let text = &mut line[used - 1].text;
                if flags.contains(Flags::HIDDEN) {
                    text.push(' ');
                    if flags.contains(Flags::WIDE_CHAR) {
                        text.push(' ');
                    }
                } else {
                    text.push(cell.c);
                    if let Some(extra) = cell.zerowidth() {
                        text.extend(extra);
                    }
                }
            }
            if plain && let Some(rules) = keywords {
                rules.decorate(line, &mut used, palette);
            }
            line.truncate(used);
            #[cfg(windows)]
            {
                self.line_hashes[visible] = line_fingerprint(line, None);
            }
        }
    }
}

// Copy bounded plain text only on explicit navigation. No color conversion,
// indexer or extra persistent copy of scrollback. Hidden cells stay hidden.
pub(super) fn recent_rows<T: EventListener>(term: &Term<T>) -> Vec<String> {
    let grid = term.grid();
    let end = term.screen_lines() as i32 - grid.display_offset() as i32;
    let limit = (131072 / term.columns().max(1)).clamp(term.screen_lines().min(512), 512);
    let start = (end - limit as i32).max(-(grid.history_size() as i32));
    let mut result = Vec::with_capacity((end - start).max(0) as usize);
    let mut row = String::new();
    for i in start..end {
        let mut wrap = false;
        for cell in &grid[Line(i)] {
            let flags = cell.flags;
            wrap = flags.contains(Flags::WRAPLINE);
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            if flags.contains(Flags::HIDDEN) {
                row.push(' ');
                if flags.contains(Flags::WIDE_CHAR) {
                    row.push(' ');
                }
            } else {
                row.push(cell.c);
                if let Some(extra) = cell.zerowidth() {
                    row.extend(extra);
                }
            }
        }
        if !wrap || i == end - 1 {
            row.truncate(row.trim_end().len());
            result.push(std::mem::take(&mut row));
        }
    }
    result
}

#[cfg(test)]
mod copy_tests {
    use super::Frame;
    use crate::{Config, Processor, Scroll, Size, Term};
    use alacritty_terminal::event::VoidListener;

    fn capture(cols: u16, text: &str) -> Frame {
        let mut term = Term::new(Config::default(), &Size(cols, 3), VoidListener);
        let mut parser: Processor = Processor::default();
        parser.advance(&mut term, text.as_bytes());
        Frame::capture(&term, false)
    }

    #[test]
    fn long_command_at_115_columns_copies_142_bytes_in_either_direction() {
        let line = "0123456789".repeat(14) + "xy";
        let mut term = Term::new(Config::default(), &Size(115, 3), VoidListener);
        let mut parser: Processor = Processor::default();
        let mut frame = Frame::default();
        parser.advance(&mut term, &line.as_bytes()[..115]);
        frame.refresh(&mut term, false);
        assert_eq!(frame.wrap_columns[0], 0);
        parser.advance(&mut term, &line.as_bytes()[115..]);
        frame.refresh(&mut term, false);
        assert_eq!(frame.selected_text((0, 0), (1, 27)), line);
        assert_eq!(frame.selected_text((1, 27), (0, 0)), line);
        assert_eq!(frame.selected_text((0, 114), (1, 1)), &line[114..116]);
        assert_eq!(frame.selected_text((0, 115), (1, 0)), "");
    }

    #[test]
    fn exact_width_hard_breaks_are_not_inferred_from_length() {
        let frame = capture(4, "abcd\r\n12  3");
        assert_eq!(frame.selected_text((0, 0), (2, 1)), "abcd\r\n12  3");
        assert_eq!(frame.selected_text((0, 4), (1, 0)), "\r\n");
        assert_eq!(frame.selected_text((0, 3), (1, 0)), "d\r\n");
        assert_eq!(frame.selected_text((2, 1), (2, 1)), "");
    }

    #[test]
    fn wide_spacers_are_not_spaces_and_combining_marks_follow_the_base() {
        let frame = capture(4, "abc中e\u{301}X");
        assert_eq!(frame.selected_text((0, 0), (1, 3)), "abc中e\u{301}");
        assert_eq!(frame.selected_text((1, 1), (1, 2)), "中");
        assert_eq!(frame.selected_text((1, 3), (1, 4)), "X");
        let frame = capture(4, "ab\x1b[31m中\x1b[0md");
        assert_eq!(frame.selected_text((0, 3), (1, 1)), "中d");
        assert_eq!(frame.selected_text((0, 0), (1, 1)), "ab中d");
    }

    #[test]
    fn scrollback_and_clear_cut_keep_wrap_flags_with_visible_rows() {
        let mut term = Term::new(Config::default(), &Size(4, 3), VoidListener);
        let mut parser: Processor = Processor::default();
        parser.advance(&mut term, b"abcdef\r\ngh\r\nij");
        let mut frame = Frame::default();
        frame.refresh(&mut term, false);
        assert_eq!(frame.selected_text((0, 0), (2, 2)), "ef\r\ngh\r\nij");
        term.scroll_display(Scroll::Delta(1));
        frame.refresh(&mut term, false);
        assert_eq!(frame.selected_text((0, 0), (2, 2)), "abcdef\r\ngh");
        frame.paint(&term, false, None, &Default::default(), 1, None);
        assert_eq!(frame.selected_text((0, 0), (1, 2)), "ef\r\ngh");
        assert_eq!(frame.wrap_columns, [0, 0, 0]);
    }

    #[test]
    fn word_and_line_bounds_select_shell_tokens_cleanly() {
        let frame = Frame {
            lines: vec![vec![super::Run {
                text: "R   MTK/AIOT/MT8362_8365/AN10   ".to_owned(),
                fg: 0xffffff,
                bg: 0,
            }]],
            wrap_columns: vec![0],
            ..Frame::default()
        };
        let w = frame.word_bounds(0, 15).unwrap();
        assert_eq!(frame.selected_text(w.0, w.1), "MT8362_8365");
        let l = frame.line_bounds(0).unwrap();
        assert_eq!(
            frame.selected_text(l.0, l.1),
            "R   MTK/AIOT/MT8362_8365/AN10"
        );
    }

    #[test]
    fn match_spans_handles_ascii_and_wide_chars() {
        let frame = Frame {
            lines: vec![
                vec![super::Run {
                    text: "git clone foo && echo foo".to_owned(),
                    fg: 0xffffff,
                    bg: 0,
                }],
                vec![super::Run {
                    text: "中文 foo 结尾".to_owned(),
                    fg: 0xffffff,
                    bg: 0,
                }],
            ],
            wrap_columns: vec![0, 0],
            ..Frame::default()
        };
        assert_eq!(
            frame.match_spans("foo"),
            vec![(0, 10, 13), (0, 22, 25), (1, 5, 8)]
        );
        assert!(frame.match_spans("").is_empty());
    }
}
