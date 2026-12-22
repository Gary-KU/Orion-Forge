use super::*;
use crate::git::{Query, Reply};

#[test]
fn git_rpc_pins_read_only_action_and_physical_scope() {
    let mut req = Request {
        version: VERSION,
        id: 1,
        scope: Scope {
            root: "/home/user/repo".into(),
            login: "/home/user".into(),
            paths: Paths::default(),
        },
        action: Action::Git(Query::Status),
    };
    let mut binding = None;
    assert!(req.bind(&mut binding));
    req.action = Action::Git(Query::Log {
        reference: None,
        path: None,
        skip: 0,
        limit: 10,
    });
    assert!(req.bind(&mut binding));
    assert!(valid_reply(
        &req.action,
        &ResultSet::Git(Reply::Log(vec![]))
    ));
    assert!(!valid_reply(
        &req.action,
        &ResultSet::Git(Reply::Diff("other".into()))
    ));
    assert!(!valid_reply(&req.action, &ResultSet::Built("done".into())));
    req.scope.root.push_str("/other");
    assert!(!req.bind(&mut binding));
    req.scope.root = "/home/user/repo".into();
    req.scope.login = "/home/other".into();
    assert!(!req.bind(&mut binding));
    req.scope.login = "/home/user".into();
    for action in [Action::Probe, Action::Build("drivers".into())] {
        req.action = action;
        assert!(!req.bind(&mut binding));
    }
}

#[test]
fn git_rpc_rejects_options_tools_legacy_version_and_traversal_before_execution() {
    let mut req = Request {
        version: VERSION - 1,
        id: 2,
        scope: Scope {
            root: "/home/user/repo".into(),
            login: "/home/user".into(),
            paths: Paths::default(),
        },
        action: Action::Git(Query::Status),
    };
    let reject = |r: &Request| {
        assert_eq!(
            Server::default()
                .run(r, || panic!("should not reach Git"))
                .unwrap_err(),
            INVALID
        );
    };
    reject(&req);
    req.version = VERSION;
    req.scope.paths.clangd = "/usr/bin/clangd".into();
    reject(&req);
    req.scope.paths = Paths::default();
    for action in [
        Query::Diff {
            sha: None,
            path: "../outside".into(),
        },
        Query::Log {
            reference: Some("--output=out".into()),
            path: None,
            skip: 0,
            limit: 1,
        },
        Query::Detail { sha: "HEAD".into() },
    ] {
        req.action = Action::Git(action);
        reject(&req);
    }
    for raw in [
        r#"{"Git":{"Diff":{"path":"a.c","host":"other"}}}"#,
        r#"{"Git":{"Log":{"limit":1,"skip":0,"args":["--exec"]}}}"#,
        r#"{"Git":"Clean"}"#,
    ] {
        assert!(serde_json::from_str::<Action>(raw).is_err());
    }
}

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

#[test]
fn git_at_keeps_rpc_bound_to_cwd_ancestor_and_expected_repository() {
    let at = |cwd: &str, expected: Option<&str>| Action::GitAt {
        query: Query::Log {
            reference: None,
            path: None,
            skip: 0,
            limit: 30,
        },
        target: crate::git::Target {
            cwd: cwd.into(),
            expected: expected.map(str::to_owned),
            tracked_only: true,
        },
    };
    let reply = |dir: &str| ResultSet::GitAt {
        repo: dir.into(),
        reply: Reply::Log(vec![]),
    };
    let action = at("kernel/drivers", Some("kernel"));
    assert!(action.valid() && action.git_only());
    assert!(valid_reply(&action, &reply("kernel")));
    for dir in ["", "ker", "kernel/drivers", "kernel2", "../kernel", "/etc"] {
        assert!(!valid_reply(&action, &reply(dir)));
    }
    assert!(!at("a/../b", None).valid());
    assert!(!at("kernel2", Some("kernel")).valid());
}
