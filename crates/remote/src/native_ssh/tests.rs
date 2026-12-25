use super::{
    LaunchPlan, NativeConfig, StrictHostKey,
    config::split_ssh_path_list,
    connect_terminal, has_live_mux,
    known_hosts::{HostKeyStatus, record_known_host, verify_known_hosts},
    mux::runtime,
    open_exec_tool, plan_interactive,
};
use crate::browser::ReadSession;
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
    path::{Path, PathBuf},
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
    Sftp,
    ExecAgent,
}

struct LoopbackState {
    host_key: PrivateKey,
    allowed_client_key: Option<PublicKey>,
    allowed_password: Option<String>,
    tcp_accepts: AtomicUsize,
    last_window: Mutex<(u32, u32)>,
    last_term: Mutex<String>,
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
                *role = ChannelRole::Sftp;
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
            ChannelRole::Sftp => {
                buf.extend_from_slice(data);
                while buf.len() >= 4 {
                    let pkt_len = u32::from_be_bytes(buf[..4].try_into().unwrap()) as usize;
                    if buf.len() < 4 + pkt_len {
                        break;
                    }
                    let pkt: Vec<u8> = buf.drain(..4 + pkt_len).collect();
                    let reply = minimal_sftp_reply(&pkt[4..]);
                    session.data(channel, reply)?;
                }
            }
            ChannelRole::Idle => {}
        }
        Ok(())
    }
}

fn minimal_sftp_reply(pkt: &[u8]) -> Vec<u8> {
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
        SSH_FXP_OPENDIR => {
            body.push(SSH_FXP_HANDLE);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&3u32.to_be_bytes());
            body.extend_from_slice(b"dir");
        }
        SSH_FXP_READDIR => {
            // Request 1 after INIT(0), OPENDIR(1) is id==2 -> return 1 regular file; next -> EOF
            if id == 2 {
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

struct RunningServer {
    port: u16,
    state: Arc<LoopbackState>,
    shutdown: server::RunningServerHandle,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.shutdown.shutdown("test complete".into());
    }
}

fn start_server(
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
    let (port, shutdown) = runtime().block_on(async move {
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

fn screen_text(term: &Terminal) -> String {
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

fn wait_for(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn test_config(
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

#[test]
fn ssh_path_list_preserves_spaces_in_windows_user_profile() {
    let list = split_ssh_path_list(
        r"C:\Users\Jane Doe/.ssh/known_hosts C:\Users\Jane Doe/.ssh/known_hosts2 ~/extra_hosts",
        Some(Path::new(r"C:\Users\Jane Doe")),
    );
    assert_eq!(
        list,
        vec![
            PathBuf::from(r"C:\Users\Jane Doe/.ssh/known_hosts"),
            PathBuf::from(r"C:\Users\Jane Doe/.ssh/known_hosts2"),
            PathBuf::from(r"C:\Users\Jane Doe").join("extra_hosts"),
        ]
    );
}

#[test]
fn plan_resolves_standard_ssh_spec_and_respects_openssh_override() {
    let spec = crate::ssh("dev@127.0.0.1:2222").unwrap();
    let plan = plan_interactive("dev@127.0.0.1:2222", &spec, Terminal::DEFAULT_TERM).unwrap();
    match plan {
        LaunchPlan::Native(cfg) => {
            assert_eq!(cfg.user, "dev");
            assert_eq!(cfg.port, 2222);
            assert_eq!(cfg.term, "xterm-256color");
        }
        LaunchPlan::FallbackOpenSsh => {
            // Only acceptable if the user's machine ~/.ssh/config globally sets ProxyJump/ProxyCommand.
        }
    }
}

#[test]
fn host_key_changed_hard_aborts_before_any_auth() {
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    let wrong_server_key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let srv = start_server(None, Some("top-secret"));
    record_known_host(
        "127.0.0.1",
        srv.port,
        wrong_server_key.public_key(),
        std::slice::from_ref(&known),
    )
    .unwrap();

    assert!(matches!(
        verify_known_hosts(
            "127.0.0.1",
            srv.port,
            srv.state.host_key.public_key(),
            std::slice::from_ref(&known)
        ),
        HostKeyStatus::Changed { .. }
    ));

    let cfg = test_config(
        format!("dev@127.0.0.1:{}", srv.port),
        srv.port,
        Vec::new(),
        known,
        StrictHostKey::Ask,
    );
    let term = connect_terminal(cfg, (100, 24)).unwrap();
    assert!(
        wait_for(Duration::from_secs(5), || term.exited()),
        "terminal must abort immediately on changed host key"
    );
    let text = screen_text(&term);
    assert!(
        text.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "missing MITM warning banner: {text}"
    );
}

#[test]
fn interactive_host_confirm_and_masked_password_auth_never_echo_secret() {
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    let secret = "S3cr3t-RK3566-Pass!";
    let srv = start_server(None, Some(secret));
    let dest = format!("dev@127.0.0.1:{}", srv.port);
    let cfg = test_config(
        dest,
        srv.port,
        Vec::new(),
        known.clone(),
        StrictHostKey::Ask,
    );

    let mut term = connect_terminal(cfg, (100, 24)).unwrap();
    assert!(
        wait_for(Duration::from_secs(5), || {
            screen_text(&term).contains("Are you sure you want to continue connecting")
        }),
        "expected interactive known_hosts prompt, got: {}",
        screen_text(&term)
    );
    assert!(term.send(b"yes\r"));

    assert!(
        wait_for(Duration::from_secs(5), || {
            screen_text(&term).contains("password:")
        }),
        "expected masked password prompt, got: {}",
        screen_text(&term)
    );
    assert!(term.send(format!("{secret}\r").as_bytes()));

    assert!(
        wait_for(Duration::from_secs(5), || {
            term.working_directory().as_deref() == Some("/home/dev/sdk")
                && screen_text(&term).contains("READY$")
        }),
        "expected authenticated PTY prompt + OSC 7 cwd, got: {}",
        screen_text(&term)
    );

    let rendered = screen_text(&term);
    assert!(
        !rendered.contains(secret),
        "password must NEVER be echoed to the terminal grid: {rendered}"
    );
    assert_eq!(
        verify_known_hosts(
            "127.0.0.1",
            srv.port,
            srv.state.host_key.public_key(),
            std::slice::from_ref(&known)
        ),
        HostKeyStatus::Trusted,
        "accepted host key must be persisted to known_hosts"
    );

    // Dynamic window_change resize over SSH2
    term.resize(132, 43);
    assert!(
        wait_for(Duration::from_secs(2), || {
            *srv.state.last_window.lock().unwrap() == (132, 43)
        }),
        "expected SSH2 window_change(132, 43)"
    );
}

#[test]
fn password_failures_keep_prompting_past_the_initial_prompt_count() {
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    let secret = "right-password-after-mistakes";
    let srv = start_server(None, Some(secret));
    record_known_host(
        "127.0.0.1",
        srv.port,
        srv.state.host_key.public_key(),
        std::slice::from_ref(&known),
    )
    .unwrap();
    let dest = format!("dev@127.0.0.1:{}", srv.port);
    let mut cfg = test_config(dest, srv.port, Vec::new(), known, StrictHostKey::Yes);
    cfg.password_prompts = 2;
    let mut term = connect_terminal(cfg, (100, 24)).unwrap();
    assert!(
        wait_for(Duration::from_secs(5), || {
            screen_text(&term).contains("password:")
        }),
        "expected initial password prompt"
    );
    for attempt in 1..=4 {
        assert!(term.send(b"wrong-password\r"));
        assert!(
            wait_for(Duration::from_secs(5), || {
                screen_text(&term).matches("Permission denied").count() >= attempt
                    && screen_text(&term).contains("password:")
            }),
            "expected retry prompt after failure {attempt}, got: {}",
            screen_text(&term)
        );
    }
    assert!(term.send(format!("{secret}\r").as_bytes()));
    assert!(
        wait_for(Duration::from_secs(5), || {
            term.working_directory().as_deref() == Some("/home/dev/sdk")
                && screen_text(&term).contains("READY$")
        }),
        "expected success after more than the configured initial prompts: {}",
        screen_text(&term)
    );
    assert!(!screen_text(&term).contains(secret));
}

#[test]
fn single_tcp_multiplexes_pty_vt_burst_sftp_and_remote_agent() {
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    let key_path = dir.path().join("id_ed25519");
    let client_key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    client_key
        .write_openssh_file(&key_path, russh::keys::ssh_key::LineEnding::LF)
        .unwrap();

    let srv = start_server(Some(client_key.public_key().clone()), None);
    record_known_host(
        "127.0.0.1",
        srv.port,
        srv.state.host_key.public_key(),
        std::slice::from_ref(&known),
    )
    .unwrap();

    let dest = format!("dev@127.0.0.1:{}", srv.port);
    let cfg = test_config(
        dest.clone(),
        srv.port,
        vec![key_path],
        known,
        StrictHostKey::Yes,
    );
    let mut term = connect_terminal(cfg, (120, 30)).unwrap();

    assert!(
        wait_for(Duration::from_secs(5), || {
            has_live_mux(&dest) && screen_text(&term).contains("READY$")
        }),
        "expected live mux registration + shell prompt, got: {}",
        screen_text(&term)
    );
    assert_eq!(*srv.state.last_term.lock().unwrap(), "xterm-256color");

    // 1) Multiplexed SFTP v3 directory listing over the EXACT SAME TCP connection!
    let mut sftp = ReadSession::default();
    let entries = sftp.list(&dest, ".").expect("multiplexed SFTP v3 list");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "main.c");
    assert_eq!(entries[0].size, 42);

    // 2) Multiplexed framed remote-agent exec channel over the EXACT SAME TCP connection!
    let mux_open_start = Instant::now();
    let proc = open_exec_tool(
        &dest,
        "./.local/bin/forge-remote-agent --index-stdio",
        Duration::from_secs(5),
    )
    .expect("live mux session found")
    .expect("multiplexed exec channel opened");
    let mux_open_ms = mux_open_start.elapsed().as_secs_f64() * 1000.0;
    proc.send(b"PING_RK3566".to_vec()).unwrap();
    let reply = proc.recv(Duration::from_secs(5)).unwrap();
    assert_eq!(reply, b"MUX_ECHO:PING_RK3566");
    drop(proc);

    // 3) High-throughput direct encrypted SSH2 -> Alacritty VT burst (2 MiB, zero ConPTY)
    let start = Instant::now();
    assert!(term.send(b"BURST\r"));
    assert!(
        wait_for(Duration::from_secs(5), || {
            screen_text(&term).contains("BURST_DONE")
        }),
        "expected 2 MiB direct VT burst completion"
    );
    let elapsed = start.elapsed();
    let mib_per_sec = 2.0 / elapsed.as_secs_f64().max(1e-6);
    eprintln!(
        "[native_ssh] mux_exec_open={mux_open_ms:.2} ms, direct_vt_2MiB={:.2} ms ({mib_per_sec:.1} MiB/s), tcp_accepts={}",
        elapsed.as_secs_f64() * 1000.0,
        srv.state.tcp_accepts.load(Ordering::SeqCst)
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "2 MiB encrypted VT stream took unexpectedly long: {elapsed:?}"
    );

    // Verify ALL THREE channels (PTY + SFTP + remote-agent) shared ONE single TCP connection!
    assert_eq!(
        srv.state.tcp_accepts.load(Ordering::SeqCst),
        1,
        "PTY, SFTP, and remote-agent must multiplex over a single TCP socket!"
    );

    // Dropping the terminal tab unregisters the mux handle cleanly.
    drop(term);
    assert!(
        wait_for(Duration::from_secs(2), || !has_live_mux(&dest)),
        "mux registration must clean up when the owning SSH tab closes"
    );
}
