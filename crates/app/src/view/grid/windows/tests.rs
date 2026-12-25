use super::*;
use core::prelude::v1::test;

fn frame(n: usize) -> Frame {
    Frame {
        lines: (0..n)
            .map(|i| {
                vec![Run {
                    text: format!("line {i}"),
                    fg: 1,
                    bg: 2,
                }]
            })
            .collect(),
        ..Default::default()
    }
}

fn pane(frame: &Frame) -> Pane<'_> {
    Pane {
        slot: 0,
        frame,
        theme: Theme::ModernDark,
        selection: None,
        selection_style: Default::default(),
        face: Face::TERMINAL,
        active: true,
        stamp: 0.,
        prefix: 0.,
        shift: 0.,
        glide: 0.,
    }
}

#[test]
fn full_cache_reuses_rows_in_both_scroll_directions() {
    let mut f = frame(RETAINED);
    let mut grid = Grid::default();
    grid.begin(1., 1);
    grid.draw(pane(&f));
    for step in [1, 7, 12] {
        for down in [false, true] {
            let first = if down {
                f.lines.rotate_right(step);
                0
            } else {
                f.lines.rotate_left(step);
                RETAINED - step
            };
            for i in first..first + step {
                f.lines[i][0].text = format!("fresh {down} {step} {i}");
            }
            let before = grid.prepared;
            let draw = grid.draw(pane(&f));
            let store = draw.store.borrow();
            assert_eq!(grid.prepared - before, step as u64);
            assert_eq!(store.rows.len(), RETAINED);
            assert!(store.index.len() <= RETAINED);
            for (&idx, expected) in store.order.iter().zip(&f.lines) {
                assert_eq!(&store.rows[idx].runs, expected);
            }
        }
    }
}

#[test]
fn same_fingerprint_cannot_alias_text_colors_or_uart_time() {
    let mut f = frame(2);
    f.line_hashes = vec![42, 42];
    f.serial_timestamps = vec![Some(10), Some(10)];
    let mut grid = Grid::default();
    for i in 0..4 {
        let draw = grid.draw(Pane {
            stamp: 120.,
            ..pane(&f)
        });
        let store = draw.store.borrow();
        assert_ne!(store.order[0], store.order[1]);
        for (n, &id) in store.order.iter().enumerate() {
            assert_eq!(store.rows[id].runs, f.lines[n]);
            assert_eq!(store.rows[id].stamp, f.serial_timestamps[n]);
        }
        f.lines[1] = f.lines[0].clone();
        match i {
            0 => f.lines[1][0].fg += 1,
            1 => f.lines[1][0].bg += 1,
            _ => f.serial_timestamps[1] = Some(11),
        }
    }
}

#[test]
fn scale_face_and_theme_invalidate_but_selection_keeps_glyphs() {
    let f = frame(2);
    let mut grid = Grid::default();
    grid.begin(1., 1);
    grid.draw(pane(&f));
    grid.draw(Pane {
        selection: Some(((0, 0), (1, 2))),
        ..pane(&f)
    });
    assert_eq!((grid.prepared, grid.reused), (2, 2));
    // Custom selection colors are painted around the retained glyph list,
    // so changing them must not rebuild rows or invalidate the cache.
    let style = crate::appearance::SelectionColors {
        bg: Some(0x123456),
        fg: Some(0xABCDEF),
    };
    grid.draw(Pane {
        selection: Some(((0, 0), (1, 2))),
        selection_style: style,
        ..pane(&f)
    });
    assert_eq!((grid.prepared, grid.reused), (2, 4));
    assert!(glyph_selected(px(0.), 8., Some((0, 2))));
    assert!(glyph_selected(px(8.), 8., Some((0, 2))));
    assert!(!glyph_selected(px(16.), 8., Some((0, 2))));
    assert!(!glyph_selected(px(0.), 8., None));
    grid.begin(1.5, 1);
    grid.draw(pane(&f));
    assert_eq!(grid.prepared, 4);
    let face = Face {
        size: 15,
        ..Face::TERMINAL
    };
    grid.draw(Pane { face, ..pane(&f) });
    assert_eq!(grid.prepared, 6);
    grid.draw(Pane {
        theme: Theme::ModernLight,
        face,
        ..pane(&f)
    });
    assert_eq!(grid.prepared, 8);
    grid.begin(1.5, 0);
    assert!(grid.panes[0].is_none());
}

#[test]
fn tall_views_keep_only_current_overflow_and_share_duplicates() {
    let mut grid = Grid::default();
    let mut f = frame(RETAINED + 80);
    grid.draw(pane(&f));
    f.lines.truncate(2);
    f.lines[1] = f.lines[0].clone();
    let draw = grid.draw(pane(&f));
    let store = draw.store.borrow();
    assert_eq!(store.order[0], store.order[1]);
    assert!(store.rows.len() <= RETAINED);
}
