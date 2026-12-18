//! End-to-end checks for the worker state machine over an actual child pipe.
//! The child only emulates messages. It never executes the example program.
use super::{receive, send};
use forge_tools::debug::{Launch, Outcome, Session};
use serde_json::{Value, json};
use std::{
    env,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn expect(command: &str) -> Value {
    let packet = receive();
    assert_eq!(packet["command"], command);
    packet
}

fn response(request: &Value, body: Value) {
    send(json!({"type":"response","request_seq":request["seq"],
        "command":request["command"],"success":true,"body":body}));
}

fn inspect(path: &Value, line: u32) {
    let stack = expect("stackTrace");
    assert_eq!(stack["arguments"]["threadId"], 7);
    assert_eq!(stack["arguments"]["levels"], 24);
    let frame =
        json!({"id":91,"line":line,"name":"调试函数","source":{"path":path,"name":"lib.rs"}});
    response(&stack, json!({"stackFrames":vec![frame;30]}));
    let scopes = expect("scopes");
    assert_eq!(scopes["arguments"]["frameId"], 91);
    response(
        &scopes,
        json!({"scopes":[
            {"name":"Registers","variablesReference":5},
            {"name":"Locals","variablesReference":3,"expensive":true},
            {"name":"局部变量","variablesReference":4,"presentationHint":"locals"}
        ]}),
    );
    let variables = expect("variables");
    assert_eq!(variables["arguments"]["variablesReference"], 4);
    assert_eq!(variables["arguments"]["count"], 64);
    let variable = json!({"name":"c\nount","value":format!("{}\u{202e}{}",line,"值".repeat(4096))});
    response(&variables, json!({"variables":vec![variable;72]}));
}

fn disconnected() {
    let request = expect("disconnect");
    assert_eq!(request["arguments"]["terminateDebuggee"], true);
    response(&request, json!({}));
}

pub(super) fn adapter() {
    assert_eq!(env::args().nth(2).as_deref(), Some("variable"));
    let init = expect("initialize");
    assert_eq!(init["arguments"]["$__lldb_sourceInitFile"], false);
    assert_eq!(init["arguments"]["supportsRunInTerminalRequest"], false);
    response(&init, json!({"supportsConfigurationDoneRequest":true}));
    let launch = expect("launch");
    assert_eq!(launch["arguments"]["shellExpandArguments"], false);
    assert_eq!(launch["arguments"]["disableASLR"], false);
    send(json!({"type":"event","event":"initialized"}));
    let points = expect("setBreakpoints");
    let line = points["arguments"]["breakpoints"][0]["line"]
        .as_u64()
        .unwrap() as u32;
    let path = &points["arguments"]["source"]["path"];
    if line == 16 {
        send(json!({"type":"event","event":"terminated"}));
        return disconnected();
    }
    let requested = points["arguments"]["breakpoints"].as_array().unwrap();
    let confirmed: Vec<_> = requested
        .iter()
        .map(|p| json!({"verified":p["line"] != 13,"line":p["line"]}))
        .collect();
    response(&points, json!({"breakpoints":confirmed}));
    if confirmed.iter().any(|p| p["verified"] == false) {
        return disconnected();
    }
    let configured = expect("configurationDone");
    response(&configured, json!({}));
    // Deliberately precede the delayed launch reply.
    send(json!({"type":"event","event":"stopped","body":{"reason":"breakpoint","threadId":7}}));
    response(&launch, json!({}));
    inspect(path, line);
    if line == 17 {
        assert_eq!(
            points["arguments"]["breakpoints"],
            json!([{"line":17},{"line":21}])
        );
        let resume = expect("continue");
        send(json!({"type":"event","event":"stopped","body":{"reason":"breakpoint","threadId":7}}));
        response(&resume, json!({}));
        inspect(path, 21);
        return disconnected();
    }
    if line == 14 {
        return disconnected();
    }
    if line == 15 {
        let resume = expect("continue");
        response(&resume, json!({}));
        // Running with no output, waiting for cancellation.
        return disconnected();
    }
    let step = expect("next");
    assert_eq!(step["arguments"]["threadId"], 7);
    send(json!({"type":"event","event":"stopped","body":{"reason":"step"}}));
    response(&step, json!({}));
    response(&expect("threads"), json!({"threads":[{"id":7}]}));
    inspect(path, line + 1);
    let resume = expect("continue");
    assert_eq!(resume["arguments"]["threadId"], 7);
    response(&resume, json!({}));
    send(json!({"type":"event","event":"exited","body":{"exitCode":0}}));
}

fn launch(line: u32) -> Launch {
    Launch {
        adapter: env::current_exe().unwrap(),
        program: env::current_exe().unwrap(),
        source: Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"),
        lines: vec![line],
    }
}

pub(super) fn check() {
    let (mut session, outcome) = Session::start(launch(12)).unwrap();
    let Outcome::Paused(pause) = outcome else {
        panic!("expected stop")
    };
    assert_eq!(pause.line, 12);
    assert_eq!(pause.reason, "breakpoint");
    assert_eq!(pause.source, Some(launch(12).source));
    assert_eq!(pause.frames.len(), 24);
    assert_eq!(pause.variables.len(), 64);
    assert!(pause.variables[0].starts_with("c ount = 12 "));
    assert!(pause.variables[0].ends_with('…'));
    let Outcome::Paused(stepped) = session.resume(true).unwrap() else {
        panic!("expected step")
    };
    assert_eq!(stepped.line, 13);
    assert_eq!(stepped.reason, "step");
    assert!(matches!(session.resume(false).unwrap(), Outcome::Exited));
    assert!(session.resume(false).is_err());
    session.stop().unwrap();

    assert!(matches!(Session::start(launch(13)),Err(e) if e.contains("断点未解析")));
    assert!(matches!(Session::start(launch(16)),Err(e) if e.contains("确认断点前退出")));
    let mut partial = launch(12);
    partial.lines.push(13);
    assert!(matches!(Session::start(partial),Err(e) if e.contains("第 13 行断点未解析")));
    let mut multiple = launch(17);
    multiple.lines.push(21);
    let (mut session, first) = Session::start(multiple).unwrap();
    assert!(matches!(first, Outcome::Paused(p) if p.line==17));
    assert!(matches!(session.resume(false).unwrap(), Outcome::Paused(p) if p.line==21));
    session.stop().unwrap();
    println!("LLDB DAP multi: lines=17,21 partial_rejected=true premature_exit_rejected=true");
    let (session, _) = Session::start(launch(14)).unwrap();
    session.stop().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let (mut running, _) = Session::start_cancellable(launch(15), cancel.clone()).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            cancel.store(true, Ordering::Release);
        });
        assert!(matches!(running.resume(false),Err(e) if e.contains("取消")));
    });
    assert!(running.resume(true).is_err());
    println!(
        "LLDB DAP simulation: breakpoint, local variables, step, continue, cancellation and disconnect passed"
    );
}
