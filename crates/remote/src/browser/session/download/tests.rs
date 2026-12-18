use super::*;
use std::{env, fs};

// On macOS a system temp directory may itself be reached via /var or /tmp.
// Deliberately pass the real directory to ordinary download tests.
fn root(stage: &Staging) -> std::path::PathBuf {
    #[cfg(windows)]
    let dir = stage.0.clone();
    #[cfg(unix)]
    let dir = stage.0.canonicalize().unwrap();
    dir
}

#[test]
fn reject_traversal_and_unverified_hosts_without_leaving_partials() {
    let dest = Staging::new().unwrap();
    let dir = root(&dest);
    let local = dir.join("payload");
    for name in [
        "/root",
        "../x",
        "./../x",
        "./sub/../x",
        "./foo\\bar",
        "./ok\n",
    ] {
        assert!(fetch(|| panic!("unexpected connection"), name, &local, |_, _| {}).is_err());
    }
    assert!(check_parent(&dir.join("../x")).is_err());
    let mut count = 0;
    assert!(
        fetch(
            || {
                count += 1;
                Err(super::super::Failure::HostKey)
            },
            "./payload",
            &local,
            |_, _| {}
        )
        .is_err()
    );
    assert_eq!(count, 1);
    assert_eq!(dir.read_dir().unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn reject_symlinked_parent() {
    let dest = Staging::new().unwrap();
    let dir = root(&dest);
    let alias = dir.join("payload");
    std::os::unix::fs::symlink(&dir, &alias).unwrap();
    assert!(check_parent(&alias.join("out")).is_err());
}

#[test]
fn same_size_is_not_evidence_of_equal_content() {
    let stage = Staging::new().unwrap();
    let path = stage.0.join("payload");
    fs::write(&path, b"abc").unwrap();
    let mut file = File::open(&path).unwrap();
    let mut scratch = [0; 3];
    assert!(verify(&mut file, &mut scratch, b"aBc").is_err());
    file.rewind().unwrap();
    assert!(verify(&mut file, &mut scratch, b"abc").is_ok());
}

#[test]
#[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
fn recover_one_interruption_and_refuse_mixed_versions() {
    let server = std::path::PathBuf::from(env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
    let src = Staging::new().unwrap();
    let dest = Staging::new().unwrap();
    let path = src.0.join("payload");
    let dir = root(&dest);
    let local = dir.join("payload");
    let data: Vec<u8> = (0..WINDOW_BYTES * 2 + 19)
        .map(|n| (n % 239) as u8)
        .collect();
    let open = || {
        let mut cmd = Command::new(&server);
        cmd.current_dir(&src.0);
        Ok(cmd)
    };
    fs::write(&path, &data).unwrap();
    let mut interrupted = false;
    let report = fetch(open, "./payload", &local, |wire, offset| {
        if !interrupted {
            assert_eq!(offset, WINDOW_BYTES as u64);
            wire.interrupt_fixture();
            interrupted = true;
        }
    })
    .unwrap();
    assert_eq!(
        report,
        DownloadReport {
            bytes: data.len() as u64,
            verified_prefix: WINDOW_BYTES as u64,
            reconnected: true
        }
    );
    assert_eq!(fs::read(&local).unwrap(), data);
    fs::remove_file(&local).unwrap();
    assert_eq!(dir.read_dir().unwrap().count(), 0);

    // Same length and mtime, different contents. The metadata comparison
    // alone would accept a file assembled from two different versions.
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let mut changed = data.clone();
    changed[WINDOW_BYTES - 1] ^= 1;
    let err = fetch(open, "./payload", &local, |wire, _| {
        wire.interrupt_fixture();
        fs::write(&path, &changed).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    })
    .unwrap_err();
    assert!(err.contains(CHANGED), "{err}");
    assert!(!local.exists());
    assert_eq!(dir.read_dir().unwrap().count(), 0);

    let mut drops = 0;
    let err = fetch(open, "./payload", &local, |wire, _| {
        drops += 1;
        wire.interrupt_fixture();
    })
    .unwrap_err();
    assert!(err.contains("重试一次"));
    assert_eq!(drops, 2);
    assert_eq!(dir.read_dir().unwrap().count(), 0);

    // Never replace a destination created by another writer during transfer.
    fs::write(&path, b"single").unwrap();
    assert!(
        fetch(open, "./payload", &local, |_, _| fs::write(&local, b"keep")
            .unwrap())
        .is_err()
    );
    assert_eq!(fs::read(&local).unwrap(), b"keep");
    fs::remove_file(&local).unwrap();
    fs::write(&path, []).unwrap();
    let empty = fetch(open, "./payload", &local, |_, _| panic!("zero-byte read")).unwrap();
    assert!(!empty.reconnected);
    assert_eq!(fs::metadata(&local).unwrap().len(), 0);
    assert_eq!(dir.read_dir().unwrap().count(), 1);
    println!(
        "SFTP v3 recovery: bytes={} verified_prefix={} reconnected=true version_mismatch_rejected=true attempts_limit=2 late_destination_intact=true empty=true",
        report.bytes, report.verified_prefix
    );
}
