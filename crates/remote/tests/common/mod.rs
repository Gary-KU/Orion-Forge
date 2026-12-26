use super::{NativeConfig, StrictHostKey};
use forge_terminal::Terminal;
use forge_tools::transport::{read_frame, write_frame};
use russh::{
    Channel, ChannelId, Pty,
    keys::{
        PrivateKey,
        ssh_key::{Algorithm, PublicKey},
    },
    server::{self, Auth, Msg, Server as _, Session, VerifiedPublicKey},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChannelRole {
    Idle,
    Shell,
    Sftp(bool),
    ExecAgent,
}

pub(super) struct LoopbackState {
    pub(super) host_key: PrivateKey,
    allowed_client_key: Option<PublicKey>,
    allowed_password: Option<String>,
    pub(super) tcp_accepts: AtomicUsize,
    pub(super) last_window: Mutex<(u32, u32)>,
    pub(super) last_term: Mutex<String>,
}

type RoleMap = HashMap<ChannelId, (ChannelRole, Vec<u8>)>;

#[derive(Clone)]
struct LoopbackServer {
    state: Arc<LoopbackState>,
    roles: Arc<tokio::sync::Mutex<RoleMap>>,
}

impl server::Server for LoopbackServer {
    type Handler = Self;

    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self::Handler {
        self.state.tcp_accepts.fetch_add(1, Ordering::SeqCst);
        Self {
            state: self.state.clone(),
            roles: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        }
    }
}

impl server::Handler for LoopbackServer {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        if user == "dev"
            && self
                .state
                .allowed_client_key
                .as_ref()
                .is_some_and(|allowed| allowed.key_data() == key.public_key.key_data())
        {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == "dev"
            && self
                .state
                .allowed_password
                .as_deref()
                .is_some_and(|expected| expected == password)
        {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.roles
            .lock()
            .await
            .insert(channel.id(), (ChannelRole::Idle, Vec::new()));
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        *self.state.last_term.lock().unwrap() = term.to_owned();
        *self.state.last_window.lock().unwrap() = (col_width, row_height);
        session.channel_success(channel)?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        *self.state.last_window.lock().unwrap() = (col_width, row_height);
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Some((role, _)) = self.roles.lock().await.get_mut(&channel) {
            *role = ChannelRole::Shell;
        }
        session.channel_success(channel)?;
        // Emit OSC 7 directory report + visible shell prompt directly to VT parser.
        session.data(
            channel,
            b"\x1b]7;file://rk3566-host/home/dev/sdk\x07READY$ ".to_vec(),
        )?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let cmd = String::from_utf8_lossy(data);
        if cmd.contains("forge-remote-agent") {
            if let Some((role, _)) = self.roles.lock().await.get_mut(&channel) {
                *role = ChannelRole::ExecAgent;
            }
            session.channel_success(channel)?;
        } else {
            if let Some((role, _)) = self.roles.lock().await.get_mut(&channel) {
                *role = ChannelRole::Shell;
            }
            session.channel_success(channel)?;
            session.data(
                channel,
                b"\x1b]7;file://rk3566-host/home/dev/ft-workspace\x07FT_BOOT_OK\r\n".to_vec(),
            )?;
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name == "sftp" {
            if let Some((role, _)) = self.roles.lock().await.get_mut(&channel) {
                *role = ChannelRole::Sftp(false);
            }
            session.channel_success(channel)?;
        } else {
            session.channel_failure(channel)?;
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let mut guard = self.roles.lock().await;
        let Some((role, buf)) = guard.get_mut(&channel) else {
            return Ok(());
        };
        match *role {
            ChannelRole::Shell => {
                buf.extend_from_slice(data);
                if buf.windows(5).any(|w| w == b"BURST") {
                    buf.clear();
                    // Stream 2 MiB of encrypted VT output over the SSH channel
                    let handle = session.handle();
                    tokio::spawn(async move {
                        let line = vec![b'X'; 32 * 1024];
                        for _ in 0..64 {
                            let _ = handle.data(channel, line.clone()).await;
                        }
                        let _ = handle.data(channel, b"\r\nBURST_DONE\r\n".to_vec()).await;
                    });
                } else if buf.windows(4).any(|w| w == b"EXIT") {
                    session.eof(channel)?;
                    session.close(channel)?;
                } else {
                    session.data(channel, data.to_vec())?;
                }
            }
            ChannelRole::ExecAgent => {
                buf.extend_from_slice(data);
                let mut cursor = std::io::Cursor::new(&buf[..]);
                if let Ok(payload) = read_frame(&mut cursor) {
                    let consumed = cursor.position() as usize;
                    buf.drain(..consumed);
                    let mut reply = Vec::new();
                    let mut echoed = b"MUX_ECHO:".to_vec();
                    echoed.extend_from_slice(&payload);
                    write_frame(&mut reply, &echoed).unwrap();
                    session.data(channel, reply)?;
                }
            }
            ChannelRole::Sftp(ref mut first) => {
                buf.extend_from_slice(data);
                while buf.len() >= 4 {
                    let pkt_len = u32::from_be_bytes(buf[..4].try_into().unwrap()) as usize;
                    if buf.len() < 4 + pkt_len {
                        break;
                    }
                    let pkt: Vec<u8> = buf.drain(..4 + pkt_len).collect();
                    let reply = minimal_sftp_reply(&pkt[4..], first);
                    session.data(channel, reply)?;
                }
            }
            ChannelRole::Idle => {}
        }
        Ok(())
    }
}

fn minimal_sftp_reply(pkt: &[u8], first: &mut bool) -> Vec<u8> {
    const SSH_FXP_INIT: u8 = 1;
    const SSH_FXP_VERSION: u8 = 2;
    const SSH_FXP_OPENDIR: u8 = 11;
    const SSH_FXP_READDIR: u8 = 12;
    const SSH_FXP_CLOSE: u8 = 4;
    const SSH_FXP_STATUS: u8 = 101;
    const SSH_FXP_HANDLE: u8 = 102;
    const SSH_FXP_NAME: u8 = 104;

    let kind = pkt[0];
    let id = u32::from_be_bytes(pkt[1..5].try_into().unwrap());
    let mut body = Vec::new();
    match kind {
        SSH_FXP_INIT => {
            body.push(SSH_FXP_VERSION);
            body.extend_from_slice(&3u32.to_be_bytes());
        }
        7 | 8 => {
            // LSTAT / FSTAT
            body.push(105);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&5u32.to_be_bytes());
            body.extend_from_slice(&42u64.to_be_bytes());
            body.extend_from_slice(&0o100644u32.to_be_bytes());
        }
        3 => {
            // OPEN
            body.push(SSH_FXP_HANDLE);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&1u32.to_be_bytes());
            body.push(b'f');
        }
        5 => {
            // READ, including the final EOF check
            let offset = u64::from_be_bytes(pkt[10..18].try_into().unwrap());
            let requested = u32::from_be_bytes(pkt[18..22].try_into().unwrap());
            let count = 42u64.saturating_sub(offset).min(requested as u64) as u32;
            if count == 0 {
                body.push(SSH_FXP_STATUS);
                body.extend_from_slice(&id.to_be_bytes());
                body.extend_from_slice(&1u32.to_be_bytes());
                body.extend_from_slice(&[0; 8]);
            } else {
                body.push(103);
                body.extend_from_slice(&id.to_be_bytes());
                body.extend_from_slice(&count.to_be_bytes());
                body.extend((offset..offset + count as u64).map(|n| n as u8));
            }
        }
        SSH_FXP_OPENDIR => {
            *first = true;
            body.push(SSH_FXP_HANDLE);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&3u32.to_be_bytes());
            body.extend_from_slice(b"dir");
        }
        SSH_FXP_READDIR => {
            // Return one entry for each new directory handle, then EOF.
            if std::mem::take(first) {
                body.push(SSH_FXP_NAME);
                body.extend_from_slice(&id.to_be_bytes());
                body.extend_from_slice(&1u32.to_be_bytes());
                for s in [&b"main.c"[..], &b"-rw-r--r-- 1 dev dev 42 main.c"[..]] {
                    body.extend_from_slice(&(s.len() as u32).to_be_bytes());
                    body.extend_from_slice(s);
                }
                // flags = SSH_FILEXFER_ATTR_SIZE (1) | SSH_FILEXFER_ATTR_PERMISSIONS (4) = 5
                body.extend_from_slice(&5u32.to_be_bytes());
                body.extend_from_slice(&42u64.to_be_bytes());
                body.extend_from_slice(&0o100644u32.to_be_bytes());
            } else {
                body.push(SSH_FXP_STATUS);
                body.extend_from_slice(&id.to_be_bytes());
                body.extend_from_slice(&1u32.to_be_bytes()); // SSH_FX_EOF
                body.extend_from_slice(&0u32.to_be_bytes());
                body.extend_from_slice(&0u32.to_be_bytes());
            }
        }
        SSH_FXP_CLOSE => {
            body.push(SSH_FXP_STATUS);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&0u32.to_be_bytes()); // SSH_FX_OK
            body.extend_from_slice(&0u32.to_be_bytes());
            body.extend_from_slice(&0u32.to_be_bytes());
        }
        _ => {
            body.push(SSH_FXP_STATUS);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&8u32.to_be_bytes()); // SSH_FX_OP_UNSUPPORTED
            body.extend_from_slice(&0u32.to_be_bytes());
            body.extend_from_slice(&0u32.to_be_bytes());
        }
    }
    let mut framed = (body.len() as u32).to_be_bytes().to_vec();
    framed.extend_from_slice(&body);
    framed
}

pub(super) struct RunningServer {
    pub(super) port: u16,
    pub(super) state: Arc<LoopbackState>,
    shutdown: server::RunningServerHandle,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.shutdown.shutdown("test complete".into());
    }
}

pub(super) fn start_server(
    allowed_client_key: Option<PublicKey>,
    allowed_password: Option<&str>,
) -> RunningServer {
    let host_key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let state = Arc::new(LoopbackState {
        host_key: host_key.clone(),
        allowed_client_key,
        allowed_password: allowed_password.map(str::to_owned),
        tcp_accepts: AtomicUsize::new(0),
        last_window: Mutex::new((0, 0)),
        last_term: Mutex::new(String::new()),
    });
    let state_clone = state.clone();
    let (port, shutdown) = super::runtime().block_on(async move {
        let cfg = Arc::new(server::Config {
            auth_rejection_time: Duration::from_millis(10),
            auth_rejection_time_initial: Some(Duration::ZERO),
            window_size: 4 * 1024 * 1024,
            maximum_packet_size: 65535,
            keys: vec![host_key],
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let mut srv = LoopbackServer {
                state: state_clone,
                roles: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            };
            let running = srv.run_on_socket(cfg, &listener);
            let _ = tx.send(running.handle());
            let _ = running.await;
        });
        let handle = rx.await.unwrap();
        (port, handle)
    });
    RunningServer {
        port,
        state,
        shutdown,
    }
}

pub(super) fn screen_text(term: &Terminal) -> String {
    let frame = term.snapshot();
    frame
        .lines
        .iter()
        .map(|row| {
            row.iter()
                .map(|r| r.text.as_str())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn wait_for(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

pub(super) fn test_config(
    destination: String,
    port: u16,
    identity_files: Vec<PathBuf>,
    known_hosts: PathBuf,
    strict: StrictHostKey,
) -> NativeConfig {
    NativeConfig {
        destination,
        hostname: "127.0.0.1".into(),
        host_key_alias: "127.0.0.1".into(),
        port,
        user: "dev".into(),
        identity_files,
        identities_only: true,
        user_known_hosts: vec![known_hosts],
        global_known_hosts: Vec::new(),
        strict_host_key: strict,
        batch_mode: false,
        allow_pubkey: true,
        allow_kbd_interactive: false,
        allow_password: true,
        password_prompts: 2,
        connect_timeout: Duration::from_secs(5),
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 3,
        compression: false,
        term: Terminal::DEFAULT_TERM.into(),
        startup_command: None,
    }
}
