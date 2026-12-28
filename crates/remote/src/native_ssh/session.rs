use super::{
    config::{NativeConfig, StrictHostKey},
    known_hosts::{HostKeyStatus, fingerprint, host_token, record_known_host, verify_known_hosts},
    mux::{ClientHandler, await_channel_reply, register, runtime},
};
use bytes::Bytes;
use forge_terminal::{RemoteControl, RemoteInput, RemoteOutput, Terminal};
use russh::{
    ChannelMsg, Disconnect,
    client::{self, AuthResult, KeyboardInteractiveAuthResponse},
    keys::{
        PrivateKeyWithHashAlg, PublicKeyOrCertificate,
        agent::client::AgentClient,
        load_public_key, load_secret_key,
        ssh_key::{Algorithm, PublicKey},
    },
};
use std::{
    net::ToSocketAddrs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const COALESCE_CAP: usize = 128 * 1024;
const PER_ADDR_CAP: Duration = Duration::from_secs(3);

enum ControlCmd {
    Resize(u16, u16),
    Close,
}

struct SshControl {
    tx: tokio::sync::mpsc::UnboundedSender<ControlCmd>,
}

impl RemoteControl for SshControl {
    fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.tx
            .send(ControlCmd::Resize(cols, rows))
            .map_err(|_| "SSH 会话已关闭".to_owned())
    }

    fn close(&self) {
        let _ = self.tx.send(ControlCmd::Close);
    }
}

/// Launch an in-process pure-Rust SSH2 terminal (`russh` -> `alacritty_terminal`)
/// with zero local ConPTY / external `ssh.exe` overhead.
pub fn connect_terminal(cfg: NativeConfig, grid: (u16, u16)) -> Result<Terminal, String> {
    let (terminal, mut output, input) = Terminal::open_remote(grid, &cfg.term, true)?;
    let initial_grid = (grid.0.clamp(2, 512), grid.1.clamp(1, 256));
    runtime().spawn(async move {
        if let Err(msg) = run_session(cfg, initial_grid, &mut output, input).await
            && !output.exited()
        {
            output.feed_local(format!("\r\n\x1b[31m[ForgeTerm SSH] {msg}\x1b[0m\r\n").as_bytes());
        }
        output.finish();
    });
    Ok(terminal)
}

async fn connect_tcp_happy_eyeballs(
    host: &str,
    port: u16,
    budget: Duration,
) -> Result<tokio::net::TcpStream, String> {
    let host_owned = host.to_owned();
    let addrs: Vec<std::net::SocketAddr> = tokio::task::spawn_blocking(move || {
        (host_owned.as_str(), port)
            .to_socket_addrs()
            .map(|it| it.collect::<Vec<_>>())
    })
    .await
    .map_err(|_| "SSH 主机名解析任务中断".to_owned())?
    .map_err(|e| format!("无法解析主机 {host}:{port} ({e})"))?;

    if addrs.is_empty() {
        return Err(format!("主机 {host}:{port} 未返回可用地址"));
    }

    let deadline = Instant::now() + budget;
    let mut last_err = None;
    for (idx, addr) in addrs.iter().copied().enumerate() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let attempt_timeout = if idx + 1 < addrs.len() {
            remaining.min(PER_ADDR_CAP)
        } else {
            remaining
        };
        match tokio::time::timeout(attempt_timeout, tokio::net::TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(e)) => last_err = Some(e.to_string()),
            Err(_) => last_err = Some("连接超时".to_owned()),
        }
    }
    Err(format!(
        "无法连接到 {host}:{port} ({})",
        last_err.unwrap_or_else(|| "连接超时".to_owned())
    ))
}

async fn prompt_line(
    output: &mut RemoteOutput,
    input: &Arc<Mutex<Option<RemoteInput>>>,
    prompt: &str,
    echo: bool,
) -> Result<Zeroizing<String>, String> {
    if !prompt.is_empty() {
        output.feed_local(prompt.as_bytes());
    }
    let rx_arc = input.clone();
    let echo_tx = std::sync::mpsc::sync_channel::<Vec<u8>>(32);
    let (etx, erx) = echo_tx;
    let mut reader_task =
        tokio::task::spawn_blocking(move || -> Result<Zeroizing<String>, String> {
            let guard = rx_arc.lock().unwrap();
            let Some(ref remote_in) = *guard else {
                return Err("终端输入已关闭".into());
            };
            let mut buf = Zeroizing::new(Vec::<u8>::with_capacity(64));
            loop {
                let Some(chunk) = remote_in.recv_timeout(Duration::from_millis(100)) else {
                    return Err("连接已取消".into());
                };
                if chunk.is_empty() {
                    continue;
                }
                for &b in &chunk {
                    match b {
                        0x03 | 0x04 => {
                            let _ = etx.send(b"^C\r\n".to_vec());
                            return Err("用户已取消认证".into());
                        }
                        b'\r' | b'\n' => {
                            let _ = etx.send(b"\r\n".to_vec());
                            let s = String::from_utf8_lossy(&buf).into_owned();
                            return Ok(Zeroizing::new(s));
                        }
                        0x7f | 0x08 => {
                            if let Some(removed) = buf.pop() {
                                // Pop remaining UTF-8 continuation bytes if multi-byte char
                                if removed & 0b1100_0000 == 0b1000_0000 {
                                    while buf
                                        .last()
                                        .is_some_and(|&c| c & 0b1100_0000 == 0b1000_0000)
                                    {
                                        buf.pop();
                                    }
                                    buf.pop();
                                }
                                if echo {
                                    let _ = etx.send(b"\x08 \x08".to_vec());
                                }
                            }
                        }
                        0x15 => {
                            // Ctrl+U: clear entire typed line
                            if echo && !buf.is_empty() {
                                let chars = std::str::from_utf8(&buf)
                                    .map_or(buf.len(), |s| s.chars().count());
                                let mut wipe = Vec::with_capacity(chars * 3);
                                for _ in 0..chars {
                                    wipe.extend_from_slice(b"\x08 \x08");
                                }
                                let _ = etx.send(wipe);
                            }
                            buf.clear();
                        }
                        c if (c >= 0x20 || c == b'\t') && buf.len() < 1024 => {
                            buf.push(c);
                            if echo {
                                let _ = etx.send(vec![c]);
                            }
                        }
                        _ => {}
                    }
                }
            }
        });

    loop {
        while let Ok(bytes) = erx.try_recv() {
            output.feed_local(&bytes);
        }
        tokio::select! {
            res = &mut reader_task => {
                while let Ok(bytes) = erx.try_recv() {
                    output.feed_local(&bytes);
                }
                return res.map_err(|_| "认证输入线程中断".to_owned())?;
            }
            () = tokio::time::sleep(Duration::from_millis(15)) => {
                if output.exited() {
                    return Err("会话已关闭".into());
                }
            }
        }
    }
}

async fn check_and_confirm_host_key(
    cfg: &NativeConfig,
    presented: &PublicKeyOrCertificate,
    output: &mut RemoteOutput,
    input: &Arc<Mutex<Option<RemoteInput>>>,
) -> Result<(), String> {
    let server_key: PublicKey = presented.public_key();
    let fp = fingerprint(&server_key);
    let alg = server_key.algorithm().to_string();
    let mut all_known =
        Vec::with_capacity(cfg.user_known_hosts.len() + cfg.global_known_hosts.len());
    all_known.extend(cfg.user_known_hosts.iter().cloned());
    all_known.extend(cfg.global_known_hosts.iter().cloned());

    match verify_known_hosts(&cfg.host_key_alias, cfg.port, &server_key, &all_known) {
        HostKeyStatus::Trusted => Ok(()),
        HostKeyStatus::Revoked { path, line } => {
            let banner = format!(
                "\r\n\x1b[1;31m@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
                 @       WARNING: REVOKED HOST KEY DETECTED!               @\r\n\
                 @@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\x1b[0m\r\n\
                 Host key for {} ({fp}) is marked @revoked in {}:{line}.\r\n",
                host_token(&cfg.host_key_alias, cfg.port),
                path.display()
            );
            output.feed_local(banner.as_bytes());
            Err("远端主机密钥已被吊销，连接已中止".into())
        }
        HostKeyStatus::Changed {
            path,
            line,
            recorded_fingerprint,
        } => {
            // Even when StrictHostKeyChecking=no, warn loudly; unless StrictHostKey::No,
            // ALWAYS hard-abort to defeat MITM attacks.
            let banner = format!(
                "\r\n\x1b[1;31m@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\r\n\
                 @    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
                 @@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\x1b[0m\r\n\
                 IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\r\n\
                 Host: {}\r\n\
                 Presented {alg} key: {fp}\r\n\
                 Recorded key ({}:{line}): {recorded_fingerprint}\r\n",
                host_token(&cfg.host_key_alias, cfg.port),
                path.display()
            );
            output.feed_local(banner.as_bytes());
            if cfg.strict_host_key == StrictHostKey::No && !cfg.batch_mode {
                Ok(())
            } else {
                Err("远端主机密钥不匹配，已拒绝连接以防止中间人攻击".into())
            }
        }
        HostKeyStatus::Unknown => match cfg.strict_host_key {
            StrictHostKey::No => Ok(()),
            StrictHostKey::Yes => Err(format!(
                "未知主机 {} ({alg} {fp})，StrictHostKeyChecking=yes 已拒绝连接",
                host_token(&cfg.host_key_alias, cfg.port)
            )),
            StrictHostKey::AcceptNew => {
                if let Ok(saved) = record_known_host(
                    &cfg.host_key_alias,
                    cfg.port,
                    &server_key,
                    &cfg.user_known_hosts,
                ) {
                    output.feed_local(
                        format!(
                            "Warning: Permanently added '{}' ({alg}) to {}.\r\n",
                            host_token(&cfg.host_key_alias, cfg.port),
                            saved.display()
                        )
                        .as_bytes(),
                    );
                }
                Ok(())
            }
            StrictHostKey::Ask => {
                if cfg.batch_mode {
                    return Err("BatchMode 已阻止未知主机密钥交互确认".into());
                }
                output.feed_local(
                    format!(
                        "The authenticity of host '{}' can't be established.\r\n\
                         {alg} key fingerprint is {fp}.\r\n",
                        host_token(&cfg.host_key_alias, cfg.port)
                    )
                    .as_bytes(),
                );
                let mut prompt =
                    "Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
                loop {
                    let answer = prompt_line(output, input, prompt, true).await?;
                    let trimmed = answer.trim();
                    if trimmed.eq_ignore_ascii_case("yes") || trimmed == fp {
                        let saved = record_known_host(
                            &cfg.host_key_alias,
                            cfg.port,
                            &server_key,
                            &cfg.user_known_hosts,
                        )?;
                        output.feed_local(
                            format!(
                                "Warning: Permanently added '{}' ({alg}) to the list of known hosts ({}).\r\n",
                                host_token(&cfg.host_key_alias, cfg.port),
                                saved.display()
                            )
                            .as_bytes(),
                        );
                        return Ok(());
                    }
                    if trimmed.eq_ignore_ascii_case("no") {
                        return Err("Host key verification failed.".into());
                    }
                    prompt = "Please type 'yes', 'no' or the fingerprint: ";
                }
            }
        },
    }
}

fn allowed_public_keys_for_identities_only(files: &[PathBuf]) -> Vec<PublicKey> {
    let mut allowed = Vec::new();
    for path in files {
        let mut pub_os = path.as_os_str().to_os_string();
        pub_os.push(".pub");
        let pub_path = PathBuf::from(pub_os);
        if let Ok(pk) = load_public_key(&pub_path) {
            allowed.push(pk);
        } else if let Ok(sk) = load_secret_key(path, None) {
            allowed.push(sk.public_key().clone());
        }
    }
    allowed
}

async fn try_agent_auth(
    cfg: &NativeConfig,
    handle: &mut client::Handle<ClientHandler>,
    rsa_hash: &mut Option<Option<russh::keys::HashAlg>>,
) -> bool {
    let allowed = cfg
        .identities_only
        .then(|| allowed_public_keys_for_identities_only(&cfg.identity_files));
    if allowed.as_ref().is_some_and(Vec::is_empty) {
        return false;
    }

    #[cfg(windows)]
    {
        let mut pipes = Vec::new();
        if let Ok(sock) = std::env::var("SSH_AUTH_SOCK")
            && !sock.trim().is_empty()
        {
            pipes.push(sock);
        }
        pipes.push(r"\\.\pipe\openssh-ssh-agent".to_owned());
        for pipe in pipes {
            if let Ok(client) = AgentClient::connect_named_pipe(&pipe).await
                && try_one_agent(cfg, handle, client.dynamic(), allowed.as_deref(), rsa_hash).await
            {
                return true;
            }
        }
        if let Ok(client) = AgentClient::connect_pageant().await
            && try_one_agent(cfg, handle, client.dynamic(), allowed.as_deref(), rsa_hash).await
        {
            return true;
        }
    }

    #[cfg(unix)]
    {
        if let Ok(client) = AgentClient::connect_env().await
            && try_one_agent(cfg, handle, client.dynamic(), allowed.as_deref(), rsa_hash).await
        {
            return true;
        }
    }

    false
}

async fn try_one_agent(
    cfg: &NativeConfig,
    handle: &mut client::Handle<ClientHandler>,
    mut agent: AgentClient<Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin>>,
    allowed: Option<&[PublicKey]>,
    rsa_hash: &mut Option<Option<russh::keys::HashAlg>>,
) -> bool {
    if let Some(binding) = handle.agent_session_binding().cloned() {
        let _ = agent.bind_session(&binding, false).await;
    }
    let Ok(identities) = agent.request_identities().await else {
        return false;
    };
    for identity in identities {
        let pubkey = identity.public_key().into_owned();
        if let Some(filter) = allowed
            && !filter.iter().any(|k| k.key_data() == pubkey.key_data())
        {
            continue;
        }
        let hash_alg = if matches!(pubkey.algorithm(), Algorithm::Rsa { .. }) {
            resolve_rsa_hash(handle, rsa_hash).await
        } else {
            None
        };
        match identity {
            russh::keys::agent::AgentIdentity::PublicKey { key, .. } => {
                if let Ok(AuthResult::Success) = handle
                    .authenticate_publickey_with(&cfg.user, key, hash_alg, &mut agent)
                    .await
                {
                    return true;
                }
            }
            russh::keys::agent::AgentIdentity::Certificate { certificate, .. } => {
                if let Ok(AuthResult::Success) = handle
                    .authenticate_certificate_with(&cfg.user, certificate, hash_alg, &mut agent)
                    .await
                {
                    return true;
                }
            }
        }
    }
    false
}

async fn resolve_rsa_hash(
    handle: &client::Handle<ClientHandler>,
    cached: &mut Option<Option<russh::keys::HashAlg>>,
) -> Option<russh::keys::HashAlg> {
    if let Some(val) = *cached {
        return val;
    }
    let alg = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .unwrap_or(Some(russh::keys::HashAlg::Sha256));
    *cached = Some(alg);
    alg
}

fn load_identity_with_passphrase(
    path: &Path,
    passphrase: Option<&str>,
) -> Result<russh::keys::PrivateKey, russh::keys::Error> {
    load_secret_key(path, passphrase)
}

async fn authenticate_session(
    cfg: &NativeConfig,
    handle: &mut client::Handle<ClientHandler>,
    output: &mut RemoteOutput,
    input: &Arc<Mutex<Option<RemoteInput>>>,
) -> Result<(), String> {
    let mut rsa_hash: Option<Option<russh::keys::HashAlg>> = None;

    if cfg.allow_pubkey {
        if try_agent_auth(cfg, handle, &mut rsa_hash).await {
            return Ok(());
        }
        for key_path in &cfg.identity_files {
            if !key_path.is_file() {
                continue;
            }
            let loaded = match load_identity_with_passphrase(key_path, None) {
                Ok(key) => Some(key),
                Err(russh::keys::Error::KeyIsEncrypted) if !cfg.batch_mode => {
                    let mut unlocked = None;
                    for attempt in 0..3 {
                        let prompt = if attempt == 0 {
                            format!("Enter passphrase for key '{}': ", key_path.display())
                        } else {
                            format!("Bad passphrase, try again for '{}': ", key_path.display())
                        };
                        let pass = prompt_line(output, input, &prompt, false).await?;
                        if pass.is_empty() {
                            break;
                        }
                        if let Ok(key) = load_identity_with_passphrase(key_path, Some(&pass)) {
                            unlocked = Some(key);
                            break;
                        }
                    }
                    unlocked
                }
                Err(_) => None,
            };
            let Some(private_key) = loaded else {
                continue;
            };
            let hash_alg = if matches!(private_key.algorithm(), Algorithm::Rsa { .. }) {
                resolve_rsa_hash(handle, &mut rsa_hash).await
            } else {
                None
            };
            let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(private_key), hash_alg);
            if let Ok(AuthResult::Success) =
                handle.authenticate_publickey(&cfg.user, key_with_alg).await
            {
                return Ok(());
            }
        }
    }

    if cfg.allow_kbd_interactive
        && let Ok(mut resp) = handle
            .authenticate_keyboard_interactive_start(&cfg.user, None::<String>)
            .await
    {
        for _round in 0..8 {
            match resp {
                KeyboardInteractiveAuthResponse::Success => return Ok(()),
                KeyboardInteractiveAuthResponse::Failure { .. } => break,
                KeyboardInteractiveAuthResponse::InfoRequest {
                    name,
                    instructions,
                    prompts,
                } => {
                    if !name.trim().is_empty() {
                        output.feed_local(format!("{}\r\n", name.trim()).as_bytes());
                    }
                    if !instructions.trim().is_empty() {
                        output.feed_local(format!("{}\r\n", instructions.trim()).as_bytes());
                    }
                    let mut answers = Vec::with_capacity(prompts.len());
                    let mut zeroizers = Vec::with_capacity(prompts.len());
                    for p in prompts {
                        if p.prompt.is_empty() {
                            answers.push(String::new());
                        } else {
                            let val = prompt_line(output, input, &p.prompt, p.echo).await?;
                            answers.push((*val).clone());
                            zeroizers.push(val);
                        }
                    }
                    resp = handle
                        .authenticate_keyboard_interactive_respond(answers)
                        .await
                        .map_err(|e| format!("键盘交互认证失败: {e}"))?;
                    drop(zeroizers);
                }
            }
        }
    }

    if cfg.allow_password {
        // Match the interactive ssh experience: a wrong password is not a
        // reason to tear down the terminal. Keep prompting until the password
        // succeeds or the user presses Ctrl+C (handled by prompt_line).
        let mut attempt = 0usize;
        loop {
            if attempt > 0 {
                output.feed_local(b"Permission denied, please try again.\r\n");
            }
            let prompt = format!("{}@{}'s password: ", cfg.user, cfg.hostname);
            let mut pass = prompt_line(output, input, &prompt, false).await?;
            let auth_res = handle
                .authenticate_password(&cfg.user, pass.as_str())
                .await
                .map_err(|e| format!("密码认证通信中断: {e}"))?;
            zeroize::Zeroize::zeroize(&mut *pass);
            if matches!(auth_res, AuthResult::Success) {
                return Ok(());
            }
            attempt = attempt.saturating_add(1);
        }
    }

    Err(format!(
        "{}@{} 认证失败（Permission denied）",
        cfg.user, cfg.hostname
    ))
}

fn append_channel_msg(msg: ChannelMsg, batch: &mut Vec<u8>, closed: &mut bool) {
    match msg {
        ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
            batch.extend_from_slice(&data);
        }
        ChannelMsg::Eof | ChannelMsg::Close => {
            *closed = true;
        }
        _ => {}
    }
}

fn try_wait(read_half: &mut russh::ChannelReadHalf) -> Option<Option<ChannelMsg>> {
    let fut = read_half.wait();
    tokio::pin!(fut);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match std::future::Future::poll(fut, &mut cx) {
        std::task::Poll::Ready(msg) => Some(msg),
        std::task::Poll::Pending => None,
    }
}

async fn run_session(
    cfg: NativeConfig,
    initial_grid: (u16, u16),
    output: &mut RemoteOutput,
    remote_input: RemoteInput,
) -> Result<(), String> {
    use crate::diagnostics::{Operation, Timer};
    let tcp = Timer::start(Operation::SshConnect)
        .result(connect_tcp_happy_eyeballs(&cfg.hostname, cfg.port, cfg.connect_timeout).await)?;

    let mut preferred = russh::Preferred::default();
    if !cfg.compression {
        preferred.compression = std::borrow::Cow::Borrowed(&[russh::compression::NONE]);
    }
    let client_cfg = Arc::new(client::Config {
        window_size: 4 * 1024 * 1024,
        maximum_packet_size: 65535,
        channel_buffer_size: 256,
        preferred,
        keepalive_interval: cfg.keepalive_interval,
        keepalive_max: cfg.keepalive_max,
        nodelay: true,
        ..Default::default()
    });

    let server_key_slot = Arc::new(Mutex::new(None));
    let handler = ClientHandler {
        server_key_slot: server_key_slot.clone(),
    };

    let mut handle = tokio::time::timeout(
        cfg.connect_timeout,
        client::connect_stream(client_cfg, tcp, handler),
    )
    .await
    .map_err(|_| format!("SSH 密钥交换超时 ({}:{})", cfg.hostname, cfg.port))?
    .map_err(|e| format!("SSH 握手失败: {e}"))?;

    let presented = server_key_slot
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| "服务端未提供主机公钥".to_owned())?;

    let shared_input = Arc::new(Mutex::new(Some(remote_input)));
    if let Err(err) = Timer::start(Operation::HostVerification)
        .result(check_and_confirm_host_key(&cfg, &presented, output, &shared_input).await)
    {
        let _ = handle
            .disconnect(Disconnect::HostKeyNotVerifiable, "host key rejected", "en")
            .await;
        return Err(err);
    }

    if let Err(err) = Timer::start(Operation::Authentication)
        .result(authenticate_session(&cfg, &mut handle, output, &shared_input).await)
    {
        let _ = handle
            .disconnect(Disconnect::ByApplication, "auth failed", "en")
            .await;
        return Err(err);
    }

    // Wrap the authenticated handle in Arc and register it for instant single-TCP
    // channel multiplexing (SFTP + save + clangd/jdtls/ctags + git graph + search)!
    let handle = Arc::new(handle);
    let _mux_guard = register(&cfg.destination, handle.clone());

    let mut channel = tokio::time::timeout(cfg.connect_timeout, handle.channel_open_session())
        .await
        .map_err(|_| "打开 SSH 会话通道超时".to_owned())?
        .map_err(|e| format!("无法打开 SSH 会话通道: {e}"))?;

    let mut early_out = Vec::new();
    let mut early_err = Vec::new();
    let pty_grid = output.current_grid();
    let pty_cols = if pty_grid.0 >= 2 {
        pty_grid.0
    } else {
        initial_grid.0
    };
    let pty_rows = if pty_grid.1 >= 2 {
        pty_grid.1
    } else {
        initial_grid.1
    };
    channel
        .request_pty(
            true,
            &cfg.term,
            u32::from(pty_cols),
            u32::from(pty_rows),
            0,
            0,
            &[],
        )
        .await
        .map_err(|e| format!("申请远端 PTY 失败: {e}"))?;
    await_channel_reply(&mut channel, &mut early_out, &mut early_err).await?;

    if let Some(ref startup_cmd) = cfg.startup_command {
        channel
            .exec(true, startup_cmd.as_bytes())
            .await
            .map_err(|e| format!("启动远端 ft 会话失败: {e}"))?;
    } else {
        channel
            .request_shell(true)
            .await
            .map_err(|e| format!("启动远端登录 Shell 失败: {e}"))?;
    }
    await_channel_reply(&mut channel, &mut early_out, &mut early_err).await?;

    let (mut read_half, write_half) = channel.split();
    let (ctrl_tx, mut ctrl_rx) = tokio::sync::mpsc::unbounded_channel::<ControlCmd>();
    output.install_control(Box::new(SshControl { tx: ctrl_tx }));

    // Take exclusive ownership of RemoteInput for the full-duplex keystroke pump.
    let owned_input = shared_input
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| "终端输入通道不可用".to_owned())?;
    let (key_tx, mut key_rx) = tokio::sync::mpsc::channel::<Bytes>(128);
    std::thread::Builder::new()
        .name("ssh-input".into())
        .spawn(move || {
            while let Some(data) = owned_input.recv() {
                if key_tx.blocking_send(Bytes::from(data)).is_err() {
                    owned_input.mark_write_failed();
                    break;
                }
            }
        })
        .map_err(|e| format!("无法启动 SSH 输入线程: {e}"))?;

    let handle_for_writer = handle.clone();
    let writer_task = runtime().spawn(async move {
        loop {
            tokio::select! {
                biased;
                cmd = ctrl_rx.recv() => {
                    match cmd {
                        Some(ControlCmd::Resize(cols, rows)) => {
                            let _ = write_half
                                .window_change(u32::from(cols), u32::from(rows), 0, 0)
                                .await;
                        }
                        Some(ControlCmd::Close) | None => {
                            let _ = write_half.close().await;
                            let _ = handle_for_writer
                                .disconnect(Disconnect::ByApplication, "tab closed", "en")
                                .await;
                            break;
                        }
                    }
                }
                maybe_bytes = key_rx.recv() => {
                    let Some(bytes) = maybe_bytes else {
                        break;
                    };
                    if write_half.data_bytes(bytes).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    for chunk in early_out {
        output.feed_remote(&chunk);
    }
    if !early_err.is_empty() {
        output.feed_remote(&early_err);
    }

    // Direct TCP -> russh decrypt -> coalesced 128 KiB VT batch -> Alacritty Term!
    let mut batch = Vec::with_capacity(COALESCE_CAP);
    loop {
        let Some(first) = read_half.wait().await else {
            break;
        };
        batch.clear();
        let mut closed = false;
        append_channel_msg(first, &mut batch, &mut closed);

        // Drain any immediately ready decrypted packets up to 128 KiB so one
        // Alacritty grid lock processes the whole burst at maximum throughput!
        while !closed && batch.len() < COALESCE_CAP {
            match try_wait(&mut read_half) {
                Some(Some(next)) => append_channel_msg(next, &mut batch, &mut closed),
                Some(None) => {
                    closed = true;
                    break;
                }
                None => break,
            }
        }

        if !batch.is_empty() {
            output.feed_remote(&batch);
        }
        if closed || output.exited() {
            break;
        }
    }

    writer_task.abort();
    Ok(())
}
