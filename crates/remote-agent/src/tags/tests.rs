use super::*;
use std::{fs, io::Cursor};

fn budget() -> Budget<'static> {
    Budget::new(20, &|| false)
}

#[test]
fn fuzzy_ascii_fast_path_and_unicode_preserve_ranking() {
    for (needle, name, expected) in [
        ("", "probe", Some(0)),
        ("probe", "pRoBe", Some(0)),
        ("probe", "ProbeGPU", Some(9)),
        ("gpu", "ProbeGPUx", Some(1024 + 9 + 8)),
        ("gpp", "gpu", None),
        ("gpu", "GP", None),
        ("état", "ÉTAT", Some(0)),
        ("桥p", "桥_GP", Some(1024 + 2 * "桥_GP".len())),
    ] {
        assert_eq!(fuzzy(needle, name), expected, "{name}");
    }
}

fn definitions(data: &str, name: &str) -> Vec<Symbol> {
    find(
        Cursor::new(data.as_bytes()),
        Mode::Definition,
        name,
        &budget(),
    )
    .unwrap()
}

#[test]
fn sorted_lower_bound_agrees_with_scan_at_boundaries_and_long_utf8_records() {
    let prefix = "probe\tm/b.c\t12;\"\tsignature:";
    let padding = MAX_LINE as usize - prefix.len() - 2;
    let long = "字".repeat(padding / 3) + &"x".repeat(padding % 3);
    let body = format!(
        "A\tm/a.c\t1\r\npro\tm/a.c\t9\r\n{prefix}{long}\r\nprobe\tm/a.c\t1\r\n\
        probe\tm/a.c\t1\r\nprobeX\tm/b.c\t11\r\n符号\tm/b.c\t6"
    );
    let sorted = format!(
        "!_TAG_FILE_FORMAT\t2\n{}!_TAG_FILE_ENCODING\tutf-8\n{body}",
        sorted::HEADER
    );
    for name in [
        "0", "A", "pr", "pro", "probe", "probeX", "probeZ", "符号", "龙",
    ] {
        assert_eq!(
            definitions(&sorted, name),
            definitions(&body, name),
            "{name}"
        );
    }
    assert_eq!(definitions(&sorted, "probe").len(), 2);
    let invalid = format!("{}{prefix}{long}x\r\n", sorted::HEADER);
    assert!(find(Cursor::new(invalid), Mode::Definition, "probe", &budget()).is_err());
    let checks = std::cell::Cell::new(0);
    let cancelled = || {
        checks.set(checks.get() + 1);
        checks.get() > 5
    };
    assert!(
        find(
            Cursor::new(sorted),
            Mode::Definition,
            "probe",
            &Budget::new(20, &cancelled)
        )
        .unwrap_err()
        .contains("取消")
    );
}

#[test]
fn absent_unsorted_or_case_folded_headers_never_enable_binary_search() {
    let body = "z\tm/a.c\t1\nA\tm/b.c\t1\nz\tm/a.c\t2\n";
    for header in [
        "",
        "!_TAG_FILE_SORTED\t0\n",
        "!_TAG_FILE_SORTED\t2\n",
        "!_TAG_FILE_SORTED\t10\n",
        "!_TAG_FILE_SORTED\t1\n!_TAG_FILE_SORTED\t0\n",
    ] {
        assert_eq!(definitions(&format!("{header}{body}"), "z").len(), 2);
    }
}

struct Probe {
    source: fs::File,
    reads: usize,
    seeks: usize,
    bytes: usize,
}

impl Probe {
    fn new(source: fs::File) -> Self {
        Self {
            source,
            reads: 0,
            seeks: 0,
            bytes: 0,
        }
    }
}

impl Read for Probe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reads += 1;
        let n = self.source.read(buf)?;
        self.bytes += n;
        Ok(n)
    }
}

impl Seek for Probe {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.seeks += 1;
        self.source.seek(pos)
    }
}

#[test]
fn large_published_index_merges_runs_and_seeks_instead_of_scanning() {
    use std::fmt::Write;
    const ROWS: usize = 65_536;
    let tmp = tempfile::tempdir().unwrap();
    let mut raw = String::new();
    let long = "const int parameter, ".repeat(5);
    for i in (0..ROWS).rev() {
        // A frequent name in every run also tests the common top-100 limit.
        let key = if i % 512 == 1 { 32_768 } else { i };
        writeln!(
            raw,
            "sym{key:05}\tmod/drv.c\t{};\"\tsignature:({long}int n)",
            i + 1
        )
        .unwrap();
    }
    assert_eq!(
        cache::publish(tmp.path(), "mod", raw.as_bytes(), &budget()).unwrap(),
        ROWS
    );
    drop(raw);
    let data = fs::read_to_string(tmp.path().join("tags")).unwrap();
    let body = data.strip_prefix(sorted::HEADER).unwrap();
    assert!(body.len() > 8 * 1024 * 1024);
    assert!(body.lines().is_sorted());
    assert_eq!(body.lines().count(), ROWS);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    let legacy = tmp.path().join("legacy");
    fs::write(&legacy, body).unwrap();
    for name in ["sym00000", "sym32768", "sym32768_tail", "sym65535", "z"] {
        let mut file = Probe::new(cache::read(tmp.path()).unwrap().unwrap());
        let mut scan = Probe::new(fs::File::open(&legacy).unwrap());
        let hits = find(&mut file, Mode::Definition, name, &budget()).unwrap();
        assert_eq!(
            hits,
            find(&mut scan, Mode::Definition, name, &budget()).unwrap()
        );
        if name == "sym32768" {
            assert_eq!(hits.len(), MAX_HITS);
        }
        eprintln!(
            "{name}: {} reads, {} seeks, {} bytes vs full scan {} reads, {} seeks, {} bytes",
            file.reads, file.seeks, file.bytes, scan.reads, scan.seeks, scan.bytes
        );
        assert!((file.reads + file.seeks) * 2 < scan.reads);
        assert!(file.bytes * 20 < scan.bytes);
    }
}

#[test]
fn publish_sorts_legacy_siblings_and_replaces_only_requested_module() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("tags");
    // Preserve the cache file's private mode on Linux when simulating an
    // older installation that appended the later module out of order.
    cache::publish(dir, "a", "old\ta/mod.c\t1\n".as_bytes(), &budget()).unwrap();
    fs::write(&path, "z\tb/m.h\t1\nold\ta/mod.c\t1\nfunc\tc/m.h\t8\n").unwrap();
    cache::publish(dir, "a", "func\ta/d.c\t3\n".as_bytes(), &budget()).unwrap();
    let data = fs::read_to_string(path).unwrap();
    assert!(
        data.strip_prefix(sorted::HEADER)
            .unwrap()
            .lines()
            .is_sorted()
    );
    assert_eq!(definitions(&data, "func").len(), 2);
    assert_eq!(definitions(&data, "z").len(), 1);
    assert!(definitions(&data, "old").is_empty());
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
    let hits = find(
        Cursor::new(JAVA.as_bytes()),
        Mode::Definition,
        "open",
        &budget(),
    )
    .unwrap();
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
            Cursor::new(JAVA.as_bytes()),
            Mode::Outline,
            "frameworks/App Main.java",
            &budget()
        )
        .unwrap()
        .len(),
        3
    );
    let hits = find(Cursor::new(JAVA.as_bytes()), Mode::Fuzzy, "oPF", &budget()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "openFile");
    assert!(
        find(
            Cursor::new(JAVA.as_bytes()),
            Mode::Definition,
            "Open",
            &budget()
        )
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
    let hits = find(Cursor::new(data.as_bytes()), Mode::Fuzzy, "foo", &budget()).unwrap();
    assert_eq!(hits[0].name, "foo");
    assert_eq!(hits.len(), MAX_HITS);
    assert!(
        find(
            Cursor::new(data.as_bytes()),
            Mode::Fuzzy,
            "",
            &Budget::new(20, &|| true)
        )
        .is_err()
    );
    assert!(
        find(
            Cursor::new(data.as_bytes()),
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
    let _before = fs::read(&tags).unwrap();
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
    let after_empty = fs::read_to_string(&tags).unwrap();
    assert!(!after_empty.contains("One.java") && after_empty.contains("Two.java"));
    cache::publish(dir, "modules/java", next.as_bytes(), &budget()).unwrap();
    let text = fs::read_to_string(&tags).unwrap();
    assert!(!text.contains("One.java"));
    assert!(text.contains("Two.java") && text.contains("New.java"));
    assert_eq!(
        find(
            Cursor::new(text.as_bytes()),
            Mode::Definition,
            "new",
            &budget()
        )
        .unwrap()[0]
            .line,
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
            find(Cursor::new(&file[..]), Mode::Definition, symbol, &budget())
                .unwrap()
                .len(),
            n,
            "{symbol}"
        );
    }
    let java = find(
        Cursor::new(&file[..]),
        Mode::Definition,
        "launch",
        &budget(),
    )
    .unwrap();
    assert_eq!(java[0].path, "frameworks/base/App Main.java");
    assert_eq!((java[0].line, java[1].line), (2, 3));
    assert!(java[0].signature.contains("int"));
    assert!(java[1].signature.contains("String"));
    assert!(!root.join("tags").exists());
}
