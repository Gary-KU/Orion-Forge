//! Local-only IPC client for ForgeTerm's diagnostic Named Pipe (Windows) or
//! Unix Domain Socket (Unix). Never connects over TCP.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
};

pub const DISCOVERY_FILE: &str = "diag-active.json";
pub const MAX_DISCOVERY_BYTES: usize = 4096;
pub const MAX_REQ_BYTES: usize = 1024 * 1024;
pub const MAX_RESP_BYTES: usize = 4 * 1024 * 1024;

#[cfg(windows)]
const PIPE_BUSY_ATTEMPTS: usize = 20;
#[cfg(windows)]
const PIPE_BUSY_DELAY: std::time::Duration = std::time::Duration::from_millis(25);
#[cfg(unix)]
const SOCKET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Debug, Deserialize)]
struct Discovery {
    endpoint: String,
}

#[derive(Serialize)]
struct Request<'a> {
    id: u64,
    method: &'a str,
    params: &'a Value,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Resolves ForgeTerm's configuration directory, matching `crates/app/src/layout.rs`.
pub fn config_dir() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("FORGETERM_CONFIG_DIR").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path));
    }

    #[cfg(windows)]
    let path = env::var_os("APPDATA")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("USERPROFILE")
                .filter(|p| !p.is_empty())
                .map(|p| PathBuf::from(p).join("AppData").join("Roaming"))
        })
        .map(|p| p.join("ForgeTerm"));

    #[cfg(target_os = "macos")]
    let path = env::var_os("HOME").filter(|p| !p.is_empty()).map(|p| {
        PathBuf::from(p)
            .join("Library")
            .join("Application Support")
            .join("ForgeTerm")
    });

    #[cfg(not(any(windows, target_os = "macos")))]
    let path = env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .filter(|p| !p.is_empty())
                .map(|p| PathBuf::from(p).join(".config"))
        })
        .map(|p| p.join("forgeterm"));

    path.ok_or_else(|| "找不到 ForgeTerm 配置目录".to_string())
}

pub fn discovery_path() -> Result<PathBuf, String> {
    Ok(config_dir()?.join(DISCOVERY_FILE))
}

#[derive(Clone, Debug, Default)]
pub struct Client {
    endpoint_override: Option<String>,
}

impl Client {
    pub fn new(endpoint_override: Option<String>) -> Self {
        Self {
            endpoint_override: endpoint_override.filter(|s| !s.trim().is_empty()),
        }
    }

    pub fn resolve_endpoint(&self) -> Result<String, String> {
        if let Some(ep) = &self.endpoint_override {
            return Ok(ep.clone());
        }
        let path = discovery_path()?;
        let meta = fs::metadata(&path).map_err(|_| {
            format!(
                "未发现正在运行的 ForgeTerm 诊断通道（{} 不存在）。请确认 ForgeTerm 已启动并开启诊断模式。",
                path.display()
            )
        })?;
        if meta.len() > MAX_DISCOVERY_BYTES as u64 {
            return Err(format!("诊断发现文件超出大小限制：{}", path.display()));
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("无法读取诊断发现文件 {}：{e}", path.display()))?;
        let disc: Discovery = serde_json::from_str(&raw)
            .map_err(|e| format!("诊断发现文件格式无效（{}）：{e}", path.display()))?;
        let endpoint = disc.endpoint.trim();
        if endpoint.is_empty() {
            return Err(format!(
                "诊断发现文件缺少有效的 endpoint：{}",
                path.display()
            ));
        }
        Ok(endpoint.to_string())
    }

    pub fn call_response(&self, method: &str, params: Value) -> Result<Response, String> {
        let endpoint = self.resolve_endpoint()?;
        let mut payload = serde_json::to_vec(&Request {
            id: 1,
            method,
            params: &params,
        })
        .map_err(|e| format!("无法序列化诊断请求：{e}"))?;
        if payload.len() > MAX_REQ_BYTES {
            return Err("诊断请求体超出 1 MiB 大小限制".to_string());
        }
        payload.push(b'\n');

        let stream = connect(&endpoint)?;
        exchange(stream, &payload)
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let resp = self.call_response(method, params)?;
        if resp.ok {
            Ok(resp.result.unwrap_or(Value::Null))
        } else {
            Err(resp.error.unwrap_or_else(|| "未知诊断错误".to_string()))
        }
    }
}

fn exchange<S: Read + Write>(mut stream: S, request_line: &[u8]) -> Result<Response, String> {
    stream
        .write_all(request_line)
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送诊断请求失败：{e}"))?;

    let mut line = String::new();
    let mut reader = BufReader::new(&mut stream).take((MAX_RESP_BYTES + 1) as u64);
    let read = reader
        .read_line(&mut line)
        .map_err(|e| format!("读取诊断响应失败：{e}"))?;
    if read == 0 {
        return Err("诊断通道已关闭，未收到响应".to_string());
    }
    if line.len() > MAX_RESP_BYTES {
        return Err("诊断响应超出 4 MiB 大小限制".to_string());
    }

    serde_json::from_str::<Response>(line.trim_end_matches(['\r', '\n']))
        .map_err(|e| format!("解析诊断响应失败：{e}"))
}

#[cfg(windows)]
fn connect(endpoint: &str) -> Result<fs::File, String> {
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

    let pipe_busy = ERROR_PIPE_BUSY as i32;
    let mut last_err = None;
    for attempt in 0..PIPE_BUSY_ATTEMPTS {
        match fs::OpenOptions::new().read(true).write(true).open(endpoint) {
            Ok(file) => return Ok(file),
            Err(err) => {
                let busy = err.raw_os_error() == Some(pipe_busy)
                    || err.kind() == io::ErrorKind::WouldBlock;
                if busy && attempt + 1 < PIPE_BUSY_ATTEMPTS {
                    last_err = Some(err);
                    std::thread::sleep(PIPE_BUSY_DELAY);
                    continue;
                }
                if err.kind() == io::ErrorKind::NotFound {
                    return Err(format!(
                        "无法连接诊断管道 {endpoint}：ForgeTerm 未运行或未开启诊断模式。"
                    ));
                }
                return Err(format!("无法连接诊断管道 {endpoint}：{err}"));
            }
        }
    }
    let detail = last_err
        .map(|e| e.to_string())
        .unwrap_or_else(|| "管道繁忙".to_string());
    Err(format!("无法连接诊断管道 {endpoint}（重试超时）：{detail}"))
}

#[cfg(unix)]
fn connect(endpoint: &str) -> Result<std::os::unix::net::UnixStream, String> {
    let stream = std::os::unix::net::UnixStream::connect(endpoint).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound || err.kind() == io::ErrorKind::ConnectionRefused {
            format!("无法连接诊断套接字 {endpoint}：ForgeTerm 未运行或未开启诊断模式。")
        } else {
            format!("无法连接诊断套接字 {endpoint}：{err}")
        }
    })?;
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));
    Ok(stream)
}
