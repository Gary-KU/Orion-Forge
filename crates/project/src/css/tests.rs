use super::*;
use std::fs;
use tempfile::tempdir;

fn find(root: &Path) -> Vec<Definition> {
    definitions(root, "--色", &AtomicBool::new(false)).unwrap()
}

#[test]
fn cursor_counts_scalars_including_end_of_reference() {
    let text = "\u{feff}a { --色: 0;\r\n  /*🙂*/color: var( --色, var(--x)); }";
    assert_eq!(variable_at(text, 0, 4).as_deref(), Some("--色"));
    let line = text.lines().nth(1).unwrap();
    let start = line.split_once("--色").unwrap().0.chars().count();
    for col in start..=start + 3 {
        assert_eq!(variable_at(text, 1, col).as_deref(), Some("--色"));
    }
    assert_eq!(variable_at(text, 1, start + 4), None);
    assert_eq!(variable_at(text, usize::MAX, usize::MAX), None);
    assert_eq!(in_text(text, "--色").unwrap(), [(0, 4)]);
    assert_eq!(
        in_text("a {🙂: 1; --色: x;}\r\nb {\r\n --色: 2;}", "--色").unwrap(),
        [(0, 9), (2, 1)]
    );
}

#[test]
fn excludes_comments_escapes_strings_and_non_declarations() {
    let text = r#"a { /* --色: 2 */
  content: "xxx\"; --色: 3";
  // --色: 4
  background: url(https://test/a); --色-dark: 5;
  --色\61: 6;
  --色 /* comment */ : 7;
  --色: var(--色);
}
@supports (--色: a) { b { --色: 9; } }"#;
    assert_eq!(in_text(text, "--色").unwrap(), [(5, 2), (6, 2), (8, 25)]);
    assert!(in_text("a{--ABC: 0; --a: 1}", "--abc").unwrap().is_empty());
    for text in [
        "/* var(--abc) */",
        "'var(--abc)'",
        "foo(--abc)",
        "var(--abc\\61)",
    ] {
        assert!(variable_at(text, 0, text.find("--abc").unwrap()).is_none());
    }
    assert!(in_text("a{--色:1;", "--").is_err());
    assert!(in_text("a{--色:1;", "色").is_err());
}

#[test]
fn bounded_walk_filters_ignored_private_oversize_and_binary_files() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let body = "\u{feff}a { --色: red; }\r\nb { --色: lime; }";
    fs::write(root.join(".gitignore"), "ignored.css\n").unwrap();
    for name in ["ignored.css", ".env.css", "source.txt", "a.scss", "b.LESS"] {
        fs::write(root.join(name), body).unwrap();
    }
    fs::write(root.join("binary.css"), format!("{body}\0")).unwrap();
    fs::write(
        root.join("invalid.css"),
        [body.as_bytes(), &[0xff]].concat(),
    )
    .unwrap();
    fs::write(root.join("private.css"), format!("{body}PRIVATE KEY-----")).unwrap();
    fs::write(
        root.join("large.css"),
        body.repeat(MAX_FILE / body.len() + 1),
    )
    .unwrap();
    let found = find(&root);
    assert_eq!(found.len(), 4);
    for (index, item) in found.iter().enumerate() {
        let name = if index < 2 { "a.scss" } else { "b.LESS" };
        assert_eq!(item.path.file_name().unwrap(), name);
        assert!(allowed(&root, &item.path));
        assert_eq!((item.row, item.column), (index % 2, 4));
    }
    for name in [
        ".env.css",
        "large.css",
        "source.txt",
        "../a.scss",
        "missing.css",
    ] {
        assert!(!allowed(&root, &root.join(name)));
    }
    assert!(!allowed(Path::new("."), &found[0].path));
    assert!(
        definitions(&root, "--色", &AtomicBool::new(true))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn result_cap_never_silently_changes_an_ambiguous_project_match() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let text = "a{--色:0;}".repeat(LIMIT + 1);
    fs::write(root.join("many.css"), &text).unwrap();
    assert_eq!(
        definitions(&root, "--色", &AtomicBool::new(false)).unwrap_err(),
        BUDGET
    );
    assert_eq!(in_text(&text, "--色").unwrap_err(), BUDGET);
    assert!(definitions(Path::new("relative"), "--色", &AtomicBool::new(false)).is_err());
    assert!(definitions(&root, "unsafe/path", &AtomicBool::new(false)).is_err());
}

#[cfg(windows)]
#[test]
fn normalizes_local_drive_only() {
    assert_eq!(
        local(Path::new(r"\\?\C:\repo\a.css")),
        Some(Path::new(r"C:\repo\a.css"))
    );
    for path in [
        r"\\server\share\a.css",
        r"\\?\UNC\server\repo\a.css",
        r"\\.\C:\repo",
        r"C:\repo\a:other.css",
        r"C:\repo\..\outside.css",
    ] {
        assert!(local(Path::new(path)).is_none());
    }
}

#[cfg(unix)]
#[test]
fn refuses_linked_ancestors_and_links_swapped_before_open() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let external = tempdir().unwrap();
    let outside = external.path().join("hidden.css");
    fs::write(&outside, "a{--色: red}").unwrap();
    let path = root.join("local.css");
    fs::write(&path, "a{--色: green}").unwrap();
    assert!(allowed(&root, &path));
    assert!(!allowed(&root, &outside));
    fs::remove_file(&path).unwrap();
    symlink(&outside, &path).unwrap();
    symlink(external.path(), root.join("sub")).unwrap();
    assert!(!allowed(&root, &path));
    assert!(!allowed(&root, &root.join("sub/hidden.css")));
    assert!(find(&root).is_empty());
}
