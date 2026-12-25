use bytes::Bytes;
use forge_tools::transport::ToolProcess;
use russh::{Channel, ChannelMsg, client};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    process::Command,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    time::Duration,
};

const DIAGNOSTIC_LIMIT: usize = 8192;
const INBOUND_DEPTH: usize = 128;
const OUTBOUND_DEPTH: usize = 64;

pub(super) struct ClientHandler {
    pub server_key_slot: Arc<Mutex<Option<russh::keys::PublicKeyOrCertificate>>>,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Store the verified KEX host key for interactive known_hosts inspection
        // right before any user credentials or channel requests are ever sent!
        // Note: `connect_stream` completes KEX before returning `Handle`, and
        // ZERO credentials or data leave the client until our `verify_server_key`
        // step explicitly passes (or disconnects immediately on mismatch).
        let cloned = match server_public_key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, hash_alg } => {
                russh::keys::PublicKeyOrCertificate::PublicKey {
                    key: key.clone(),
                    hash_alg: *hash_alg,
                }
            }
            russh::keys::PublicKeyOrCertificate::Certificate(cert) => {
                russh::keys::PublicKeyOrCertificate::Certificate(cert.clone())
            }
        };
        *self.server_key_slot.lock().unwrap() = Some(cloned);
        Ok(true)
    }
}

pub(super) fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("forge-ssh-io")
            .enable_all()
            .build()
            .expect("forge-ssh-io tokio runtime")
    })
}

struct MuxEntry {
    id: u64,
    handle: Arc<client::Handle<ClientHandler>>,
}

static NEXT_MUX_ID: AtomicU64 = AtomicU64::new(1);

fn registry() -> &'static Mutex<HashMap<String, Vec<MuxEntry>>> {
    static REG: OnceLock<Mutex<HashMap<String, Vec<MuxEntry>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) struct MuxRegistration {
    destination: String,
    id: u64,
}

impl Drop for MuxRegistration {
    fn drop(&mut self) {
        let mut map = registry().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(list) = map.get_mut(&self.destination) {
            list.retain(|entry| entry.id != self.id && !entry.handle.is_closed());
            if list.is_empty() {
                map.remove(&self.destination);
            }
        }
    }
}

pub(super) fn register(
    destination: &str,
    handle: Arc<client::Handle<ClientHandler>>,
) -> MuxRegistration {
    let id = NEXT_MUX_ID.fetch_add(1, Ordering::Relaxed);
    let mut map = registry().lock().unwrap_or_else(|e| e.into_inner());
    let list = map.entry(destination.to_owned()).or_default();
    list.retain(|entry| !entry.handle.is_closed());
    list.push(MuxEntry { id, handle });
    MuxRegistration {
        destination: destination.to_owned(),
        id,
    }
}

fn lookup(destination: &str) -> Option<Arc<client::Handle<ClientHandler>>> {
    let mut map = registry().lock().unwrap_or_else(|e| e.into_inner());
    let list = map.get_mut(destination)?;
    list.retain(|entry| !entry.handle.is_closed());
    let found = list.last().map(|entry| entry.handle.clone());
    if list.is_empty() {
        map.remove(destination);
    }
    found
}

pub fn has_live_mux(destination: &str) -> bool {
    lookup(destination).is_some()
}

pub struct MuxStreams {
    pub input: Box<dyn Write + Send>,
    pub output: Box<dyn Read + Send>,
    pub errors: Receiver<io::Result<Vec<u8>>>,
    pub closer: Box<dyn FnOnce() + Send>,
}

enum Outbound {
    Data(Bytes),
    Eof,
    Close,
}

struct MuxWriter {
    tx: tokio::sync::mpsc::Sender<Outbound>,
}

impl Write for MuxWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.tx
            .blocking_send(Outbound::Data(Bytes::copy_from_slice(buf)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "SSH channel closed"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for MuxWriter {
    fn drop(&mut self) {
        let _ = self.tx.try_send(Outbound::Eof);
    }
}

struct MuxReader {
    rx: Receiver<io::Result<Bytes>>,
    current: Bytes,
    offset: usize,
    eof: bool,
}

impl Read for MuxReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.eof {
            return Ok(0);
        }
        while self.offset >= self.current.len() {
            match self.rx.recv() {
                Ok(Ok(chunk)) => {
                    if chunk.is_empty() {
                        self.eof = true;
                        return Ok(0);
                    }
                    self.current = chunk;
                    self.offset = 0;
                }
                Ok(Err(err)) => return Err(err),
                Err(_) => {
                    self.eof = true;
                    return Ok(0);
                }
            }
        }
        let available = &self.current[self.offset..];
        let count = available.len().min(buf.len());
        buf[..count].copy_from_slice(&available[..count]);
        self.offset += count;
        Ok(count)
    }
}

pub(super) async fn await_channel_reply(
    channel: &mut Channel<client::Msg>,
    early_stdout: &mut Vec<Bytes>,
    early_stderr: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure) => return Err("远端拒绝了 SSH 通道请求".into()),
            Some(ChannelMsg::WindowAdjusted { .. }) => continue,
            Some(ChannelMsg::Data { data }) => {
                if !data.is_empty() {
                    early_stdout.push(data);
                }
            }
            Some(ChannelMsg::ExtendedData { data, ext: 1 }) => {
                let room = DIAGNOSTIC_LIMIT.saturating_sub(early_stderr.len());
                early_stderr.extend_from_slice(&data[..data.len().min(room)]);
            }
            Some(ChannelMsg::ExtendedData { .. }) => {}
            Some(ChannelMsg::Eof | ChannelMsg::Close) | None => {
                return Err("SSH 通道在确认前已关闭".into());
            }
            _ => {}
        }
    }
}

fn bridge_channel(
    channel: Channel<client::Msg>,
    early_stdout: Vec<Bytes>,
    mut stderr_buf: Vec<u8>,
) -> MuxStreams {
    let (mut read_half, write_half) = channel.split();
    let (in_tx, in_rx) = mpsc::sync_channel::<io::Result<Bytes>>(INBOUND_DEPTH);
    let (err_tx, err_rx) = mpsc::sync_channel::<io::Result<Vec<u8>>>(1);
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Outbound>(OUTBOUND_DEPTH);
    let close_tx = out_tx.clone();

    let rt = runtime();
    let write_task = rt.spawn(async move {
        let mut sent_eof = false;
        while let Some(msg) = out_rx.recv().await {
            match msg {
                Outbound::Data(bytes) => {
                    if write_half.data_bytes(bytes).await.is_err() {
                        break;
                    }
                }
                Outbound::Eof => {
                    if !sent_eof {
                        sent_eof = true;
                        let _ = write_half.eof().await;
                    }
                }
                Outbound::Close => {
                    let _ = write_half.close().await;
                    break;
                }
            }
        }
    });

    let read_task = rt.spawn(async move {
        for chunk in early_stdout {
            if in_tx.send(Ok(chunk)).is_err() {
                let _ = err_tx.send(Ok(stderr_buf));
                return;
            }
        }
        while let Some(msg) = read_half.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    if !data.is_empty() && in_tx.send(Ok(data)).is_err() {
                        break;
                    }
                }
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    let room = DIAGNOSTIC_LIMIT.saturating_sub(stderr_buf.len());
                    stderr_buf.extend_from_slice(&data[..data.len().min(room)]);
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        let _ = in_tx.send(Ok(Bytes::new()));
        let _ = err_tx.send(Ok(stderr_buf));
    });

    let closer = Box::new(move || {
        let _ = close_tx.try_send(Outbound::Close);
        read_task.abort();
        std::mem::drop(write_task);
    });

    MuxStreams {
        input: Box::new(MuxWriter { tx: out_tx }),
        output: Box::new(MuxReader {
            rx: in_rx,
            current: Bytes::new(),
            offset: 0,
            eof: false,
        }),
        errors: err_rx,
        closer,
    }
}

/// Open a multiplexed SFTP v3 subsystem channel over an existing authenticated
/// in-process SSH2 connection for `destination`. Returns `None` if no live
/// native session is currently registered for `destination`.
pub fn open_sftp_streams(
    destination: &str,
    timeout: Duration,
) -> Option<Result<MuxStreams, String>> {
    let handle = lookup(destination)?;
    let res = runtime().block_on(async move {
        tokio::time::timeout(timeout, async move {
            let mut channel = handle
                .channel_open_session()
                .await
                .map_err(|e| format!("无法复用 SSH 会话通道: {e}"))?;
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(|e| format!("无法请求 SFTP 子系统: {e}"))?;
            let mut early_out = Vec::new();
            let mut early_err = Vec::new();
            await_channel_reply(&mut channel, &mut early_out, &mut early_err).await?;
            Ok(bridge_channel(channel, early_out, early_err))
        })
        .await
        .map_err(|_| "SFTP 多路复用通道打开超时".to_owned())?
    });
    Some(res)
}

/// Open a multiplexed `exec` channel over an existing authenticated in-process
/// SSH2 connection and wrap it directly in a framed [`ToolProcess`]. Returns
/// `None` if no live native session is registered for `destination`.
pub fn open_exec_tool(
    destination: &str,
    command: &str,
    timeout: Duration,
) -> Option<Result<ToolProcess, String>> {
    let handle = lookup(destination)?;
    let cmd_bytes = command.as_bytes().to_vec();
    let res = runtime().block_on(async move {
        let streams = tokio::time::timeout(timeout, async move {
            let mut channel = handle
                .channel_open_session()
                .await
                .map_err(|e| format!("无法复用 SSH 代理通道: {e}"))?;
            channel
                .exec(true, cmd_bytes)
                .await
                .map_err(|e| format!("无法启动远端代理命令: {e}"))?;
            let mut early_out = Vec::new();
            let mut early_err = Vec::new();
            await_channel_reply(&mut channel, &mut early_out, &mut early_err).await?;
            Ok::<_, String>(bridge_channel(channel, early_out, early_err))
        })
        .await
        .map_err(|_| "SSH 远端代理通道打开超时".to_owned())??;

        ToolProcess::from_streams(streams.input, streams.output, streams.closer)
            .map_err(|e| format!("无法初始化多路复用代理流: {e}"))
    });
    Some(res)
}

/// Inspect a `Command` constructed via [`crate::agent_command`]; if it targets
/// system OpenSSH and an authenticated in-process `russh` session is alive for
/// that destination, open a multiplexed `exec` channel instead of spawning `ssh`.
pub fn try_mux_ssh_command(
    command: &Command,
    timeout: Duration,
) -> Option<Result<ToolProcess, String>> {
    let expected_ssh = crate::openssh("ssh");
    if command.get_program() != std::ffi::OsStr::new(&expected_ssh) {
        return None;
    }
    let args: Vec<&str> = command
        .get_args()
        .map(|a| a.to_str())
        .collect::<Option<Vec<_>>>()?;
    let sep = args.iter().position(|&a| a == "--")?;
    let (flags, rest) = args.split_at(sep);
    let &[target, remote_cmd] = &rest[1..] else {
        return None;
    };
    if remote_cmd.is_empty() {
        return None;
    }
    let mut port: Option<&str> = None;
    let mut idx = 0;
    while idx < flags.len() {
        if flags[idx] == "-p" {
            port = flags.get(idx + 1).copied();
            idx += 2;
        } else {
            idx += 1;
        }
    }
    let candidates = build_destination_candidates(target, port);
    for dest in candidates {
        if let Some(res) = open_exec_tool(&dest, remote_cmd, timeout) {
            return Some(res);
        }
    }
    None
}

fn build_destination_candidates(target: &str, port: Option<&str>) -> Vec<String> {
    let mut out = Vec::with_capacity(3);
    let (user_prefix, host) = match target.split_once('@') {
        Some((u, h)) => (format!("{u}@"), h),
        None => (String::new(), target),
    };
    if let Some(p) = port {
        if host.contains(':') {
            out.push(format!("{user_prefix}[{host}]:{p}"));
        } else {
            out.push(format!("{user_prefix}{host}:{p}"));
        }
    }
    out.push(target.to_owned());
    if host.contains(':') && port.is_none() {
        out.push(format!("{user_prefix}[{host}]"));
    }
    out
}

/// Execute a bounded shell command over an already authenticated native SSH
/// session and collect stdout/stderr up to `max_bytes`. Returns `None` if no
/// live native session exists for `destination`.
pub fn exec_stdout(
    destination: &str,
    command: &str,
    timeout: Duration,
    max_bytes: usize,
    cancelled: impl Fn() -> bool + Send + 'static,
) -> Option<Result<String, String>> {
    let handle = lookup(destination)?;
    let cmd_bytes = command.as_bytes().to_vec();
    let res = runtime().block_on(async move {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut channel = tokio::time::timeout_at(deadline, handle.channel_open_session())
            .await
            .map_err(|_| "SSH 通道打开超时".to_owned())?
            .map_err(|e| format!("无法复用 SSH 通道: {e}"))?;
        tokio::time::timeout_at(deadline, channel.exec(true, cmd_bytes))
            .await
            .map_err(|_| "远端命令启动超时".to_owned())?
            .map_err(|e| format!("无法启动远端命令: {e}"))?;
        let mut out = Vec::with_capacity(4096.min(max_bytes));
        let mut stderr = Vec::with_capacity(1024);
        loop {
            if cancelled() {
                let _ = channel.close().await;
                return Err("已取消".to_owned());
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                let _ = channel.close().await;
                return Err("远端命令执行超时".to_owned());
            }
            let slice = remaining.min(Duration::from_millis(120));
            match tokio::time::timeout(slice, channel.wait()).await {
                Err(_) => continue,
                Ok(Some(ChannelMsg::Data { data })) => {
                    let room = max_bytes.saturating_sub(out.len());
                    if room > 0 {
                        out.extend_from_slice(&data[..data.len().min(room)]);
                    }
                }
                Ok(Some(ChannelMsg::ExtendedData { data, ext: 1 })) => {
                    let room = DIAGNOSTIC_LIMIT.saturating_sub(stderr.len());
                    if room > 0 {
                        stderr.extend_from_slice(&data[..data.len().min(room)]);
                    }
                }
                Ok(Some(ChannelMsg::Eof | ChannelMsg::Close)) | Ok(None) => break,
                Ok(Some(_)) => {}
            }
        }
        let mut text = String::from_utf8_lossy(&out).into_owned();
        if !stderr.is_empty() && text.trim().is_empty() {
            text = String::from_utf8_lossy(&stderr).into_owned();
        }
        Ok(text)
    });
    Some(res)
}
