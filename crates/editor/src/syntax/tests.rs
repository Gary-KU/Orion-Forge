use super::*;
use crate::highlight::{COMMENT, FUNCTION, KEYWORD, STRING};

fn check(document: &Document, path: &Path, previous: Option<&Syntax>) -> Syntax {
    let input = document.syntax_input().unwrap();
    let full = analyze(path, input.clone(), None).unwrap();
    let current = analyze(path, input, previous).unwrap();
    assert_eq!(current.revision(), document.stamp().0);
    assert_eq!(current.is_incremental(), previous.is_some());
    let root = full.tree.root_node();
    let inc = current.tree.root_node();
    assert_eq!(root.to_sexp(), inc.to_sexp());
    assert_eq!(root.range(), inc.range());
    assert!(full.tree.changed_ranges(&current.tree).next().is_none());
    for row in 0..document.line_count() {
        let runs = current.line(row);
        assert_eq!(runs, full.line(row));
        let text: String = runs.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(text, document.line(row));
        assert_eq!(text, document.line_chars(row).collect::<String>());
    }
    current
}

#[test]
fn revisions_undo_redo_and_coalescing_match_full_trees() {
    for (filename, sample) in [
        ("fixture.rs", "fn name() {\r\n    let a = \"🙂\";\r\n}\r\n"),
        ("fixture.css", ".name {\r\n    color: #ffe;\r\n}\r\n"),
    ] {
        let path = Path::new(filename);
        let mut doc = Document::from_remote(sample).unwrap();
        let first = check(&doc, path, None);
        assert!(!first.tree.root_node().has_error());
        doc.set_cursor(1, 4);
        doc.insert("/* 中🙂\n続 */ ");
        let mut prev = check(&doc, path, Some(&first));
        assert!(
            prev.line(2)
                .iter()
                .any(|(s, color)| s.contains("続") && *color == COMMENT)
        );
        doc.undo();
        prev = check(&doc, path, Some(&prev));
        doc.redo();
        prev = check(&doc, path, Some(&prev));
        doc.set_cursor(0, 0);
        doc.insert("/*");
        doc.set_cursor(1, 1);
        doc.delete();
        doc.set_cursor(2, 2);
        doc.backspace();
        prev = check(&doc, path, Some(&prev));
        doc.undo();
        doc.undo();
        doc.undo();
        doc.undo();
        doc.insert("/*branch*/");
        check(&doc, path, Some(&prev));
        assert_eq!(
            first
                .line(0)
                .iter()
                .map(|(s, _)| s.as_str())
                .collect::<String>(),
            sample.lines().next().unwrap()
        );
    }
}

#[test]
fn unicode_delta_never_splits_unchanged_utf8_sequences() {
    for (old, new) in [
        ("\r\n👌abc", "\r\n👍abc"),
        ("\r\n亀q", "\r\n一q"),
        ("甲\r\n🙂abc", "甲\r\n如\n🙂abc"),
        ("abc", ""),
        ("", "def"),
        ("abc", "ab"),
        ("abc", "abcd"),
        ("é🚂", "Ⓐ🚂"),
    ] {
        let edit = delta::between(&Rope::from_str(old), &Rope::from_str(new)).unwrap();
        let mut result = old.to_owned();
        result.replace_range(
            edit.start_byte..edit.old_end_byte,
            &new[edit.start_byte..edit.new_end_byte],
        );
        assert_eq!(result, new);
    }
    assert!(delta::between(&Rope::new(), &Rope::new()).is_none());
}

#[test]
fn wide_multiline_tokens_clip_by_scalar_without_losing_tabs_or_bom() {
    let mut doc = Document::from_remote(&format!(
        "\u{feff}fn demo() {{ let s = r#\"\n{}🙂\t中\n\"#; }}\n",
        "左".repeat(4096)
    ))
    .unwrap();
    let path = Path::new("demo.RS");
    let tree = check(&doc, path, None);
    assert_eq!(tree.line_slice(0, 0..2), [("fn".into(), KEYWORD)]);
    assert_eq!(tree.line_slice(0, 3..7), [("demo".into(), FUNCTION)]);
    assert_eq!(
        tree.line_slice(1, 4095..usize::MAX),
        [("左🙂\t中".into(), STRING)]
    );
    assert!(tree.line_slice(1, usize::MAX..usize::MAX).is_empty());
    assert!(tree.line_slice(100, 1..20).is_empty());
    assert_eq!(doc.line_chars(usize::MAX).next(), None);
    assert_eq!(doc.line_chars(3).next(), None);
    doc.set_cursor(1, 3500);
    doc.insert("changed");
    check(&doc, path, Some(&tree));
}

#[test]
fn mismatched_snapshots_fall_back_and_worker_types_can_be_shared() {
    fn worker<T: Send + Sync>() {}
    worker::<SyntaxInput>();
    worker::<Syntax>();
    let input = Document::from_remote("a { color:red; }")
        .unwrap()
        .syntax_input()
        .unwrap();
    let css = Path::new("a.css");
    let prior = analyze(css, input.clone(), None).unwrap();
    assert!(
        prior
            .line(0)
            .iter()
            .any(|(s, fg)| s == "color" && *fg == FUNCTION)
    );
    let other = Document::from_remote("b {}")
        .unwrap()
        .syntax_input()
        .unwrap();
    assert!(!analyze(css, other, Some(&prior)).unwrap().is_incremental());
    assert!(
        !analyze(Path::new("a.rs"), input.clone(), Some(&prior))
            .unwrap()
            .is_incremental()
    );
    assert!(analyze(Path::new("a.ts"), input, None).is_err());
    assert!(!Syntax::supported(Path::new("noext")));
}

#[test]
fn oversized_and_paged_documents_stay_on_fallback() {
    let mut doc = Document::from_remote(&"a".repeat(1024 * 1024)).unwrap();
    assert!(doc.syntax_input().is_some());
    doc.insert("x");
    assert!(doc.syntax_input().is_none());
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "page").unwrap();
    let page = Document::load_page(file.path().to_owned(), 0).unwrap();
    assert!(page.syntax_input().is_none());
}

#[test]
fn incremental_parser_reuses_unchanged_subtrees() {
    let path = Path::new("demo.rs");
    let mut doc = Document::from_remote(&"fn f() { let n = 1; }\n".repeat(32)).unwrap();
    let old = check(&doc, path, None);
    doc.set_cursor(15, 17);
    doc.delete();
    doc.insert("2");
    let new = check(&doc, path, Some(&old));
    assert_eq!(
        old.tree.root_node().child(1).unwrap().id(),
        new.tree.root_node().child(1).unwrap().id()
    );
}
