//! Public API integration over encrypted localhost SSH. No ambient SSH config.
use forge_remote::{
    browser::ReadSession,
    diagnostics,
    native_ssh::{NativeConfig, StrictHostKey, connect_terminal, has_live_mux},
};
use russh::keys::{
    PrivateKey,
    ssh_key::{Algorithm, LineEnding},
};
use std::{
    sync::{OnceLock, atomic::Ordering},
    time::Duration,
};
mod common;
use common::*;

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    })
}

fn fixture() -> (tempfile::TempDir, RunningServer, NativeConfig) {
    let dir = tempfile::tempdir().unwrap();
    let identity = dir.path().join("secret_client");
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    key.write_openssh_file(&identity, LineEnding::LF).unwrap();
    let srv = start_server(Some(key.public_key().clone()), None);
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!(
            "[127.0.0.1]:{} {}\n",
            srv.port,
            srv.state.host_key.public_key().to_openssh().unwrap()
        ),
    )
    .unwrap();
    let mut cfg = test_config(
        format!("dev@127.0.0.1:{}", srv.port),
        srv.port,
        vec![identity],
        known,
        StrictHostKey::Yes,
    );
    cfg.batch_mode = true;
    cfg.allow_password = false;
    (dir, srv, cfg)
}

#[test]
fn repeated_directory_reads_reset_and_reopen_share_the_terminal() {
    let (_dir, srv, cfg) = fixture();
    let dest = cfg.destination.clone();
    let term = connect_terminal(cfg, (100, 24)).unwrap();
    assert!(
        wait_for(Duration::from_secs(5), || has_live_mux(&dest)),
        "{}",
        screen_text(&term)
    );
    let mut sftp = ReadSession::default();
    assert!(sftp.list_connected(&dest, ".").is_err());
    assert_eq!(sftp.connections(), 0);
    for n in 1..=2 {
        assert_eq!(sftp.list(&dest, ".").unwrap()[0].name, "main.c");
        assert_eq!(sftp.list_connected(&dest, ".").unwrap()[0].size, 42);
        assert_eq!(sftp.connections(), n);
        sftp.reset();
        assert!(sftp.idle_timeout().is_none());
        assert!(sftp.list_connected(&dest, ".").is_err());
        assert_eq!(sftp.connections(), n);
    }
    assert_eq!(srv.state.tcp_accepts.load(Ordering::SeqCst), 1);
    let report = String::from_utf8(diagnostics::snapshot().unwrap()).unwrap();
    assert!(report.contains("sftp_request"));
    for sensitive in ["main.c", "127.0.0.1", "secret_client", "dev@"] {
        assert!(!report.contains(sensitive));
    }
}

#[test]
fn closing_a_terminal_removes_registration_and_fresh_login_reconnects() {
    let (_dir, srv, cfg) = fixture();
    let dest = cfg.destination.clone();
    for n in 1..=2 {
        let term = connect_terminal(cfg.clone(), (100, 24)).unwrap();
        assert!(wait_for(Duration::from_secs(5), || has_live_mux(&dest)));
        let mut sftp = ReadSession::default();
        assert_eq!(sftp.list(&dest, ".").unwrap().len(), 1);
        drop(sftp);
        drop(term);
        assert!(wait_for(Duration::from_secs(5), || !has_live_mux(&dest)));
        assert_eq!(srv.state.tcp_accepts.load(Ordering::SeqCst), n);
    }
}

#[test]
fn download_validates_eof_and_never_overwrites_a_local_file() {
    let (dir, srv, cfg) = fixture();
    let dest = cfg.destination.clone();
    let term = connect_terminal(cfg, (100, 24)).unwrap();
    assert!(
        wait_for(Duration::from_secs(5), || has_live_mux(&dest)),
        "{}",
        screen_text(&term)
    );
    let local = dir.path().join("main.c");
    let report = forge_remote::browser::download_with_report(&dest, "./main.c", &local).unwrap();
    assert_eq!(report.bytes, 42);
    assert!(!report.reconnected);
    assert_eq!(
        std::fs::read(&local).unwrap(),
        (0..42u8).collect::<Vec<_>>()
    );
    std::fs::write(&local, b"unsaved local edit").unwrap();
    assert!(forge_remote::browser::download(&dest, "./main.c", &local).is_err());
    assert_eq!(std::fs::read(local).unwrap(), b"unsaved local edit");
    assert_eq!(srv.state.tcp_accepts.load(Ordering::SeqCst), 1);
}
