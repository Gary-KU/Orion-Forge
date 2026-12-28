use super::*;

#[test]
fn fixed_command_and_build_addressed_path() {
    let script = include_str!("linux.sh");
    assert!(!script.contains(['\'', '\r']));
    assert!(script.contains("--save-stdio"));
    assert!(script.contains("FORGETERM_SAVE_DETAIL=1"));
    assert!(script.contains("user_dir"));
    const { assert!(CHUNK < forge_tools::transport::MAX_FRAME) };
    let hash = "a".repeat(64);
    let view = format!("x86_64 1000 {hash} 0 /home/test user");
    assert!(!parse(&view).unwrap().eligible());
    assert!(command(&hash, "probe").ends_with(&format!("{hash} probe")));
    assert!(command(&hash, "--save-stdio").ends_with(&format!("{hash} --save-stdio")));
    assert!(parse("x86_64 1 - 0 /home/u").unwrap().eligible());
    assert!(!parse("aarch64 1 - 0 /home/u").unwrap().eligible());
    assert!(!parse("x86_64 1 - 1 /home/u").unwrap().eligible());
    let unknown = format!("x86_64 1 {} 0 /home/u", "0".repeat(64));
    assert!(!parse(&unknown).unwrap().eligible());
    for bad in [
        "x86_64 0 - 0 /home/u",
        "x86_64 1 - 0 relative",
        "x86_64 1 - 0 /home/\x1b[31m",
        "x86_64 1 x 0 /home/u",
        "amd64 1 - 0 /home/u",
    ] {
        assert!(parse(bad).is_err());
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

    fn spawn(home: &Path) -> ToolProcess {
        fs::set_permissions(home, fs::Permissions::from_mode(0o700)).unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", &command(&hash(), "probe")])
            .current_dir(home)
            .env("HOME", home);
        ToolProcess::spawn(&mut cmd).unwrap()
    }

    fn local(home: &Path) -> Result<Check, String> {
        inspect("test", spawn(home))
    }

    fn hash() -> String {
        format!("{:x}", Sha256::digest(payload()))
    }

    fn payload() -> Vec<u8> {
        let mut bytes: Vec<_> = (0..=255).cycle().take(CHUNK + 17).collect();
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16..20].copy_from_slice(&[3, 0, 62, 0]);
        bytes
    }

    #[test]
    fn framed_binary_install_is_explicit_and_single_use() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        if rustix::process::getuid().is_root() {
            assert!(local(&home).is_err());
            return;
        }
        let check = local(&home).unwrap();
        assert!(check.can_install());
        assert!(check.transfer(b"not an ELF").is_err());
        let mut changed = check.clone();
        changed.home.push('x');
        assert!(!changed.can_install());
        assert!(!home.join(".local").exists());
        let bytes = payload();
        let legacy = home.join(".local/bin/forge-remote-agent");
        check.clone().transfer(&bytes).unwrap();
        assert!(!legacy.exists());
        assert!(!check.can_install());
        let bin = home.join(".local/share/forgeterm/agents");
        let target = bin.join(hash());
        assert_eq!(fs::read(&target).unwrap(), bytes);
        assert_eq!(
            target.metadata().unwrap().permissions().mode() & 0o7777,
            0o700
        );
        assert_eq!(fs::read_dir(bin).unwrap().count(), 1);
        let after = local(&home).unwrap();
        assert_eq!(
            after.installed,
            Some(format!("{:x}", Sha256::digest(&bytes)))
        );
        assert!(!after.can_install());
    }

    #[test]
    fn bad_checksum_leaves_no_staging_or_target() {
        if rustix::process::getuid().is_root() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let tool = spawn(&home);
        assert!(parse(&receive(&tool).unwrap()).unwrap().eligible());
        let request = format!("install 64 {}\n", hash());
        exchange(&tool, request.into_bytes(), "ready").unwrap();
        tool.send(vec![0; 64]).unwrap();
        assert!(receive(&tool).is_err());
        assert_eq!(
            fs::read_dir(home.join(".local/share/forgeterm/agents"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn refuses_stale_state_collisions_and_links() {
        if rustix::process::getuid().is_root() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let check = local(&home).unwrap();
        let bin = home.join(".local/share/forgeterm/agents");
        fs::create_dir_all(&bin).unwrap();
        for dir in bin.ancestors().take(4) {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let lock = bin.join(format!(".install-{}", hash()));
        fs::write(&lock, b"keep").unwrap();
        assert!(check.transfer(&payload()).is_err());
        assert!(!local(&home).unwrap().can_install());
        assert_eq!(fs::read(&lock).unwrap(), b"keep");
        let target = bin.join(hash());
        std::os::unix::fs::symlink("missing", &target).unwrap();
        assert!(local(&home).is_err());
        fs::remove_file(target).unwrap();
        fs::set_permissions(bin, fs::Permissions::from_mode(0o770)).unwrap();
        assert!(local(&home).is_err());
    }
}
