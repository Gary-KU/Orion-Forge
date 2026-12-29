//! Local-only IPC transport for ForgeTerm diagnostics & control.
//! - Windows: Named Pipe `\\.\pipe\forgeterm-diag-<pid>` with `PIPE_REJECT_REMOTE_CLIENTS`.
//! - Unix: Unix Domain Socket in temp dir with permissions `0o600`.
//!
//! Never opens a TCP port.
use super::{Incoming, MAX_REQ_BYTES, MAX_RESP_BYTES, Request, Response};
use crate::layout;
use serde_json::json;
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const DISCOVERY_FILE: &str = "diag-active.json";
const DISCOVERY_LIMIT: usize = 4096;
const MAX_ACTIVE_CLIENTS: usize = 16;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) struct ServerHandle {
    shutdown: Arc<AtomicBool>,
    #[cfg(windows)]
    exited: Arc<AtomicBool>,
    endpoint: String,
    thread: Option<JoinHandle<()>>,
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        #[cfg(windows)]
        wake_windows_pipe(&self.endpoint, &self.exited);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&self.endpoint);
        }
        remove_discovery();
    }
}

pub(crate) fn start(
    allow_control: bool,
    tx: async_channel::Sender<Incoming>,
) -> Result<(ServerHandle, String), String> {
    let shutdown = Arc::new(AtomicBool::new(false));
    let exited = Arc::new(AtomicBool::new(false));
    let active_clients = Arc::new(AtomicUsize::new(0));
    let (endpoint, thread) = start_platform(
        tx,
        Arc::clone(&shutdown),
        Arc::clone(&exited),
        Arc::clone(&active_clients),
    )?;
    let ep = endpoint.clone();
    write_discovery(&ep, allow_control);
    Ok((
        ServerHandle {
            shutdown,
            #[cfg(windows)]
            exited,
            endpoint,
            thread: Some(thread),
        },
        ep,
    ))
}

pub(crate) fn write_discovery(endpoint: &str, allow_control: bool) {
    if let Err(err) = write_discovery_inner(endpoint, allow_control) {
        eprintln!("[forgeterm-diag] 写入发现文件失败：{err}");
    }
}

fn write_discovery_inner(endpoint: &str, allow_control: bool) -> Result<(), String> {
    let dir = layout::config_directory()?;
    let payload = json!({
        "pid": std::process::id(),
        "endpoint": endpoint,
        "allow_control": allow_control,
        "version": env!("CARGO_PKG_VERSION"),
    });
    let bytes = serde_json::to_vec(&payload).map_err(|e| format!("序列化发现文件失败：{e}"))?;
    if bytes.len() > DISCOVERY_LIMIT {
        return Err(format!(
            "发现文件超出大小限制（{} > {} 字节）",
            bytes.len(),
            DISCOVERY_LIMIT
        ));
    }
    let _guard = layout::lock(&dir, true)?;
    let path = dir.join(DISCOVERY_FILE);
    layout::inspect(&path, true, true)?;
    let before = layout::read_limited(&path, DISCOVERY_LIMIT)?;
    if before.as_deref() == Some(bytes.as_slice()) {
        return Ok(());
    }
    layout::commit_limited(
        &dir,
        DISCOVERY_FILE,
        before.as_deref(),
        &bytes,
        DISCOVERY_LIMIT,
    )
}

pub(crate) fn remove_discovery() {
    let Ok(dir) = layout::config_directory() else {
        return;
    };
    let path = dir.join(DISCOVERY_FILE);
    if !dir.exists() {
        return;
    }
    let Ok(_guard) = layout::lock(&dir, false) else {
        return;
    };
    if layout::inspect(&path, true, true).is_err() {
        return;
    }
    let Ok(Some(bytes)) = layout::read_limited(&path, DISCOVERY_LIMIT) else {
        return;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    if value.get("pid").and_then(|v| v.as_u64()) == Some(u64::from(std::process::id())) {
        let _ = fs::remove_file(&path);
    }
}

fn enqueue_request(
    tx: &async_channel::Sender<Incoming>,
    req: Request,
    reply: mpsc::SyncSender<Response>,
    shutdown: &AtomicBool,
    deadline: Instant,
) -> Result<(), (Response, bool)> {
    let req_id = req.id;
    let mut incoming = Some(Incoming {
        request: req,
        reply,
    });
    loop {
        if shutdown.load(Ordering::Acquire) {
            return Err((Response::err(req_id, "诊断通道正在关闭"), true));
        }
        match tx.try_send(incoming.take().expect("incoming request")) {
            Ok(()) => return Ok(()),
            Err(async_channel::TrySendError::Closed(_)) => {
                return Err((Response::err(req_id, "主窗口已关闭或诊断通道已停止"), true));
            }
            Err(async_channel::TrySendError::Full(returned)) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err((Response::err(req_id, "诊断请求队列已满，主线程繁忙"), false));
                }
                incoming = Some(returned);
                thread::sleep(remaining.min(Duration::from_millis(10)));
            }
        }
    }
}

fn process_line(
    line: &[u8],
    tx: &async_channel::Sender<Incoming>,
    shutdown: &AtomicBool,
) -> (Vec<u8>, bool) {
    let req = match serde_json::from_slice::<Request>(line) {
        Ok(req) => req,
        Err(err) => {
            let resp = Response::err(0, format!("无效 JSON 请求：{err}"));
            return (encode_response(&resp), false);
        }
    };
    let req_id = req.id;
    let (reply_tx, reply_rx) = mpsc::sync_channel::<Response>(1);
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    if let Err((resp, close)) = enqueue_request(tx, req, reply_tx, shutdown, deadline) {
        return (encode_response(&resp), close);
    }
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let resp = Response::err(req_id, "诊断请求超时（10s）");
            return (encode_response(&resp), false);
        }
        let wait = remaining.min(Duration::from_millis(100));
        match reply_rx.recv_timeout(wait) {
            Ok(resp) => return (encode_response(&resp), false),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if shutdown.load(Ordering::Acquire) {
                    let resp = Response::err(req_id, "诊断通道正在关闭");
                    return (encode_response(&resp), true);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let resp = Response::err(req_id, "主窗口已关闭或诊断通道已停止");
                return (encode_response(&resp), true);
            }
        }
    }
}

fn encode_response(resp: &Response) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(resp).unwrap_or_else(|_| {
        let fallback = Response::err(resp.id, "响应序列化失败");
        serde_json::to_vec(&fallback)
            .unwrap_or_else(|_| b"{\"id\":0,\"ok\":false,\"error\":\"serialize failed\"}".to_vec())
    });
    if bytes.len() > MAX_RESP_BYTES {
        let fallback = Response::err(resp.id, "响应体超出大小限制");
        bytes = serde_json::to_vec(&fallback).unwrap_or_else(|_| {
            b"{\"id\":0,\"ok\":false,\"error\":\"response too large\"}".to_vec()
        });
    }
    bytes.push(b'\n');
    bytes
}

fn trim_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::core::BOOL;

    // `windows-sys` in crates/app/Cargo.toml does not currently enable
    // `Win32_System_Pipes`, `Win32_System_IO`, and `Win32_Security`, so bind
    // the minimal local-only named-pipe entry points directly from kernel32.
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    const PIPE_BUF_SIZE: u32 = 64 * 1024;
    const PIPE_MODE: u32 =
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;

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
        ) -> HANDLE;
        fn ConnectNamedPipe(h_named_pipe: HANDLE, lp_overlapped: *mut c_void) -> BOOL;
        fn DisconnectNamedPipe(h_named_pipe: HANDLE) -> BOOL;
        fn PeekNamedPipe(
            h_named_pipe: HANDLE,
            lp_buffer: *mut c_void,
            n_buffer_size: u32,
            lp_bytes_read: *mut u32,
            lp_total_bytes_avail: *mut u32,
            lp_bytes_left_this_message: *mut u32,
        ) -> BOOL;
        fn ReadFile(
            h_file: HANDLE,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> BOOL;
        fn WriteFile(
            h_file: HANDLE,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> BOOL;
    }

    struct PipeHandle(HANDLE);

    // Windows pipe handles are safe to transfer between threads.
    unsafe impl Send for PipeHandle {}

    impl PipeHandle {
        fn raw(&self) -> HANDLE {
            self.0
        }

        fn write_all(&self, mut buf: &[u8]) -> bool {
            while !buf.is_empty() {
                let chunk = buf.len().min(u32::MAX as usize) as u32;
                let mut written = 0u32;
                let ok = unsafe {
                    WriteFile(self.0, buf.as_ptr(), chunk, &mut written, ptr::null_mut())
                };
                if ok == 0 || written == 0 {
                    return false;
                }
                buf = &buf[written as usize..];
            }
            unsafe {
                let _ = FlushFileBuffers(self.0);
            }
            true
        }

        fn disconnect_and_close(self) {
            unsafe {
                let _ = DisconnectNamedPipe(self.0);
            }
            drop(self);
        }
    }

    impl Drop for PipeHandle {
        fn drop(&mut self) {
            if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
                self.0 = INVALID_HANDLE_VALUE;
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn create_instance(wide_name: &[u16], first: bool) -> Result<PipeHandle, u32> {
        let open_mode = if first {
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            PIPE_ACCESS_DUPLEX
        };
        let handle = unsafe {
            CreateNamedPipeW(
                wide_name.as_ptr(),
                open_mode,
                PIPE_MODE,
                PIPE_UNLIMITED_INSTANCES,
                PIPE_BUF_SIZE,
                PIPE_BUF_SIZE,
                0,
                ptr::null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            Err(unsafe { GetLastError() })
        } else {
            Ok(PipeHandle(handle))
        }
    }

    fn create_first_instance(wide_name: &[u16], endpoint: &str) -> Result<PipeHandle, String> {
        // When restarting immediately after stop, a previous client worker may
        // briefly still hold its instance handle. Retry briefly before failing.
        for attempt in 0..15 {
            match create_instance(wide_name, true) {
                Ok(h) => return Ok(h),
                Err(ERROR_ACCESS_DENIED) if attempt < 14 => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(code) => {
                    return Err(format!(
                        "无法创建本机命名管道 {endpoint}（Win32 错误 {code}）"
                    ));
                }
            }
        }
        Err(format!("无法创建本机命名管道 {endpoint}"))
    }

    fn serve_client(
        pipe: PipeHandle,
        tx: async_channel::Sender<Incoming>,
        shutdown: Arc<AtomicBool>,
    ) {
        let mut pending = Vec::new();
        let mut chunk = [0u8; 4096];

        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            let mut avail = 0u32;
            let peek_ok = unsafe {
                PeekNamedPipe(
                    pipe.raw(),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut avail,
                    ptr::null_mut(),
                )
            };
            if peek_ok == 0 {
                break;
            }
            if avail == 0 {
                thread::sleep(Duration::from_millis(15));
                continue;
            }
            let to_read = (avail as usize).min(chunk.len()) as u32;
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    pipe.raw(),
                    chunk.as_mut_ptr(),
                    to_read,
                    &mut read,
                    ptr::null_mut(),
                )
            };
            if ok == 0 || read == 0 {
                break;
            }
            let mut slice = &chunk[..read as usize];
            while !slice.is_empty() {
                if let Some(pos) = slice.iter().position(|&b| b == b'\n') {
                    let part = &slice[..pos];
                    slice = &slice[pos + 1..];
                    if pending.len() + part.len() > MAX_REQ_BYTES {
                        pending.clear();
                        let resp = Response::err(0, "请求体超出大小限制");
                        let _ = pipe.write_all(&encode_response(&resp));
                        pipe.disconnect_and_close();
                        return;
                    }
                    pending.extend_from_slice(part);
                    let line = trim_cr(&pending);
                    let should_close = if line.iter().all(|b| b.is_ascii_whitespace()) {
                        false
                    } else {
                        let (bytes, close) = process_line(line, &tx, &shutdown);
                        if !pipe.write_all(&bytes) {
                            pending.clear();
                            pipe.disconnect_and_close();
                            return;
                        }
                        close
                    };
                    pending.clear();
                    if should_close {
                        pipe.disconnect_and_close();
                        return;
                    }
                } else {
                    if pending.len() + slice.len() > MAX_REQ_BYTES {
                        pending.clear();
                        let resp = Response::err(0, "请求体超出大小限制");
                        let _ = pipe.write_all(&encode_response(&resp));
                        pipe.disconnect_and_close();
                        return;
                    }
                    pending.extend_from_slice(slice);
                    break;
                }
            }
        }
        pipe.disconnect_and_close();
    }

    pub(super) fn wake_windows_pipe(endpoint: &str, exited: &AtomicBool) {
        let deadline = Instant::now() + Duration::from_millis(500);
        while !exited.load(Ordering::Acquire) && Instant::now() < deadline {
            if let Ok(client) = fs::OpenOptions::new().read(true).write(true).open(endpoint) {
                drop(client);
                thread::sleep(Duration::from_millis(5));
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    pub(super) fn start_platform(
        tx: async_channel::Sender<Incoming>,
        shutdown: Arc<AtomicBool>,
        exited: Arc<AtomicBool>,
        active_clients: Arc<AtomicUsize>,
    ) -> Result<(String, JoinHandle<()>), String> {
        let endpoint = format!(r"\\.\pipe\forgeterm-diag-{}", std::process::id());
        let wide_name = to_wide(&endpoint);
        let initial = create_first_instance(&wide_name, &endpoint)?;
        let ep_ret = endpoint.clone();
        let thread = thread::Builder::new()
            .name("forgeterm-diag-pipe".into())
            .spawn(move || {
                let mut next = Some(initial);
                while !shutdown.load(Ordering::Acquire) {
                    let pipe = match next.take() {
                        Some(p) => p,
                        None => match create_instance(&wide_name, false) {
                            Ok(p) => p,
                            Err(_) => {
                                thread::sleep(Duration::from_millis(25));
                                continue;
                            }
                        },
                    };
                    let connected = unsafe { ConnectNamedPipe(pipe.raw(), ptr::null_mut()) };
                    if connected == 0 {
                        let err = unsafe { GetLastError() };
                        if err != ERROR_PIPE_CONNECTED {
                            pipe.disconnect_and_close();
                            continue;
                        }
                    }
                    if shutdown.load(Ordering::Acquire) {
                        pipe.disconnect_and_close();
                        break;
                    }
                    if active_clients.load(Ordering::Acquire) >= MAX_ACTIVE_CLIENTS {
                        let resp = Response::err(0, "诊断连接数已达上限");
                        let _ = pipe.write_all(&encode_response(&resp));
                        pipe.disconnect_and_close();
                        continue;
                    }
                    active_clients.fetch_add(1, Ordering::AcqRel);
                    let tx_c = tx.clone();
                    let sd_c = Arc::clone(&shutdown);
                    let ac_c = Arc::clone(&active_clients);
                    let spawn_res = thread::Builder::new()
                        .name("forgeterm-diag-client".into())
                        .spawn(move || {
                            serve_client(pipe, tx_c, sd_c);
                            ac_c.fetch_sub(1, Ordering::AcqRel);
                        });
                    if spawn_res.is_err() {
                        active_clients.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                exited.store(true, Ordering::Release);
            })
            .map_err(|e| format!("无法启动诊断管道线程：{e}"))?;
        Ok((ep_ret, thread))
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    fn serve_client(
        mut stream: UnixStream,
        tx: async_channel::Sender<Incoming>,
        shutdown: Arc<AtomicBool>,
    ) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let mut pending = Vec::new();
        let mut chunk = [0u8; 4096];

        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            let n = match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    continue;
                }
                Err(_) => break,
            };
            let mut slice = &chunk[..n];
            while !slice.is_empty() {
                if let Some(pos) = slice.iter().position(|&b| b == b'\n') {
                    let part = &slice[..pos];
                    slice = &slice[pos + 1..];
                    if pending.len() + part.len() > MAX_REQ_BYTES {
                        let resp = Response::err(0, "请求体超出大小限制");
                        let _ = stream.write_all(&encode_response(&resp));
                        let _ = stream.flush();
                        return;
                    }
                    pending.extend_from_slice(part);
                    let line = trim_cr(&pending);
                    let should_close = if line.iter().all(|b| b.is_ascii_whitespace()) {
                        false
                    } else {
                        let (bytes, close) = process_line(line, &tx, &shutdown);
                        if stream.write_all(&bytes).is_err() || stream.flush().is_err() {
                            return;
                        }
                        close
                    };
                    pending.clear();
                    if should_close {
                        return;
                    }
                } else {
                    if pending.len() + slice.len() > MAX_REQ_BYTES {
                        let resp = Response::err(0, "请求体超出大小限制");
                        let _ = stream.write_all(&encode_response(&resp));
                        let _ = stream.flush();
                        return;
                    }
                    pending.extend_from_slice(slice);
                    break;
                }
            }
        }
    }

    pub(super) fn start_platform(
        tx: async_channel::Sender<Incoming>,
        shutdown: Arc<AtomicBool>,
        exited: Arc<AtomicBool>,
        active_clients: Arc<AtomicUsize>,
    ) -> Result<(String, JoinHandle<()>), String> {
        let sock_path =
            std::env::temp_dir().join(format!("forgeterm-diag-{}.sock", std::process::id()));
        let _ = fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path)
            .map_err(|e| format!("无法绑定本机诊断套接字 {}：{e}", sock_path.display()))?;
        fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600)).map_err(|e| {
            let _ = fs::remove_file(&sock_path);
            format!("无法设置诊断套接字权限：{e}")
        })?;
        listener.set_nonblocking(true).map_err(|e| {
            let _ = fs::remove_file(&sock_path);
            format!("无法设置诊断套接字非阻塞模式：{e}")
        })?;
        let endpoint = sock_path.to_string_lossy().into_owned();
        let thread = thread::Builder::new()
            .name("forgeterm-diag-unix".into())
            .spawn(move || {
                while !shutdown.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            if shutdown.load(Ordering::Acquire) {
                                break;
                            }
                            if active_clients.load(Ordering::Acquire) >= MAX_ACTIVE_CLIENTS {
                                let resp = Response::err(0, "诊断连接数已达上限");
                                let _ = stream.write_all(&encode_response(&resp));
                                let _ = stream.flush();
                                continue;
                            }
                            active_clients.fetch_add(1, Ordering::AcqRel);
                            let tx_c = tx.clone();
                            let sd_c = Arc::clone(&shutdown);
                            let ac_c = Arc::clone(&active_clients);
                            let spawn_res = thread::Builder::new()
                                .name("forgeterm-diag-client".into())
                                .spawn(move || {
                                    serve_client(stream, tx_c, sd_c);
                                    ac_c.fetch_sub(1, Ordering::AcqRel);
                                });
                            if spawn_res.is_err() {
                                active_clients.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(25));
                        }
                    }
                }
                exited.store(true, Ordering::Release);
            })
            .map_err(|e| {
                let _ = fs::remove_file(&sock_path);
                format!("无法启动诊断套接字线程：{e}")
            })?;
        Ok((endpoint, thread))
    }
}

use platform::start_platform;
#[cfg(windows)]
use platform::wake_windows_pipe;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_req(id: u64) -> Request {
        Request {
            id,
            method: "ping".into(),
            params: serde_json::Value::Null,
        }
    }

    #[test]
    fn enqueue_request_does_not_block_forever_when_full_or_closed() {
        let (tx, rx) = async_channel::bounded::<Incoming>(1);
        let shutdown = AtomicBool::new(false);
        let (reply_tx, _reply_rx) = mpsc::sync_channel(1);
        enqueue_request(
            &tx,
            sample_req(1),
            reply_tx,
            &shutdown,
            Instant::now() + Duration::from_millis(50),
        )
        .expect("first request should fit");

        let (reply_tx2, _reply_rx2) = mpsc::sync_channel(1);
        let (err, close) = enqueue_request(
            &tx,
            sample_req(2),
            reply_tx2,
            &shutdown,
            Instant::now() + Duration::from_millis(30),
        )
        .expect_err("full queue should time out");
        assert!(!err.ok);
        assert!(!close);
        assert_eq!(err.id, 2);

        shutdown.store(true, Ordering::Release);
        let (reply_tx3, _reply_rx3) = mpsc::sync_channel(1);
        let (err, close) = enqueue_request(
            &tx,
            sample_req(3),
            reply_tx3,
            &shutdown,
            Instant::now() + Duration::from_secs(5),
        )
        .expect_err("shutdown should abort immediately");
        assert!(close);
        assert_eq!(err.id, 3);

        shutdown.store(false, Ordering::Release);
        drop(rx);
        let (reply_tx4, _reply_rx4) = mpsc::sync_channel(1);
        let (err, close) = enqueue_request(
            &tx,
            sample_req(4),
            reply_tx4,
            &shutdown,
            Instant::now() + Duration::from_secs(5),
        )
        .expect_err("closed queue should fail immediately");
        assert!(close);
        assert_eq!(err.id, 4);
    }
}
