use super::*;

#[test]
fn language_matrix_gates_process_launch_and_falls_back() {
    let route = |file: &str, db, meta, jdk: bool, server: bool| {
        let p = preferred(file);
        let semantic = semantic_tools(p, db, meta, |tool| {
            if (tool == Tool::Java && !jdk) || (tool != Tool::Java && !server) {
                return Err("unavailable".into());
            }
            Ok(PathBuf::from("/opt/jdk/bin").join(tool.name()))
        });
        if semantic.is_ok() { p } else { Provider::Ctags }
    };
    use Provider::*;
    for file in ["a.c", "a.h", "a.cc", "a.cpp", "a.hpp", "a.CXX"] {
        assert_eq!(route(file, true, false, false, true), Clangd);
        assert_eq!(route(file, false, true, true, true), Ctags);
        assert_eq!(route(file, true, true, true, false), Ctags);
    }
    for file in ["A.java", "B.kt"] {
        for jdk in [false, true] {
            for metadata in [false, true] {
                for server in [false, true] {
                    assert_eq!(
                        route(file, true, metadata, jdk, server),
                        if jdk && metadata && server {
                            Jdtls
                        } else {
                            Ctags
                        }
                    );
                }
            }
        }
    }
    for f in ["a.dts", "a.dtsi", "Makefile", "Kconfig", "a.sh", "a.py"] {
        assert_eq!(preferred(f), Ctags);
    }
    assert_eq!(
        semantic_tools(Clangd, false, true, |_| panic!()).unwrap_err(),
        DATABASE
    );
    assert_eq!(
        semantic_tools(Jdtls, true, false, |_| panic!()).unwrap_err(),
        JAVA_PROJECT
    );
}

#[test]
fn module_scope_and_wire_guards() {
    let private = Action::Definition {
        file: "drivers/usb.c".into(),
        symbol: "key".into(),
        doc: Some(Document {
            text: "-----BEGIN PRIVATE KEY-----".into(),
            row: 0,
            col: 0,
        }),
    };
    assert!(!private.valid());
    for bad in [
        "",
        ".",
        "/",
        "../kernel",
        "out/lib",
        "src/../main",
        "src/.repo",
        "a//b",
        "a/",
        "a\\b",
        "prebuilts/foo",
        "a/\u{202e}.c",
    ] {
        assert!(!Action::Build(bad.into()).valid(), "{bad}");
    }
    assert!(Action::Build("arch/arm64/boot/dts/rockchip".into()).valid());
    assert!(!Action::Fuzzy("".into()).valid());
    assert!(
        !Action::Definition {
            file: "src/a.c".into(),
            symbol: "run".into(),
            doc: Some(Document {
                text: "a".repeat(MAX_TEXT + 1),
                row: 0,
                col: 0
            })
        }
        .valid()
    );
    assert!(serde_json::from_str::<Request>(r#"{"version":1,"id":4,"scope":{"login":"/home/user","root":"/home/user/project","paths":{"clangd":"","ctags":"","jdtls":"","java_home":""}},"action":"Probe","host":"attacker"}"#).is_err());
}

#[test]
fn picker_only_accepts_bounded_relative_source_locations() {
    let query = Action::Outline("drivers/usb.c".into());
    let reply = |src, path: &str, line, n| {
        ResultSet::Matches(Matches {
            source: src,
            note: String::new(),
            items: vec![
                Symbol {
                    path: path.into(),
                    line,
                    name: "probe".into(),
                    signature: "(void)".into()
                };
                n
            ],
        })
    };
    let good = reply(Provider::Ctags, "drivers/usb.c", 120, 1);
    assert!(valid_reply(&query, &good));
    for bad in [
        reply(Provider::Jdtls, "drivers/usb.c", 120, 1),
        reply(Provider::Ctags, "drivers/other.c", 11, 1),
        reply(Provider::Ctags, "drivers/usb.c", 0, 1),
        reply(Provider::Ctags, "drivers/usb.c", 1, 101),
    ] {
        assert!(!valid_reply(&query, &bad));
    }
    for bad in ["/etc/passwd", "x/../etc", "a/\u{1b}x", "secret/.git/config"] {
        assert!(!valid_reply(
            &Action::Fuzzy("a".into()),
            &reply(Provider::Ctags, bad, 1, 1)
        ));
    }
    assert!(!valid_reply(
        &Action::Definition {
            file: "drivers/usb.c".into(),
            symbol: "other".into(),
            doc: None
        },
        &good
    ));
}
