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

fn main() {
    if let Some(mode) = env::args().nth(1).and_then(|a| a.parse::<u8>().ok()) {
        return server(mode);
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
