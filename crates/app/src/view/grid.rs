//! Terminal-only retained display lists. No second device, texture cache or
//! GPU lifetime: GPUI owns the glyph atlas, instance buffers and composition.
use super::*;
use crate::appearance::SelectionColors;
use crate::theme::Theme;
#[cfg(not(windows))]
use std::cell::OnceCell;
use std::cell::RefCell;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Grid;
#[cfg(not(windows))]
const ROWS: usize = 6;
type Selection = Option<((usize, usize), (usize, usize))>;

// Cache only visible panes. An unchanged band can replay GPUI scene operations,
// a dirty band reuses glyphs and positions from its unchanged rows.
#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct Grid {
    panes: [Vec<Entity<Band>>; 4],
    scale: u32,
    pub(crate) prepared: u64,
    pub(crate) reused: u64,
}
#[derive(Clone, Copy, PartialEq)]
struct StyleKey {
    theme: Theme,
    face: Face,
    active: bool,
    left: f32,
    prefix: f32,
}
#[cfg(not(windows))]
struct Band {
    key: StyleKey,
    selection_style: SelectionColors,
    shapes: Shapes,
    rows: Rc<[Rc<Row>]>,
}
#[derive(Default)]
struct DisplayList {
    backgrounds: Vec<(f32, f32, u32)>,
    glyphs: Vec<Glyph>,
    width: f32,
}
struct Glyph {
    offset: Point<Pixels>,
    font: FontId,
    id: GlyphId,
    emoji: bool,
    color: Hsla,
}
#[cfg(not(windows))]
struct Row {
    runs: Vec<Run>,
    selected: Option<(usize, usize)>,
    stamp: Option<u64>,
    paint: OnceCell<DisplayList>,
}

fn glyph_selected(offset: Pixels, cell: f32, selected: Option<(usize, usize)>) -> bool {
    let Some((a, b)) = selected else {
        return false;
    };
    let col = (f32::from(offset) / cell.max(1.)).round() as isize;
    col >= a as isize && col < b as isize
}

#[allow(clippy::too_many_arguments)]
fn paint_selected_text(
    runs: &[Run],
    selected: (usize, usize),
    left: f32,
    y: f32,
    cell: f32,
    face: Face,
    foreground: u32,
    cache: &mut shapes::Cache,
    w: &mut Window,
    cx: &mut App,
) {
    let mut col = 0usize;
    for run in runs {
        let width = columns(&run.text, usize::MAX);
        let start = col;
        col += width;
        if col <= selected.0 || start >= selected.1 {
            continue;
        }
        grid_runs(&run.text, |offset, segment| {
            let at = start + offset;
            if at >= selected.0 && at < selected.1 {
                cache.paint_text(
                    segment,
                    foreground,
                    point(px(left + at as f32 * cell), px(y)),
                    face,
                    w,
                    cx,
                );
            }
        });
    }
}

fn highlight(selection: Selection, i: usize) -> Option<(usize, usize)> {
    let (a, b) = selection?;
    if i < a.0 || i > b.0 {
        return None;
    }
    let left = if i == a.0 { a.1 } else { 0 };
    let right = if i == b.0 { b.1 } else { usize::MAX };
    (left < right).then_some((left, right))
}
impl DisplayList {
    fn span(
        &mut self,
        text: &str,
        fg: u32,
        x: f32,
        face: Face,
        cache: &mut shapes::Cache,
        w: &mut Window,
    ) {
        let ink = rgb(fg).into();
        grid_runs(text, |col, text| {
            let anchor = px(x + face.cell() * col as f32);
            #[cfg(windows)]
            if let Some(table) = cache.ascii(text, face, w) {
                self.glyphs.reserve(text.len());
                table.each(text, |offset, font, id| {
                    self.glyphs.push(Glyph {
                        offset: point(anchor + offset.x, offset.y),
                        font,
                        id,
                        emoji: false,
                        color: ink,
                    });
                });
                return;
            }
            cache.with_span(text, fg, face, w, |line, _| {
                let baseline =
                    (px(f32::from(face.height)) - line.ascent - line.descent) / 2. + line.ascent;
                for run in &line.runs {
                    self.glyphs.extend(
                        run.glyphs
                            .iter()
                            .filter(|g| text.as_bytes().get(g.index) != Some(&b' '))
                            .map(|g| Glyph {
                                offset: point(anchor + g.position.x, baseline),
                                font: run.font_id,
                                id: g.id,
                                emoji: g.is_emoji,
                                color: ink,
                            }),
                    );
                }
            });
        });
    }
    fn prepare(
        &mut self,
        runs: &[Run],
        stamp: Option<u64>,
        key: StyleKey,
        cache: &mut shapes::Cache,
        w: &mut Window,
    ) {
        let out = self;
        out.glyphs.clear();
        out.backgrounds.clear();
        out.width = 0.;
        let p = key.theme.palette();
        if let Some(ms) = stamp {
            out.span(
                &forge_terminal::local_serial_timestamp(ms),
                p.secondary,
                -key.left + key.prefix,
                key.face,
                cache,
                w,
            );
        }
        for run in runs {
            let width = columns(&run.text, usize::MAX) as f32 * key.face.cell();
            let x = out.width;
            let fg = if run.bg == p.canvas {
                p.contrast(run.fg, key.active)
            } else {
                if let Some((start, len, bg)) = out.backgrounds.last_mut()
                    && *bg == run.bg
                    && *start + *len == x
                {
                    *len += width;
                } else {
                    out.backgrounds.push((x, width, run.bg));
                }
                run.fg
            };
            out.span(run.text.trim_end(), fg, x, key.face, cache, w);
            out.width += width;
        }
    }
}
#[cfg(not(windows))]
impl Render for Band {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let key = self.key;
        let style = self.selection_style;
        let rows = self.rows.clone();
        let shapes = self.shapes.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let mut cache = shapes.borrow_mut();
                cache.begin(w.scale_factor());
                let height = f32::from(key.face.height);
                let size = px(f32::from(key.face.size));
                let left = f32::from(bounds.left()) + INSET_X + key.left;
                let top = f32::from(bounds.top());
                let cell = key.face.cell();
                let soft = key.theme.palette().soft;
                let clip = w.content_mask().bounds;
                if !bounds.intersects(&clip) {
                    return;
                }
                // One order for all background quads, one for all glyph instances.
                // Never cover an earlier glyph with a later run's background.
                w.paint_layer(bounds, |w| {
                    for (i, row) in rows.iter().enumerate() {
                        let y = top + i as f32 * height;
                        let list = row.paint.get_or_init(|| {
                            let mut list = DisplayList::default();
                            list.prepare(&row.runs, row.stamp, key, &mut cache, w);
                            list
                        });
                        for &(x, width, bg) in &list.backgrounds {
                            w.paint_quad(fill(box_at(left + x, y, width, height), rgb(bg)));
                        }
                        if let Some((a, b)) = row.selected {
                            let start = a as f32 * cell;
                            let end = (b as f32 * cell).min(list.width);
                            if end > start {
                                let paint = match style.bg {
                                    Some(bg) => rgb(bg),
                                    None => rgba(soft),
                                };
                                w.paint_quad(fill(
                                    box_at(left + start, y, end - start, height),
                                    paint,
                                ))
                            }
                        }
                    }
                });
                w.paint_layer(bounds, |w| {
                    for (i, row) in rows.iter().enumerate() {
                        let origin = point(px(left), px(top + i as f32 * height));
                        for glyph in &row.paint.get().expect("prepared above").glyphs {
                            if style.fg.is_some()
                                && glyph_selected(glyph.offset.x, cell, row.selected)
                            {
                                continue;
                            }
                            let at = origin + glyph.offset;
                            if at.x >= clip.right() || at.x + size * 2. < clip.left() {
                                continue;
                            }
                            if glyph.emoji {
                                let _ = w.paint_emoji(at, glyph.font, glyph.id, size);
                            } else {
                                let _ = w.paint_glyph(at, glyph.font, glyph.id, size, glyph.color);
                            }
                        }
                    }
                });
                if let Some(fg) = style.fg {
                    w.paint_layer(bounds, |w| {
                        for (i, row) in rows.iter().enumerate() {
                            if let Some(selected) = row.selected {
                                paint_selected_text(
                                    &row.runs,
                                    selected,
                                    left,
                                    top + i as f32 * height,
                                    cell,
                                    key.face,
                                    fg,
                                    &mut cache,
                                    w,
                                    cx,
                                );
                            }
                        }
                    });
                }
            },
        )
        .size_full()
    }
}

pub(super) struct Pane<'a> {
    pub slot: usize,
    pub frame: &'a Frame,
    pub selection: Selection,
    pub selection_style: SelectionColors,
    pub theme: Theme,
    pub face: Face,
    pub active: bool,
    pub stamp: f32,
    pub prefix: f32,
    pub shift: f32,
    pub glide: f32,
}
#[cfg(not(windows))]
impl Grid {
    pub(super) fn begin(&mut self, scale: f32, count: usize) {
        if self.scale != scale.to_bits() {
            self.panes = Default::default();
            self.scale = scale.to_bits();
        }
        for unused in &mut self.panes[count..] {
            unused.clear()
        }
    }
    pub(super) fn bands(
        &mut self,
        p: Pane<'_>,
        shapes: &Shapes,
        cx: &mut Context<Workspace>,
    ) -> Vec<AnyView> {
        let key = StyleKey {
            theme: p.theme,
            face: p.face,
            active: p.active,
            left: p.stamp,
            prefix: p.prefix,
        };
        let bands = &mut self.panes[p.slot];
        bands.truncate(p.frame.lines.len().div_ceil(ROWS));
        let mut out = Vec::with_capacity(p.frame.lines.len().div_ceil(ROWS));
        for (b, lines) in p.frame.lines.chunks(ROWS).enumerate() {
            let old = bands
                .get(b)
                .map(|v| v.read(cx))
                .filter(|v| v.key == key && v.selection_style == p.selection_style);
            let offset = b * ROWS;
            let previous = |i: usize, runs: &[Run]| {
                let r = old?.rows.get(i)?;
                (r.runs == runs
                    && r.stamp == stamp(&p, i + offset)
                    && r.selected == highlight(p.selection, i + offset))
                .then_some(r.clone())
            };
            let mut rows = None;
            for (i, runs) in lines.iter().enumerate() {
                if let Some(r) = previous(i, runs) {
                    self.reused += 1;
                    if let Some(ref mut new) = rows {
                        Vec::push(new, r)
                    }
                } else {
                    self.prepared += 1;
                    let new = rows.get_or_insert_with(|| {
                        let mut v = Vec::with_capacity(lines.len());
                        if let Some(band) = old {
                            v.extend_from_slice(&band.rows[..i])
                        }
                        v
                    });
                    new.push(Rc::new(Row {
                        runs: runs.clone(),
                        stamp: stamp(&p, offset + i),
                        selected: highlight(p.selection, offset + i),
                        paint: OnceCell::new(),
                    }));
                }
            }
            // A bottom-edge resize can truncate a band without changing any prefix.
            if rows.is_none()
                && let Some(old) = old
                && old.rows.len() != lines.len()
            {
                rows = Some(old.rows[..lines.len()].to_vec());
            }
            if let Some(rows) = rows {
                let new = cx.new(|_| Band {
                    key,
                    selection_style: p.selection_style,
                    shapes: shapes.clone(),
                    rows: rows.into(),
                });
                if b == bands.len() {
                    bands.push(new)
                } else {
                    bands[b] = new
                }
            }
            let h = f32::from(p.face.height);
            let style = StyleRefinement::default()
                .absolute()
                .left(px(p.shift))
                .top(px(INSET_Y + p.glide + h * offset as f32))
                .w_full()
                .h(px(h * lines.len() as f32));
            out.push(AnyView::from(bands[b].clone()).cached(style));
        }
        out
    }
}
fn stamp(p: &Pane<'_>, i: usize) -> Option<u64> {
    if p.stamp > 0. {
        p.frame.serial_timestamps.get(i).copied().flatten()
    } else {
        None
    }
}

pub(crate) type Grids = RefCell<Grid>;

#[cfg(test)]
mod tests {
    use super::highlight;
    #[test]
    fn selection_crosses_bands_without_highlighting_the_exclusive_end() {
        const ROWS: usize = 6;
        let range = Some(((ROWS - 1, 3), (ROWS + 1, 0)));
        assert_eq!(highlight(range, ROWS - 2), None);
        assert_eq!(highlight(range, ROWS - 1), Some((3, usize::MAX)));
        assert_eq!(highlight(range, ROWS), Some((0, usize::MAX)));
        assert_eq!(highlight(range, ROWS + 1), None);
    }
}
