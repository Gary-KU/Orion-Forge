use forge_tools::{
    lsp::{LspClient, Position},
    transport::{read_frame, write_frame},
    workspace::{Feature, Location, Session},
};
use serde_json::{Value, json};
use std::{env, io, process::Command, sync::mpsc::channel, time::Duration};

fn receive() -> Value {
    serde_json::from_slice(&read_frame(&mut io::stdin().lock()).unwrap()).unwrap()
}
fn expect(method: &str) -> Value {
    let packet = receive();
    assert_eq!(packet["method"], method);
    assert_eq!(packet["jsonrpc"], "2.0");
    packet
}
fn send(packet: Value) {
    write_frame(
        &mut io::stdout().lock(),
        &serde_json::to_vec(&packet).unwrap(),
    )
    .unwrap();
}
fn server(mode: u8) {
    let init = expect("initialize");
    assert_eq!(
        init["params"]["capabilities"]["general"]["positionEncodings"][0],
        "utf-16"
    );
    let sync = if mode == 1 {
        json!(1)
    } else {
        json!({"openClose":true,"change":2})
    };
    send(
        json!({"jsonrpc":"2.0","id":init["id"],"result":{"capabilities":{"textDocumentSync":sync}}}),
    );
    expect("initialized");
    let open = expect("textDocument/didOpen");
    assert_eq!(open["params"]["textDocument"]["version"], 1);
    let change = expect("textDocument/didChange");
    assert_eq!(change["params"]["textDocument"]["version"], 2);
    let update = &change["params"]["contentChanges"][0];
    assert_eq!(update["text"], "🙂text");
    if mode == 1 {
        assert!(update.get("range").is_none());
    } else {
        assert_eq!(update["range"]["end"], json!({"line":1,"character":3}));
    }
    let completion = expect("textDocument/completion");
    assert_eq!(completion["params"]["position"]["character"], 2);
    send(json!({"jsonrpc":"2.0","method":"window/logMessage","params":{"message":"ok","type":3}}));
    send(json!({"jsonrpc":"2.0","id":"reverse","method":"workspace/applyEdit","params":{}}));
    let declined = receive();
    assert_eq!(declined["id"], "reverse");
    assert_eq!(declined["error"]["code"], -32601);
    send(json!({"jsonrpc":"2.0","id":completion["id"],"result":[{"label":"text"}]}));
    let definition = expect("textDocument/definition");
    send(json!({"jsonrpc":"2.0","id":definition["id"],"result":null}));
    expect("textDocument/didClose");
    let shutdown = expect("shutdown");
    send(json!({"jsonrpc":"2.0","id":shutdown["id"],"result":null}));
    expect("exit");
}

// Simulate the same desktop --stdio executable that the application launches.
// The parent process passes the server path only to the isolated client fixture.
#[cfg(windows)]
fn css_server() {
    let init = expect("initialize");
    assert!(init["params"]["rootUri"].is_null());
    send(json!({"jsonrpc":"2.0","id":init["id"],"result":{"capabilities":{"textDocumentSync":1}}}));
    expect("initialized");
    let mut previous = Value::Null;
    loop {
        let open = receive();
        if open["method"] == "shutdown" {
            send(json!({"jsonrpc":"2.0","id":open["id"],"result":null}));
            expect("exit");
            return;
        }
        assert_eq!(open["method"], "textDocument/didOpen");
        let doc = &open["params"]["textDocument"];
        let uri = &doc["uri"];
        let name = uri.as_str().unwrap();
        assert!(name.starts_with("untitled:forgeterm-") && name.ends_with(".css"));
        assert!(!name.contains("private"));
        assert_ne!(uri, &previous);
        let request = receive();
        assert_eq!(&request["params"]["textDocument"]["uri"], uri);
        let result = match doc["text"].as_str().unwrap() {
            "bad-id" => {
                send(json!({"jsonrpc":"2.0","id":999,"result":[]}));
                return;
            }
            "def" => {
                assert_eq!(request["method"], "textDocument/definition");
                assert!(!previous.is_null());
                let range =
                    json!({"start":{"line":0,"character":1},"end":{"line":0,"character":2}});
                json!([{"uri":previous, "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}},
                    {"uri":uri,"range":range}])
            }
            _ => {
                assert_eq!(request["method"], "textDocument/completion");
                let label = if previous.is_null() { "cold" } else { "warm" };
                json!([{"label":label}])
            }
        };
        send(json!({"jsonrpc":"2.0","id":request["id"],"result":result}));
        assert_eq!(
            &expect("textDocument/didClose")["params"]["textDocument"]["uri"],
            uri
        );
        previous = uri.clone();
    }
}

#[cfg(windows)]
fn css_client() {
    use forge_tools::desktop::CssSession;
    use std::path::Path;
    let path = Path::new("private.css");
    let mut session = CssSession::default();
    assert_eq!(session.complete(path, "", 0, 0).unwrap(), ["cold"]);
    assert_eq!(session.complete(path, "", 0, 0).unwrap(), ["warm"]);
    assert_eq!(
        session.definition(path, "def", 0, 0).unwrap(),
        (path.into(), 0, 1)
    );
    session.reset();
    assert_eq!(session.complete(path, "", 0, 0).unwrap(), ["cold"]);
    assert!(session.complete(path, "bad-id", 0, 0).is_err());
    assert_eq!(session.complete(path, "", 0, 0).unwrap(), ["cold"]);
    session.reset();
}

fn workspace_server() {
    let init = expect("initialize");
    let root = &init["params"]["rootUri"];
    assert_eq!(init["params"]["workspaceFolders"][0]["uri"], *root);
    assert_eq!(
        init["params"]["capabilities"]["workspace"]["configuration"],
        true
    );
    send(json!({"jsonrpc":"2.0","id":init["id"],"result":{"capabilities":{"textDocumentSync":2}}}));
    expect("initialized");
    let open = expect("textDocument/didOpen");
    let uri = &open["params"]["textDocument"]["uri"];
    assert_eq!(open["params"]["textDocument"]["languageId"], "cpp");
    let definition = expect("textDocument/definition");
    assert_eq!(
        definition["params"]["position"],
        json!({"line":1,"character":3})
    );
    #[cfg(windows)]
    if open["params"]["textDocument"]["text"] == "job\n🙂x" {
        use std::process::Stdio;
        let mut leaf = Command::new(env::current_exe().unwrap())
            .arg("--leaf")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let point = json!({"line":0,"character":leaf.id()});
        send(json!({"jsonrpc":"2.0","id":definition["id"],"result":
            {"uri":uri,"range":{"start":point,"end":point}}}));
        expect("textDocument/definition");
        // A mismatched reply forces the client to drop the transport without shutdown.
        send(json!({"jsonrpc":"2.0","id":999,"result":[]}));
        let _ = leaf.wait();
        return;
    }
    if open["params"]["textDocument"]["text"] == "bad\n🙂x" {
        send(json!({"jsonrpc":"2.0","id":999,"result":[]}));
        return;
    }
    send(
        json!({"jsonrpc":"2.0","id":"config","method":"workspace/configuration",
        "params":{"items":[{"section":"clangd"},{"section":"unknown"}]}}),
    );
    let reply = receive();
    assert_eq!(reply["id"], "config");
    assert_eq!(reply["result"], json!([null, null]));
    send(json!({"jsonrpc":"2.0","id":"root","method":"workspace/workspaceFolders","params":null}));
    assert_eq!(receive()["result"][0]["uri"], *root);
    send(json!({"jsonrpc":"2.0","id":"write","method":"workspace/executeCommand","params":{}}));
    assert_eq!(receive()["error"]["code"], -32601);
    let range = json!({"start":{"line":0,"character":4},"end":{"line":0,"character":7}});
    let target = format!("{}/def.hpp", root.as_str().unwrap());
    let link = json!({"targetUri":target, "targetRange":range,"targetSelectionRange":range});
    send(json!({"jsonrpc":"2.0","id":definition["id"],"result":[link, link]}));
    let change = expect("textDocument/didChange");
    assert_eq!(change["params"]["textDocument"]["version"], 2);
    assert_eq!(
        change["params"]["contentChanges"][0]["range"]["end"],
        json!({"line":1,"character":3})
    );
    let references = expect("textDocument/references");
    assert_eq!(references["params"]["context"]["includeDeclaration"], true);
    send(json!({"jsonrpc":"2.0","id":references["id"],"result":[
        {"uri":uri,"range":range}, {"uri":"https://example.invalid/file.cpp","range":range}
    ]}));
    let same = expect("textDocument/definition");
    send(json!({"jsonrpc":"2.0","id":same["id"],"result":null}));
    assert_eq!(
        expect("textDocument/didClose")["params"]["textDocument"]["uri"],
        *uri
    );
    assert_eq!(
        expect("textDocument/didOpen")["params"]["textDocument"]["uri"],
        target
    );
    let other = expect("textDocument/definition");
    send(json!({"jsonrpc":"2.0","id":other["id"],"result":{"uri":uri,"range":range}}));
    expect("textDocument/didClose");
    let shutdown = expect("shutdown");
    send(json!({"jsonrpc":"2.0","id":shutdown["id"],"result":null}));
    expect("exit");
}

fn workspace_client() {
    let mut session = Session::default();
    // The mock uses only in-memory snapshots and never opens the supplied paths.
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in ["src", "tests"] {
        let root = base.join(name);
        let path = root.join("main.cpp");
        let header = root.join("def.hpp");
        let here = Location {
            path: path.clone(),
            row: 0,
            utf16: 4,
        };
        if name == "src" {
            assert!(
                session
                    .query(&root, &path, "bad\n🙂x", 1, 2, Feature::Definition)
                    .is_err()
            );
        }
        assert_eq!(
            session
                .query(&root, &path, "int abc;\r\n🙂x", 1, 2, Feature::Definition)
                .unwrap(),
            [Location {
                path: header.clone(),
                row: 0,
                utf16: 4
            }]
        );
        assert_eq!(
            session
                .query(&root, &path, "int abc;", 0, 4, Feature::References)
                .unwrap(),
            std::slice::from_ref(&here)
        );
        assert!(
            session
                .query(&root, &path, "int abc;", 0, 4, Feature::Definition)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            session
                .query(&root, &header, "int abc;", 0, 4, Feature::Definition)
                .unwrap(),
            [here]
        );
    }
    session.reset();
    #[cfg(windows)]
    verify_job_cleanup(base);
}

#[cfg(windows)]
fn verify_job_cleanup(base: &std::path::Path) {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let root = base.join("src");
    let path = root.join("job.cpp");
    let mut session = Session::default();
    let mut query = || session.query(&root, &path, "job\n🙂x", 1, 2, Feature::Definition);
    let pid = query().unwrap()[0].utf16 as u32;
    // SAFETY: read-only synchronization access to the test leaf reported by our mock.
    let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    assert!(!raw.is_null());
    // SAFETY: the returned non-null handle has one owner, live through both waits.
    let leaf = unsafe { OwnedHandle::from_raw_handle(raw) };
    let wait = |ms| unsafe { WaitForSingleObject(leaf.as_raw_handle(), ms) };
    assert_eq!(wait(0), WAIT_TIMEOUT);
    assert!(query().is_err());
    assert_eq!(wait(3000), WAIT_OBJECT_0);
    println!("Windows LSP job reaped the test grandchild after a mismatched server reply");
}

fn main() {
    if let Some(mode) = env::args().nth(1).and_then(|a| a.parse::<u8>().ok()) {
        return server(mode);
    }
    match env::args().nth(1).as_deref() {
        Some("--enable-config=false") => return workspace_server(),
        Some("--workspace-client") => return workspace_client(),
        #[cfg(windows)]
        Some("--leaf") => return std::thread::sleep(Duration::from_secs(12)),
        #[cfg(windows)]
        Some("--stdio") => return css_server(),
        #[cfg(windows)]
        Some("--css-client") => return css_client(),
        _ => {
            let exe = env::current_exe().unwrap();
            assert!(
                Command::new(&exe)
                    .arg("--workspace-client")
                    .env("FORGETERM_CLANGD", &exe)
                    .status()
                    .unwrap()
                    .success()
            );
            println!(
                "Project LSP definition, references, snapshot sync, isolation and recovery passed"
            );
        }
    }
    #[cfg(windows)]
    {
        let exe = env::current_exe().unwrap();
        let status = Command::new(&exe)
            .arg("--css-client")
            .env("FORGETERM_CSS_SERVER", &exe)
            .status()
            .unwrap();
        assert!(status.success());
        println!("CSS session reuse, snapshot URI isolation, reset and protocol recovery passed");
    }
    for mode in [1, 2] {
        let (tx, rx) = channel();
        let mut client = LspClient::start(
            Command::new(env::current_exe().unwrap()).arg(mode.to_string()),
            None,
            Duration::from_secs(5),
            move |method, _| tx.send(method.to_owned()).unwrap(),
        )
        .unwrap();
        let uri = "file:///sample.rs";
        assert!(client.did_change(uri, "x").is_err());
        client.did_open(uri, "rust", "a\r\n🙂中").unwrap();
        assert!(client.did_open(uri, "rust", "duplicate").is_err());
        client.did_change(uri, "🙂text").unwrap();
        let position = Position::at("🙂text", 4).unwrap();
        assert_eq!(
            client.completion(uri, position).unwrap()[0]["label"],
            "text"
        );
        assert_eq!(rx.try_recv().unwrap(), "window/logMessage");
        assert!(client.definition(uri, position).unwrap().is_null());
        client.did_close(uri).unwrap();
        client.shutdown().unwrap();
    }
    println!("LSP process roundtrip passed for both full and incremental sync");
}
