use super::*;
use crate::browser::Staging;
use std::fs;

// A numbered wire makes a new handshake observable even on systems without
// OpenSSH. Passive requests must never invoke the connect closure.
fn request(pool: &mut Pool<u64>, host: &str, access: Access) -> Result<u64> {
    let next = pool.connections + 1;
    pool.run(
        host,
        access,
        || {
            assert!(matches!(access, Access::AllowConnect));
            Ok(next)
        },
        Ok,
        |wire| Ok(*wire),
    )
}

#[test]
fn pool_alternates_hosts_by_exact_destination_and_evicts_only_lru() {
    use Access::{AllowConnect, ExistingOnly};
    let mut pool = Pool::default();
    for _ in 0..5 {
        assert_eq!(request(&mut pool, "dev@112", AllowConnect), Ok(1));
        assert_eq!(request(&mut pool, "dev@113", AllowConnect), Ok(2));
    }
    for host in ["DEV@112", "dev@112:22", "112", "dev@118"] {
        assert!(request(&mut pool, host, ExistingOnly).is_err());
    }
    assert_eq!(pool.connections, 2);
    assert_eq!(request(&mut pool, "dev@118", AllowConnect), Ok(3));
    assert_eq!(request(&mut pool, "dev@112:22", AllowConnect), Ok(4));
    assert_eq!(request(&mut pool, "dev@112", ExistingOnly), Ok(1));
    // Invalid destinations cannot evict a healthy connection.
    assert!(
        pool.run(
            "-bad",
            AllowConnect,
            || Err("bad host".into()),
            Ok,
            |_| Ok(())
        )
        .is_err()
    );
    assert_eq!(pool.connections, 4);
    assert_eq!(pool.entries.len(), 4);
    assert_eq!(request(&mut pool, "dev@119", AllowConnect), Ok(5));
    assert_eq!(pool.entries.len(), 4);
    assert!(request(&mut pool, "dev@113", ExistingOnly).is_err());
    for (host, id) in [
        ("dev@112", 1),
        ("dev@118", 3),
        ("dev@112:22", 4),
        ("dev@119", 5),
    ] {
        assert_eq!(request(&mut pool, host, ExistingOnly), Ok(id));
    }
    assert_eq!(pool.connections, 5);
}

#[test]
fn pool_reaps_lru_before_starting_fifth_handshake() {
    use std::rc::Rc;
    let probe = Rc::new(());
    let mut pool = Pool::default();
    for host in ["a", "b", "c", "d", "e"] {
        let result = pool.run(
            host,
            Access::AllowConnect,
            || Ok(()),
            |()| {
                // One Rc is the probe, the others are all currently live wires.
                assert!(Rc::strong_count(&probe) - 1 < MAX_HOSTS);
                if host == "e" {
                    return Err(Failure::HostKey);
                }
                Ok(probe.clone())
            },
            |_| Ok(()),
        );
        assert_eq!(
            result,
            if host == "e" {
                Err(Failure::HostKey)
            } else {
                Ok(())
            }
        );
    }
    assert_eq!(pool.connections, 4);
    assert_eq!(Rc::strong_count(&probe), 4);
    assert_eq!(
        pool.entries
            .iter()
            .map(|e| e.host.as_str())
            .collect::<Vec<_>>(),
        ["b", "c", "d"]
    );
}

#[test]
fn pool_isolates_protocol_and_transport_errors_without_reusing_failed_wire() {
    use Access::{AllowConnect, ExistingOnly};
    let mut pool = Pool::default();
    assert_eq!(request(&mut pool, "a", AllowConnect), Ok(1));
    assert_eq!(request(&mut pool, "b", AllowConnect), Ok(2));
    for err in [Failure::from(BAD), Failure::Disconnected, Failure::Deadline] {
        let next = pool.connections + 1;
        let result: Result<()> = pool.run(
            "a",
            ExistingOnly,
            || panic!(),
            Ok,
            |wire| {
                *wire = 999;
                Err(err)
            },
        );
        assert!(result.is_err());
        assert!(request(&mut pool, "a", ExistingOnly).is_err());
        assert_eq!(request(&mut pool, "b", ExistingOnly), Ok(2));
        assert_eq!(request(&mut pool, "a", AllowConnect), Ok(next));
    }
    assert_eq!(pool.connections, 5);
}

#[test]
fn pool_expires_each_host_at_its_own_deadline_and_rejects_passive_relogin() {
    use Access::{AllowConnect, ExistingOnly};
    let mut pool = Pool::default();
    assert_eq!(request(&mut pool, "a", AllowConnect), Ok(1));
    assert_eq!(request(&mut pool, "b", AllowConnect), Ok(2));
    let now = Instant::now();
    pool.entries[0].expires = now;
    pool.entries[1].expires = now + IDLE;
    assert!(request(&mut pool, "a", ExistingOnly).is_err());
    assert_eq!(pool.expire(now), Some(IDLE));
    assert_eq!(pool.expire(now + IDLE), None);
    assert!(request(&mut pool, "b", ExistingOnly).is_err());
    assert_eq!(pool.connections, 2);
    assert_eq!(request(&mut pool, "b", AllowConnect), Ok(3));
}

#[test]
fn strict_ssh_arguments_and_no_shell_command() {
    assert!(subsystem("-oProxyCommand=foo").is_err());
    let cmd = subsystem("dev@[::1]:2222").unwrap();
    let args = cmd
        .get_args()
        .map(|s| s.to_str().unwrap())
        .collect::<Vec<_>>();
    for key in [
        "StrictHostKeyChecking=yes",
        "BatchMode=yes",
        "PreferredAuthentications=publickey",
        "ControlPath=none",
        "ForwardAgent=no",
        "ClearAllForwardings=yes",
        "PermitLocalCommand=no",
        "RemoteCommand=none",
        "PasswordAuthentication=no",
        "KbdInteractiveAuthentication=no",
        "IPQoS=throughput",
    ] {
        assert!(args.windows(2).any(|pair| pair == ["-o", key]));
    }
    assert!(!args.contains(&"StrictHostKeyChecking=ask"));
    assert!(args.contains(&"-s") && args.contains(&"-T"));
    assert!(args.ends_with(&["-p", "2222", "--", "dev@::1", "sftp"]));
}

#[test]
fn reject_traversal_and_ambiguous_names_before_connecting() {
    let mut client = ReadSession::default();
    for path in [
        "/abs", "~admin", "../out", "./a/../b", "./a/./b", "./a//b", "./a/", "./../z", "./a\0b",
        "./x\\out", "./a:b",
    ] {
        assert!(client.list("-reject", path).is_err());
        assert!(validate(path, true).is_err());
    }
    for name in [
        "",
        ".",
        "..",
        "x/child",
        " a",
        "x ",
        "a\u{202e}b",
        "\u{2069}a",
        "a\rb",
        "x?",
        "a:\\b",
        "~root",
    ] {
        assert!(directory_path(".", name).is_err(), "{name}");
    }
    assert!(directory_path(".", &"z".repeat(256)).is_err());
    assert!(directory_path(&format!(".{}", "/x".repeat(48)), "next").is_err());
    assert_eq!(directory_path("./a b", "日志").unwrap(), "./a b/日志");
    assert!(client.mkdir("bad", "./../write").is_err());
    assert_eq!(client.connections(), 0);
}

#[test]
fn duplicate_leaf_across_kinds_is_rejected() {
    let entry = Entry {
        name: "item".into(),
        is_dir: true,
        size: 0,
    };
    assert!(
        sort_unique(&mut [
            entry.clone(),
            Entry {
                is_dir: false,
                ..entry
            }
        ])
        .is_err()
    );
}

#[test]
fn reject_foreign_responses_truncated_attrs_and_invalid_eof() {
    use packet::{decode, negotiate};
    assert!(negotiate(&[2, 0, 0, 0, 3]).is_ok());
    assert!(negotiate(&[2, 0, 0, 0, 6]).is_err());
    assert!(negotiate(&[2, 0, 0, 0, 3, 0, 0, 0, 1, 10]).is_err());
    assert!(decode(&[HANDLE, 0, 0, 0, 7], 8, HANDLE).is_err());
    assert!(decode(&[HANDLE, 0, 0, 0, 7], 7, DATA).is_err());
    for attrs in [
        vec![0, 0, 0, 1],
        vec![0, 0, 0, 16],
        vec![0x80, 0, 0, 0, 0xff, 0xff, 0xff, 0xff],
    ] {
        let mut msg = vec![ATTRS, 0, 0, 0, 7];
        msg.extend(attrs);
        assert!(decode(&msg, 7, ATTRS).unwrap().unwrap().attrs().is_err());
    }
    let mut status = vec![STATUS, 0, 0, 0, 7, 0, 0, 0, 1];
    put(&mut status, b"untrusted server output");
    put(&mut status, b"en");
    assert!(decode(&status, 7, NAME).unwrap().is_none());
    assert!(decode(&status, 7, DATA).unwrap().is_none());
    assert!(decode(&status, 7, STATUS).is_err());
    status[8] = 0;
    assert!(decode(&status, 7, STATUS).unwrap().is_some());
    assert!(decode(&status, 7, DATA).is_err());
    status[8] = 3;
    let error = decode(&status, 7, DATA).err().unwrap().message();
    assert!(!error.contains("untrusted"));
    status.push(1);
    status[8] = 0;
    assert!(decode(&status, 7, STATUS).is_err());
}

// Process ownership here is limited to this test's own local child. There is
// no socket, sshd, host key file, or authentication prompt.
#[test]
#[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
fn real_v3_pool_disconnect_affects_only_one_host() {
    let server = PathBuf::from(std::env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
    let a = Staging::new().unwrap();
    let b = Staging::new().unwrap();
    let mut session = ReadSession::local_fixture(&server, &a.0).unwrap();
    assert_eq!(session.idle_timeout(), None);
    // Admit two distinct local subsystems with separate roots. Production's
    // local_fixture still refuses all destinations other than "fixture".
    for (host, root) in [("112", &a.0), ("113", &b.0)] {
        fs::write(root.join("payload"), host).unwrap();
        let mut cmd = Command::new(&server);
        cmd.current_dir(root);
        session
            .pool
            .run(
                host,
                Access::AllowConnect,
                || Ok(cmd),
                |cmd| Channel::connect(cmd, Instant::now() + TIMEOUT),
                |wire| wire.list("."),
            )
            .unwrap();
    }
    for _ in 0..3 {
        for host in ["112", "113"] {
            assert_eq!(session.read_text(host, "./payload").unwrap(), host);
        }
    }
    assert_eq!(session.connections(), 2);
    assert!(session.idle_timeout().is_some());
    session.pool.entries[0].wire.interrupt_fixture();
    assert!(session.read_connected("112", "./payload").is_err());
    assert!(session.list_connected("112", ".").is_err());
    assert_eq!(session.read_connected("113", "./payload").unwrap(), "113");
    assert_eq!(session.connections(), 2);
    session.reset();
    assert_eq!(session.idle_timeout(), None);
    assert!(session.list_connected("113", ".").is_err());
    assert_eq!(session.connections(), 2);
}

#[test]
#[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
fn real_v3_reuses_connection_and_retries_only_reads() {
    let server = PathBuf::from(std::env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
    let fixture = Staging::new().unwrap();
    let path = fixture.0.join("payload");
    let sample = "文🌱\r\n".repeat(12000);
    fs::write(&path, &sample).unwrap();
    let mut session = ReadSession::local_fixture(&server, &fixture.0).unwrap();
    let list = session.list("fixture", ".").unwrap();
    assert_eq!(
        list,
        [Entry {
            name: "payload".into(),
            is_dir: false,
            size: sample.len() as u64
        }]
    );
    assert_eq!(session.read_text("fixture", "./payload").unwrap(), sample);
    session.mkdir("fixture", "./new folder").unwrap();
    assert!(session.list("fixture", "./new folder").unwrap().is_empty());
    let next = session.list("fixture", ".").unwrap();
    assert!(next[0].is_dir);
    assert_eq!(next[0].name, "new folder");
    assert_eq!(session.connections(), 1);
    session.pool.entries[0].wire.interrupt_fixture();
    assert_eq!(session.list("fixture", ".").unwrap(), next);
    assert_eq!(session.connections(), 2);
    session.pool.entries[0].wire.interrupt_fixture();
    assert!(
        session
            .mkdir("fixture", "./no retry")
            .unwrap_err()
            .contains("未重试")
    );
    assert_eq!(session.connections(), 2);
    assert!(!fixture.0.join("no retry").exists());
    assert!(session.mkdir("fixture", "./new folder").is_err());
    assert!(session.mkdir("fixture", "./payload").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), sample);
    fs::remove_dir(fixture.0.join("new folder")).unwrap();
    fs::write(&path, b"abc\0xyz").unwrap();
    assert!(
        session
            .read_text("fixture", "./payload")
            .unwrap_err()
            .contains("二进制")
    );
    fs::write(&path, [0xff]).unwrap();
    assert!(
        session
            .read_text("fixture", "./payload")
            .unwrap_err()
            .contains("UTF-8")
    );
    fs::File::create(&path)
        .unwrap()
        .set_len((TEXT_LIMIT + 1) as u64)
        .unwrap();
    assert!(
        session
            .read_text("fixture", "./payload")
            .unwrap_err()
            .contains("1 MiB")
    );
    assert!(session.list("not-fixture", ".").is_err());
    assert!(session.pool.entries.is_empty());
    println!(
        "SFTP v3 local: list/read/mkdir/list/list on one child, interrupted read reconnected, write not retried, collision and text checks passed"
    );
}

#[test]
#[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
fn compare_fresh_and_reused_listings() {
    let server = PathBuf::from(std::env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
    let fixture = Staging::new().unwrap();
    fs::write(fixture.0.join("payload"), b"test").unwrap();
    let mut session = ReadSession::local_fixture(&server, &fixture.0).unwrap();
    let mut fresh = [0; 9];
    let mut reused = [0; 9];
    for (a, b) in fresh.iter_mut().zip(&mut reused) {
        session.reset();
        let start = Instant::now();
        let expected = session.list("fixture", ".").unwrap();
        *a = start.elapsed().as_micros();
        let start = Instant::now();
        let actual = session.list("fixture", ".").unwrap();
        *b = start.elapsed().as_micros();
        assert_eq!(expected, actual);
        assert_eq!(actual.len(), 1);
    }
    assert_eq!(session.connections(), 9);
    println!("SFTP v3 local list us fresh={fresh:?} reused={reused:?}");
    fresh.sort_unstable();
    reused.sort_unstable();
    println!(
        "SFTP v3 local list n=9 children=9 requests=18 fresh_p50_us={} reused_p50_us={}",
        fresh[4], reused[4]
    );
}
