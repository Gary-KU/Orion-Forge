//! Per-window shaping. Keep position out of the key so scrolling and moving a
//! split can reuse layouts. Never share layouts across window text systems.
use super::{Face, grid_runs};
use gpui::{App, Pixels, Point, ShapedLine, SharedString, TextRun, Window, font, point, px, rgb};
use std::{
    cell::RefCell,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

const SETS: usize = 256;
const WAYS: usize = 4;
const MAX_BYTES: usize = 512;

#[cfg(windows)]
mod ascii;

pub(crate) type Shapes = Rc<RefCell<Cache>>;

struct Entry {
    line: ShapedLine,
    face: Face,
    fg: u32,
    used: u64,
}

// ShapedLine includes a large inline decoration array. Allocate only occupied
// slots, reuse them on eviction and compare borrowed text even on collisions.
type Set = [Option<Box<Entry>>; WAYS];
#[derive(Default)]
pub(crate) struct Cache {
    sets: Vec<Set>,
    scale: u32,
    lookups: u64,
    hits: u64,
    #[cfg(windows)]
    ascii: ascii::Tables,
}

impl Cache {
    pub(crate) fn stats(&self) -> (u64, u64) {
        (self.lookups, self.hits)
    }

    #[cfg(windows)]
    pub(crate) fn ascii_stats(&self) -> (u64, u64) {
        self.ascii.stats()
    }

    #[cfg(windows)]
    pub(super) fn ascii(&mut self, text: &str, face: Face, w: &Window) -> Option<&ascii::Table> {
        self.ascii.get(text, face, w)
    }

    pub(super) fn begin(&mut self, scale: f32) {
        if self.scale != scale.to_bits() {
            self.scale = scale.to_bits();
            self.sets.clear();
            self.sets.resize_with(SETS, Default::default);
            #[cfg(windows)]
            self.ascii.invalidate();
        }
    }

    fn resolve(
        &mut self,
        text: &str,
        face: Face,
        fg: u32,
        shape: impl FnOnce() -> ShapedLine,
    ) -> &ShapedLine {
        let mut hasher = DefaultHasher::new();
        (text, face.family, face.custom, face.size, face.height, fg).hash(&mut hasher);
        let set = &mut self.sets[hasher.finish() as usize % SETS];
        self.lookups += 1;
        let mut victim = 0;
        let mut hit = false;
        let mut oldest = u64::MAX;
        for (i, slot) in set.iter().enumerate() {
            let Some(e) = slot else {
                victim = i;
                break;
            };
            if e.fg == fg && e.face == face && e.line.text.as_ref() == text {
                victim = i;
                hit = true;
                break;
            }
            if e.used < oldest {
                victim = i;
                oldest = e.used;
            }
        }
        let slot = &mut set[victim];
        let entry = match slot {
            Some(entry) => {
                if hit {
                    self.hits += 1;
                } else {
                    entry.line = shape();
                    entry.face = face;
                    entry.fg = fg;
                }
                entry.used = self.lookups;
                entry
            }
            None => slot.insert(Box::new(Entry {
                line: shape(),
                face,
                fg,
                used: self.lookups,
            })),
        };
        &entry.line
    }

    pub(super) fn paint_text(
        &mut self,
        text: &str,
        fg: u32,
        at: Point<Pixels>,
        face: Face,
        w: &mut Window,
        cx: &mut App,
    ) {
        if text.is_ascii() {
            self.paint_span(text, fg, at, face, w, cx);
            return;
        }
        grid_runs(text, |col, segment| {
            self.paint_span(
                segment,
                fg,
                point(at.x + px(col as f32 * face.cell()), at.y),
                face,
                w,
                cx,
            );
        });
    }

    fn paint_span(
        &mut self,
        text: &str,
        fg: u32,
        at: Point<Pixels>,
        face: Face,
        w: &mut Window,
        cx: &mut App,
    ) {
        let height = px(f32::from(face.height));
        #[cfg(windows)]
        if let Some(table) = self.ascii(text, face, w) {
            let width = px(face.cell() * text.len() as f32);
            let bounds = gpui::Bounds::new(at, gpui::size(width, height));
            let size = px(f32::from(face.size));
            let color = rgb(fg).into();
            w.paint_layer(bounds, |w| {
                table.each(text, |offset, font, id| {
                    let _ = w.paint_glyph(at + offset, font, id, size, color);
                });
            });
            return;
        }
        self.with_span(text, fg, face, w, |line, w| {
            let _ = line.paint(at, height, w, cx);
        });
    }

    pub(super) fn with_span(
        &mut self,
        text: &str,
        fg: u32,
        face: Face,
        w: &mut Window,
        draw: impl FnOnce(&ShapedLine, &mut Window),
    ) {
        if text.trim().is_empty() {
            return;
        }
        let shape = || {
            let run = TextRun {
                len: text.len(),
                font: font(face.render_family()),
                color: rgb(fg).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let width = text.is_ascii().then(|| px(face.cell()));
            w.text_system().shape_line(
                SharedString::new(text),
                px(f32::from(face.size)),
                &[run],
                width,
            )
        };
        if text.len() > MAX_BYTES {
            draw(&shape(), w)
        } else {
            draw(self.resolve(text, face, fg, shape), w)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(cache: &mut Cache, text: &str, face: Face, fg: u32) {
        let line = cache.resolve(text, face, fg, || {
            let mut line = ShapedLine::default();
            line.text = SharedString::new(text);
            line
        });
        assert_eq!(line.text.as_ref(), text);
    }

    #[test]
    fn borrowed_text_hits_but_face_zoom_color_and_dpi_do_not_alias() {
        let mut cache = Cache::default();
        cache.begin(1.);
        let f = Face::default();
        for face in [
            f,
            Face { family: 2, ..f },
            Face { size: 15, ..f },
            Face { height: 22, ..f },
        ] {
            for color in [0xffffff, 0xabcdef] {
                sample(&mut cache, "编译", face, color);
                sample(&mut cache, "编译", face, color);
            }
        }
        assert_eq!(cache.stats(), (16, 8));
        cache.begin(1.5);
        sample(&mut cache, "编译", f, 0xabcdef);
        assert_eq!(cache.stats(), (17, 8));
        cache.begin(1.5);
        sample(&mut cache, "编译", f, 0xabcdef);
        assert_eq!(cache.stats(), (18, 9));
    }

    #[test]
    fn cached_line_skips_shaping() {
        let mut cache = Cache::default();
        cache.begin(1.);
        sample(&mut cache, "status", Face::default(), 42);
        let line = cache.resolve("status", Face::default(), 42, || {
            panic!("a cache hit must not shape the same span again")
        });
        assert_eq!(line.text.as_ref(), "status");
    }

    #[test]
    fn eviction_is_bounded_and_never_substitutes_other_text() {
        let mut cache = Cache::default();
        cache.begin(2.);
        for i in 0..(SETS * WAYS * 8) {
            let text = format!("build {i} 你好");
            sample(&mut cache, &text, Face::default(), 42);
            sample(&mut cache, &text, Face::default(), 42);
        }
        assert_eq!(cache.hits, (SETS * WAYS * 8) as u64);
        assert!(cache.sets.iter().flatten().flatten().count() <= SETS * WAYS);
    }
}
