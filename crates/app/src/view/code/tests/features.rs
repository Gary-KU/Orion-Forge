use super::super::{active_row_bg, brackets::bracket_depth_before};
use super::{editor, four};
use crate::{
    Content, Editor, RemoteFile, Tab,
    appearance::{self, Typography},
    input::columns,
    theme,
};
use forge_terminal::Run;

#[test]
fn blank_lines_inherit_min_indent_wrap_marks_gutter_and_long_fold_pins_pill() {
    let p = theme::Theme::ModernDark.palette();
    let src = concat!(
        "void demo_very_long_function_signature_that_overflows_viewport(int alpha, int beta) {\n",
        "    int a = 1;\n",
        "\n",
        "        int b = 2;\n",
        "}\n",
    );
    let mut ed = editor(src);
    let ty = Typography {
        numbers: true,
        tab_width: 4,
        auto_indent: false,
        ..Default::default()
    };
    let _ = ed.frame((32, 6), &[], p, ty, false);
    {
        let overlay = ed.folding.overlay.borrow();
        // Blank line 2 sits between indent 4 (line 1) and indent 8 (line 3) -> min = 4.
        assert_eq!(overlay.rows[2].leading_cols, 4);
    }
    // Soft-wrapped continuation row shows muted `↪ ` at the end of the 9-cell gutter.
    let wrapped = ed.frame((24, 6), &[], p, ty, true);
    assert_eq!(wrapped.lines[1][1].text, "↪ ");
    assert_eq!(wrapped.lines[1][1].fg, p.muted);
    assert_eq!(
        columns(&wrapped.lines[1][0].text, usize::MAX)
            + columns(&wrapped.lines[1][1].text, usize::MAX),
        9
    );
    // Collapsed long unwrapped header clamps its pill flush to the viewport right edge and records hidden_lines.
    assert!(ed.toggle_fold(0));
    let _ = ed.frame((32, 4), &[], p, ty, false);
    let overlay = ed.folding.overlay.borrow();
    assert_eq!(overlay.rows[0].hidden_lines, 3);
    assert_eq!(overlay.rows[0].pill_cells, Some((26, 32)));
    drop(overlay);
    // Matched bracket pair cells are recorded for 1px border drawing.
    assert!(ed.unfold_all());
    ed.doc.set_cursor(0, 62);
    let _ = ed.frame((96, 4), &[], p, ty, false);
    assert_eq!(ed.folding.overlay.borrow().pair_cells.len(), 2);
}

fn rust_editor(source: &str) -> Box<Editor> {
    let file = RemoteFile {
        host: "fixture".into(),
        path: "./demo.rs".into(),
    };
    let tab = Tab::from_remote(file, source.into()).unwrap();
    let Content::Code(ed) = tab.content else {
        panic!()
    };
    ed
}

fn bracket_colors(line: &[Run]) -> Vec<(char, u32)> {
    let mut out = Vec::new();
    for run in line {
        for ch in run.text.chars() {
            if matches!(ch, '{' | '}' | '(' | ')' | '[' | ']') {
                out.push((ch, run.fg));
            }
        }
    }
    out
}

#[test]
fn rainbow_brackets_ignore_rust_lifetimes_but_respect_char_literals() {
    let p = theme::Theme::ModernDark.palette();
    let palette = p.brackets();
    let src = concat!(
        "fn demo<'a>(x: &'a str, y: &'static str) -> (&'a str, [u8; 1]) {\n",
        "    let a = '(';\n",
        "    let b = '\\'';\n",
        "    let c = '\\u{1234}';\n",
        "    let d = '中';\n",
        "    (x, [0])\n",
        "}\n",
    );
    let ed = rust_editor(src);
    // Line 0 opens 1 net `{` despite multiple `'a` / `'static` lifetimes.
    assert_eq!(bracket_depth_before(&ed.doc, 1), 1);
    // Char literals `'('`, `'\''`, `'\u{1234}'`, `'中'` never disturb depth.
    assert_eq!(bracket_depth_before(&ed.doc, 5), 1);
    assert_eq!(bracket_depth_before(&ed.doc, 6), 1);

    let f = ed.frame((80, 7), &[], p, four(), false);
    assert_eq!(
        bracket_colors(&f.lines[0]),
        vec![
            ('(', palette[0]),
            (')', palette[0]),
            ('(', palette[0]),
            ('[', palette[1]),
            (']', palette[1]),
            (')', palette[0]),
            ('{', palette[0]),
        ]
    );
    assert_eq!(
        bracket_colors(&f.lines[5]),
        vec![
            ('(', palette[1]),
            ('[', palette[2]),
            (']', palette[2]),
            (')', palette[1]),
        ]
    );
    assert_eq!(bracket_colors(&f.lines[6]), vec![('}', palette[0])]);
}

#[test]
fn rainbow_brackets_stay_stable_under_horizontal_scroll() {
    let p = theme::Theme::ModernDark.palette();
    let palette = p.brackets();
    let src = concat!(
        "fn outer<'a>(x: &'a str) { let v = ((a + [b + {c}])); }\n",
        "fn next<'b>(y: &'b str)  { let w = ((d + [e + {f}])); }\n",
    );
    let mut ed = rust_editor(src);
    let full = ed.frame((80, 3), &[], p, four(), false);
    let full_line0 = bracket_colors(&full.lines[0]);
    let full_line1 = bracket_colors(&full.lines[1]);
    // Scroll horizontally past `fn outer<'a>(x: &'a str) { let v = (` (36 columns).
    ed.left = 36;
    let scrolled = ed.frame((40, 3), &[], p, four(), false);
    let expected = vec![
        ('(', palette[2]),
        ('[', palette[0]),
        ('{', palette[1]),
        ('}', palette[1]),
        (']', palette[0]),
        (')', palette[2]),
        (')', palette[1]),
        ('}', palette[0]),
    ];
    for (vis, full_line) in [
        (bracket_colors(&scrolled.lines[0]), &full_line0),
        (bracket_colors(&scrolled.lines[1]), &full_line1),
    ] {
        assert_eq!(vis, expected);
        assert_eq!(vis, full_line[full_line.len() - vis.len()..]);
    }
}

#[test]
fn rainbow_brackets_preference_gates_nesting_tint() {
    let p = theme::Theme::ModernDark.palette();
    let palette = p.brackets();
    let ed = rust_editor("fn f() { let v = ((a + [b])); }\n");
    let prefs = appearance::Options {
        ty: four(),
        wrap: false,
        rainbow_brackets: false,
        ..Default::default()
    };
    let frame = ed.frame_with_options((80, 2), &[], p, &prefs);
    let colors = bracket_colors(&frame.lines[0]);
    assert!(!colors.is_empty());
    assert!(colors.iter().all(|&(_, fg)| !palette.contains(&fg)));
}

#[test]
fn code_folding_preference_unfolds_display_and_clears_markers() {
    let p = theme::Theme::ModernDark.palette();
    let src = "void demo(void) {\n    int a = 1;\n    int b = 2;\n}\n";
    let mut ed = editor(src);
    assert!(ed.toggle_fold(0));
    for wrap in [false, true] {
        let prefs = appearance::Options {
            ty: Typography {
                numbers: true,
                tab_width: 4,
                auto_indent: false,
                ..Default::default()
            },
            wrap,
            code_folding: false,
            ..Default::default()
        };
        let frame = ed.frame_with_options((40, 6), &[], p, &prefs);
        assert_eq!(frame.lines.len(), 5);
        let overlay = ed.folding.overlay.borrow();
        assert_eq!(overlay.rows.len(), 5);
        assert!(overlay.rows.iter().all(|r| !r.foldable
            && !r.collapsed
            && r.hidden_lines == 0
            && r.pill_cells.is_none()));
    }
}

#[test]
fn inactive_pane_omits_active_row_highlight_and_accent_gutter_digit() {
    let p = theme::Theme::Obsidian.palette();
    let mut ed = editor("int alpha = 1;\nint beta = 2;\n");
    ed.doc.set_cursor(0, 4);
    let prefs = appearance::Options {
        ty: Typography {
            numbers: true,
            tab_width: 4,
            auto_indent: false,
            ..Default::default()
        },
        wrap: false,
        ..Default::default()
    };
    let active = ed.frame_for_pane((40, 3), &[], p, &prefs, true);
    let inactive = ed.frame_for_pane((40, 3), &[], p, &prefs, false);
    let row_bg = active_row_bg(p, false);
    assert_eq!(active.lines[0][0].fg, p.accent);
    assert!(active.lines[0].iter().any(|r| r.bg == row_bg));
    assert_eq!(inactive.lines[0][0].fg, p.muted);
    assert!(inactive.lines[0].iter().all(|r| r.bg == p.canvas));
}
