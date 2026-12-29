//! Language and debug protocol clients for stdio child processes.
pub mod debug;
pub mod lsp;
pub mod lsp_calls;
pub mod lsp_diagnostics;
pub mod lsp_hover;
pub mod process;
pub mod transport;
pub mod workspace;

use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io,
    process::Command,
    time::{Duration, Instant},
};
use transport::ToolProcess;

#[derive(Debug)]
pub enum Message {
    Event {
        event: String,
        body: Value,
    },
    Response {
        request_seq: u64,
        command: String,
        success: bool,
        message: Option<String>,
        body: Value,
    },
    UnsupportedRequest {
        command: String,
    },
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

pub struct DapClient {
    tool: ToolProcess,
    next_seq: u64,
    pending: HashMap<u64, String>,
}

impl DapClient {
    pub fn spawn(adapter: &mut Command) -> io::Result<Self> {
        Ok(Self::from_tool(ToolProcess::spawn(adapter)?))
    }

    fn from_tool(tool: ToolProcess) -> Self {
        Self {
            tool,
            next_seq: 1,
            pending: HashMap::new(),
        }
    }

    fn send(&mut self, mut packet: Value) -> io::Result<u64> {
        let seq = self.next_seq;
        packet["seq"] = json!(seq);
        self.tool.send(serde_json::to_vec(&packet)?)?;
        self.next_seq += 1;
        Ok(seq)
    }

    pub fn request(&mut self, command: &str, arguments: Value) -> io::Result<u64> {
        if self.pending.len() >= 256 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if command.is_empty() || !arguments.is_object() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let seq = self.send(json!({"type":"request", "command":command, "arguments":arguments}))?;
        self.pending.insert(seq, command.to_owned());
        Ok(seq)
    }

    pub fn initialize(&mut self, adapter_id: &str) -> io::Result<u64> {
        let mut options = json!({
            "clientID":"forgeterm", "clientName":"ForgeTerm", "adapterID":adapter_id,
            "pathFormat":"path", "linesStartAt1":true, "columnsStartAt1":true,
            "supportsRunInTerminalRequest":false, "supportsStartDebuggingRequest":false,
        });
        // LLVM lldb-dap's InitializeRequestHandler normally sources init scripts.
        if adapter_id == "lldb-dap" {
            options["$__lldb_sourceInitFile"] = json!(false);
        }
        self.request("initialize", options)
    }

    pub fn launch(&mut self, arguments: Value) -> io::Result<u64> {
        self.request("launch", arguments)
    }

    pub fn set_breakpoints(&mut self, path: &str, lines: &[u32]) -> io::Result<u64> {
        if path.is_empty() || lines.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let points: Vec<_> = lines.iter().map(|line| json!({"line":line})).collect();
        self.request(
            "setBreakpoints",
            json!({"source":{"path":path}, "breakpoints":points}),
        )
    }

    pub fn configuration_done(&mut self) -> io::Result<u64> {
        self.request("configurationDone", json!({}))
    }

    pub fn continue_thread(&mut self, thread_id: i64) -> io::Result<u64> {
        self.request("continue", json!({"threadId":thread_id}))
    }

    pub fn disconnect(&mut self, terminate_debuggee: bool) -> io::Result<u64> {
        self.request(
            "disconnect",
            json!({"terminateDebuggee":terminate_debuggee}),
        )
    }

    /// A response may be delayed until after events or later responses.
    pub fn recv(&mut self, timeout: Duration) -> io::Result<Message> {
        let mut packet: Value = serde_json::from_slice(&self.tool.recv(timeout)?)?;
        match packet["type"].as_str() {
            Some("event") => {
                let event = packet["event"]
                    .as_str()
                    .ok_or_else(|| invalid("missing event"))?
                    .to_owned();
                Ok(Message::Event {
                    event,
                    body: packet["body"].take(),
                })
            }
            Some("response") => {
                let request_seq = packet["request_seq"]
                    .as_u64()
                    .ok_or_else(|| invalid("missing request_seq"))?;
                let command = self
                    .pending
                    .get(&request_seq)
                    .ok_or_else(|| invalid("unknown response"))?;
                if packet["command"].as_str() != Some(command.as_str()) {
                    return Err(invalid("response command mismatch"));
                }
                let success = packet["success"]
                    .as_bool()
                    .ok_or_else(|| invalid("missing success"))?;
                Ok(Message::Response {
                    request_seq,
                    command: self.pending.remove(&request_seq).unwrap(),
                    success,
                    message: packet["message"].as_str().map(str::to_owned),
                    body: packet["body"].take(),
                })
            }
            Some("request") => {
                let command = packet["command"]
                    .as_str()
                    .ok_or_else(|| invalid("missing command"))?;
                let seq = packet["seq"]
                    .as_u64()
                    .ok_or_else(|| invalid("missing request seq"))?;
                self.send(
                    json!({"type":"response", "command":command, "request_seq":seq,
                    "success":false, "message":"Reverse requests are not supported"}),
                )?;
                Ok(Message::UnsupportedRequest {
                    command: command.into(),
                })
            }
            _ => Err(invalid("unknown DAP packet")),
        }
    }

    /// Consume the client, drain unrelated events and reap the adapter even on timeout.
    pub fn stop(mut self, timeout: Duration) -> io::Result<()> {
        let seq = self.disconnect(true)?;
        let start = Instant::now();
        while let Some(remaining) = timeout.checked_sub(start.elapsed()) {
            if let Message::Response {
                request_seq,
                success,
                message,
                ..
            } = self.recv(remaining)?
                && request_seq == seq
            {
                if !success {
                    return Err(io::Error::other(
                        message.unwrap_or_else(|| "disconnect rejected".into()),
                    ));
                }
                return self.tool.close();
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }
}
pub mod desktop;
