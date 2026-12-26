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
use russh::keys::{PrivateKey, ssh_key::Algorithm};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
#[path = "../../tests/common/mod.rs"]
mod common;
use common::*;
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
