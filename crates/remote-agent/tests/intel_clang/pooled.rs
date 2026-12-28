//! A real stdio child for each pool slot. A monotonically increasing
//! definition line number proves process reuse without inspecting PIDs.
use super::*;
use forge_remote_agent::intel::pool::Pool;
use std::time::{Duration, Instant};

pub(super) fn dispatch() -> bool {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let java = args.iter().any(|s| s == "-data");
    if !java && !args.iter().any(|s| s == "--limit-results=50") {
        return false;
    }
    let tmp = PathBuf::from(env::var_os("HOME").unwrap());
    assert_eq!(
        tmp.canonicalize().unwrap(),
        env::current_dir().unwrap().canonicalize().unwrap()
    );
    assert_eq!(env::var_os("TMPDIR").unwrap(), tmp.as_os_str());
    if java {
        assert!(env::var_os("JAVA_HOME").is_some());
        assert!(
            args.iter()
                .any(|s| s == "--jvm-arg=-Djava.import.generatesMetadataFilesAtProjectRoot=false")
        );
        assert!(args.iter().any(|s| Path::new(s) == tmp.join("workspace")));
        fs::write(tmp.join("private"), "OK").unwrap();
    } else {
        for flag in [
            "--enable-config=false",
            "--clang-tidy=false",
            "--header-insertion=never",
            "--limit-results=50",
            "--pch-storage=disk",
        ] {
            assert!(args.iter().any(|arg| arg == flag));
        }
        let db = fs::read_to_string(tmp.join("compile_commands.json")).unwrap();
        let record: Value = serde_json::from_str(&db).unwrap();
        assert_eq!(record.as_array().unwrap().len(), 2);
        assert!(db.contains("a.c") && db.contains("b.c"));
        assert!(!db.contains("BLOCKED"));
        assert!(db.contains("-DBOARD=3566") || db.contains("-fsyntax-only"));
    }
    let mut root = PathBuf::new();
    let mut open = None;
    let mut count = 0;
    let mut overlays = 0;
    let mut wait = false;
    loop {
        let Ok(raw) = read_frame(&mut io::stdin().lock()) else {
            return true;
        };
        let m: Value = serde_json::from_slice(&raw).unwrap();
        let p = &m["params"];
        let result = match m["method"].as_str().unwrap() {
            "initialize" => {
                root = url::Url::parse(p["rootUri"].as_str().unwrap())
                    .unwrap()
                    .to_file_path()
                    .unwrap();
                assert!(!tmp.starts_with(&root));
                if java {
                    assert_eq!(
                        p["initializationOptions"]["settings"]["java"]["autobuild"]["enabled"],
                        false
                    );
                    #[cfg(target_os = "linux")]
                    assert!(fs::write(root.join("must-not-write"), "denied").is_err());
                }
                json!({"capabilities":{"positionEncoding":"utf-16"}})
            }
            "initialized" => continue,
            "workspace/didChangeConfiguration" => {
                let changes = p["settings"]["compilationDatabaseChanges"]
                    .as_object()
                    .unwrap();
                let args = &changes[root.join("b.c").to_str().unwrap()]["compilationCommand"];
                assert!(!args.to_string().contains("BLOCKED"));
                assert!(args.as_array().unwrap().contains(&json!("-DBOARD=3566")));
                overlays += 1;
                continue;
            }
            "textDocument/didOpen" => {
                assert!(open.is_none());
                open = Some(p["textDocument"]["uri"].clone());
                wait = p["textDocument"]["text"].as_str().unwrap().contains("wait");
                continue;
            }
            "textDocument/didClose" => {
                assert_eq!(open.take().unwrap(), p["textDocument"]["uri"]);
                continue;
            }
            "textDocument/definition" => {
                assert_eq!(open.as_ref().unwrap(), &p["textDocument"]["uri"]);
                assert_eq!(p["position"], json!({"line":0,"character":5}));
                if wait {
                    std::thread::sleep(Duration::from_secs(10));
                }
                if !java && count == 2 {
                    assert_eq!(overlays, 1);
                }
                let range = json!({"start":{"line":count,"character":0},"end":{"line":count,"character":5}});
                let target = root.join(if java {
                    "Board.java"
                } else {
                    "inc/driver file.h"
                });
                let uri = url::Url::from_file_path(target).unwrap().to_string();
                count += 1;
                json!([{"targetUri":uri,"targetSelectionRange":range}])
            }
            other => panic!("unexpected {other}"),
        };
        let answer = json!({"jsonrpc":"2.0","id":m["id"],"result":result});
        write_frame(
            &mut io::stdout().lock(),
            &serde_json::to_vec(&answer).unwrap(),
        )
        .unwrap();
    }
}

pub(super) fn run() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    #[cfg(windows)]
    let home = PathBuf::from(home.to_str().unwrap().trim_start_matches(r"\\?\"));
    let root = home.join("driver test");
    fs::create_dir_all(root.join("inc")).unwrap();
    let server = env::current_exe().unwrap();
    let java = home.join("jdk");
    fs::create_dir_all(java.join("bin")).unwrap();
    fs::write(
        java.join("bin")
            .join(if cfg!(windows) { "java.exe" } else { "java" }),
        "mock",
    )
    .unwrap();
    let text = "🙂 board();";
    for file in ["a.c", "b.c", "Device.java", "Android.bp"] {
        fs::write(root.join(file), text).unwrap();
    }
    for file in ["inc/driver file.h", "Board.java"] {
        fs::write(root.join(file), "board\nboard\nboard\nboard\n").unwrap();
    }
    let mut pool = Pool::default();
    let query =
        |p: &mut Pool, file, jdk| p.definition(&root, file, &server, jdk, text, 0, 4, || false);
    // Without compile_commands.json, clangd falls back to synthesized module flags and succeeds.
    let synth = query(&mut pool, "a.c", None).unwrap();
    assert_eq!(synth.len(), 1);
    assert_eq!(synth[0].path, "inc/driver file.h");
    assert_eq!(synth[0].line, 1);
    let err = query(&mut pool, "Device.java", Some(java.as_path())).unwrap_err();
    assert!(err.contains(".classpath") && err.contains("Android.bp"));
    let rows = ["a.c", "b.c"].map(|file| {
        json!({"directory":root,"file":file,
        "arguments":["tool","-DBOARD=3566","-Xclang","BLOCKED",file]})
    });
    let db = root.join("compile_commands.json");
    fs::write(&db, serde_json::to_vec(&rows).unwrap()).unwrap();
    for (i, file) in ["a.c", "a.c", "b.c"].iter().enumerate() {
        let symbols = query(&mut pool, file, None).unwrap();
        assert_eq!(symbols.len(), 1);
        let sym = &symbols[0];
        assert_eq!(sym.path, "inc/driver file.h");
        assert_eq!(sym.line, i as u32 + 1);
        assert_eq!(sym.name, "board");
    }
    fs::write(root.join(".classpath"), "<classpath/>").unwrap();
    match query(&mut pool, "Device.java", Some(&java)) {
        Ok(symbols) => {
            assert_eq!(symbols[0].path, "Board.java");
            assert_eq!(symbols[0].line, 1);
            assert_eq!(
                query(&mut pool, "Device.java", Some(&java)).unwrap()[0].line,
                2
            );
            println!("jdtls pooled stdio mock OK");
        }
        #[cfg(target_os = "linux")]
        Err(msg) if msg.contains("Landlock ABI") => {
            println!("jdtls isolation unavailable, verified refusal: {msg}");
        }
        Err(e) => panic!("{e}"),
    }
    assert_eq!(query(&mut pool, "a.c", None).unwrap()[0].line, 4);
    let start = Instant::now();
    let result = pool.definition(&root, "a.c", &server, None, "🙂 wait();", 0, 4, || {
        start.elapsed() >= Duration::from_millis(80)
    });
    assert!(result.unwrap_err().contains("取消"));
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(query(&mut pool, "a.c", None).unwrap()[0].line, 1);
    fs::write(&db, serde_json::to_vec_pretty(&rows).unwrap()).unwrap();
    assert_eq!(query(&mut pool, "a.c", None).unwrap()[0].line, 1);
    assert!(
        pool.definition(
            &root,
            "a.c",
            &server,
            None,
            "PRIVATE KEY-----",
            0,
            0,
            || false
        )
        .is_err()
    );
    drop(pool);
    assert!(!root.join("must-not-write").exists());
    assert!(!root.join(".cache").exists());
    println!("clangd pooled stdio reuse, overlay, cancellation, reset OK");
}
