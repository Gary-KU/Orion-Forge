//! A real one-shot Linux subprocess with disposable, isolated files. Cross
//! tests may point FORGETERM_TEST_LINUX_AGENT at the corresponding ELF.
#![cfg(target_os = "linux")]

use forge_remote_agent::save::save;
use std::{
    fs::{self, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    sync::Barrier,
};
use tempfile::{TempDir, tempdir};

const NAME: &str = "./src/测试 file.rs";
const BASE: &str = "line 1\r\nline 2\n";

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, Permissions::from_mode(bits)).unwrap();
}

fn fixture() -> TempDir {
    let dir = tempdir().unwrap();
    mode(dir.path(), 0o700);
    let src = dir.path().join("src");
    fs::create_dir(&src).unwrap();
    mode(&src, 0o700);
    let file = dir.path().join(NAME);
    fs::write(&file, BASE).unwrap();
    mode(&file, 0o740);
    dir
}

fn login(dir: &TempDir) -> &str {
    dir.path().to_str().unwrap()
}

fn agent(dir: &TempDir) -> Command {
    let exe = std::env::var_os("FORGETERM_TEST_LINUX_AGENT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_forge-remote-agent")));
    assert!(exe.is_absolute() && exe.is_file());
    let mut command = Command::new(exe);
    command.current_dir(dir.path()).arg("--save-stdio");
    command
}

#[test]
fn exchange_retains_original_inode_permissions_and_exact_bytes() {
    let dir = fixture();
    let file = dir.path().join(NAME);
    let inode = fs::metadata(&file).unwrap().ino();
    let changed = "新版本\n".repeat(16384);
    let backup = save(agent(&dir), login(&dir), NAME, BASE, &changed).unwrap();
    assert!(backup.starts_with("./src/.ft-backup-"));
    let displaced = dir.path().join(backup);
    assert_eq!(fs::metadata(&displaced).unwrap().ino(), inode);
    assert_eq!(fs::read_to_string(displaced).unwrap(), BASE);
    assert_eq!(fs::read_to_string(&file).unwrap(), changed);
    assert_eq!(fs::metadata(&file).unwrap().mode() & 0o7777, 0o740);
    let second = save(agent(&dir), login(&dir), NAME, &changed, "").unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join(second)).unwrap(),
        changed
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "");
}

#[test]
fn changed_base_links_and_unsafe_metadata_leave_every_file_intact() {
    let dir = fixture();
    let root = dir.path();
    let file = root.join(NAME);
    assert!(
        save(agent(&dir), login(&dir), NAME, "line 9\r\nline 2\n", "B")
            .unwrap_err()
            .contains("变化")
    );
    // Target symlink is refused.
    symlink(&file, root.join("src/link")).unwrap();
    assert!(save(agent(&dir), login(&dir), "./src/link", BASE, "B").is_err());
    // Escaping directory symlink is refused.
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), root.join("escape")).unwrap();
    assert!(save(agent(&dir), login(&dir), "./escape/foo.rs", BASE, "B").is_err());
    // Setuid file is refused.
    mode(&file, 0o4700);
    assert!(save(agent(&dir), login(&dir), NAME, BASE, "B").is_err());
    mode(&file, 0o664);
    mode(&root.join("src"), 0o775);
    assert_eq!(fs::read_to_string(&file).unwrap(), BASE);
    // Shared-server 0664 file, 0775 dir, xattr, and hardlink are allowed and succeed cleanly.
    rustix::fs::setxattr(&file, "user.test", b"x", rustix::fs::XattrFlags::empty()).unwrap();
    fs::hard_link(&file, root.join("alias")).unwrap();
    let backup = save(agent(&dir), login(&dir), NAME, BASE, "shared-ok\n").unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "shared-ok\n");
    assert_eq!(fs::read_to_string(root.join(&backup)).unwrap(), BASE);
    fs::remove_file(root.join("alias")).unwrap();
}

#[test]
fn concurrent_replacements_cannot_both_win() {
    let dir = fixture();
    let gate = Barrier::new(2);
    let run = |text| {
        let command = agent(&dir);
        gate.wait();
        save(command, login(&dir), NAME, BASE, text)
    };
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| run("left"));
        let right = run("right");
        (left.join().unwrap(), right)
    });
    assert_ne!(left.is_ok(), right.is_ok(), "{left:?} {right:?}");
    let winner = if left.is_ok() { "left" } else { "right" };
    let backup = dir.path().join(left.or(right).unwrap());
    assert_eq!(fs::read_to_string(backup).unwrap(), BASE);
    assert_eq!(fs::read_to_string(dir.path().join(NAME)).unwrap(), winner);
    assert_eq!(fs::read_dir(dir.path().join("src")).unwrap().count(), 2);
}

#[test]
fn different_login_rejects_identical_file_before_sending_edits() {
    let sftp = fixture();
    let ssh = fixture();
    let message = save(agent(&ssh), login(&sftp), NAME, BASE, "new").unwrap_err();
    assert!(message.contains("登录目录不一致"));
    for dir in [sftp, ssh] {
        assert_eq!(fs::read_to_string(dir.path().join(NAME)).unwrap(), BASE);
        assert_eq!(fs::read_dir(dir.path().join("src")).unwrap().count(), 1);
    }
}
