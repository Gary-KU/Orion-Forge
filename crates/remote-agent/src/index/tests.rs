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
fn bundled_navigation_requires_the_actual_document_language() {
    for f in ["App.java", "driver.C", "hal.hpp"] {
        assert!(super::supports_navigation(f));
    }
    for f in ["Test.kt", "build.kts", "boot.S", "Makefile"] {
        assert!(!super::supports_navigation(f));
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

#[test]
fn alternating_git_and_index_queries_preserve_both_warm_pipes() {
    use std::io::BufRead;
    let mut client = Client::default();
    let scope = Scope {
        login: "/home/user".into(),
        root: "/home/user/repo".into(),
        paths: Paths::default(),
    };
    let spawns = std::cell::Cell::new(0usize);
    let make_child = || {
        spawns.set(spawns.get() + 1);
        let (mut client_read, mut server_write) = io::pipe().unwrap();
        let (mut server_read, mut client_write) = io::pipe().unwrap();
        let (tx, outgoing) = mpsc::sync_channel::<Vec<u8>>(8);
        let (incoming, rx) = mpsc::sync_channel::<io::Result<Vec<u8>>>(8);
        std::thread::spawn(move || {
            for frame in outgoing {
                if write_frame(&mut client_write, &frame).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            loop {
                let res = read_frame(&mut client_read);
                let done = res.is_err();
                if incoming.send(res).is_err() || done {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut input = io::BufReader::new(&mut server_read);
            let mut binding = None;
            while input.fill_buf().is_ok_and(|b| !b.is_empty()) {
                let raw = read_frame(&mut input).unwrap();
                let req: Request = serde_json::from_slice(&raw).unwrap();
                assert!(req.bind(&mut binding));
                let result = match req.action {
                    Action::Git(Query::Log { .. }) => Ok(ResultSet::Git(Reply::Log(vec![]))),
                    Action::Fuzzy(_) => Ok(ResultSet::Matches(Matches {
                        source: Provider::Ctags,
                        note: String::new(),
                        items: vec![],
                    })),
                    _ => Err("unexpected helper action".into()),
                };
                let resp = Response {
                    version: VERSION,
                    id: req.id,
                    result,
                };
                if write_frame(&mut server_write, &serde_json::to_vec(&resp).unwrap()).is_err() {
                    break;
                }
            }
        });
        Ok(Wire {
            inner: TestWire::Pipe(tx, rx),
        })
    };
    for _ in 0..4 {
        let res = client
            .request_scoped(
                "dev@113",
                scope.clone(),
                Action::Fuzzy("drm".into()),
                || false,
                make_child,
            )
            .unwrap();
        assert!(matches!(res, ResultSet::Matches(_)));

        let git_res = client
            .request_scoped(
                "dev@113",
                scope.clone(),
                Action::Git(Query::Log {
                    reference: None,
                    path: None,
                    skip: 0,
                    limit: 20,
                }),
                || false,
                make_child,
            )
            .unwrap();
        assert!(matches!(git_res, ResultSet::Git(Reply::Log(_))));
    }
    // 4 index queries + 4 Git queries must spawn only 1 index pipe + 1 Git pipe.
    assert_eq!(spawns.get(), 2);

    // Changing root on the index slot resets only that slot.
    let mut other_scope = scope.clone();
    other_scope.root = "/home/user/repo2".into();
    client
        .request_scoped(
            "dev@113",
            other_scope,
            Action::Fuzzy("vop".into()),
            || false,
            make_child,
        )
        .unwrap();
    assert_eq!(spawns.get(), 3);

    // The Git pipe for the original repo is still warm and unharmed!
    client
        .request_scoped(
            "dev@113",
            scope,
            Action::Git(Query::Log {
                reference: None,
                path: None,
                skip: 0,
                limit: 10,
            }),
            || false,
            make_child,
        )
        .unwrap();
    assert_eq!(spawns.get(), 3);
}
