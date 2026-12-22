//! Executed twice: Cargo starts the test, the real agent starts this same
//! binary as a deterministic stdio language server. No network or shell.
#[path = "intel_clang/pooled.rs"]
mod pooled;
use forge_remote_agent::intel::{ClangdState, Feature, Reply, query_checked};
use forge_tools::transport::{read_frame, write_frame};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

const DEFINITION: &str =
    "/*🙂*/ int board(void) { return 7; }\r\n/*🙂*/ int run(void) { return board(); }";
const COMPLETION: &str = "int rk3566;\r\n/*🙂*/ int read_reg(void) { return 1-rk3";

fn mock(dir: &Path) {
    let flags = env::args().skip(1).collect::<Vec<_>>();
    assert!(flags.iter().all(|s| !s.contains("query-driver")));
    for flag in [
        "--enable-config=false",
        "--background-index=false",
        "--clang-tidy=false",
    ] {
        assert!(flags.iter().any(|s| s == flag));
    }
    assert!(env::var_os("FORGETERM_MOCK_SECRET").is_none());
    let db = fs::read(dir.join("compile_commands.json")).unwrap();
    let db: Value = serde_json::from_slice(&db).unwrap();
    assert_eq!(db.as_array().unwrap().len(), 1);
    let args = db[0]["arguments"].as_array().unwrap();
    assert_eq!(args[0], "clang");
    assert!(args.contains(&json!("-DBOARD=3566")));
    assert!(args.contains(&json!("-I")));
    assert!(args.contains(&json!("-std=gnu11")));
    assert!(!db.to_string().contains("BLOCKED"));
    let path = PathBuf::from(db[0]["file"].as_str().unwrap());
    let uri = url::Url::from_file_path(&path).unwrap().to_string();
    let mut source = String::new();
    loop {
        let raw = read_frame(&mut io::stdin().lock()).unwrap();
        let msg: Value = serde_json::from_slice(&raw).unwrap();
        let params = &msg["params"];
        let result = match msg["method"].as_str().unwrap() {
            "initialize" => {
                assert_eq!(
                    params["capabilities"]["general"]["positionEncodings"],
                    json!(["utf-16"])
                );
                json!({"capabilities":{"positionEncoding":"utf-16"}})
            }
            "initialized" | "textDocument/didClose" => continue,
            "textDocument/didOpen" => {
                assert_eq!(params["textDocument"]["uri"], uri);
                source = params["textDocument"]["text"].as_str().unwrap().into();
                continue;
            }
            "textDocument/definition" => {
                assert_eq!(source, DEFINITION);
                assert_eq!(params["position"]["line"], 1);
                assert_eq!(
                    params["position"]["character"],
                    "/*🙂*/ int run(void) { return bo".encode_utf16().count()
                );
                let range =
                    json!({"start":{"line":0,"character":11},"end":{"line":0,"character":16}});
                json!([{"targetUri":uri,"targetSelectionRange":range}])
            }
            "textDocument/completion" => {
                assert_eq!(source, COMPLETION);
                json!({"items":[{"label":" rk3566(int)","filterText":"rk3566",
                    "command":{"command":"BLOCKED"},"textEdit":{"newText":"BLOCKED"}},
                    {"label":"rk3566"},{"label":"rk3$1"},{"label":"unrelated"}]})
            }
            "shutdown" => Value::Null,
            "exit" => return,
            method => panic!("Unexpected method {method}"),
        };
        let answer = json!({"jsonrpc":"2.0","id":msg["id"],"result":result});
        write_frame(
            &mut io::stdout().lock(),
            &serde_json::to_vec(&answer).unwrap(),
        )
        .unwrap();
    }
}

fn main() {
    if pooled::dispatch() {
        return;
    }
    if let Some(dir) =
        env::args().find_map(|s| s.strip_prefix("--compile-commands-dir=").map(PathBuf::from))
    {
        return mock(&dir);
    }
    pooled::run();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    #[cfg(windows)]
    let home = PathBuf::from(home.to_str().unwrap().trim_start_matches(r"\\?\"));
    let root = home.join("kernel 6");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("inc")).unwrap();
    let server = env::current_exe().unwrap();
    let make = |exe: &Path| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_forge-remote-agent"));
        child
            .current_dir(&home)
            .arg("--intel-stdio")
            .env("FORGETERM_CLANGD", exe)
            .env("FORGETERM_CLANGD_ROOT", &root)
            .env("FORGETERM_MOCK_SECRET", "unset in server");
        child
    };
    let file = "./kernel 6/board.c";
    fs::write(root.join("board.c"), "// disk snapshot differs").unwrap();
    let query = |child| {
        query_checked(
            child,
            file,
            DEFINITION,
            1,
            "/*🙂*/ int run(void) { return bo".chars().count(),
            Feature::Definition,
            || false,
        )
    };
    let mut no_server = make(&server);
    no_server.env_remove("FORGETERM_CLANGD");
    assert_eq!(
        query(no_server).unwrap_err().clangd,
        Some(ClangdState::ServerMissing)
    );
    let mut no_root = make(&server);
    no_root.env("FORGETERM_CLANGD_ROOT", &home);
    assert_eq!(
        query(no_root).unwrap_err().clangd,
        Some(ClangdState::RootMissing)
    );
    assert_eq!(
        query(make(&server)).unwrap_err().clangd,
        Some(ClangdState::DatabaseMissing)
    );
    let db = root.join("compile_commands.json");
    fs::write(&db, "[]").unwrap();
    assert_eq!(
        query(make(&server)).unwrap_err().clangd,
        Some(ClangdState::NoEntry)
    );
    let record = json!([{"directory":root,"file":"board.c",
        "command":"BLOCKED-driver -DBOARD=3566 -I inc -std=gnu11 -Xclang -load -Xclang BLOCKED-plugin @BLOCKED -fplugin=BLOCKED -c board.c"}]);
    fs::write(&db, record.to_string()).unwrap();
    assert_eq!(query(make(&server)).unwrap(), Reply::Definition(0, 11));
    let names = query_checked(
        make(&server),
        file,
        COMPLETION,
        1,
        COMPLETION.split('\n').nth(1).unwrap().chars().count(),
        Feature::Completion,
        || false,
    )
    .unwrap();
    assert_eq!(names, Reply::Completions(vec!["rk3566".into()]));
    assert_eq!(fs::read_to_string(&db).unwrap(), record.to_string());
    assert_eq!(
        fs::read_to_string(root.join("board.c")).unwrap(),
        "// disk snapshot differs"
    );
    println!(
        "clangd stdio mock: configuration errors, sanitized database, unsaved snapshot, UTF-16 definition and plain completion passed"
    );
    if let Some(exe) = env::var_os("FORGETERM_TEST_CLANGD") {
        assert_eq!(
            query(make(Path::new(&exe))).unwrap(),
            Reply::Definition(0, 11)
        );
        println!("clangd installed: UTF-16 definition passed");
    }
}
