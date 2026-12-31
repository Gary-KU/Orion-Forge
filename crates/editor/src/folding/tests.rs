use super::*;

#[test]
fn detects_c_braces_comments_and_preprocessor_ignoring_strings() {
    let src = "\
/* header\n\
 * comment\n\
 */\n\
#ifdef CONFIG_FOO\n\
int foo(int a) {\n\
    const char *s = \"{\";\n\
    if (a) {\n\
        return 1;\n\
    }\n\
    return 0;\n\
}\n\
#else\n\
int bar(void) {\n\
    return 2;\n\
}\n\
#endif\n";
    let report = detect_for_rope(
        &Rope::from_str(src),
        Path::new("drv.c"),
        1,
        FoldOptions::for_path(Path::new("drv.c")),
    );
    assert_eq!(
        report.find(0),
        Some(FoldRange {
            start: 0,
            end: 2,
            kind: FoldKind::Comment
        })
    );
    assert_eq!(
        report.find(3),
        Some(FoldRange {
            start: 3,
            end: 10,
            kind: FoldKind::Preprocessor
        })
    );
    assert_eq!(
        report.find(4),
        Some(FoldRange {
            start: 4,
            end: 9,
            kind: FoldKind::Block
        })
    );
    assert_eq!(
        report.find(6),
        Some(FoldRange {
            start: 6,
            end: 7,
            kind: FoldKind::Block
        })
    );
    assert_eq!(
        report.find(11),
        Some(FoldRange {
            start: 11,
            end: 14,
            kind: FoldKind::Preprocessor
        })
    );
    assert_eq!(
        report.find(12),
        Some(FoldRange {
            start: 12,
            end: 13,
            kind: FoldKind::Block
        })
    );
}

#[test]
fn python_indentation_and_fold_state_mapping() {
    let src = concat!(
        "def alpha():\n",
        "    x = 1\n",
        "    if x:\n",
        "        return 2\n",
        "\n",
        "def beta():\n",
        "    return 3\n",
    );
    let report = detect_for_rope(
        &Rope::from_str(src),
        Path::new("test.py"),
        1,
        FoldOptions::for_path(Path::new("test.py")),
    );
    assert_eq!(
        report.find(0),
        Some(FoldRange {
            start: 0,
            end: 3,
            kind: FoldKind::Indent
        })
    );
    assert_eq!(
        report.find(2),
        Some(FoldRange {
            start: 2,
            end: 3,
            kind: FoldKind::Indent
        })
    );
    assert_eq!(
        report.find(5),
        Some(FoldRange {
            start: 5,
            end: 6,
            kind: FoldKind::Indent
        })
    );

    let mut state = FoldState::new();
    assert!(state.toggle(0, &report.ranges));
    assert!(state.is_hidden(1) && state.is_hidden(3) && !state.is_hidden(4));
    assert_eq!(state.visible_lines(7), 4);
    assert_eq!(state.visual_to_doc(0, 7), Some(0));
    assert_eq!(state.visual_to_doc(1, 7), Some(4));
    assert_eq!(state.visual_to_doc(2, 7), Some(5));
    assert_eq!(state.next_visible(0, 7), Some(4));
    assert_eq!(state.prev_visible(4), Some(0));
    assert!(state.unfold_enclosing(2));
    assert!(!state.is_hidden(2));
    assert_eq!(state.visible_lines(7), 7);
}

#[test]
fn guards_if_zero_and_multiline_macros() {
    let src = "\
#define BEGIN do {\n\
    int a = 0;\n\
#if 0\n\
void broken( {\n\
#endif\n\
int ok(void) {\n\
    return 1;\n\
}\n";
    let report = detect_for_rope(
        &Rope::from_str(src),
        Path::new("m.c"),
        1,
        FoldOptions::for_path(Path::new("m.c")),
    );
    assert_eq!(
        report.find(2),
        Some(FoldRange {
            start: 2,
            end: 3,
            kind: FoldKind::Preprocessor
        })
    );
    assert_eq!(
        report.find(5),
        Some(FoldRange {
            start: 5,
            end: 6,
            kind: FoldKind::Block
        })
    );
}

#[test]
fn handles_one_line_blocks_and_reconciles_edits() {
    let src = "void f(void) {}\nvoid g(void) {\n    return;\n}\n";
    let report = detect_for_rope(
        &Rope::from_str(src),
        Path::new("x.c"),
        1,
        FoldOptions::for_path(Path::new("x.c")),
    );
    assert!(report.find(0).is_none());
    assert_eq!(
        report.find(1),
        Some(FoldRange {
            start: 1,
            end: 2,
            kind: FoldKind::Block
        })
    );
    let mut state = FoldState::new();
    state.fold_all(&report.ranges, 1);
    assert!(state.is_collapsed(1));
    state.reconcile(&[], 4, 2);
    assert!(state.is_empty());
}

#[test]
fn nested_if_zero_comment_define_and_fold_rev() {
    let src = concat!(
        "#if 0 /* disabled */\n",
        "#ifdef INNER\n",
        "void stray(void) {\n",
        "#endif\n",
        "#endif\n",
        "#define BEGIN do { \\\n",
        "    int _x = 0;\n",
        "void real_fn(void) {\n",
        "    int a = 1;\n",
        "    int b = 2;\n",
        "}\n",
    );
    let report = detect_for_rope(
        &Rope::from_str(src),
        Path::new("drv.c"),
        1,
        FoldOptions::for_path(Path::new("drv.c")),
    );
    assert_eq!(
        report.find(7),
        Some(FoldRange {
            start: 7,
            end: 9,
            kind: FoldKind::Block
        })
    );
    assert!(report.find(2).is_none());
    let mut state = FoldState::new();
    let r0 = state.fold_rev();
    assert!(!state.unfold(99));
    assert_eq!(state.fold_rev(), r0);
    assert!(state.fold(report.find(7).unwrap()));
    let r1 = state.fold_rev();
    assert!(r1 > r0);
    assert!(!state.fold(report.find(7).unwrap()));
    assert_eq!(state.fold_rev(), r1);
    assert!(state.unfold(7));
    assert!(state.fold_rev() > r1);
}

#[test]
fn rust_char_literals_lifetimes_and_raw_strings_preserve_folds() {
    let src = concat!(
        "fn parse<'a>(s: &'a str) -> bool {\n",
        "    let open = '{';\n",
        "    let close = '}';\n",
        "    let esc = '\\'';\n",
        "    let uni = '\\u{7b}';\n",
        "    let cjk = '中';\n",
        "    let raw1 = r#\"{\"#;\n",
        "    let raw2 = r##\"}\"##;\n",
        "    let raw3 = br#\"\n",
        "        fn fake() {\n",
        "    \"#;\n",
        "    if s.contains(open) && s.contains(close) {\n",
        "        let _ = (esc, uni, cjk, raw1, raw2, raw3);\n",
        "        return true;\n",
        "    }\n",
        "    false\n",
        "}\n",
    );
    let path = Path::new("parser.rs");
    let report = detect_for_rope(&Rope::from_str(src), path, 1, FoldOptions::for_path(path));
    assert_eq!(
        report.find(0),
        Some(FoldRange {
            start: 0,
            end: 15,
            kind: FoldKind::Block,
        })
    );
    assert_eq!(
        report.find(11),
        Some(FoldRange {
            start: 11,
            end: 13,
            kind: FoldKind::Block,
        })
    );
    assert!(report.find(1).is_none());
    assert!(report.find(9).is_none());
}
