use super::Keywords;
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::Line,
    term::{TermDamage, cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Frame {
    pub lines: Vec<Vec<Run>>,
    pub cursor: Option<(usize, usize)>,
    pub exited: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub fg: u32,
    pub bg: u32,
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
        for (y, line) in self.lines.iter_mut().enumerate() {
            let y = y + cut;
            if y >= term.screen_lines() {
                line.clear();
                continue;
            }
            if changed.is_some_and(|rows| !rows[y]) {
                continue;
            }
            let index = Line(y as i32 - view.display_offset as i32);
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
