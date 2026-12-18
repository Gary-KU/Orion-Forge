use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::Line,
    term::{TermDamage, cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, Rgb},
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

pub(super) fn palette(idx: usize) -> u32 {
    const ANSI: [u32; 16] = [
        0x202833, 0xf4707c, 0x74cd99, 0xeac778, 0x6aaeff, 0xc496f5, 0x55d7da, 0xd7dfeb, 0x748398,
        0xff9198, 0x90e3b0, 0xfadd97, 0x97c5ff, 0xe1b5ff, 0x8fecef, 0xffffff,
    ];
    match idx {
        0..=15 => ANSI[idx],
        16..=231 => {
            let n = idx - 16;
            let c = |i: usize| [0, 95, 135, 175, 215, 255][i % 6];
            c(n / 36) << 16 | c(n / 6) << 8 | c(n)
        }
        232..=255 => (8 + 10 * (idx as u32 - 232)) * 0x010101,
        257 => 0x10151d,
        259..=266 => dim(ANSI[idx - 259]),
        267 => 0xffffff,
        268 => dim(0xd7dfeb),
        _ => 0xd7dfeb,
    }
}
fn dim(rgb: u32) -> u32 {
    (rgb >> 1 & 0x7f7f7f) + (rgb >> 2 & 0x3f3f3f)
}
fn pack(Rgb { r, g, b }: Rgb) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}
fn resolve(color: Color, colors: &Colors) -> u32 {
    let index = match color {
        Color::Spec(rgb) => return pack(rgb),
        Color::Named(name) => name as usize,
        Color::Indexed(idx) => idx.into(),
    };
    colors[index].map(pack).unwrap_or_else(|| palette(index))
}

impl Frame {
    /// Read all visible rows without changing the terminal's damage history.
    pub fn capture<T: EventListener>(term: &Term<T>, exited: bool) -> Self {
        let mut frame = Self::default();
        frame.paint(term, exited, None);
        frame
    }

    /// Consume damage using the last output of this same terminal.
    pub fn refresh<T: EventListener>(&mut self, term: &mut Term<T>, exited: bool) {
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
        self.paint(term, exited, changed);
        term.reset_damage();
    }

    fn paint<T: EventListener>(&mut self, term: &Term<T>, exited: bool, changed: Option<&[bool]>) {
        let view = term.renderable_content();
        let point = view.cursor.point;
        let row = point.line.0 + view.display_offset as i32;
        self.cursor = (!exited
            && view.cursor.shape != CursorShape::Hidden
            && (row as usize) < term.screen_lines())
        .then_some((point.column.0, row as usize));
        self.exited = exited;
        self.lines.resize_with(term.screen_lines(), Vec::new);
        for (y, line) in self.lines.iter_mut().enumerate() {
            if changed.is_some_and(|rows| !rows[y]) {
                continue;
            }
            let index = Line(y as i32 - view.display_offset as i32);
            let mut used = 0;
            for cell in &term.grid()[index] {
                let flags = cell.flags;
                if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let mut fg = resolve(cell.fg, view.colors);
                let mut bg = resolve(cell.bg, view.colors);
                if flags.contains(Flags::DIM) {
                    fg = dim(fg);
                }
                if flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if used == 0 || line[used - 1].fg != fg || line[used - 1].bg != bg {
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
            line.truncate(used);
        }
    }
}
