//! MCP (Model Context Protocol) JSON-RPC 2.0 server over stdin/stdout.
//! Never writes logs or non-JSON text to stdout.
use crate::client::Client;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";
const SUPPORTED_PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
const ERR_PARSE: i64 = -32700;
const ERR_INVALID_REQUEST: i64 = -32600;
const ERR_METHOD_NOT_FOUND: i64 = -32601;
const ERR_INVALID_PARAMS: i64 = -32602;

struct ToolDef {
    name: &'static str,
    method: &'static str,
    description: &'static str,
}

const TOOLS: &[ToolDef] = &[
    ToolDef {
        name: "forgeterm_ping",
        method: "ping",
        description: "Check whether ForgeTerm diagnostics channel is alive and report pid, version, uptime, and control mode.",
    },
    ToolDef {
        name: "forgeterm_state",
        method: "state",
        description: "Inspect high-level ForgeTerm workspace state, active tab, overlays, and session summary.",
    },
    ToolDef {
        name: "forgeterm_terminal",
        method: "terminal",
        description: "Inspect active terminal viewport, cursor, selection, dimensions, and recent buffer lines.",
    },
    ToolDef {
        name: "forgeterm_editor",
        method: "editor",
        description: "Inspect active code/log editor state, file path, cursor position, diagnostics, and visible lines.",
    },
    ToolDef {
        name: "forgeterm_prefs",
        method: "prefs",
        description: "Inspect current ForgeTerm user preferences and appearance options.",
    },
    ToolDef {
        name: "forgeterm_f12_trace",
        method: "f12_trace",
        description: "Retrieve recorded F12 / go-to-definition trace entries for debugging navigation behavior.",
    },
    ToolDef {
        name: "forgeterm_events",
        method: "events",
        description: "Retrieve recent ForgeTerm diagnostic events.",
    },
    ToolDef {
        name: "forgeterm_layout",
        method: "layout",
        description: "Inspect ForgeTerm window and panel layout geometry.",
    },
    ToolDef {
        name: "forgeterm_screenshot",
        method: "screenshot",
        description: "Capture a screenshot of the active ForgeTerm window and return image path/metadata.",
    },
    ToolDef {
        name: "forgeterm_select_tab",
        method: "select_tab",
        description: "Select a ForgeTerm tab by 0-based index (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_open_settings",
        method: "open_settings",
        description: "Open ForgeTerm settings dialog, optionally jumping to a section (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_close_settings",
        method: "close_settings",
        description: "Close ForgeTerm settings dialog (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_execute_command",
        method: "execute_command",
        description: "Execute a ForgeTerm command palette action by id/name (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_set_pref",
        method: "set_pref",
        description: "Update a ForgeTerm preference key to a JSON value (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_send_key",
        method: "send_key",
        description: "Send a simulated keystroke (e.g. 'f12', 'enter', 'ctrl-p') to ForgeTerm (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_send_text",
        method: "send_text",
        description: "Send simulated text input to the active ForgeTerm view (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_click",
        method: "click",
        description: "Simulate a mouse click at window coordinates (x, y) (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_trigger_f12",
        method: "trigger_f12",
        description: "Trigger F12 / go-to-definition action in the active context (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_toggle_follow",
        method: "toggle_follow",
        description: "Toggle or explicitly set terminal/log follow mode (requires control permission).",
    },
    ToolDef {
        name: "forgeterm_set_remote_root",
        method: "set_remote_root",
        description: "Set the active remote root directory path (requires control permission).",
    },
];

fn tool_schema(name: &str) -> Value {
    match name {
        "forgeterm_select_tab" => json!({
            "type": "object",
            "properties": {
                "index": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "0-based tab index to select."
                }
            },
            "required": ["index"],
            "additionalProperties": false
        }),
        "forgeterm_open_settings" => json!({
            "type": "object",
            "properties": {
                "page": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 8,
                    "description": "Optional settings page index (0..=8)."
                }
            },
            "additionalProperties": false
        }),
        "forgeterm_execute_command" => json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Command identifier (e.g. 'sidebar', 'minimap', 'timestamps', 'settings', 'fold_all', 'unfold_all', 'zoom_in', 'zoom_out', 'zoom_reset', 'next_tab', 'close')."
                }
            },
            "required": ["id"],
            "additionalProperties": false
        }),
        "forgeterm_set_pref" => json!({
            "type": "object",
            "properties": {
                "key": {
                    "type": "string",
                    "description": "Safe display boolean key (e.g. 'terminal_numbers', 'terminal_timestamps', 'minimap', 'code_folding', 'indent_guides', 'rainbow_brackets', 'weather_feedback', 'wrap', 'glass', 'dense', 'ft_tab', 'fast_save', 'hide_sidebar')."
                },
                "value": {
                    "type": "boolean",
                    "description": "Boolean value to assign."
                }
            },
            "required": ["key", "value"],
            "additionalProperties": false
        }),
        "forgeterm_send_key" => json!({
            "type": "object",
            "properties": {
                "key": {
                    "type": "string",
                    "description": "Key name, e.g. 'f12', 'enter', 'escape', 'tab', 'up', 'down'."
                },
                "ctrl": { "type": "boolean" },
                "shift": { "type": "boolean" },
                "alt": { "type": "boolean" }
            },
            "required": ["key"],
            "additionalProperties": false
        }),
        "forgeterm_send_text" => json!({
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "description": "Text string to type."
                }
            },
            "required": ["text"],
            "additionalProperties": false
        }),
        "forgeterm_click" => json!({
            "type": "object",
            "properties": {
                "x": {
                    "type": "number",
                    "description": "X coordinate in window pixels."
                },
                "y": {
                    "type": "number",
                    "description": "Y coordinate in window pixels."
                },
                "button": {
                    "type": "string",
                    "enum": ["left", "right", "middle"],
                    "description": "Optional mouse button (default: left)."
                },
                "double": {
                    "type": "boolean",
                    "description": "Whether to perform a double-click."
                }
            },
            "required": ["x", "y"],
            "additionalProperties": false
        }),
        "forgeterm_toggle_follow" => json!({
            "type": "object",
            "properties": {
                "enabled": {
                    "type": "boolean",
                    "description": "Optional explicit state; toggles when omitted."
                }
            },
            "additionalProperties": false
        }),
        "forgeterm_set_remote_root" => json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Remote root directory path."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        _ => json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
    }
}

pub fn tools_list() -> Value {
    let tools: Vec<Value> = TOOLS
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": tool_schema(tool.name),
            })
        })
        .collect();
    json!({ "tools": tools })
}

fn find_tool(name: &str) -> Option<&'static ToolDef> {
    TOOLS.iter().find(|t| t.name == name)
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
}

fn negotiate_protocol(params: &Value) -> &'static str {
    if let Some(requested) = params.get("protocolVersion").and_then(Value::as_str)
        && let Some(matched) = SUPPORTED_PROTOCOLS
            .iter()
            .copied()
            .find(|v| *v == requested)
    {
        return matched;
    }
    DEFAULT_PROTOCOL_VERSION
}

fn handle_request(
    msg: Value,
    call: &impl Fn(&str, Value) -> Result<Value, String>,
) -> Option<Value> {
    let obj = match msg.as_object() {
        Some(obj) => obj,
        None => return Some(rpc_err(Value::Null, ERR_INVALID_REQUEST, "Invalid Request")),
    };

    // Notifications omit `id` and MUST NOT receive a response.
    let id = obj.get("id")?.clone();

    let method = match obj.get("method").and_then(Value::as_str) {
        Some(m) => m,
        None => return Some(rpc_err(id, ERR_INVALID_REQUEST, "Missing method")),
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => Some(rpc_ok(
            id,
            json!({
                "protocolVersion": negotiate_protocol(&params),
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "forgeterm-ctl",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )),
        "notifications/initialized" => None,
        "ping" => Some(rpc_ok(id, json!({}))),
        "tools/list" => Some(rpc_ok(id, tools_list())),
        "tools/call" => {
            let name = match params.get("name").and_then(Value::as_str) {
                Some(n) => n,
                None => {
                    return Some(rpc_err(
                        id,
                        ERR_INVALID_PARAMS,
                        "tools/call requires string parameter 'name'",
                    ));
                }
            };
            let tool = match find_tool(name) {
                Some(t) => t,
                None => {
                    return Some(rpc_err(
                        id,
                        ERR_INVALID_PARAMS,
                        format!("Unknown tool: {name}"),
                    ));
                }
            };
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(v @ Value::Object(_)) => v.clone(),
                Some(_) => {
                    return Some(rpc_err(
                        id,
                        ERR_INVALID_PARAMS,
                        "tools/call 'arguments' must be an object",
                    ));
                }
            };
            match call(tool.method, args) {
                Ok(value) => {
                    let text =
                        serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
                    Some(rpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "isError": false,
                        }),
                    ))
                }
                Err(err) => Some(rpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": err }],
                        "isError": true,
                    }),
                )),
            }
        }
        other => Some(rpc_err(
            id,
            ERR_METHOD_NOT_FOUND,
            format!("Method not found: {other}"),
        )),
    }
}

pub fn handle_line(
    line: &str,
    call: &impl Fn(&str, Value) -> Result<Value, String>,
) -> Option<Value> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(msg) => handle_request(msg, call),
        Err(err) => Some(rpc_err(
            Value::Null,
            ERR_PARSE,
            format!("Parse error: {err}"),
        )),
    }
}

pub fn run_stdio(client: &Client) -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut line = String::new();
    let caller = |method: &str, params: Value| client.call(method, params);

    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("读取 MCP 输入失败：{e}"))?;
        if n == 0 {
            break;
        }
        if let Some(resp) = handle_line(&line, &caller) {
            let mut bytes =
                serde_json::to_vec(&resp).map_err(|e| format!("序列化 MCP 响应失败：{e}"))?;
            bytes.push(b'\n');
            if let Err(err) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                if err.kind() == io::ErrorKind::BrokenPipe {
                    break;
                }
                return Err(format!("写入 MCP 输出失败：{err}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn noop_call(_method: &str, _params: Value) -> Result<Value, String> {
        Err("unexpected call".to_string())
    }

    #[test]
    fn initialize_returns_capabilities_and_server_info() {
        let line = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"0.1"}}}"#;
        let resp = handle_line(line, &noop_call).expect("response expected");
        assert_eq!(resp["jsonrpc"], "2.0");
        assert_eq!(resp["id"], 1);
        assert_eq!(resp["result"]["protocolVersion"], "2025-03-26");
        assert!(resp["result"]["capabilities"]["tools"].is_object());
        assert_eq!(resp["result"]["serverInfo"]["name"], "forgeterm-ctl");
    }

    #[test]
    fn initialize_falls_back_to_default_protocol_version() {
        let line = r#"{"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#;
        let resp = handle_line(line, &noop_call).expect("response expected");
        assert_eq!(resp["id"], "init");
        assert_eq!(resp["result"]["protocolVersion"], DEFAULT_PROTOCOL_VERSION);
    }

    #[test]
    fn notifications_initialized_emits_no_response() {
        let line = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert!(handle_line(line, &noop_call).is_none());
        assert!(handle_line("   \n", &noop_call).is_none());
    }

    #[test]
    fn tools_list_exposes_all_expected_tools_with_valid_schemas() {
        let line = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let resp = handle_line(line, &noop_call).expect("response expected");
        let tools = resp["result"]["tools"]
            .as_array()
            .expect("tools must be an array");

        let expected = [
            "forgeterm_ping",
            "forgeterm_state",
            "forgeterm_terminal",
            "forgeterm_editor",
            "forgeterm_prefs",
            "forgeterm_f12_trace",
            "forgeterm_events",
            "forgeterm_layout",
            "forgeterm_screenshot",
            "forgeterm_select_tab",
            "forgeterm_open_settings",
            "forgeterm_close_settings",
            "forgeterm_execute_command",
            "forgeterm_set_pref",
            "forgeterm_send_key",
            "forgeterm_send_text",
            "forgeterm_click",
            "forgeterm_trigger_f12",
            "forgeterm_toggle_follow",
            "forgeterm_set_remote_root",
        ];
        assert_eq!(tools.len(), expected.len());

        for name in expected {
            let tool = tools
                .iter()
                .find(|t| t["name"] == name)
                .unwrap_or_else(|| panic!("missing tool {name}"));
            assert!(
                tool["description"].as_str().is_some_and(|s| !s.is_empty()),
                "tool {name} missing description"
            );
            let schema = &tool["inputSchema"];
            assert_eq!(
                schema["type"], "object",
                "tool {name} schema must be object"
            );
            assert!(
                schema["properties"].is_object(),
                "tool {name} schema missing properties"
            );
        }
    }

    #[test]
    fn tools_call_formats_success_and_error_results() {
        let recorded = RefCell::new(Vec::new());
        let caller = |method: &str, params: Value| {
            recorded
                .borrow_mut()
                .push((method.to_string(), params.clone()));
            if method == "select_tab" {
                Ok(json!({ "selected": params["index"] }))
            } else {
                Err("control denied".to_string())
            }
        };

        let ok_line = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"forgeterm_select_tab","arguments":{"index":2}}}"#;
        let ok_resp = handle_line(ok_line, &caller).expect("response expected");
        assert_eq!(ok_resp["id"], 3);
        assert_eq!(ok_resp["result"]["isError"], false);
        assert_eq!(ok_resp["result"]["content"][0]["type"], "text");
        let parsed_text: Value =
            serde_json::from_str(ok_resp["result"]["content"][0]["text"].as_str().unwrap())
                .expect("content text should be valid JSON");
        assert_eq!(parsed_text["selected"], 2);

        let err_line = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"forgeterm_click","arguments":{"x":10,"y":20}}}"#;
        let err_resp = handle_line(err_line, &caller).expect("response expected");
        assert_eq!(err_resp["result"]["isError"], true);
        assert_eq!(err_resp["result"]["content"][0]["text"], "control denied");

        assert_eq!(
            *recorded.borrow(),
            vec![
                ("select_tab".to_string(), json!({ "index": 2 })),
                ("click".to_string(), json!({ "x": 10, "y": 20 })),
            ]
        );
    }

    #[test]
    fn tools_call_rejects_unknown_tool_and_bad_arguments() {
        let unknown =
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"forgeterm_nope"}}"#;
        let resp = handle_line(unknown, &noop_call).expect("response expected");
        assert_eq!(resp["error"]["code"], ERR_INVALID_PARAMS);

        let bad_args = r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"forgeterm_ping","arguments":[1,2]}}"#;
        let resp = handle_line(bad_args, &noop_call).expect("response expected");
        assert_eq!(resp["error"]["code"], ERR_INVALID_PARAMS);
    }

    #[test]
    fn invalid_json_returns_parse_error() {
        let resp = handle_line("{not json", &noop_call).expect("response expected");
        assert_eq!(resp["id"], Value::Null);
        assert_eq!(resp["error"]["code"], ERR_PARSE);
    }

    #[test]
    fn ping_and_unknown_method() {
        let ping = r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;
        let resp = handle_line(ping, &noop_call).expect("response expected");
        assert_eq!(resp["result"], json!({}));

        let missing = r#"{"jsonrpc":"2.0","id":8,"method":"unknown/op"}"#;
        let resp = handle_line(missing, &noop_call).expect("response expected");
        assert_eq!(resp["error"]["code"], ERR_METHOD_NOT_FOUND);
    }
}
