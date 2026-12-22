use super::*;
use std::{fs, io::Cursor};

fn budget() -> Budget<'static> {
    Budget::new(20, &|| false)
}

const JAVA: &str = concat!(
    "!_TAG_FILE_FORMAT\t2\t/extended/\n",
    "open\t./frameworks/App Main.java\t18;\"\tm\tline:18\tsignature:(String name)\n",
    "open\t./frameworks/App Main.java\t9;\"\tm\tline:9\tsignature:(int id)\n",
    "open\t./frameworks/App Main.java\t9;\"\tm\tline:9\tsignature:(int id)\n",
    "openFile\tframeworks/App Main.java\t42;\"\tm\tline:42\n",
    "open\tframeworks/../outside.java\t7;\"\tm\tline:7\n",
    "other\tother/file.h\t4;\"\tf\n"
);

#[test]
fn overloads_keep_signatures_paths_line_order_and_query_modes() {
    let hits = find(JAVA.as_bytes(), Mode::Definition, "open", &budget()).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(
        hits[0],
        Symbol {
            path: "frameworks/App Main.java".into(),
            name: "open".into(),
            line: 9,
            signature: "(int id)".into()
        }
    );
    assert_eq!(hits[1].line, 18);
    assert_eq!(hits[1].signature, "(String name)");
    assert_eq!(
        find(
            JAVA.as_bytes(),
            Mode::Outline,
            "frameworks/App Main.java",
            &budget()
        )
        .unwrap()
        .len(),
        3
    );
    let hits = find(JAVA.as_bytes(), Mode::Fuzzy, "oPF", &budget()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "openFile");
    assert!(
        find(JAVA.as_bytes(), Mode::Definition, "Open", &budget())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn escaped_pattern_is_inert_and_line_is_mandatory() {
    let hit =
        parse("probe\tmod/drm.c\t/^int probe(\\/*path*\\/, char *s) {$/;\"\tf\tline:121").unwrap();
    assert_eq!(hit.line, 121);
    assert_eq!(hit.signature, "int probe(/*path*/, char *s) {");
    assert_eq!(
        parse("port\tmod/x.c\t?^port\\??;\"\tline:7")
            .unwrap()
            .signature,
        "port?"
    );
    for line in [
        "a\tm/c.c\t/^int a;$/;\"\tv",
        "a\tm/c.c\t:!date;\"\tline:4",
        "a\tm/c.c\t3;\"\tline:4",
        "a\tm/c.c\t0;\"",
        "a\tm/c.c\t10000000;\"",
        "a\tm/c.c\t1;\"\tsignature:a\u{202e}b",
        "a\tm/c.c\t1;\"\tsignature:a\u{200b}b",
        "x\u{feff}\tm/c.c\t1;\"",
        "a\tm/.ssh/key\t1;\"",
        "!_TAG_FILE_ENCODING\tutf-8\t1;\"",
    ] {
        assert!(parse(line).is_none(), "{line:?}");
    }
    let large = format!("a\tm/c.c\t12;\"\tsignature:{}", "字".repeat(190));
    assert_eq!(parse(&large).unwrap().signature.len(), 510);
}

#[test]
fn queries_are_bounded_interruptible_and_prefer_the_exact_name() {
    let mut data = (0..500)
        .map(|n| format!("zfoo{n}\tmod/x.h\t1;\"\n"))
        .collect::<String>();
    data.push_str("foo\tmod/y.h\t23;\"\n");
    let hits = find(data.as_bytes(), Mode::Fuzzy, "foo", &budget()).unwrap();
    assert_eq!(hits[0].name, "foo");
    assert_eq!(hits.len(), MAX_HITS);
    assert!(find(data.as_bytes(), Mode::Fuzzy, "", &Budget::new(20, &|| true)).is_err());
    assert!(
        find(
            data.as_bytes(),
            Mode::Definition,
            "x",
            &Budget::new(0, &|| false)
        )
        .is_err()
    );
    assert!(
        find(
            Cursor::new(vec![b'a'; MAX_LINE as usize + 1]),
            Mode::Fuzzy,
            "",
            &budget()
        )
        .is_err()
    );
}

#[test]
fn only_real_submodules_are_indexed_without_credential_or_build_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for name in [
        "",
        ".",
        "..",
        "./",
        "/mnt/module",
        "../app",
        "app/../../etc",
        "app\\x",
        "app//x",
        "app/..",
        "app/.git",
        "app/.repo",
        "app/.cache",
        "app/out",
        "app/node_modules",
        "app/build",
        "app/prebuilts",
        "app/unsafe\u{2069}",
        "app/sub\u{200d}dir",
    ] {
        assert!(!relative(name), "{name:?}");
    }
    fs::create_dir(root.join("app")).unwrap();
    fs::create_dir(root.join("app/.repo")).unwrap();
    assert!(generate::check_module(&root, "app").is_err());
    fs::remove_dir(root.join("app/.repo")).unwrap();
    fs::create_dir_all(root.join("app/build")).unwrap();
    fs::create_dir_all(root.join("app/frameworks")).unwrap();
    fs::write(root.join("app/build/envsetup.sh"), b"demo").unwrap();
    assert!(generate::check_module(&root, "app").is_err());
    fs::remove_file(root.join("app/build/envsetup.sh")).unwrap();
    fs::remove_dir(root.join("app/build")).unwrap();
    generate::check_module(&root, "app").unwrap();
    fs::create_dir_all(root.join("app/checkout/.repo")).unwrap();
    fs::write(root.join("app/checkout/excluded.c"), b"demo").unwrap();
    for name in [
        "App Main.java",
        "drivers.c",
        "kernel.dtsi",
        "Kconfig",
        "Android.mk",
        "install.sh",
        "bin.py",
        "test.kt",
    ] {
        fs::write(root.join("app").join(name), b"text\n").unwrap();
    }
    for name in [
        ".ssh",
        ".cache",
        ".git",
        "node_modules",
        "prebuilts",
        "out",
        "build",
    ] {
        let d = root.join("app").join(name);
        fs::create_dir(&d).unwrap();
        fs::write(d.join("foo.c"), b"hello").unwrap();
    }
    fs::write(root.join("app/secret.c"), b"-----BEGIN PRIVATE KEY-----").unwrap();
    fs::write(root.join("app/bin.c"), b"hi\0bye").unwrap();
    fs::write(root.join("app/module.apk"), b"unused").unwrap();
    fs::File::create(root.join("app/huge.c"))
        .unwrap()
        .set_len(MAX_SOURCE + 1)
        .unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("app"), root.join("alias")).unwrap();
        std::os::unix::fs::symlink(root.join("app/bin.py"), root.join("app/link.py")).unwrap();
        assert!(generate::check_module(&root, "alias").is_err());
    }
    let stage = tempfile::tempdir().unwrap();
    generate::snapshot(&root, "app", stage.path(), &budget()).unwrap();
    assert_eq!(fs::read_dir(stage.path().join("app")).unwrap().count(), 8);
    assert!(!root.join("tags").exists());
}

#[test]
fn rebuilding_one_module_keeps_siblings_and_never_publishes_cancelled_output() {
    let cache = tempfile::tempdir().unwrap();
    let dir = cache.path();
    let tags = dir.join("tags");
    let first = "old\tmodules/java/One.java\t1;\"\n";
    let second = "sibling\tmodules/java-x/Two.java\t1;\"\n";
    let next = "new\tmodules/java/New.java\t23;\"\n";
    assert_eq!(
        cache::publish(dir, "modules/java", first.as_bytes(), &budget()).unwrap(),
        1
    );
    assert_eq!(
        cache::publish(dir, "modules/java-x", second.as_bytes(), &budget()).unwrap(),
        1
    );
    let before = fs::read(&tags).unwrap();
    assert!(
        cache::publish(
            dir,
            "modules/java",
            next.as_bytes(),
            &Budget::new(10, &|| true)
        )
        .is_err()
    );
    assert!(cache::publish(dir, "modules/java", second.as_bytes(), &budget()).is_err());
    assert_eq!(fs::read(&tags).unwrap(), before);
    cache::publish(dir, "modules/java", next.as_bytes(), &budget()).unwrap();
    let text = fs::read_to_string(&tags).unwrap();
    assert!(!text.contains("One.java"));
    assert!(text.contains("Two.java") && text.contains("New.java"));
    assert_eq!(
        find(text.as_bytes(), Mode::Definition, "new", &budget()).unwrap()[0].line,
        23
    );
}

#[test]
#[ignore = "requires FORGETERM_TEST_CTAGS pointing to a trusted local Universal Ctags executable"]
fn local_ctags_generates_real_tags_for_an_isolated_module() {
    let tool = std::env::var_os("FORGETERM_TEST_CTAGS").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let module = "frameworks/base";
    fs::create_dir_all(root.join(module)).unwrap();
    for (path, source) in [
        (
            "frameworks/base/App Main.java",
            "class App {\n void launch(int id) {}\n void launch(String key) {}\n}\n",
        ),
        (
            "frameworks/base/Board.kt",
            "class Board {\n fun boot(): Int = 1\n}\n",
        ),
        (
            "frameworks/base/test.dtsi",
            "uart9: serial@fe000000 {\n};\n",
        ),
        (
            "frameworks/base/Kconfig",
            "config FORGETERM_TEST\n bool \"demo\"\n",
        ),
        (
            "frameworks/base/board.c",
            "int init_board(void) { return 0; }\n",
        ),
        ("frameworks/base/board.cpp", "class Sensor {};\n"),
        ("frameworks/base/Makefile", "ft_target:\n\techo demo\n"),
        (
            "frameworks/base/collect.py",
            "def collect_symbols():\n    pass\n",
        ),
        (
            "frameworks/base/init.sh",
            "#!/bin/sh\nstart_board() { echo test; }\n",
        ),
    ] {
        fs::write(root.join(path), source).unwrap();
    }
    let raw = generate::index(&root, module, Path::new(&tool), cache.path(), &budget()).unwrap();
    cache::publish(cache.path(), module, raw, &budget()).unwrap();
    let file = fs::read(cache.path().join("tags")).unwrap();
    for (symbol, n) in [
        ("launch", 2),
        ("boot", 1),
        ("uart9", 1),
        ("FORGETERM_TEST", 1),
        ("init_board", 1),
        ("Sensor", 1),
        ("ft_target", 1),
        ("collect_symbols", 1),
        ("start_board", 1),
    ] {
        assert_eq!(
            find(&file[..], Mode::Definition, symbol, &budget())
                .unwrap()
                .len(),
            n,
            "{symbol}"
        );
    }
    let java = find(&file[..], Mode::Definition, "launch", &budget()).unwrap();
    assert_eq!(java[0].path, "frameworks/base/App Main.java");
    assert_eq!((java[0].line, java[1].line), (2, 3));
    assert!(java[0].signature.contains("int"));
    assert!(java[1].signature.contains("String"));
    assert!(!root.join("tags").exists());
}
