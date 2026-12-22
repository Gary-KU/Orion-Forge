//! A single calibration run per face and DPI supplies all printable glyphs.
//! Only one-to-one, fixed-pitch DirectWrite runs qualify for the grid path.
use super::*;
use gpui::{FontId, GlyphId};

const FIRST: u8 = b' ';
const LAST: u8 = b'~';
const COUNT: usize = (LAST - FIRST + 1) as usize;

fn printable(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| (FIRST..=LAST).contains(&b))
}

pub(in crate::view) struct Table {
    font: FontId,
    glyphs: [GlyphId; COUNT],
    baseline: Pixels,
    step: Pixels,
    native: Pixels,
}

impl Table {
    fn build(face: Face, w: &Window) -> Option<Self> {
        // Separate neighbours to avoid contextual alternates or ligatures
        // changing the punctuation that follows them in ASCII order.
        let probe: String = (FIRST..=LAST).flat_map(|b| [char::from(b), ' ']).collect();
        let line = w.text_system().layout_line(
            &probe,
            px(f32::from(face.size)),
            &[TextRun {
                len: probe.len(),
                font: font(face.render_family()),
                color: rgb(0).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let font = line.runs.first()?.font_id;
        let mut all = line.runs.iter().flat_map(|run| &run.glyphs);
        let space = all.next()?;
        let native = all.next()?.position.x;
        if native <= px(0.) || space.index != 0 || space.is_emoji {
            return None;
        }
        let mut glyphs = [space.id; COUNT];
        let mut pos = px(0.);
        let mut column = 0;
        for run in &line.runs {
            if run.font_id != font {
                return None;
            }
            for g in &run.glyphs {
                if g.index != column || g.is_emoji || (g.position.x - pos).abs() > px(0.02) {
                    return None;
                }
                if column.is_multiple_of(2) {
                    *glyphs.get_mut(column / 2)? = g.id;
                }
                pos += native;
                column += 1;
            }
        }
        if column != probe.len() {
            return None;
        }
        Some(Self {
            font,
            glyphs,
            baseline: (px(f32::from(face.height)) - line.ascent - line.descent) / 2. + line.ascent,
            step: px(face.cell()),
            native,
        })
    }

    pub(in crate::view) fn each(
        &self,
        text: &str,
        mut emit: impl FnMut(Point<Pixels>, FontId, GlyphId),
    ) {
        // GPUI 0.2.2 force_width preserves offsets up to 1px before snapping
        // to cell boundaries. Match that rule even at fractional advances.
        let mut natural = px(0.);
        for (i, byte) in text.bytes().enumerate() {
            if byte != FIRST {
                let anchor = self.step * i as f32;
                let x = if (natural - anchor).abs() <= px(1.) {
                    natural
                } else {
                    anchor
                };
                emit(
                    point(x, self.baseline),
                    self.font,
                    self.glyphs[usize::from(byte - FIRST)],
                );
            }
            natural += self.native;
        }
    }
}

type FaceSlot = Option<(Face, Option<Box<Table>>)>;

#[derive(Default)]
pub(super) struct Tables {
    // Keep both the editor and terminal hot even in a four-pane layout.
    faces: [FaceSlot; 4],
    hand: usize,
    spans: u64,
    builds: u64,
}

impl Tables {
    pub(super) fn invalidate(&mut self) {
        self.faces = Default::default();
        self.hand = 0;
    }

    pub(super) fn stats(&self) -> (u64, u64) {
        (self.spans, self.builds)
    }

    pub(super) fn get(&mut self, text: &str, face: Face, w: &Window) -> Option<&Table> {
        if !printable(text) {
            return None;
        }
        let idx = self
            .faces
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|(f, _)| *f == face))
            .unwrap_or_else(|| {
                let i = self.hand;
                self.hand = (i + 1) % self.faces.len();
                self.builds += 1;
                self.faces[i] = Some((face, Table::build(face, w).map(Box::new)));
                i
            });
        let table = self.faces[idx].as_ref()?.1.as_deref()?;
        self.spans += 1;
        Some(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_printable_segments_can_use_direct_glyphs() {
        assert!(printable(
            &(FIRST..=LAST).map(char::from).collect::<String>()
        ));
        for bad in ["", "\t", "A\x1f", "\u{7f}", "e\u{301}", "中", "🙂"] {
            assert!(!printable(bad));
        }
        let mut parts = Vec::new();
        grid_runs("ABe\u{301}中XYZ🙂D", |col, segment| {
            parts.push((col, printable(segment), segment.to_owned()));
        });
        assert_eq!(
            parts,
            [
                (0, true, "AB".to_owned()),
                (2, false, "e\u{301}".to_owned()),
                (3, false, "中".to_owned()),
                (5, true, "XYZ".to_owned()),
                (8, false, "🙂".to_owned()),
                (10, true, "D".to_owned()),
            ]
        );
    }
}
