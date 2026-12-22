//! Explicitly enabled, isolated Windows OpenSSH checks. No production hosts,
//! user configuration, persistent host keys, credentials or SSH services.
use super::{Staging, listing};
use crate::{Protocol, connection, openssh};
use std::{
    fs,
    net::TcpListener,
    process::Command,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires Windows OpenSSH ssh.exe and ssh-keygen.exe"]
fn effective_options_and_private_host_file() {
    let dir = Staging::new().unwrap();
    let ssh = openssh("ssh");
    let keygen = openssh("ssh-keygen");
    struct Files<'a>(&'a Staging);
    impl Drop for Files<'_> {
        fn drop(&mut self) {
            for name in ["host_test", "host_test.pub", "test_hosts"] {
                let _ = fs::remove_file(self.0.0.join(name));
            }
        }
    }
    let _files = Files(&dir);
    let key = Command::new(&keygen)
        .current_dir(&dir.0)
        .args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "fixture",
            "-f",
            "host_test",
        ])
        .output()
        .unwrap();
    assert!(key.status.success());
    let public = fs::read_to_string(dir.0.join("host_test.pub")).unwrap();
    fs::write(
        dir.0.join("test_hosts"),
        format!("[127.0.0.1]:23456 {public}"),
    )
    .unwrap();
    for (port, found) in [(23456, true), (23457, false)] {
        let lookup = Command::new(&keygen)
            .current_dir(&dir.0)
            .args(["-F", &format!("[127.0.0.1]:{port}"), "-f", "test_hosts"])
            .output()
            .unwrap();
        assert_eq!(lookup.status.success(), found);
    }
    for protocol in [Protocol::Ssh, Protocol::Sftp, Protocol::BatchSftp] {
        let spec = connection(protocol, "dev@127.0.0.1:23456").unwrap();
        let mut cmd = Command::new(&ssh);
        cmd.current_dir(&dir.0).args([
            "-G",
            "-F",
            "none",
            "-o",
            "UserKnownHostsFile=test_hosts",
            "-o",
            "GlobalKnownHostsFile=none",
        ]);
        // ssh -G parses the same -o options. SFTP spells the port flag -P.
        for arg in spec.args {
            cmd.arg(if arg == "-P" { "-p" } else { &arg });
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success());
        let config = String::from_utf8(out.stdout).unwrap();
        let expected: &[&str] = match protocol {
            Protocol::BatchSftp => &[
                "stricthostkeychecking true",
                "batchmode yes",
                "passwordauthentication no",
                "kbdinteractiveauthentication no",
                "preferredauthentications publickey",
                "connecttimeout 8",
                "serveraliveinterval 5",
                "serveralivecountmax 2",
                "ipqos throughput throughput",
            ],
            Protocol::Sftp => &[
                "stricthostkeychecking ask",
                "connecttimeout 10",
                "serveraliveinterval 15",
                "serveralivecountmax 3",
                "ipqos throughput throughput",
            ],
            Protocol::Ssh => &[
                "stricthostkeychecking ask",
                "connecttimeout 10",
                "serveraliveinterval 15",
                "serveralivecountmax 3",
                "ipqos lowdelay lowdelay",
            ],
        };
        for &entry in expected.iter().chain(&[
            "user dev",
            "hostname 127.0.0.1",
            "port 23456",
            "verifyhostkeydns false",
            "connectionattempts 1",
            "userknownhostsfile test_hosts",
        ]) {
            assert!(
                config.lines().any(|l| l == entry),
                "unexpected ssh -G result for {entry}"
            );
        }
    }
}

#[test]
#[ignore = "runs real Windows OpenSSH against a silent loopback TCP socket"]
fn stalled_handshake_retries_read_once() {
    // Keep the TCP listener bound but never answer the SSH banner. No SSH
    // daemon, host key exchange or authentication is involved.
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let calls = std::cell::Cell::new(0);
    let open = || {
        calls.set(calls.get() + 1);
        let production = super::client(&format!("dev@127.0.0.1:{port}"))?;
        let mut cmd = Command::new(production.get_program());
        cmd.args([
            "-F",
            "none",
            "-o",
            "UserKnownHostsFile=none",
            "-o",
            "GlobalKnownHostsFile=none",
        ]);
        for opt in production.get_args() {
            if opt == "ConnectTimeout=8" {
                cmd.arg("ConnectTimeout=1");
            } else {
                cmd.arg(opt);
            }
        }
        Ok(cmd)
    };
    // Read each client identification while the connection is alive.
    // Windows may reset sockets as soon as the SSH process exits.
    let start = Instant::now();
    listener.set_nonblocking(true).unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let observer = std::thread::spawn(move || {
        use std::io::Read;
        let mut sockets = Vec::new();
        while start.elapsed() < Duration::from_secs(15) {
            if let Ok((mut stream, _)) = listener.accept() {
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut banner = [0; 8];
                stream.read_exact(&mut banner).unwrap();
                assert_eq!(&banner, b"SSH-2.0-");
                sockets.push(stream);
            } else if done_rx.recv_timeout(Duration::from_millis(5)).is_ok() {
                break;
            }
        }
        sockets.len()
    });
    let message = listing(&open, ".").unwrap_err();
    assert!(message.contains("握手超时"), "{message}");
    assert_eq!(calls.get(), 2);
    // The ordinary batch path used for mutations must remain single-shot.
    // A harmless command exercises the same dispatch without writing a file.
    let message = super::run(open().unwrap(), "@pwd\n".into(), Duration::from_secs(5)).unwrap_err();
    assert!(
        message.contains("握手超时") && !message.contains("重试"),
        "{message}"
    );
    done_tx.send(()).unwrap();
    assert_eq!(observer.join().unwrap(), 3);
    assert_eq!(calls.get(), 3);
    assert!(start.elapsed() < Duration::from_secs(15));
}
