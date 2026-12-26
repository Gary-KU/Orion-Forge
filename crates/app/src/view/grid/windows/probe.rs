//! Live DirectWrite parity check for --smoke-grid only.
use super::*;

impl Grid {
    pub(crate) fn verify_display(&self, window: &mut Window) {
        let live = self.panes[0]
            .as_ref()
            .expect("smoke-grid requires the first pane to have been painted")
            .borrow();
        assert!(live.order.iter().all(|&id| !live.rows[id].dirty));
        let mut cache = shapes::Cache::default();
        let scale = window.scale_factor();
        cache.begin(scale);
        let printable: String = (b' '..=b'~').map(char::from).collect();
        for face in [Face::TERMINAL, Face::default(), Face::COMPACT] {
            let saved = cache.ascii_stats();
            for text in [printable.as_str(), "00 e\u{301}中🙂X end"] {
                let mut direct = DisplayList::default();
                direct.span(text, 0xffffff, 0., face, &mut cache, window);
                let mut expected = Vec::new();
                grid_runs(text, |col, run| {
                    let start = px(face.cell() * col as f32);
                    if run.is_ascii() {
                        // ASCII uses the fixed-pitch table with one integer anchor
                        // per column; do not inherit GPUI's partial fractional snap.
                        let table = cache
                            .ascii(run, face, window)
                            .expect("smoke-grid requires ASCII glyphs for each terminal face");
                        let mut next = 0usize;
                        table.each(run, |offset, font, id| {
                            while run.as_bytes().get(next) == Some(&b' ') {
                                next += 1;
                            }
                            let grid_x = px(face.cell() * next as f32);
                            assert!(
                                (offset.x - grid_x).abs() < px(0.001),
                                "ASCII glyph left the fixed grid: {offset:?} vs {grid_x:?}"
                            );
                            expected.push((font, id, point(start + grid_x, offset.y), false));
                            next += 1;
                        });
                        return;
                    }
                    cache.with_span(run, 0xffffff, face, window, |line, _| {
                        let base = (px(f32::from(face.height)) - line.ascent - line.descent) / 2.
                            + line.ascent;
                        for group in &line.runs {
                            for glyph in &group.glyphs {
                                if run.as_bytes().get(glyph.index) != Some(&b' ') {
                                    expected.push((
                                        group.font_id,
                                        glyph.id,
                                        point(start + glyph.position.x, base),
                                        glyph.is_emoji,
                                    ));
                                }
                            }
                        }
                    });
                });
                assert_eq!(direct.glyphs.len(), expected.len());
                for (actual, (font, glyph, offset, emoji)) in direct.glyphs.iter().zip(expected) {
                    assert_eq!((actual.font, actual.id, actual.emoji), (font, glyph, emoji));
                    assert_eq!(actual.offset, offset, "DirectWrite mismatch for {face:?}");
                }
            }
            let (spans, builds) = cache.ascii_stats();
            assert!(spans > saved.0, "missing fixed-pitch table for {face:?}");
            assert_eq!(builds - saved.1, 1);
        }
        let (_, builds) = cache.ascii_stats();
        cache.begin(scale + 0.25);
        assert!(cache.ascii("text", Face::TERMINAL, window).is_some());
        assert_eq!(cache.ascii_stats().1, builds + 1);
    }
}
