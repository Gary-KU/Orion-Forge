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
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
#[cfg(windows)]
const IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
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
            endpoint_override: endpoint_override
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        }
    }

    pub fn resolve_endpoint(&self) -> Result<String, String> {
        let endpoint = if let Some(ep) = &self.endpoint_override {
            ep.clone()
        } else {
            let path = discovery_path()?;
            let meta = fs::metadata(&path).map_err(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    format!(
                        "未发现正在运行的 ForgeTerm 诊断通道（{} 不存在）。请确认 ForgeTerm 已启动并开启诊断模式。",
                        path.display()
                    )
                } else {
                    format!("无法访问诊断发现文件 {}：{e}", path.display())
                }
            })?;
            if meta.len() > MAX_DISCOVERY_BYTES as u64 {
                return Err(format!("诊断发现文件超出大小限制：{}", path.display()));
            }
            let raw = fs::read_to_string(&path)
                .map_err(|e| format!("无法读取诊断发现文件 {}：{e}", path.display()))?;
            let raw_no_bom = raw.strip_prefix('\u{feff}').unwrap_or(raw.as_str());
            let disc: Discovery = serde_json::from_str(raw_no_bom)
                .map_err(|e| format!("诊断发现文件格式无效（{}）：{e}", path.display()))?;
            let endpoint = disc.endpoint.trim();
            if endpoint.is_empty() {
                return Err(format!(
                    "诊断发现文件缺少有效的 endpoint：{}",
                    path.display()
                ));
            }
            endpoint.to_string()
        };
        validate_endpoint(&endpoint)?;
        Ok(endpoint)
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
        exchange(stream, &endpoint, &payload)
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

#[cfg(any(windows, test))]
fn validate_windows_pipe_endpoint(endpoint: &str) -> Result<(), String> {
    const PREFIX: &str = r"\\.\pipe\";
    let has_prefix = endpoint
        .get(..PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PREFIX));
    let rest = if has_prefix {
        &endpoint[PREFIX.len()..]
    } else {
        ""
    };
    if !has_prefix || rest.is_empty() {
        return Err(format!(
            "无效的本地诊断管道地址 {endpoint}：必须以 {PREFIX} 开头且包含管道名称"
        ));
    }
    Ok(())
}

fn validate_endpoint(endpoint: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        validate_windows_pipe_endpoint(endpoint)?;
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint;
    }
    Ok(())
}

fn exchange<S: Read + Write>(
    mut stream: S,
    endpoint: &str,
    request_line: &[u8],
) -> Result<Response, String> {
    stream
        .write_all(request_line)
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送诊断请求到 {endpoint} 失败（写入阶段）：{e}"))?;

    let mut buf = Vec::new();
    // Allow up to MAX_RESP_BYTES of JSON body plus a trailing `\n` or `\r\n`.
    let mut reader = BufReader::new(&mut stream).take((MAX_RESP_BYTES + 2) as u64);
    let read = reader
        .read_until(b'\n', &mut buf)
        .map_err(|e| format!("读取诊断响应失败（{endpoint}，读取阶段）：{e}"))?;
    if read == 0 {
        return Err(format!("诊断通道 {endpoint} 已关闭，未收到响应"));
    }
    let body = buf
        .strip_suffix(b"\n")
        .map(|s| s.strip_suffix(b"\r").unwrap_or(s))
        .unwrap_or(buf.as_slice());
    if body.len() > MAX_RESP_BYTES {
        return Err(format!("诊断响应超出 4 MiB 大小限制（{endpoint}）"));
    }

    serde_json::from_slice::<Response>(body)
        .map_err(|e| format!("解析诊断响应失败（{endpoint}，解析阶段）：{e}"))
}

#[cfg(windows)]
mod win_pipe {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING,
        ERROR_MORE_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, ERROR_SEM_TIMEOUT,
        GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, OPEN_EXISTING};
    use windows_sys::core::BOOL;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: HANDLE,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: HANDLE,
        ) -> HANDLE;
        fn WaitNamedPipeW(lp_named_pipe_name: *const u16, n_time_out: u32) -> BOOL;
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: BOOL,
            b_initial_state: BOOL,
            lp_name: *const u16,
        ) -> HANDLE;
        fn ResetEvent(h_event: HANDLE) -> BOOL;
        fn WaitForSingleObject(h_handle: HANDLE, dw_milliseconds: u32) -> u32;
        fn GetOverlappedResult(
            h_file: HANDLE,
            lp_overlapped: *const Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: BOOL,
        ) -> BOOL;
        fn CancelIoEx(h_file: HANDLE, lp_overlapped: *const Overlapped) -> BOOL;
        fn ReadFile(
            h_file: HANDLE,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> BOOL;
        fn WriteFile(
            h_file: HANDLE,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> BOOL;
    }

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
                self.0 = INVALID_HANDLE_VALUE;
            }
        }
    }

    pub(super) struct PipeStream {
        handle: OwnedHandle,
        event: OwnedHandle,
        endpoint: String,
        deadline: Instant,
        io_timeout: Duration,
    }

    impl PipeStream {
        fn remaining_ms(&self, phase: &str) -> io::Result<u32> {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "命名管道 {} {phase}超时（超过 {} ms）",
                        self.endpoint,
                        self.io_timeout.as_millis()
                    ),
                ));
            }
            Ok(remaining.as_millis().clamp(1, (u32::MAX - 1) as u128) as u32)
        }

        fn new_overlapped(&self) -> io::Result<Overlapped> {
            let ok = unsafe { ResetEvent(self.event.0) };
            if ok == 0 {
                return Err(io::Error::from_raw_os_error(unsafe {
                    GetLastError() as i32
                }));
            }
            Ok(Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: self.event.0,
            })
        }

        fn finish_overlapped(
            &self,
            overlapped: &mut Overlapped,
            start_err: u32,
            phase: &str,
        ) -> io::Result<u32> {
            if start_err != ERROR_IO_PENDING && start_err != ERROR_MORE_DATA {
                return Err(io::Error::from_raw_os_error(start_err as i32));
            }
            let mut transferred = 0u32;
            if start_err == ERROR_MORE_DATA {
                let ok =
                    unsafe { GetOverlappedResult(self.handle.0, overlapped, &mut transferred, 0) };
                return if ok != 0 {
                    Ok(transferred)
                } else {
                    Err(io::Error::from_raw_os_error(unsafe {
                        GetLastError() as i32
                    }))
                };
            }

            let wait_ms = match self.remaining_ms(phase) {
                Ok(ms) => ms,
                Err(err) => {
                    self.cancel_and_drain(overlapped);
                    return Err(err);
                }
            };
            let wait = unsafe { WaitForSingleObject(self.event.0, wait_ms) };
            match wait {
                WAIT_OBJECT_0 => {
                    let ok = unsafe {
                        GetOverlappedResult(self.handle.0, overlapped, &mut transferred, 0)
                    };
                    if ok != 0 {
                        Ok(transferred)
                    } else {
                        let code = unsafe { GetLastError() };
                        if code == ERROR_MORE_DATA {
                            Ok(transferred)
                        } else {
                            Err(io::Error::from_raw_os_error(code as i32))
                        }
                    }
                }
                WAIT_TIMEOUT => {
                    self.cancel_and_drain(overlapped);
                    Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "命名管道 {} {phase}超时（超过 {} ms）",
                            self.endpoint,
                            self.io_timeout.as_millis()
                        ),
                    ))
                }
                _ => {
                    let code = unsafe { GetLastError() };
                    self.cancel_and_drain(overlapped);
                    Err(io::Error::from_raw_os_error(code as i32))
                }
            }
        }

        fn cancel_and_drain(&self, overlapped: &mut Overlapped) {
            // Ensure the kernel finishes touching `overlapped` and the caller's
            // buffer before returning from Read/Write.
            let mut transferred = 0u32;
            unsafe {
                let _ = CancelIoEx(self.handle.0, overlapped);
                let _ = GetOverlappedResult(self.handle.0, overlapped, &mut transferred, 1);
            }
        }
    }

    impl Read for PipeStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let _ = self.remaining_ms("读取")?;
            let mut overlapped = self.new_overlapped()?;
            let len = buf.len().min(u32::MAX as usize) as u32;
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    self.handle.0,
                    buf.as_mut_ptr(),
                    len,
                    &mut read,
                    &mut overlapped,
                )
            };
            let result = if ok != 0 {
                Ok(read)
            } else {
                self.finish_overlapped(&mut overlapped, unsafe { GetLastError() }, "读取")
            };
            match result {
                Ok(n) => Ok(n as usize),
                Err(err)
                    if matches!(
                        err.raw_os_error(),
                        Some(code)
                            if code == ERROR_BROKEN_PIPE as i32
                                || code == ERROR_PIPE_NOT_CONNECTED as i32
                    ) =>
                {
                    Ok(0)
                }
                Err(err) => Err(err),
            }
        }
    }

    impl Write for PipeStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let _ = self.remaining_ms("写入")?;
            let mut overlapped = self.new_overlapped()?;
            let len = buf.len().min(u32::MAX as usize) as u32;
            let mut written = 0u32;
            let ok = unsafe {
                WriteFile(
                    self.handle.0,
                    buf.as_ptr(),
                    len,
                    &mut written,
                    &mut overlapped,
                )
            };
            let result = if ok != 0 {
                Ok(written)
            } else {
                self.finish_overlapped(&mut overlapped, unsafe { GetLastError() }, "写入")
            };
            result.map(|n| n as usize)
        }

        fn flush(&mut self) -> io::Result<()> {
            // Overlapped WriteFile already submits bytes to the pipe buffer
            // under `deadline`; avoid blocking FlushFileBuffers on a stalled peer.
            Ok(())
        }
    }

    pub(super) fn connect_with_timeouts(
        endpoint: &str,
        connect_timeout: Duration,
        io_timeout: Duration,
    ) -> Result<PipeStream, String> {
        validate_windows_pipe_endpoint(endpoint)?;
        let wide: Vec<u16> = std::ffi::OsStr::new(endpoint)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let deadline = Instant::now() + connect_timeout;

        loop {
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
                let handle = OwnedHandle(handle);
                if event.is_null() {
                    let err = io::Error::from_raw_os_error(unsafe { GetLastError() as i32 });
                    return Err(format!("无法创建诊断管道 {endpoint} 事件（连接阶段）：{err}"));
                }
                return Ok(PipeStream {
                    handle,
                    event: OwnedHandle(event),
                    endpoint: endpoint.to_string(),
                    deadline: Instant::now() + io_timeout,
                    io_timeout,
                });
            }

            let code = unsafe { GetLastError() };
            if code == ERROR_FILE_NOT_FOUND {
                return Err(format!(
                    "无法连接诊断管道 {endpoint}：ForgeTerm 未运行或未开启诊断模式。"
                ));
            }
            if code != ERROR_PIPE_BUSY {
                let err = io::Error::from_raw_os_error(code as i32);
                return Err(format!("无法连接诊断管道 {endpoint}（连接阶段）：{err}"));
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "无法连接诊断管道 {endpoint}（连接超时，超过 {} ms）",
                    connect_timeout.as_millis()
                ));
            }
            let wait_ms = remaining.as_millis().clamp(1, (u32::MAX - 1) as u128) as u32;
            let waited = unsafe { WaitNamedPipeW(wide.as_ptr(), wait_ms) };
            if waited == 0 {
                let wait_code = unsafe { GetLastError() };
                if wait_code == ERROR_FILE_NOT_FOUND {
                    return Err(format!(
                        "无法连接诊断管道 {endpoint}：ForgeTerm 未运行或未开启诊断模式。"
                    ));
                }
                if wait_code == ERROR_SEM_TIMEOUT || Instant::now() >= deadline {
                    return Err(format!(
                        "无法连接诊断管道 {endpoint}（等待繁忙管道超时，超过 {} ms）",
                        connect_timeout.as_millis()
                    ));
                }
                let err = io::Error::from_raw_os_error(wait_code as i32);
                return Err(format!("无法连接诊断管道 {endpoint}（连接阶段）：{err}"));
            }
        }
    }
}

#[cfg(windows)]
fn connect(endpoint: &str) -> Result<win_pipe::PipeStream, String> {
    win_pipe::connect_with_timeouts(endpoint, CONNECT_TIMEOUT, IO_TIMEOUT)
}

#[cfg(unix)]
fn connect(endpoint: &str) -> Result<std::os::unix::net::UnixStream, String> {
    let stream = std::os::unix::net::UnixStream::connect(endpoint).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound || err.kind() == io::ErrorKind::ConnectionRefused {
            format!("无法连接诊断套接字 {endpoint}：ForgeTerm 未运行或未开启诊断模式。")
        } else if err.kind() == io::ErrorKind::TimedOut {
            format!(
                "无法连接诊断套接字 {endpoint}（连接超时，超过 {} ms）：{err}",
                SOCKET_TIMEOUT.as_millis()
            )
        } else {
            format!("无法连接诊断套接字 {endpoint}（连接阶段）：{err}")
        }
    })?;
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::{MAX_RESP_BYTES, exchange, validate_windows_pipe_endpoint};
    use std::io::{self, Cursor, Read, Write};

    const TEST_ENDPOINT: &str = r"\\.\pipe\forgeterm-ctl-unit-test";

    struct MockStream {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl MockStream {
        fn new(response: Vec<u8>) -> Self {
            Self {
                input: Cursor::new(response),
                output: Vec::new(),
            }
        }
    }

    impl Read for MockStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for MockStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn padded_ok_response(target_len: usize) -> Vec<u8> {
        let prefix = b"{\"id\":1,\"ok\":true,\"result\":\"";
        let suffix = b"\"}";
        let pad = target_len - prefix.len() - suffix.len();
        let mut out = Vec::with_capacity(target_len + 2);
        out.extend_from_slice(prefix);
        out.resize(prefix.len() + pad, b'a');
        out.extend_from_slice(suffix);
        assert_eq!(out.len(), target_len);
        out
    }

    #[test]
    fn exchange_accepts_exact_max_response_with_newline_and_crlf() {
        let mut lf = padded_ok_response(MAX_RESP_BYTES);
        lf.push(b'\n');
        let resp =
            exchange(MockStream::new(lf), TEST_ENDPOINT, b"{}\n").expect("exact MAX_RESP_BYTES + LF");
        assert!(resp.ok);

        let mut crlf = padded_ok_response(MAX_RESP_BYTES);
        crlf.extend_from_slice(b"\r\n");
        let resp = exchange(MockStream::new(crlf), TEST_ENDPOINT, b"{}\n")
            .expect("exact MAX_RESP_BYTES + CRLF");
        assert!(resp.ok);
    }

    #[test]
    fn exchange_rejects_response_over_max_bytes() {
        let mut over = padded_ok_response(MAX_RESP_BYTES + 1);
        over.push(b'\n');
        let err = exchange(MockStream::new(over), TEST_ENDPOINT, b"{}\n").unwrap_err();
        assert!(err.contains("4 MiB"), "{err}");
        assert!(err.contains(TEST_ENDPOINT), "{err}");

        let no_nl = padded_ok_response(MAX_RESP_BYTES + 2);
        let err = exchange(MockStream::new(no_nl), TEST_ENDPOINT, b"{}\n").unwrap_err();
        assert!(err.contains("4 MiB"), "{err}");
        assert!(err.contains(TEST_ENDPOINT), "{err}");
    }

    #[test]
    fn exchange_rejects_oversized_multibyte_utf8_with_size_limit() {
        // Place a 3-byte UTF-8 character ('中') so the `take(MAX_RESP_BYTES + 2)` cap
        // slices right through the middle of the character.
        let prefix = b"{\"id\":1,\"ok\":true,\"result\":\"";
        let mut payload = Vec::with_capacity(MAX_RESP_BYTES + 8);
        payload.extend_from_slice(prefix);
        payload.resize(MAX_RESP_BYTES + 1, b'a');
        payload.extend_from_slice("中\"}\n".as_bytes());
        assert_eq!(payload[MAX_RESP_BYTES + 1], 0xE4);

        let err = exchange(MockStream::new(payload), TEST_ENDPOINT, b"{}\n").unwrap_err();
        assert!(err.contains("诊断响应超出 4 MiB 大小限制"), "{err}");
        assert!(err.contains(TEST_ENDPOINT), "{err}");
        assert!(!err.to_ascii_lowercase().contains("utf-8"), "{err}");
    }

    #[test]
    fn windows_pipe_endpoint_validation() {
        assert!(validate_windows_pipe_endpoint(r"\\.\pipe\forgeterm-diag-1").is_ok());
        assert!(validate_windows_pipe_endpoint(r"\\.\PIPE\forgeterm-diag-2").is_ok());

        for bad in [
            r"\\remote-host\pipe\forgeterm-diag-1",
            r"\\?\pipe\forgeterm-diag-1",
            r"C:\Temp\forgeterm.sock",
            r"\\.\pipe\",
            r"/tmp/forgeterm.sock",
            "",
            "测试测试测试",
        ] {
            let err = validate_windows_pipe_endpoint(bad).unwrap_err();
            assert!(err.contains(r"\\.\pipe\"), "{bad}: {err}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_pipe_read_times_out_when_server_stalls() {
        use super::{exchange, win_pipe};
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr;
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::core::BOOL;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateNamedPipeW(
                lp_name: *const u16,
                dw_open_mode: u32,
                dw_pipe_mode: u32,
                n_max_instances: u32,
                n_out_buffer_size: u32,
                n_in_buffer_size: u32,
                n_default_timeout: u32,
                lp_security_attributes: *const c_void,
            ) -> windows_sys::Win32::Foundation::HANDLE;
            fn ConnectNamedPipe(
                h_named_pipe: windows_sys::Win32::Foundation::HANDLE,
                lp_overlapped: *mut c_void,
            ) -> BOOL;
            fn DisconnectNamedPipe(h_named_pipe: windows_sys::Win32::Foundation::HANDLE) -> BOOL;
        }

        let name = format!(r"\\.\pipe\forgeterm-ctl-timeout-test-{}", std::process::id());
        let wide: Vec<u16> = std::ffi::OsStr::new(&name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let pipe = unsafe {
            CreateNamedPipeW(wide.as_ptr(), PIPE_ACCESS_DUPLEX, 0, 1, 4096, 4096, 0, ptr::null())
        };
        assert!(pipe != INVALID_HANDLE_VALUE && !pipe.is_null());
        let server_raw = pipe as usize;
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let handle = server_raw as windows_sys::Win32::Foundation::HANDLE;
            unsafe {
                let _ = ConnectNamedPipe(handle, ptr::null_mut());
            }
            let _ = done_rx.recv_timeout(Duration::from_secs(2));
            unsafe {
                let _ = DisconnectNamedPipe(handle);
                let _ = CloseHandle(handle);
            }
        });

        let start = Instant::now();
        let stream = win_pipe::connect_with_timeouts(
            &name,
            Duration::from_millis(500),
            Duration::from_millis(120),
        )
        .expect("connect to test pipe");
        let err = exchange(stream, &name, b"{}\n").unwrap_err();
        let elapsed = start.elapsed();
        let _ = done_tx.send(());
        let _ = server.join();

        assert!(err.contains("超时"), "{err}");
        assert!(err.contains(&name), "{err}");
        assert!(err.contains("120 ms"), "{err}");
        assert!(err.contains("读取阶段"), "{err}");
        assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    }
}
