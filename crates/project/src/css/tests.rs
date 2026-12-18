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
fn references_only_match_literal_first_arguments() {
    let text = "\u{feff}a { --色: green; }\r\n/*🙂*/c: VAR( /*x*/ --色, var(--色));\r\nd: var(\r\n --色 );";
    let line = text.lines().nth(1).unwrap();
    let first = line.split_once("--色").unwrap().0.chars().count();
    let second = line.rsplit_once("--色").unwrap().0.chars().count();
    assert_eq!(
        references_in_text(text, "--色").unwrap(),
        [(1, first), (1, second), (3, 1)]
    );
    assert_eq!(in_text(text, "--色").unwrap(), [(0, 4)]);
    for source in [
        "a{--色:1}",
        "var(--other, --色)",
        "var(--色-dark)",
        "var(--色\\61)",
        "var(--色 value)",
        "myvar(--色)",
        "var (--色)",
        "var(--色",
        "/* var(--色) */",
        "var(--other, // var(--色)\n black)",
        r#"content: "\"var(--色)";"#,
        "url(https://example.org/var(--色))",
    ] {
        assert!(
            references_in_text(source, "--色").unwrap().is_empty(),
            "{source}"
        );
    }
    assert!(
        references_in_text("var(--Color)", "--color")
            .unwrap()
            .is_empty()
    );
    assert!(references_in_text("", "--").is_err());
}

#[test]
fn project_references_share_filters_cancellation_and_limits() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let cancel = AtomicBool::new(false);
    let body = "a{--色:1}\nb{c:var(--色)}";
    fs::write(root.join(".gitignore"), "ignored.css\n").unwrap();
    for name in ["ignored.css", "b.scss", "a.less", ".env.css", "x.txt"] {
        fs::write(root.join(name), body).unwrap();
    }
    let hits = references(&root, "--色", &cancel).unwrap();
    assert_eq!(hits.len(), 2);
    for (hit, file) in hits.iter().zip(["a.less", "b.scss"]) {
        assert_eq!(hit.path.file_name().unwrap(), file);
        assert_eq!((hit.row, hit.column), (1, 8));
        assert!(allowed(&root, &hit.path));
    }
    let excessive = "var(--色)".repeat(LIMIT + 1);
    fs::write(root.join("many.css"), &excessive).unwrap();
    assert_eq!(references(&root, "--色", &cancel).unwrap_err(), BUDGET);
    assert_eq!(references_in_text(&excessive, "--色").unwrap_err(), BUDGET);
    cancel.store(true, Ordering::Relaxed);
    assert!(references(&root, "--色", &cancel).unwrap().is_empty());
}

#[test]
fn language_navigation_requires_local_visible_source_text() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for ext in [
        "RS", "c", "h", "cc", "hh", "cxx", "hxx", "cpp", "hpp", "m", "mm", "js", "mjs", "cjs",
        "jsx", "ts", "tsx", "mts", "cts",
    ] {
        let path = root.join(format!("示例.{ext}"));
        fs::write(&path, "// example").unwrap();
        assert!(allowed_source(&root, &path), "{ext}");
        assert!(!allowed(&root, &path));
    }
    for name in [".hidden", "credentials", "id_rsa", "saved.pem", "src"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("example.rs"), "").unwrap();
    }
    for name in [
        "x.css",
        "x.json",
        "x.txt",
        "x.rs.exe",
        ".env.rs",
        "x\u{202e}.ts",
    ] {
        fs::write(root.join(name), "").unwrap();
        assert!(!allowed_source(&root, &root.join(name)), "{name}");
    }
    for name in [
        ".hidden/example.rs",
        "credentials/example.rs",
        "id_rsa/example.rs",
        "saved.pem/example.rs",
        "missing.rs",
        "src/example.rs:stream.rs",
    ] {
        assert!(!allowed_source(&root, &root.join(name)), "{name}");
    }
    let path = root.join("src/example.rs");
    assert!(allowed_source(&root, &path));
    // PathBuf::join may already resolve ".." on verbatim Windows paths.
    let mut traversal = root.as_os_str().to_owned();
    traversal.push("/src/../src/example.rs");
    assert!(!allowed_source(&root, Path::new(&traversal)));
    assert!(!allowed_source(&root.join("src"), &root.join("示例.c")));
    assert!(!allowed_source(Path::new("."), &path));
    assert!(!allowed_source(&root, Path::new("src/example.rs")));
    for bytes in [b"\0".as_slice(), b"\xff", b"-----BEGIN PRIVATE KEY-----"] {
        fs::write(&path, bytes).unwrap();
        assert!(!allowed_source(&root, &path));
    }
    fs::write(&path, vec![b'x'; MAX_FILE]).unwrap();
    assert!(allowed_source(&root, &path));
    fs::write(&path, vec![b'x'; MAX_FILE + 1]).unwrap();
    assert!(!allowed_source(&root, &path));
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

#[test]
fn parallel_scan_keeps_global_limits_and_stable_order() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    for i in 0..100 {
        fs::write(
            root.join(format!("theme-{i:03}.css")),
            "a{--色:red;color:var(--色)}",
        )
        .unwrap();
    }
    let cancel = AtomicBool::new(false);
    let hits = references(&root, "--色", &cancel).unwrap();
    assert_eq!(hits.len(), 100);
    assert!(hits.windows(2).all(|pair| pair[0].path < pair[1].path));
    fs::write(root.join("extra.css"), "a{color:var(--色)}").unwrap();
    assert_eq!(references(&root, "--色", &cancel).unwrap_err(), BUDGET);
    assert_eq!(find(&root).len(), 100);
    for i in 0..33 {
        File::create(root.join(format!("large-{i}.css")))
            .unwrap()
            .set_len(MAX_FILE as u64)
            .unwrap();
    }
    assert_eq!(definitions(&root, "--unused", &cancel).unwrap_err(), BUDGET);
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
        r"C:\repo\nul.rs",
        r"C:\repo\lpt².h",
        r"C:\repo\COM1.cpp",
        r"C:\repo\dir. \file.rs",
        "C:\\repo\\line\nbreak.ts",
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
    let source = external.path().join("outside.rs");
    fs::write(&source, "fn main() {}").unwrap();
    symlink(&source, root.join("link.rs")).unwrap();
    assert!(!allowed_source(&root, &root.join("link.rs")));
    assert!(!allowed_source(&root, &root.join("sub/outside.rs")));
    assert!(find(&root).is_empty());
}
