//! Windows terminal display lists, indexed by content instead of screen Y.
//! GPUI owns the canvas, glyph atlas and GPU instance buffers.
use super::*;
use std::collections::HashMap;

const RETAINED: usize = 128;
const MISS: usize = usize::MAX;

mod probe;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Grid {
    panes: [Option<Rc<RefCell<Store>>>; 4],
    scale: u32,
    pub(crate) prepared: u64,
    pub(crate) reused: u64,
}

#[derive(Default)]
struct Entry {
    hash: u64,
    stamp: Option<u64>,
    runs: Vec<Run>,
    visible: bool,
    dirty: bool,
    list: DisplayList,
}

impl Entry {
    fn replace(&mut self, hash: u64, stamp: Option<u64>, runs: &[Run]) {
        self.hash = hash;
        self.stamp = stamp;
        self.dirty = true;
        self.runs.resize_with(runs.len(), Run::default);
        for (dst, src) in self.runs.iter_mut().zip(runs) {
            dst.text.clone_from(&src.text);
            dst.fg = src.fg;
            dst.bg = src.bg;
        }
    }
}

#[derive(Default)]
struct Store {
    key: Option<StyleKey>,
    rows: Vec<Entry>,
    index: HashMap<u64, usize>,
    order: Vec<usize>,
    hand: usize,
}

fn fingerprint(p: &Pane<'_>, y: usize) -> u64 {
    // Synthetic snapshots in tests need not carry the terminal's sidecar.
    p.frame
        .line_hashes
        .get(y)
        .copied()
        .unwrap_or_else(|| forge_terminal::line_fingerprint(&p.frame.lines[y], stamp(p, y)))
}

impl Store {
    fn find(&self, hash: u64, stamp: Option<u64>, runs: &[Run]) -> Option<usize> {
        let &idx = self.index.get(&hash)?;
        let row = &self.rows[idx];
        (row.stamp == stamp && row.runs == runs).then_some(idx)
    }

    fn vacant(&mut self, limit: usize) -> usize {
        if self.rows.len() < limit {
            self.rows.push(Entry::default());
            return self.rows.len() - 1;
        }
        // There is always a victim: at most order.len()-1 rows are pinned.
        while self.rows[self.hand].visible {
            self.hand = (self.hand + 1) % limit;
        }
        let idx = self.hand;
        self.hand = (self.hand + 1) % limit;
        let old = self.rows[idx].hash;
        if self.index.get(&old) == Some(&idx) {
            self.index.remove(&old);
        }
        idx
    }

    fn update(&mut self, p: &Pane<'_>, key: StyleKey) -> usize {
        let count = p.frame.lines.len();
        // Above 128 visible rows the active viewport is the only extra storage.
        let limit = RETAINED.max(count);
        if self.key != Some(key) {
            self.key = Some(key);
            self.index.clear();
            self.rows.clear();
            self.hand = 0;
        } else {
            for &idx in &self.order {
                self.rows[idx].visible = false;
            }
            if self.rows.len() > limit {
                self.rows.truncate(limit);
                self.index.retain(|_, idx| *idx < limit);
                self.hand %= limit;
            }
        }
        self.order.clear();
        self.order.reserve(count);
        // Pin all matching rows first. Inserting a new first line must not
        // evict the row that moved from the first to the second position.
        let mut missing = false;
        for (y, runs) in p.frame.lines.iter().enumerate() {
            let hash = fingerprint(p, y);
            if let Some(idx) = self.find(hash, stamp(p, y), runs) {
                self.rows[idx].visible = true;
                self.order.push(idx);
            } else {
                missing = true;
                self.order.push(MISS);
            }
        }
        let mut built = 0;
        if missing {
            for (y, runs) in p.frame.lines.iter().enumerate() {
                if self.order[y] != MISS {
                    continue;
                }
                let hash = fingerprint(p, y);
                let stamp = stamp(p, y);
                // Repeated log records (and empty rows) share one display list.
                let idx = self.find(hash, stamp, runs).unwrap_or_else(|| {
                    let idx = self.vacant(limit);
                    self.rows[idx].replace(hash, stamp, runs);
                    self.index.insert(hash, idx);
                    built += 1;
                    idx
                });
                self.rows[idx].visible = true;
                self.order[y] = idx;
            }
        }
        built
    }
}

impl Grid {
    pub(in crate::view) fn begin(&mut self, scale: f32, count: usize) {
        if self.scale != scale.to_bits() {
            self.panes = Default::default();
            self.scale = scale.to_bits();
        }
        for pane in &mut self.panes[count..] {
            *pane = None;
        }
    }

    pub(in crate::view) fn draw(&mut self, p: Pane<'_>) -> Draw {
        let key = StyleKey {
            theme: p.theme,
            face: p.face,
            active: p.active,
            left: p.stamp,
            prefix: p.prefix,
        };
        let store = self.panes[p.slot].get_or_insert_with(Default::default);
        let prepared = store.borrow_mut().update(&p, key);
        self.prepared += prepared as u64;
        self.reused += (p.frame.lines.len() - prepared) as u64;
        Draw {
            store: store.clone(),
            key,
            shift: p.shift,
            glide: p.glide,
            selection: p.selection,
            selection_style: p.selection_style,
        }
    }
}

pub(in crate::view) struct Draw {
    store: Rc<RefCell<Store>>,
    key: StyleKey,
    shift: f32,
    glide: f32,
    selection: Selection,
    selection_style: crate::appearance::SelectionColors,
}

impl Draw {
    pub(in crate::view) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        cache: &mut shapes::Cache,
        w: &mut Window,
        cx: &mut App,
    ) {
        let clip = w.content_mask().bounds;
        if !bounds.intersects(&clip) {
            return;
        }
        let key = self.key;
        let height = f32::from(key.face.height);
        let size = px(f32::from(key.face.size));
        let left = f32::from(bounds.left()) + INSET_X + key.left + self.shift;
        let top = f32::from(bounds.top()) + INSET_Y + self.glide;
        let cell = key.face.cell();
        let soft = key.theme.palette().soft;
        let mut store = self.store.borrow_mut();
        let Store { order, rows, .. } = &mut *store;
        w.paint_layer(bounds, |w| {
            for (i, &idx) in order.iter().enumerate() {
                let y = top + i as f32 * height;
                let row = &mut rows[idx];
                if row.dirty {
                    row.list.prepare(&row.runs, row.stamp, key, cache, w);
                    row.dirty = false;
                }
                for &(x, width, bg) in &row.list.backgrounds {
                    w.paint_quad(fill(box_at(left + x, y, width, height), rgb(bg)));
                }
                // Selection stays in viewport coordinates, never in the cache.
                if let Some((a, b)) = highlight(self.selection, i) {
                    let start = a as f32 * cell;
                    let end = (b as f32 * cell).min(row.list.width);
                    if end > start {
                        let paint = match self.selection_style.bg {
                            Some(bg) => rgb(bg),
                            None => rgba(soft),
                        };
                        w.paint_quad(fill(box_at(left + start, y, end - start, height), paint))
                    }
                }
            }
        });
        w.paint_layer(bounds, |w| {
            for (i, &idx) in order.iter().enumerate() {
                let origin = point(px(left), px(top + i as f32 * height));
                let selected = highlight(self.selection, i);
                for glyph in &rows[idx].list.glyphs {
                    if self.selection_style.fg.is_some()
                        && super::glyph_selected(glyph.offset.x, cell, selected)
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
        if let Some(fg) = self.selection_style.fg {
            w.paint_layer(bounds, |w| {
                for (i, &idx) in order.iter().enumerate() {
                    if let Some(selected) = highlight(self.selection, i) {
                        super::paint_selected_text(
                            &rows[idx].runs,
                            selected,
                            left,
                            top + i as f32 * height,
                            cell,
                            key.face,
                            fg,
                            cache,
                            w,
                            cx,
                        );
                    }
                }
            });
        }
    }
}
