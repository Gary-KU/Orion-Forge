use super::*;
use core::prelude::v1::test;

mod features;

fn editor(source: &str) -> Box<Editor> {
    let file = RemoteFile {
        host: "fixture".into(),
        path: "./demo.c".into(),
    };
    let tab = Tab::from_remote(file, source.into()).unwrap();
    let Content::Code(ed) = tab.content else {
        panic!()
    };
    ed
}

fn selected(line: &[Run], p: Palette) -> String {
    line.iter()
        .filter(|r| r.bg == selection_colors(p).1)
        .map(|r| r.text.as_str())
        .collect()
}

fn four() -> Typography {
    Typography {
        numbers: false,
        tab_width: 4,
        auto_indent: false,
        ..Default::default()
    }
}

#[test]
fn definition_is_paint_only_and_uses_scalar_columns() {
    let skin = theme::Theme::Graphite.palette();
    for (name, source, col) in [
        (Some("init"), "初始化 init_more init()", 14),
        (None, "int init()", 4),
    ] {
        let mut ed = editor(source);
        if name.is_none() {
            ed.doc.set_cursor(0, col);
        }
        ed.mark_definition(name);
        assert_eq!(ed.doc.cursor(), (0, col));
        assert!(ed.doc.selection().is_none() && !ed.doc.dirty());
        let f = ed.frame((40, 3), &[], skin, four(), false);
        let text: String = f.lines[0]
            .iter()
            .filter(|run| run.bg == skin.accent)
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(text, "init");
        ed.doc.insert("X");
        assert!(ed.visible_mark().is_none());
        assert!(ed.doc.line(0).contains("Xinit"));
    }
}

#[test]
fn gutter_marks_preserve_breakpoints_and_reject_stale_edits() {
    let base = "old\nsame\nomitted\nend";
    let mut ed = editor(base);
    ed.doc.select_all();
    ed.doc.insert("new\nadded\nsame\nend");
    let key = ed.doc.gutter_stamp().unwrap();
    let input = ed.doc.gutter_input(Some(base.into())).unwrap();
    ed.colors.update_gutter(&ed.doc, key, input.compute());
    let skin = theme::Theme::Graphite.palette();
    let f = ed.frame((24, 4), &[1], skin, Typography::default(), false);
    assert!(f.lines[0][0].text.contains('●'));
    for (line, color) in [(0, skin.warn), (1, skin.ok), (3, skin.error)] {
        assert_eq!(f.lines[line][1].text, "▎");
        assert_eq!(f.lines[line][1].fg, color);
        assert_eq!(
            columns(&f.lines[line][0].text, usize::MAX)
                + columns(&f.lines[line][1].text, usize::MAX)
                + columns(&f.lines[line][2].text, usize::MAX),
            9
        );
    }
    assert_eq!(f.cursor, Some((12, 3)));
    ed.doc.insert("!");
    assert!(ed.colors.gutter(&ed.doc).is_none());
}

#[test]
fn matching_pair_current_line_and_multiple_carets_are_distinct() {
    let p = theme::Theme::Obsidian.palette();
    let mut ed = editor("call(gpio);\ngpio");
    ed.doc.set_cursor(0, 4);
    let f = ed.frame((20, 2), &[], p, four(), false);
    let brackets: String = f.lines[0]
        .iter()
        .filter(|r| r.bg == mix(p.canvas, p.accent, 48))
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(brackets, "()");
    assert_eq!(f.lines[0].last().unwrap().bg, mix(p.canvas, p.primary, 15));
    assert_eq!(f.lines[1].last().unwrap().bg, p.canvas);
    ed.doc.set_cursor(0, 6);
    ed.doc.select_next_occurrence();
    ed.doc.select_next_occurrence();
    let f = ed.frame((20, 2), &[], p, four(), false);
    for line in &f.lines {
        assert_eq!(selected(line, p), "gpio");
    }
    ed.doc.insert("gpio2");
    let f = ed.frame((20, 2), &[], p, four(), false);
    assert!(f.lines[0].iter().any(|r| r.bg == p.active && r.text == ")"));
    ed.doc.clear_selection();
    let f = ed.frame((20, 2), &[], p, four(), false);
    assert!(!f.lines[0].iter().any(|r| r.bg == p.active));
}

#[test]
fn clip_both_edges_and_show_only_visible_selected_crlf_cells() {
    let mut ed = editor("a\t中e\u{301}\tZ\r\n\t\r\nX");
    ed.doc.set_cursor(0, 1);
    ed.doc.extend_cursor(2, 0);
    let p = theme::Theme::Obsidian.palette();
    for (left, width, first, second) in [
        (1, 2, "  ", "  "),
        (2, 3, "   ", "   "),
        (2, 7, "  中e\u{301} Z", "   "),
        (5, 8, " e\u{301} Z ", ""),
    ] {
        ed.left = left;
        let f = ed.frame((width, 3), &[], p, four(), false);
        assert_eq!(selected(&f.lines[0], p), first);
        assert_eq!(selected(&f.lines[1], p), second);
        assert_eq!(selected(&f.lines[2], p), "");
        assert_eq!(f.cursor, None);
    }
    assert_eq!(
        ed.doc.selected_text().as_deref(),
        Some("\t中e\u{301}\tZ\r\n\t\r\n")
    );
}

#[test]
fn wrap_keeps_tabs_aligned_without_selecting_soft_breaks() {
    let mut ed = editor("a 中e\u{301}\tX\r\n\r\nY");
    let p = theme::Theme::Graphite.palette();
    ed.doc.set_cursor(0, 6);
    let f = ed.frame((5, 5), &[], p, four(), true);
    assert_eq!(f.cursor, Some((3, 2)));
    ed.doc.set_cursor(0, 0);
    ed.doc.extend_cursor(2, 0);
    let f = ed.frame((5, 5), &[], p, four(), true);
    let lines: Vec<_> = f.lines.iter().map(|line| selected(line, p)).collect();
    assert_eq!(lines, ["a ", "中e\u{301}", "   X ", " ", ""]);
    assert_eq!(f.cursor, Some((0, 4)));
    let wrap = wrapped::Wrap::new((5, 2), four());
    wrap.scroll(&mut ed, -2);
    assert_eq!((ed.wrap_start, ed.wrap_column), (5, 5));
    let scrolled = ed.frame((5, 2), &[], p, four(), true);
    assert_eq!(selected(&scrolled.lines[0], p), "   X ");
    wrap.scroll(&mut ed, 2);
    assert_eq!((ed.wrap_start, ed.wrap_column), (0, 0));
}

#[test]
fn narrow_grid_and_combining_selection_never_overpaint_the_pane() {
    let p = theme::Theme::Paper.palette();
    let mut ed = editor("\t中\u{301}A\r\n");
    ed.doc.set_cursor(0, 0);
    ed.doc.extend_cursor(0, 4);
    let f = ed.frame((1, 3), &[], p, Typography::default(), true);
    let lines: Vec<_> = f.lines.iter().map(|line| selected(line, p)).collect();
    assert_eq!(lines, [" ", " ", "A"]);
    assert_eq!(f.cursor, Some((0, 2)));
    ed.doc.set_cursor(0, 2);
    ed.doc.extend_cursor(0, 3);
    let f = ed.frame((18, 1), &[], p, Typography::default(), false);
    assert_eq!(selected(&f.lines[0], p), " ");
    let f = ed.frame((24, 1), &[], p, Typography::default(), false);
    assert_eq!(selected(&f.lines[0], p), "中\u{301}");
    assert_eq!(ed.doc.selected_text().as_deref(), Some("\u{301}"));
    assert_eq!(f.cursor, Some((19, 0)));
}

#[test]
fn find_keeps_the_whole_hit_in_view_going_both_directions() {
    let text = format!(
        "{}{}ForgeTerm\n{}1. 把 [forgeterm.bash](forgeterm.bash)",
        "\n".repeat(18),
        "中\t".repeat(64),
        "\n".repeat(11)
    );
    let mut ed = editor(&text);
    let prefs = appearance::Options {
        wrap: false,
        ..Default::default()
    };
    let p = theme::Theme::ModernDark.palette();
    let grid = (22, 6);
    for (backward, line, hit) in [
        (false, 18, "ForgeTerm"),
        (false, 30, "forgeterm"),
        (false, 30, "forgeterm"),
        (true, 30, "forgeterm"),
    ] {
        assert!(ed.doc.search("FORGETERM", backward, false));
        ed.reveal(grid, &prefs);
        assert_eq!(ed.doc.cursor().0, line);
        let frame = ed.frame(grid, &[], p, prefs.ty, false);
        assert_eq!(selected(&frame.lines[line - ed.top], p), hit);
        assert!(frame.cursor.is_some());
    }
    assert_eq!(ed.doc.cursor(), (30, 15));
}

#[test]
fn custom_selection_colors_apply_to_runs_and_keep_readable_auto_ink() {
    let p = theme::Theme::Obsidian.palette();
    let mut ed = editor("abc\ndef");
    ed.doc.set_cursor(0, 0);
    ed.doc.extend_cursor(0, 2);
    let custom = crate::appearance::SelectionColors {
        bg: Some(0xfff4c2),
        fg: Some(0x112233),
    };
    let frame = ed.frame_with_selection((10, 2), &[], p, four(), false, custom);
    let run = frame.lines[0]
        .iter()
        .find(|run| run.bg == 0xfff4c2)
        .unwrap();
    assert_eq!((run.text.as_str(), run.fg), ("ab", 0x112233));
    let auto = crate::appearance::SelectionColors {
        bg: Some(0xffee66),
        fg: None,
    };
    let (fg, bg) = p.selection_colors(auto);
    assert_eq!(bg, 0xffee66);
    assert!(crate::theme::ratio(fg, bg) >= 4.5);
}

#[test]
fn selection_has_visible_ink_and_matches_source_in_all_themes() {
    let mut ed = editor("\t中文 = 1;\n");
    ed.doc.set_cursor(0, 1);
    ed.doc.extend_cursor(0, 3);
    for theme in theme::Theme::ALL {
        let p = theme.palette();
        for tab_width in [2, 4, 8] {
            let ty = Typography {
                tab_width,
                ..four()
            };
            ed.left = tab_width - 1;
            let frame = ed.frame((30, 3), &[], p, ty, false);
            assert_eq!(frame.cursor, Some((5, 0)));
            assert_eq!(selected(&frame.lines[0], p), "中文");
            for r in frame.lines[0]
                .iter()
                .filter(|r| r.bg == selection_colors(p).1)
            {
                assert!(theme::ratio(r.fg, r.bg) >= 4.5, "{}", theme.name());
                assert!(theme::ratio(r.bg, p.canvas) >= 3., "{}", theme.name());
            }
        }
    }
}
