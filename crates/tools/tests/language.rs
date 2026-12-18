use forge_tools::{
    lsp::{LspClient, Position},
    transport::{read_frame, write_frame},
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

fn main() {
    if let Some(mode) = env::args().nth(1).and_then(|a| a.parse::<u8>().ok()) {
        return server(mode);
    }
    #[cfg(windows)]
    match env::args().nth(1).as_deref() {
        Some("--stdio") => return css_server(),
        Some("--css-client") => return css_client(),
        _ => {
            let exe = env::current_exe().unwrap();
            let status = Command::new(&exe)
                .arg("--css-client")
                .env("FORGETERM_CSS_SERVER", &exe)
                .status()
                .unwrap();
            assert!(status.success());
            println!(
                "CSS session reuse, snapshot URI isolation, reset and protocol recovery passed"
            );
        }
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
