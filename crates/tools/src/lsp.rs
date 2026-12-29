//! Synchronous stdio language server client. Run on a worker thread, never the UI thread.

use crate::transport::ToolProcess;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io,
    process::Command,
    time::{Duration, Instant},
};

const MAX_DIAGNOSTIC_URIS: usize = 64;
const MAX_DIAGNOSTICS_PER_URI: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

/// Only negotiated read/preview requests. Never execute a WorkspaceEdit here.
#[derive(Clone, Copy)]
pub enum SymbolRequest<'a> {
    Declaration,
    References,
    Rename(&'a str),
}

impl Position {
    /// Convert a UTF-8 byte offset at a character boundary to a zero-based UTF-16 position.
    pub fn at(text: &str, offset: usize) -> io::Result<Self> {
        let prefix = text.get(..offset).ok_or(io::ErrorKind::InvalidInput)?;
        if prefix.ends_with('\r') && text[offset..].starts_with('\n') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut line = 0u32;
        let mut character = 0u32;
        let mut cr = false;
        for ch in prefix.chars() {
            match ch {
                '\n' if cr => (),
                '\n' | '\r' => {
                    line = line.checked_add(1).ok_or(io::ErrorKind::InvalidInput)?;
                    character = 0;
                }
                _ => {
                    character = character
                        .checked_add(ch.len_utf16() as u32)
                        .ok_or(io::ErrorKind::InvalidInput)?
                }
            }
            cr = ch == '\r';
        }
        Ok(Self { line, character })
    }

    fn value(self) -> Value {
        json!({"line":self.line,"character":self.character})
    }
}

struct Document {
    version: i32,
    end: Position,
}

type NotificationHandler = Box<dyn FnMut(&str, &Value) + Send>;

pub struct LspClient {
    tool: ToolProcess,
    next_id: u64,
    timeout: Duration,
    sync_kind: u64,
    symbol_support: [bool; 3],
    documents: HashMap<String, Document>,
    diagnostics: HashMap<String, Vec<Value>>,
    diagnostics_order: VecDeque<String>,
    folders: Value,
    settings: Value,
    notify: NotificationHandler,
}

fn store_diagnostics(
    diagnostics: &mut HashMap<String, Vec<Value>>,
    order: &mut VecDeque<String>,
    params: &Value,
) {
    let Some(uri) = params
        .get("uri")
        .and_then(Value::as_str)
        .filter(|uri| !uri.is_empty())
    else {
        return;
    };
    let Some(items) = params.get("diagnostics").and_then(Value::as_array) else {
        return;
    };
    let capped: Vec<Value> = items
        .iter()
        .take(MAX_DIAGNOSTICS_PER_URI)
        .cloned()
        .collect();
    if diagnostics.contains_key(uri) {
        order.retain(|existing| existing != uri);
    } else {
        while diagnostics.len() >= MAX_DIAGNOSTIC_URIS {
            let Some(oldest) = order.pop_front() else {
                break;
            };
            diagnostics.remove(&oldest);
        }
    }
    order.push_back(uri.to_owned());
    diagnostics.insert(uri.to_owned(), capped);
}

impl LspClient {
    /// Initialize a trusted server. Notifications are delivered inline while waiting for a reply.
    pub fn start(
        command: &mut Command,
        root_uri: Option<&str>,
        timeout: Duration,
        notify: impl FnMut(&str, &Value) + Send + 'static,
    ) -> io::Result<Self> {
        Self::initialize(
            ToolProcess::spawn(command)?,
            root_uri,
            timeout,
            notify,
            Value::Null,
        )
    }

    pub(crate) fn initialize(
        tool: ToolProcess,
        root_uri: Option<&str>,
        timeout: Duration,
        notify: impl FnMut(&str, &Value) + Send + 'static,
        settings: Value,
    ) -> io::Result<Self> {
        Self::initialize_while(tool, root_uri, timeout, notify, settings, &|| false)
    }

    /// Long-lived remote services own a process tree. The caller must retire
    /// the entire client after an interrupted or timed-out request.
    pub fn start_isolated(
        command: &mut Command,
        root_uri: &str,
        timeout: Duration,
        settings: Value,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Self> {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Self::initialize_while(
            ToolProcess::spawn_isolated(command)?,
            Some(root_uri),
            timeout,
            |_, _| {},
            settings,
            cancelled,
        )
    }

    fn initialize_while(
        tool: ToolProcess,
        root_uri: Option<&str>,
        timeout: Duration,
        notify: impl FnMut(&str, &Value) + Send + 'static,
        settings: Value,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Self> {
        let mut client = Self {
            tool,
            next_id: 1,
            timeout,
            sync_kind: 0,
            symbol_support: [false; 3],
            documents: HashMap::new(),
            diagnostics: HashMap::new(),
            diagnostics_order: VecDeque::new(),
            folders: root_uri.map_or(Value::Null, |uri| json!([{"uri":uri,"name":"ForgeTerm"}])),
            settings,
            notify: Box::new(notify),
        };
        let response=client.request_while("initialize", json!({
            "processId":std::process::id(), "rootUri":root_uri, "clientInfo":{"name":"ForgeTerm"},
            "workspaceFolders":client.folders,
            "initializationOptions":client.settings,
            "capabilities":{"general":{"positionEncodings":["utf-16"]},
                "workspace":{"configuration":true,"workspaceFolders":true},
                "textDocument":{"completion":{},"definition":{"linkSupport":true},
                    "declaration":{"linkSupport":true},"references":{},"rename":{"prepareSupport":false},
                    "hover":{},"implementation":{"linkSupport":true},"callHierarchy":{},
                    "publishDiagnostics":{}}}
        }),timeout,cancelled)?;
        let caps = response
            .get("capabilities")
            .filter(|c| c.is_object())
            .ok_or(io::ErrorKind::InvalidData)?;
        if caps.get("positionEncoding").is_some_and(|v| v != "utf-16") {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "server did not negotiate UTF-16",
            ));
        }
        let sync = &caps["textDocumentSync"];
        client.symbol_support = [
            "declarationProvider",
            "referencesProvider",
            "renameProvider",
        ]
        .map(|key| caps[key] == true || caps[key].is_object());
        client.sync_kind = sync
            .as_u64()
            .or_else(|| sync["change"].as_u64())
            .unwrap_or(0);
        client.notification("initialized", json!({}))?;
        Ok(client)
    }

    fn send(&self, message: Value) -> io::Result<()> {
        self.tool.send(serde_json::to_vec(&message)?)
    }

    fn notification(&self, method: &str, params: Value) -> io::Result<()> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
    }

    /// No file writes, commands, registration or arbitrary settings lookup.
    fn respond(&self, id: &Value, method: &str, params: &Value) -> io::Result<()> {
        let result = match method {
            "workspace/workspaceFolders" => self.folders.clone(),
            "workspace/configuration" => {
                let Some(items) = params["items"]
                    .as_array()
                    .filter(|items| items.len() <= 256)
                else {
                    return self.send(json!({"jsonrpc":"2.0","id":id,
                        "error":{"code":-32602,"message":"Invalid configuration items"}}));
                };
                Value::Array(
                    items
                        .iter()
                        .map(|item| match item["section"].as_str() {
                            Some("java") => self.settings["settings"]["java"].clone(),
                            None | Some("rust-analyzer") => self.settings.clone(),
                            _ => Value::Null,
                        })
                        .collect(),
                )
            }
            _ => {
                return self.send(json!({"jsonrpc":"2.0","id":id,
                "error":{"code":-32601,"message":"Method not supported"}}));
            }
        };
        self.send(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }

    fn request(&mut self, method: &str, params: Value) -> io::Result<Value> {
        self.request_while(method, params, self.timeout, &|| false)
    }

    fn request_while(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let start = Instant::now();
        loop {
            if cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let remaining = timeout
                .checked_sub(start.elapsed())
                .ok_or(io::ErrorKind::TimedOut)?;
            let payload = match self.tool.recv(remaining.min(Duration::from_millis(80))) {
                Err(e) if e.kind() == io::ErrorKind::TimedOut => continue,
                other => other?,
            };
            let mut packet: Value = serde_json::from_slice(&payload)?;
            if packet["jsonrpc"] != "2.0" {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(method) = packet["method"].as_str() {
                if let Some(request_id) = packet.get("id") {
                    self.respond(request_id, method, &packet["params"])?;
                } else {
                    if method == "textDocument/publishDiagnostics" {
                        store_diagnostics(
                            &mut self.diagnostics,
                            &mut self.diagnostics_order,
                            &packet["params"],
                        );
                    }
                    (self.notify)(method, &packet["params"]);
                }
                continue;
            }
            if packet["id"] != id {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(error) = packet.get("error") {
                return Err(io::Error::other(error.to_string()));
            }
            return packet
                .get_mut("result")
                .map(Value::take)
                .ok_or(io::ErrorKind::InvalidData.into());
        }
    }

    pub fn did_open(&mut self, uri: &str, language: &str, text: &str) -> io::Result<()> {
        if self.documents.contains_key(uri) || uri.is_empty() || language.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let end = Position::at(text, text.len())?;
        self.notification(
            "textDocument/didOpen",
            json!({"textDocument":{
            "uri":uri,"languageId":language,"version":1,"text":text}}),
        )?;
        self.documents
            .insert(uri.into(), Document { version: 1, end });
        Ok(())
    }

    /// Send a complete replacement, using the previous end position for incremental servers.
    pub fn did_change(&mut self, uri: &str, text: &str) -> io::Result<()> {
        let old = self.documents.get(uri).ok_or(io::ErrorKind::NotFound)?;
        let version = old
            .version
            .checked_add(1)
            .ok_or(io::ErrorKind::InvalidInput)?;
        let end = Position::at(text, text.len())?;
        let change = match self.sync_kind {
            1 => json!({"text":text}),
            2 => {
                json!({"text":text,"range":{"start":{"line":0,"character":0},"end":old.end.value()}})
            }
            _ => return Err(io::ErrorKind::Unsupported.into()),
        };
        self.notification(
            "textDocument/didChange",
            json!({
            "textDocument":{"uri":uri,"version":version},"contentChanges":[change]}),
        )?;
        self.documents.insert(uri.into(), Document { version, end });
        Ok(())
    }

    pub fn take_diagnostics(&mut self, uri: &str) -> Option<Vec<Value>> {
        let removed = self.diagnostics.remove(uri)?;
        self.diagnostics_order.retain(|existing| existing != uri);
        Some(removed)
    }

    pub fn diagnostics_for(&self, uri: &str) -> Option<&[Value]> {
        self.diagnostics.get(uri).map(Vec::as_slice)
    }

    fn query(&mut self, method: &str, uri: &str, position: Position) -> io::Result<Value> {
        self.query_while(method, uri, position, self.timeout, &|| false)
    }

    fn query_while(
        &mut self,
        method: &str,
        uri: &str,
        position: Position,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        if !self.documents.contains_key(uri) {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.request_while(
            method,
            json!({"textDocument":{"uri":uri},"position":position.value()}),
            timeout,
            cancelled,
        )
    }

    pub fn completion(&mut self, uri: &str, position: Position) -> io::Result<Value> {
        self.query("textDocument/completion", uri, position)
    }
    pub fn definition(&mut self, uri: &str, position: Position) -> io::Result<Value> {
        self.query("textDocument/definition", uri, position)
    }

    pub fn definition_while(
        &mut self,
        uri: &str,
        position: Position,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        self.query_while("textDocument/definition", uri, position, timeout, cancelled)
    }

    pub fn hover_while(
        &mut self,
        uri: &str,
        position: Position,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        self.query_while("textDocument/hover", uri, position, self.timeout, cancelled)
    }

    pub fn implementation_while(
        &mut self,
        uri: &str,
        position: Position,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        self.query_while(
            "textDocument/implementation",
            uri,
            position,
            self.timeout,
            cancelled,
        )
    }

    pub fn prepare_call_hierarchy_while(
        &mut self,
        uri: &str,
        position: Position,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        self.query_while(
            "textDocument/prepareCallHierarchy",
            uri,
            position,
            self.timeout,
            cancelled,
        )
    }

    pub fn incoming_calls_while(
        &mut self,
        item: Value,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        if !item.is_object() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.request_while(
            "callHierarchy/incomingCalls",
            json!({"item": item}),
            self.timeout,
            cancelled,
        )
    }

    pub fn outgoing_calls_while(
        &mut self,
        item: Value,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        if !item.is_object() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.request_while(
            "callHierarchy/outgoingCalls",
            json!({"item": item}),
            self.timeout,
            cancelled,
        )
    }

    pub fn symbol_while(
        &mut self,
        uri: &str,
        position: Position,
        op: SymbolRequest<'_>,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        if !self.documents.contains_key(uri) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut params = json!({"textDocument":{"uri":uri},"position":position.value()});
        let (index, method) = match op {
            SymbolRequest::Declaration => (0, "textDocument/declaration"),
            SymbolRequest::References => {
                params["context"] = json!({"includeDeclaration":true});
                (1, "textDocument/references")
            }
            SymbolRequest::Rename(name) => {
                params["newName"] = json!(name);
                (2, "textDocument/rename")
            }
        };
        if !self.symbol_support[index] {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.request_while(method, params, timeout, cancelled)
    }

    /// clangd's in-memory compilation database overlay uses raw file paths,
    /// not URIs. Only pass a restricted argument vector, never shell text.
    pub fn clang_command(&self, file: &str, root: &str, args: &[String]) -> io::Result<()> {
        self.notification("workspace/didChangeConfiguration",json!({"settings":{
            "compilationDatabaseChanges":{(file):{"workingDirectory":root,"compilationCommand":args}}
        }}))
    }
    pub fn references(&mut self, uri: &str, position: Position) -> io::Result<Value> {
        if !self.documents.contains_key(uri) {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.request(
            "textDocument/references",
            json!({"textDocument":{"uri":uri},"position":position.value(),
                "context":{"includeDeclaration":true}}),
        )
    }
    pub fn did_close(&mut self, uri: &str) -> io::Result<()> {
        if !self.documents.contains_key(uri) {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.notification("textDocument/didClose", json!({"textDocument":{"uri":uri}}))?;
        self.documents.remove(uri);
        Ok(())
    }

    pub fn shutdown(mut self) -> io::Result<()> {
        self.request("shutdown", Value::Null)?;
        self.notification("exit", Value::Null)?;
        let status = self.tool.wait_for_exit(self.timeout)?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "language server exited with {status}"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_offsets_respect_surrogates_and_newlines() {
        let src = "α\r\n🙂中";
        assert_eq!(
            Position::at(src, src.len()).unwrap(),
            Position {
                line: 1,
                character: 3
            }
        );
        assert!(Position::at(src, 1).is_err());
        assert!(Position::at(src, 3).is_err());
        assert_eq!(
            Position::at("a\rb\nc", 5).unwrap(),
            Position {
                line: 2,
                character: 1
            }
        );
    }

    #[test]
    fn diagnostics_capture_replaces_caps_and_evicts_oldest() {
        let mut map = HashMap::new();
        let mut order = VecDeque::new();

        // Caps items per URI at MAX_DIAGNOSTICS_PER_URI
        let many: Vec<Value> = (0..(MAX_DIAGNOSTICS_PER_URI + 10))
            .map(|i| json!({"message": format!("d{i}")}))
            .collect();
        store_diagnostics(&mut map, &mut order, &json!({"uri": "file:///a.c", "diagnostics": many}));
        assert_eq!(map["file:///a.c"].len(), MAX_DIAGNOSTICS_PER_URI);
        assert_eq!(map["file:///a.c"][0]["message"], "d0");

        // Replaces per-URI and moves URI to most-recent position
        store_diagnostics(
            &mut map,
            &mut order,
            &json!({"uri": "file:///b.c", "diagnostics": [{"message": "b1"}]}),
        );
        store_diagnostics(
            &mut map,
            &mut order,
            &json!({"uri": "file:///a.c", "diagnostics": [{"message": "a2"}]}),
        );
        assert_eq!(map["file:///a.c"].len(), 1);
        assert_eq!(map["file:///a.c"][0]["message"], "a2");
        assert_eq!(order.front().map(String::as_str), Some("file:///b.c"));
        assert_eq!(order.back().map(String::as_str), Some("file:///a.c"));

        // Evicts oldest when exceeding MAX_DIAGNOSTIC_URIS
        for i in 0..MAX_DIAGNOSTIC_URIS {
            let uri = format!("file:///f{i}.c");
            store_diagnostics(&mut map, &mut order, &json!({"uri": uri, "diagnostics": []}));
        }
        assert_eq!(map.len(), MAX_DIAGNOSTIC_URIS);
        assert_eq!(order.len(), MAX_DIAGNOSTIC_URIS);
        assert!(!map.contains_key("file:///b.c"));
        assert!(!map.contains_key("file:///a.c"));
        assert!(map.contains_key("file:///f0.c"));

        // Ignores malformed notifications
        store_diagnostics(&mut map, &mut order, &json!({"uri": "", "diagnostics": []}));
        store_diagnostics(&mut map, &mut order, &json!({"uri": "file:///x.c", "diagnostics": "bad"}));
        assert_eq!(map.len(), MAX_DIAGNOSTIC_URIS);
        assert!(!map.contains_key("file:///x.c"));
    }
}
