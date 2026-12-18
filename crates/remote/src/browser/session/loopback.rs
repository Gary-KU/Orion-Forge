//! An explicit, isolated OpenSSH interop test. No external hosts, personal
//! identities or host files. Only the test payload is served, read-only.
use super::{Channel, Failure, subsystem};
use crate::browser::Staging;
use std::{
    fs,
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Fixture(Staging);
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = &self.0.0;
        for file in [
            "client",
            "client.pub",
            "host",
            "host.pub",
            "known_hosts",
            "export/sample.txt",
            "export/blob.bin",
            "rclone.conf",
        ] {
            let _ = fs::remove_file(root.join(file));
        }
        let _ = fs::remove_dir(root.join("export"));
    }
}

fn keygen(root: &Path, name: &str) {
    let tool = if cfg!(windows) {
        "ssh-keygen.exe"
    } else {
        "ssh-keygen"
    };
    let ssh = PathBuf::from(crate::openssh("ssh"));
    let mut command = Command::new(ssh.with_file_name(tool));
    command
        .current_dir(root)
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f", name])
        .stdin(Stdio::null());
    assert!(command.status().unwrap().success());
}

#[test]
#[ignore = "requires trusted FORGETERM_TEST_RCLONE and OpenSSH with ssh-keygen"]
fn encrypted_sftp_with_pinned_host_and_ephemeral_identity() {
    let binary =
        PathBuf::from(std::env::var_os("FORGETERM_TEST_RCLONE").expect("rclone test binary"));
    assert!(binary.is_absolute() && binary.is_file());
    let fixture = Fixture(Staging::new().unwrap());
    let root = &fixture.0.0;
    keygen(root, "host");
    keygen(root, "client");
    fs::create_dir(root.join("export")).unwrap();
    fs::write(root.join("export/sample.txt"), "测试 🌱").unwrap();
    let data: Vec<u8> = (0..900_000).map(|i| (i % 251) as u8).collect();
    fs::write(root.join("export/blob.bin"), &data).unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let mut server = Command::new(binary);
    server.current_dir(root).env_clear();
    for key in ["SystemRoot", "WINDIR", "TMP", "TEMP", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            server.env(key, value);
        }
    }
    server
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args([
            "serve",
            "sftp",
            "export",
            "--read-only",
            "--addr",
            &addr.to_string(),
            "--key",
            "host",
            "--authorized-keys",
            "client.pub",
            "--config",
            "rclone.conf",
            "--log-level",
            "ERROR",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        server.creation_flags(0x08000000);
    }
    let mut server = Server(server.spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        assert!(
            server.0.try_wait().unwrap().is_none(),
            "fixture server exited"
        );
        if TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "fixture did not listen");
        thread::sleep(Duration::from_millis(20));
    }
    let command = || {
        let ssh = subsystem(&format!("fixture@{addr}")).unwrap();
        let mut cmd = Command::new(ssh.get_program());
        cmd.current_dir(root)
            .args([
                "-F",
                "none",
                "-o",
                "UserKnownHostsFile=known_hosts",
                "-o",
                "GlobalKnownHostsFile=none",
                "-o",
                "IdentitiesOnly=yes",
                "-o",
                "IdentityAgent=none",
                "-i",
                "client",
            ])
            .args(ssh.get_args());
        cmd
    };
    let open = || Channel::connect(command(), Instant::now() + Duration::from_secs(10));
    let pin = |file: &str| {
        let key = fs::read_to_string(root.join(file)).unwrap();
        fs::write(
            root.join("known_hosts"),
            format!("[127.0.0.1]:{} {key}", addr.port()),
        )
        .unwrap();
    };
    pin("client.pub");
    assert!(
        matches!(open(), Err(Failure::HostKey)),
        "incorrect host key was not rejected"
    );
    pin("host.pub");
    let start = Instant::now();
    let mut wire = open().unwrap_or_else(|e| panic!("handshake: {}", e.message()));
    let first = wire.list(".").unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].name, "blob.bin");
    assert_eq!(first[1].name, "sample.txt");
    let cold = start.elapsed().as_micros();
    assert_eq!(wire.read_text("./sample.txt").unwrap(), "测试 🌱");
    let mut times = [0; 9];
    for sample in &mut times {
        let start = Instant::now();
        let entries = wire.list(".").unwrap();
        *sample = start.elapsed().as_micros();
        assert_eq!(entries, first);
    }
    times.sort_unstable();
    println!(
        "loopback OpenSSH: wrong_key_rejected=true publickey=true read_utf8=true first_list_us={cold} reused_n=9 reused_p50_us={}",
        times[4]
    );
    drop(wire);
    #[cfg(windows)]
    let local = root.join("payload");
    #[cfg(unix)]
    let local = root.canonicalize().unwrap().join("payload");
    let mut interrupted = false;
    let report = super::download::fetch(
        || Ok(command()),
        "./blob.bin",
        &local,
        |channel, _| {
            if !interrupted {
                channel.interrupt_fixture();
                interrupted = true;
            }
        },
    )
    .unwrap();
    assert!(report.reconnected);
    assert_eq!(report.verified_prefix, super::channel::WINDOW_BYTES as u64);
    assert_eq!(fs::read(local).unwrap(), data);
    println!(
        "loopback SFTP download: bytes={} verified_prefix={} reconnect=true identical=true",
        report.bytes, report.verified_prefix
    );
}
