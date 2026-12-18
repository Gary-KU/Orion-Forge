//! This test binary is its own independent stdio adapter when spawned with --mock.
#[path = "protocol/debugger.rs"]
mod debugger;
use forge_tools::{
    DapClient, Message,
    transport::{read_frame, write_frame},
};
use serde_json::{Value, json};
use std::{env, io, process::Command, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(5);

fn receive() -> Value {
    serde_json::from_slice(&read_frame(&mut io::stdin().lock()).unwrap()).unwrap()
}

fn send(packet: Value) {
    write_frame(
        &mut io::stdout().lock(),
        &serde_json::to_vec(&packet).unwrap(),
    )
    .unwrap();
}

fn reply(seq: u64, request: &Value) {
    send(
        json!({"type":"response","seq":seq,"command":request["command"],
        "request_seq":request["seq"],"success":true,"body":{}}),
    );
}

fn mock() {
    let init = receive();
    assert_eq!(init["command"], "initialize");
    assert_eq!(init["seq"], 1);
    reply(1, &init);
    let launch = receive();
    assert_eq!(launch["command"], "launch");
    send(json!({"type":"event","seq":2,"event":"initialized"}));
    let points = receive();
    assert_eq!(points["command"], "setBreakpoints");
    assert_eq!(points["arguments"]["breakpoints"][0]["line"], 12);
    reply(3, &points);
    let done = receive();
    assert_eq!(done["command"], "configurationDone");
    reply(4, &done);
    reply(5, &launch);
    send(json!({"type":"request","seq":6,"command":"runInTerminal","arguments":{}}));
    let rejected = receive();
    assert_eq!(rejected["request_seq"], 6);
    assert_eq!(rejected["success"], false);
    send(json!({"type":"event","seq":7,"event":"stopped","body":{"threadId":4}}));
    let resume = receive();
    assert_eq!(resume["command"], "continue");
    assert_eq!(resume["arguments"]["threadId"], 4);
    reply(8, &resume);
    let stop = receive();
    assert_eq!(stop["command"], "disconnect");
    assert_eq!(stop["arguments"]["terminateDebuggee"], true);
    reply(9, &stop);
}

fn ok(client: &mut DapClient, expected: u64) {
    assert!(matches!(client.recv(TIMEOUT).unwrap(),
        Message::Response {request_seq,success:true,..} if request_seq == expected));
}

fn main() {
    let exe = env::current_exe().unwrap();
    match env::args().nth(1).as_deref() {
        Some("--repl-mode") => return debugger::adapter(),
        Some("--mock") => return mock(),
        Some("--stall") => return std::thread::sleep(Duration::from_secs(30)),
        _ => {}
    }
    let mut client = DapClient::spawn(Command::new(&exe).arg("--mock")).unwrap();
    let init = client.initialize("mock").unwrap();
    ok(&mut client, init);
    let launch = client.launch(json!({"program":"mock"})).unwrap();
    assert!(
        matches!(client.recv(TIMEOUT).unwrap(), Message::Event{event,..} if event=="initialized")
    );
    assert!(client.set_breakpoints("sample.c", &[0]).is_err());
    let bp = client.set_breakpoints("sample.c", &[12]).unwrap();
    ok(&mut client, bp);
    let done = client.configuration_done().unwrap();
    ok(&mut client, done);
    ok(&mut client, launch);
    assert!(matches!(
        client.recv(TIMEOUT).unwrap(),
        Message::UnsupportedRequest { .. }
    ));
    assert!(
        matches!(client.recv(TIMEOUT).unwrap(), Message::Event{event,body} if event=="stopped" && body["threadId"]==4)
    );
    let resume = client.continue_thread(4).unwrap();
    ok(&mut client, resume);
    client.stop(TIMEOUT).unwrap();
    let stalled = DapClient::spawn(Command::new(&exe).arg("--stall")).unwrap();
    assert_eq!(
        stalled.stop(Duration::from_millis(100)).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    println!("DAP process roundtrip and timeout cleanup passed");
    debugger::check();
}
