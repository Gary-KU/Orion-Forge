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
