use super::*;
use forge_remote::bundle::Member;
use sha2::{Digest, Sha256};

fn fixture() -> (Manifest, Vec<u8>) {
    let mut bin = vec![0; 64];
    bin[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bin[16] = 3;
    bin[18] = if ARCH == "aarch64" { 183 } else { 62 };
    let member = |path: &str, bytes: &[u8]| Member {
        path: path.into(),
        size: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    };
    let entry = member("bin/ctags", &bin);
    let manifest = Manifest {
        name: "ctags".into(),
        version: "6.2.0".into(),
        arch: ARCH.into(),
        entry: entry.path.clone(),
        sha256: entry.sha256.clone(),
        files: vec![entry, member("COPYING", b"test")],
    };
    bin.extend_from_slice(b"test");
    (manifest, bin)
}

#[test]
fn private_stage_rollback_no_overwrite_and_receipt_scoped_removal() {
    if !matches!(ARCH, "x86_64" | "aarch64") {
        return;
    }
    let dir = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = File::open(dir.path()).unwrap();
    if root.metadata().unwrap().mode() & 0o022 != 0 {
        // DrvFS without Linux metadata cannot represent private files.
        assert_eq!(owned(&root, true), Err(Fault::Restricted));
        eprintln!(
            "refusal verified; publish/remove fixture skipped on non-private temp filesystem"
        );
        return;
    }
    let parent = folder(&root, "ctags", true).unwrap();
    let (m, bytes) = fixture();
    let attempt = |data: &[u8], verify: fn(&File, &Manifest) -> Result<()>| {
        let tmp = scratch(&root).unwrap();
        let stage = File::open(tmp.path()).unwrap();
        create(&stage, "payload").unwrap().write_all(data).unwrap();
        let result = install_payload(&stage, &parent, &m, verify);
        tmp.close().unwrap();
        result
    };
    fn valid(tree: &File, m: &Manifest) -> Result<()> {
        let file = read(tree, &m.entry)?;
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o700);
        Ok(())
    }
    let installed = dir.path().join("ctags/6.2.0");
    assert_eq!(attempt(&bytes[..64], valid), Err(Fault::BadHash));
    assert_eq!(attempt(&bytes, |_, _| Err(Fault::Glibc)), Err(Fault::Glibc));
    assert!(!installed.exists());
    attempt(&bytes, valid).unwrap();
    assert!(installed.join(MARKER).is_file());
    assert_eq!(attempt(&bytes, valid), Err(Fault::Conflict));
    let extra = installed.join("private.txt");
    std::fs::write(&extra, b"mine").unwrap();
    let uninstall = || remove(&root, &parent, "ctags", &m.version);
    assert_eq!(uninstall(), Err(Fault::Changed));
    assert_eq!(std::fs::read(&extra).unwrap(), b"mine");
    std::fs::remove_file(extra).unwrap();
    let sibling = folder(&parent, "6.1.0", true).unwrap();
    assert!(remove(&root, &parent, "ctags", "6.1.0").is_err());
    uninstall().unwrap();
    assert!(sibling.metadata().unwrap().is_dir());
    assert!(dir.path().join("ctags/6.1.0").is_dir());
    assert!(!installed.exists());
    assert!(uninstall().is_err());
}
