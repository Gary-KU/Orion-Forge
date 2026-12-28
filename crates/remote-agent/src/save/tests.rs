use super::*;

#[test]
fn refuses_unscoped_hidden_sensitive_and_oversized_requests() {
    for bad in [
        "src/a",
        "./a",
        "./../a",
        "./src/../a",
        "./.ssh/config",
        "./src/.env",
        "./src/credentials",
        "./src/key.pem",
        "./src/name\0",
        "./src//a",
        "./src\\x/a",
        "./src/.ft-backup-whatever",
    ] {
        assert!(Save::checked([0; 16], bad, "A", "B").is_err(), "{bad}");
    }
    for (base, text) in [
        ("A", "A"),
        ("A", "b\0"),
        ("A", "BEGIN PGP PRIVATE KEY"),
        ("\0", ""),
        ("", &"a".repeat(LIMIT + 1)),
        (&"a".repeat(LIMIT + 1), "B"),
    ] {
        assert!(Save::checked([0; 16], "./src/a", base, text).is_err());
    }
}

#[test]
fn version_lengths_and_utf8_are_checked_on_the_agent_too() {
    let base = "\u{1}".repeat(LIMIT);
    let text = "\n".repeat(LIMIT);
    let input = Save::checked([9; 16], "./目录/空 格.rs", &base, &text).unwrap();
    let mut raw = input.encode();
    assert!(raw.len() <= forge_tools::transport::MAX_FRAME);
    let decoded = Save::decode(&raw).unwrap();
    assert_eq!(decoded.base, base);
    assert_eq!(decoded.text, text);
    assert_eq!(decoded.path, input.path);
    assert_eq!(decoded.backup(), input.backup());
    for end in 0..=HEADER {
        assert!(Save::decode(&raw[..end]).is_err());
    }
    for pos in [0, 20, 22, HEADER, raw.len() - 1] {
        let prev = raw[pos];
        raw[pos] = 255;
        assert!(Save::decode(&raw).is_err());
        raw[pos] = prev;
    }
    raw.push(0);
    assert!(Save::decode(&raw).is_err());
}

#[test]
fn lost_or_mismatched_reply_reports_both_paths_without_retry() {
    let req = Save::checked([1; 16], "./src/a", "A", "B").unwrap();
    let ack = |nonce| {
        serde_json::to_vec(&Reply {
            nonce,
            status: Ok(()),
            detail: None,
        })
        .unwrap()
    };
    assert_eq!(req.result(Some(&ack([1; 16]))).unwrap(), req.backup());
    for raw in [None, Some(b"{}".as_slice()), Some(ack([0; 16]).as_slice())] {
        let message = req.result(raw).unwrap_err();
        assert!(message.contains("勿直接重试"));
        assert!(message.contains(&req.backup()));
    }
}

#[test]
fn agent_greeting_requires_exact_absolute_sftp_root_bytes() {
    let login = "/home/开发";
    assert!(matches_login(login, "FTS1/home/开发".as_bytes()));
    for bad in [
        b"".as_slice(),
        b"FTS1",
        b"FTS1/home/\xff",
        "FTS2/home/开发".as_bytes(),
        "FTS1/home/开发/".as_bytes(),
        "FTS1/home/开发\0".as_bytes(),
        "FTS1/home/开发2".as_bytes(),
        "FTS1/Home/开发".as_bytes(),
    ] {
        assert!(!matches_login(login, bad));
    }
    for bad in [
        "", "home", "//", "/a/../b", "/a/./b", "/a/", "/a\nb", "/a\\b",
    ] {
        assert!(!matches_login(bad, format!("FTS1{bad}").as_bytes()));
    }
    assert!(!matches_login("/home/é", "FTS1/home/e\u{301}".as_bytes()));
}

#[test]
fn save_pool_reuses_fts2_pipe_falls_back_on_legacy_and_evicts_broken() {
    use forge_tools::transport::{read_frame, write_frame};
    use std::{io::BufRead, sync::mpsc};

    let spawn_fake = |mode: &'static str, login: &'static str| -> Result<SaveWire, String> {
        let (mut client_read, mut server_write) = io::pipe().unwrap();
        let (mut server_read, mut client_write) = io::pipe().unwrap();
        let (tx, outgoing) = mpsc::sync_channel::<Vec<u8>>(8);
        let (incoming, rx) = mpsc::sync_channel::<io::Result<Vec<u8>>>(8);
        std::thread::spawn(move || {
            for frame in outgoing {
                if write_frame(&mut client_write, &frame).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            loop {
                let res = read_frame(&mut client_read);
                let done = res.is_err();
                if incoming.send(res).is_err() || done {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut input = io::BufReader::new(&mut server_read);
            let _ = write_frame(&mut server_write, format!("FTS1{login}").as_bytes());
            while input.fill_buf().is_ok_and(|b| !b.is_empty()) {
                let Ok(raw) = read_frame(&mut input) else {
                    break;
                };
                if raw.as_slice() == PING {
                    if mode == "legacy" {
                        break;
                    }
                    let _ = write_frame(&mut server_write, PONG);
                    continue;
                }
                let req = Save::decode(&raw).unwrap();
                if mode == "broken" {
                    break;
                }
                let reply = Reply {
                    nonce: req.nonce,
                    status: Ok(()),
                    detail: None,
                };
                if write_frame(&mut server_write, &serde_json::to_vec(&reply).unwrap()).is_err() {
                    break;
                }
                if mode == "legacy" {
                    break;
                }
            }
        });
        let wire = SaveWire {
            inner: SaveWireKind::Pipe(tx, rx),
        };
        let greeting = wire.recv(Duration::from_secs(2)).unwrap();
        assert!(matches_login(login, &greeting));
        Ok(wire)
    };

    let mut pool = SavePool::default();
    for (a, b) in [("v0", "v1"), ("v1", "v2"), ("v2", "v3")] {
        let backup = pool
            .dispatch_pooled(
                "dev@113",
                || spawn_fake("fts2", "/home/dev"),
                "/home/dev",
                "./src/main.c",
                a,
                b,
                None,
            )
            .unwrap();
        assert!(backup.starts_with("./src/.ft-backup-"));
    }
    assert_eq!(
        pool.spawns(),
        1,
        "all 3 saves must reuse one persistent SSH pipe"
    );

    // Legacy 1-shot remote agent exits after its first reply; SavePool must
    // detect EOF on FTS2? pre-ping and spawn a fresh process cleanly.
    pool.reset();
    for (a, b) in [("v0", "v1"), ("v1", "v2")] {
        pool.dispatch_pooled(
            "dev@113",
            || spawn_fake("legacy", "/home/dev"),
            "/home/dev",
            "./src/main.c",
            a,
            b,
            None,
        )
        .unwrap();
    }
    assert_eq!(pool.spawns(), 3);

    // Lost acknowledgement must report Uncertain and evict the pipe immediately.
    pool.reset();
    let err = pool
        .dispatch_pooled(
            "dev@113",
            || spawn_fake("broken", "/home/dev"),
            "/home/dev",
            "./src/main.c",
            "v0",
            "v1",
            None,
        )
        .unwrap_err();
    assert!(err.contains("勿直接重试"));
    assert!(pool.entries.is_empty());
}

#[test]
fn reply_detail_handles_legacy_json_and_sanitizes_diagnostics() {
    let req = Save::checked([1; 16], "./src/a", "A", "B").unwrap();

    let legacy = br#"{"nonce":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],"status":{"Err":"Restricted"}}"#;
    let parsed: Reply = serde_json::from_slice(legacy).unwrap();
    assert_eq!(parsed.status, Err(Failure::Restricted));
    assert_eq!(parsed.detail, None);
    let legacy_err = req.result(Some(legacy)).unwrap_err();
    assert!(legacy_err.contains("旧版"), "{legacy_err}");

    let raw_detail = "\x1bopenat2(dir): EACCES\r\n (errno 13)\0\u{202e}";
    let with_detail = serde_json::to_vec(&Reply {
        nonce: [1; 16],
        status: Err(Failure::Restricted),
        detail: Some(raw_detail.into()),
    })
    .unwrap();
    let detailed_err = req.result(Some(&with_detail)).unwrap_err();
    assert!(
        detailed_err.contains("[openat2(dir): EACCES (errno 13)]"),
        "{detailed_err}"
    );
    assert!(
        !detailed_err.chars().any(char::is_control),
        "{detailed_err}"
    );
    assert!(!detailed_err.contains("旧版"), "{detailed_err}");
}
