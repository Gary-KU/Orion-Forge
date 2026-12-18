//! Launch an executable through lldb-dap, stop at a line, then continue or quit.
use forge_tools::{DapClient, Message};
use serde_json::json;
use std::{env, io, process::Command, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let adapter = args.next().ok_or("expected adapter path")?;
    let program = args.next().ok_or("expected executable path")?;
    let source = args.next().ok_or("expected source file")?;
    let line: u32 = args.next().ok_or("expected line number")?.parse()?;
    let mut client = DapClient::spawn(&mut Command::new(adapter))?;
    client.initialize("lldb-dap")?;
    let mut ready = false;
    let mut launched = false;
    let mut configured = false;
    let mut supports_done = false;
    loop {
        match client.recv(Duration::from_secs(120))? {
            Message::Response {
                command,
                success: false,
                message,
                ..
            } => {
                return Err(format!("{command} failed: {message:?}").into());
            }
            Message::Response { command, body, .. } if command == "initialize" => {
                supports_done = body["supportsConfigurationDoneRequest"] == true;
                client.launch(json!({"program":program, "stopOnEntry":false}))?;
                launched = true;
            }
            Message::Response { command, body, .. } if command == "setBreakpoints" => {
                eprintln!("Breakpoints: {body}");
                if supports_done {
                    client.configuration_done()?;
                }
            }
            Message::Event { event, body } => match event.as_str() {
                "initialized" => ready = true,
                "output" => print!("{}", body["output"].as_str().unwrap_or("")),
                "stopped" => {
                    let id = body["threadId"].as_i64().ok_or("missing threadId")?;
                    eprintln!("Stopped: {body}. Enter to continue or q to terminate.");
                    let mut input = String::new();
                    if io::stdin().read_line(&mut input)? == 0 || input.trim() == "q" {
                        client.stop(Duration::from_secs(3))?;
                        return Ok(());
                    }
                    client.continue_thread(id)?;
                }
                "terminated" => return Ok(()),
                _ => {}
            },
            _ => {}
        }
        // Some adapters delay the launch response until configuration is complete.
        if ready && launched && !configured {
            client.set_breakpoints(&source, &[line])?;
            configured = true;
        }
    }
}
