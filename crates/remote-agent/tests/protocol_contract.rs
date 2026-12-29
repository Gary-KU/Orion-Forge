use forge_remote_agent::{
    index::{Action, ErrorCode, Matches, Provider, ResultSet, preferred, valid_reply},
    tags::Symbol,
};

fn def(file: &str, symbol: &str) -> Action {
    Action::Definition {
        file: file.into(),
        symbol: symbol.into(),
        doc: None,
    }
}

fn sym(path: &str, line: u32, name: &str, signature: &str) -> Symbol {
    Symbol {
        path: path.into(),
        line,
        name: name.into(),
        signature: signature.into(),
    }
}

fn reply_matches(
    source: Provider,
    note: &str,
    fallback: Option<ErrorCode>,
    items: Vec<Symbol>,
) -> ResultSet {
    ResultSet::Matches(Matches {
        source,
        note: note.into(),
        fallback,
        items,
    })
}

#[test]
fn preferred_routes_by_extension() {
    for (path, expected) in [
        ("src/main.c", Provider::Clangd),
        ("src/main.cpp", Provider::Clangd),
        ("include/api.h", Provider::Clangd),
        ("src/Main.java", Provider::Jdtls),
        ("src/Main.kt", Provider::Jdtls),
        ("scripts/run.py", Provider::Ctags),
        ("src/lib.rs", Provider::Ctags),
    ] {
        assert_eq!(preferred(path), expected, "path: {path}");
    }
}

#[test]
fn valid_reply_accepts_matching_provider_and_ctags_fallback() {
    let c_action = def("src/main.c", "init");
    let c_item = vec![sym("src/main.c", 10, "init", "int init(void)")];
    assert!(valid_reply(
        &c_action,
        &reply_matches(Provider::Clangd, "ok", None, c_item.clone()),
    ));
    assert!(valid_reply(
        &c_action,
        &reply_matches(
            Provider::Ctags,
            "fallback",
            Some(ErrorCode::DatabaseMissing),
            c_item,
        ),
    ));

    let java_action = def("src/Main.java", "run");
    let java_item = vec![sym("src/Main.java", 20, "run", "void run()")];
    assert!(valid_reply(
        &java_action,
        &reply_matches(Provider::Jdtls, "ok", None, java_item.clone()),
    ));
    assert!(valid_reply(
        &java_action,
        &reply_matches(
            Provider::Ctags,
            "fallback",
            Some(ErrorCode::AgentUnavailable),
            java_item,
        ),
    ));

    let rs_action = def("src/lib.rs", "entry");
    let rs_item = vec![sym("src/lib.rs", 3, "entry", "pub fn entry()")];
    assert!(valid_reply(
        &rs_action,
        &reply_matches(Provider::Ctags, "", None, rs_item),
    ));
}

#[test]
fn valid_reply_rejects_mismatched_provider() {
    let cases = [
        (
            def("src/main.c", "init"),
            Provider::Jdtls,
            sym("src/main.c", 10, "init", "int init(void)"),
        ),
        (
            def("src/Main.java", "run"),
            Provider::Clangd,
            sym("src/Main.java", 20, "run", "void run()"),
        ),
        (
            def("src/lib.rs", "entry"),
            Provider::Clangd,
            sym("src/lib.rs", 3, "entry", "pub fn entry()"),
        ),
        (
            def("src/lib.rs", "entry"),
            Provider::Jdtls,
            sym("src/lib.rs", 3, "entry", "pub fn entry()"),
        ),
    ];

    for (action, provider, item) in cases {
        assert!(!valid_reply(
            &action,
            &reply_matches(provider, "", None, vec![item]),
        ));
    }
}

#[test]
fn valid_reply_rejects_unsafe_paths() {
    let action = def("src/main.c", "init");
    for bad_path in ["../secret", "/etc/passwd"] {
        let reply = reply_matches(
            Provider::Clangd,
            "",
            None,
            vec![sym(bad_path, 1, "init", "int init(void)")],
        );
        assert!(!valid_reply(&action, &reply), "path: {bad_path}");
    }
}

#[test]
fn valid_reply_rejects_oversized_items() {
    let action = def("src/main.c", "init");
    let item = sym("src/main.c", 1, "init", "int init(void)");

    let ok_items = vec![item.clone(); 100];
    assert!(valid_reply(
        &action,
        &reply_matches(Provider::Clangd, "", None, ok_items),
    ));

    let too_many_items = vec![item; 101];
    assert!(!valid_reply(
        &action,
        &reply_matches(Provider::Clangd, "", None, too_many_items),
    ));
}

#[test]
fn valid_reply_rejects_control_chars_in_note_and_signature() {
    let action = def("src/main.c", "init");
    for bad in ["ok\nbad", "ok\rbad", "ok\0bad", "\x1b[31mred"] {
        let bad_note = reply_matches(
            Provider::Clangd,
            bad,
            None,
            vec![sym("src/main.c", 1, "init", "int init(void)")],
        );
        assert!(!valid_reply(&action, &bad_note), "note: {bad:?}");

        let bad_sig = reply_matches(
            Provider::Clangd,
            "ok",
            None,
            vec![sym("src/main.c", 1, "init", bad)],
        );
        assert!(!valid_reply(&action, &bad_sig), "signature: {bad:?}");
    }
}
