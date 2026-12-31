//! Opt-in local-only diagnostics and control channel (Named Pipe on Windows,
//! Unix Domain Socket on Unix). Disabled by default; never opens a TCP port.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::time::Instant;

pub(crate) mod config;
pub(crate) mod control;
pub(crate) mod events;
pub(crate) mod inspect_editor;
pub(crate) mod inspect_prefs;
pub(crate) mod inspect_state;
pub(crate) mod inspect_terminal;
pub(crate) mod ipc;
pub(crate) mod screenshot;
pub(crate) mod trace;

pub(crate) const MAX_REQ_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_RESP_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const CONTROL_DENIED: &str =
    "模拟点击与按键控制已关闭，请在「设置 → 关于 → 开发者诊断与 MCP」中开启";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub(crate) fn ok(id: u64, result: Value) -> Self {
        Self {
            id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub(crate) fn err(id: u64, error: impl Into<String>) -> Self {
        Self {
            id,
            ok: false,
            result: None,
            error: Some(error.into()),
        }
    }
}

pub(crate) struct Incoming {
    pub request: Request,
    pub reply: std::sync::mpsc::SyncSender<Response>,
}

pub(crate) struct State {
    pub enabled: bool,
    pub allow_control: bool,
    pub forced_by_cli: bool,
    pub endpoint: Option<String>,
    pub started_at: Instant,
    pub server: Option<ipc::ServerHandle>,
    pub rx: Option<async_channel::Receiver<Incoming>>,
    pub traces: VecDeque<trace::TraceEntry>,
    pub events: VecDeque<events::EventEntry>,
    pub last_error: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_control: false,
            forced_by_cli: false,
            endpoint: None,
            started_at: Instant::now(),
            server: None,
            rx: None,
            traces: VecDeque::new(),
            events: VecDeque::new(),
            last_error: None,
        }
    }
}

impl Workspace {
    pub(crate) fn init_diag(&mut self, cli_diag: bool, cx: &mut Context<Self>) {
        let cfg = config::Config::read().unwrap_or_default();
        self.diag.forced_by_cli = cli_diag;
        self.diag.enabled = cfg.enabled || cli_diag;
        self.diag.allow_control = cfg.allow_control;
        if self.diag.enabled {
            self.start_diag_server(cx);
        }
    }

    pub(crate) fn start_diag_server(&mut self, cx: &mut Context<Self>) {
        self.stop_diag_server();
        let (tx, rx) = async_channel::bounded::<Incoming>(32);
        match ipc::start(self.diag.allow_control, tx) {
            Ok((handle, endpoint)) => {
                self.diag.endpoint = Some(endpoint.clone());
                self.diag.server = Some(handle);
                self.diag.rx = Some(rx.clone());
                self.diag.last_error = None;
                self.record_diag_event("diag", format!("已启动本机诊断管道：{endpoint}"));
                cx.spawn(async move |this, cx| {
                    while let Ok(incoming) = rx.recv().await {
                        let req = incoming.request;
                        let reply = incoming.reply;
                        let res = this.update(cx, |s, cx| s.handle_diag_request(req, cx));
                        match res {
                            Ok(resp) => {
                                let _ = reply.try_send(resp);
                            }
                            Err(_) => break,
                        }
                    }
                })
                .detach();
            }
            Err(err) => {
                self.diag.last_error = Some(err.clone());
                self.diag.endpoint = None;
                self.record_diag_event("diag", format!("诊断管道启动失败：{err}"));
            }
        }
    }

    pub(crate) fn stop_diag_server(&mut self) {
        self.diag.server = None;
        self.diag.rx = None;
        self.diag.endpoint = None;
        ipc::remove_discovery();
    }

    pub(crate) fn set_diag_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.diag.enabled = enabled;
        if !enabled {
            self.diag.forced_by_cli = false;
            self.stop_diag_server();
        } else {
            self.start_diag_server(cx);
        }
        let cfg = config::Config {
            enabled: self.diag.enabled,
            allow_control: self.diag.allow_control,
        };
        if let Err(err) = cfg.save() {
            self.diag.last_error = Some(err.clone());
            self.appearance.error = err;
        } else {
            self.appearance.notice = if enabled {
                "已启用本机诊断通道"
            } else {
                "已关闭本机诊断通道"
            }
            .into();
        }
        cx.notify();
    }

    pub(crate) fn set_diag_control(&mut self, allow: bool, cx: &mut Context<Self>) {
        self.diag.allow_control = allow;
        if let Some(endpoint) = self.diag.endpoint.clone() {
            ipc::write_discovery(&endpoint, allow);
        }
        let cfg = config::Config {
            enabled: self.diag.enabled,
            allow_control: self.diag.allow_control,
        };
        if let Err(err) = cfg.save() {
            self.diag.last_error = Some(err.clone());
            self.appearance.error = err;
        } else {
            self.appearance.notice = if allow {
                "已允许本机 MCP/CLI 模拟点击与按键"
            } else {
                "已切换为纯只读诊断模式"
            }
            .into();
        }
        cx.notify();
    }

    pub(crate) fn handle_diag_request(&mut self, req: Request, cx: &mut Context<Self>) -> Response {
        let id = req.id;
        match req.method.as_str() {
            "ping" => Response::ok(
                id,
                serde_json::json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "pid": std::process::id(),
                    "allow_control": self.diag.allow_control,
                    "endpoint": self.diag.endpoint,
                    "uptime_ms": self.diag.started_at.elapsed().as_millis() as u64,
                }),
            ),
            "state" => Response::ok(id, self.diag_state_snapshot()),
            "terminal" => Response::ok(id, self.diag_terminal_snapshot()),
            "editor" => Response::ok(id, self.diag_editor_snapshot()),
            "prefs" => Response::ok(id, self.diag_prefs_snapshot()),
            "f12_trace" => Response::ok(id, self.diag_f12_traces()),
            "events" => Response::ok(id, self.diag_events_snapshot()),
            "layout" => Response::ok(id, self.diag_layout_snapshot()),
            "screenshot" => match screenshot::capture_window() {
                Ok(info) => Response::ok(id, info),
                Err(e) => Response::err(id, e),
            },
            "terminal_read" => match self.diag_terminal_read(&req.params) {
                Ok(val) => Response::ok(id, val),
                Err(e) => Response::err(id, e),
            },
            "editor_read" => match self.diag_editor_read(&req.params) {
                Ok(val) => Response::ok(id, val),
                Err(e) => Response::err(id, e),
            },
            "remote_list" => match self.diag_remote_list(&req.params) {
                Ok(val) => Response::ok(id, val),
                Err(e) => Response::err(id, e),
            },
            "atlas_lookup" => match self.diag_atlas_lookup(&req.params) {
                Ok(val) => Response::ok(id, val),
                Err(e) => Response::err(id, e),
            },
            "select_tab" | "open_settings" | "close_settings" | "execute_command" | "set_pref"
            | "send_key" | "send_text" | "click" | "trigger_f12" | "toggle_follow"
            | "set_remote_root" => {
                if !self.diag.allow_control {
                    return Response::err(id, CONTROL_DENIED);
                }
                match self.diag_control(&req.method, &req.params, cx) {
                    Ok(val) => {
                        self.record_diag_event("control", format!("执行 {}", req.method));
                        cx.notify();
                        Response::ok(id, val)
                    }
                    Err(e) => Response::err(id, e),
                }
            }
            other => Response::err(id, format!("未知诊断方法：{other}")),
        }
    }
}
