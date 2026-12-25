//! Only external grants use this policy. Rules refer to pinned inodes, not
//! strings that could be redirected between validation and exec.
use super::{ISOLATION, SYSTEM_GIT, git_launch_error};
use rustix::fs::{self, CWD, FileType, Mode, OFlags, ResolveFlags};
use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::Command,
};

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
// Handle ABI 3 through TRUNCATE. No writable files except the null device.
// Unsupported bits make create_ruleset fail; never retry with fewer rights.
const HANDLED: u64 = (1 << 15) - 1;
const OPEN: OFlags = OFlags::PATH.union(OFlags::CLOEXEC);

fn ruleset() -> io::Result<OwnedFd> {
    // SAFETY: the v1 ruleset_attr prefix is one u64, valid for this call.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &HANDLED as *const u64,
            8usize,
            0u32,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful creation returns a fresh owned descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn allow(rules: &OwnedFd, file: &OwnedFd, access: u64) -> io::Result<()> {
    #[repr(C, packed)]
    struct PathRule {
        access: u64,
        parent: i32,
    }
    let rule = PathRule {
        access,
        parent: file.as_raw_fd(),
    };
    // SAFETY: LANDLOCK_RULE_PATH_BENEATH takes this packed layout, with
    // both descriptors live until the syscall returns.
    if unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            rules.as_raw_fd(),
            1u32,
            &rule as *const PathRule,
            0u32,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn runtime(rules: &OwnedFd) -> io::Result<()> {
    let null = fs::open("/dev/null", OPEN | OFlags::NOFOLLOW, Mode::empty())?;
    let meta = fs::fstat(&null)?;
    if FileType::from_raw_mode(meta.st_mode) != FileType::CharacterDevice
        || meta.st_rdev != fs::makedev(1, 3)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Git opens /dev/null with O_RDWR even with inherited standard I/O.
    allow(rules, &null, READ_FILE | WRITE_FILE)?;
    // The kernel opens the ELF interpreter for execution too. Grant only
    // individual runtime files, never a library directory or loader config.
    let arch = std::env::consts::ARCH;
    let loader = match arch {
        "x86_64" => "/lib64/ld-linux-x86-64.so.2",
        "aarch64" => "/lib/ld-linux-aarch64.so.1",
        "x86" => "/lib/ld-linux.so.2",
        "arm" => "/lib/ld-linux-armhf.so.3",
        "riscv64" => "/lib/ld-linux-riscv64-lp64d.so.1",
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    for path in [loader, &format!("/lib/ld-musl-{arch}.so.1")] {
        optional_file(rules, Path::new(path), READ_FILE | EXECUTE)?;
    }
    for dir in [
        "/lib64",
        "/usr/lib64",
        "/lib",
        "/usr/lib",
        &format!("/lib/{arch}-linux-gnu"),
        &format!("/usr/lib/{arch}-linux-gnu"),
    ] {
        for name in [
            "libc.so.6",
            "libpcre2-8.so.0",
            "libz.so.1",
            "libcrypto.so.3",
            "libpthread.so.0",
            "libdl.so.2",
        ] {
            optional_file(rules, &Path::new(dir).join(name), READ_FILE)?;
        }
    }
    Ok(())
}

fn optional_file(rules: &OwnedFd, path: &Path, access: u64) -> io::Result<()> {
    let fd = match fs::open(path, OPEN, Mode::empty()) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    allow_file(rules, &fd, access)
}

fn allow_file(rules: &OwnedFd, file: &OwnedFd, access: u64) -> io::Result<()> {
    if FileType::from_raw_mode(fs::fstat(file)?.st_mode) != FileType::RegularFile {
        return Err(io::ErrorKind::InvalidData.into());
    }
    allow(rules, file, access)
}

pub(super) fn restrict(cmd: &mut Command, tree: &Path, store: &Path) -> Result<(), String> {
    let rules = ruleset().map_err(|_| ISOLATION)?;
    for path in [tree, store] {
        let dir = fs::openat2(
            CWD,
            path,
            OPEN | OFlags::DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .map_err(|_| ISOLATION)?;
        allow(&rules, &dir, READ_FILE | READ_DIR).map_err(|_| ISOLATION)?;
    }
    let git = fs::open(SYSTEM_GIT, OPEN, Mode::empty()).map_err(|e| git_launch_error(e.into()))?;
    allow_file(&rules, &git, READ_FILE | EXECUTE).map_err(|_| ISOLATION)?;
    runtime(&rules).map_err(|_| ISOLATION)?;
    install(cmd, rules);
    Ok(())
}

fn install(cmd: &mut Command, rules: OwnedFd) {
    // SAFETY: only signal-safe operations after fork. The closure owns the
    // ruleset until exec. Report setup failures separately from Git errors.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                || libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32) < 0
            {
                return Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP));
            }
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn failed_restrict_self_aborts_before_exec() {
        let mut cmd = Command::new(SYSTEM_GIT);
        install(&mut cmd, fs::File::open("/dev/null").unwrap().into());
        let err = cmd.arg("--version").output().unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EOPNOTSUPP));
    }

    #[test]
    fn only_git_can_run_and_read_the_two_granted_trees() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let tree = base.join("work");
        let store = base.join("store");
        let other = base.join("other.git");
        for dir in [&tree, &store, &other] {
            fs::create_dir(dir).unwrap();
            fs::write(dir.join("data"), "data").unwrap();
        }
        let link = store.join("redirect");
        symlink(other.join("data"), &link).unwrap();
        let confined = |program: &str| {
            let mut cmd = Command::new(program);
            cmd.env_clear()
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_ATTR_NOSYSTEM", "1")
                .current_dir(&tree);
            restrict(&mut cmd, &tree, &store).map(|()| cmd)
        };
        // SAFETY: LANDLOCK_CREATE_RULESET_VERSION takes no attribute buffer.
        let abi = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<u64>(),
                0usize,
                1u32,
            )
        };
        if abi < 3 {
            assert_eq!(confined(SYSTEM_GIT).unwrap_err(), ISOLATION);
            return;
        }
        let hash = |path: &Path| {
            confined(SYSTEM_GIT)
                .unwrap()
                .args(["hash-object", "--no-filters", "--"])
                .arg(path)
                .output()
                .unwrap()
        };
        for dir in [&tree, &store] {
            let output = hash(&dir.join("data"));
            assert!(output.status.success(), "{output:?}");
        }
        for path in [
            other.join("data"),
            link,
            "/etc/group".into(),
            "/usr/bin/env".into(),
        ] {
            let output = hash(&path);
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("Permission denied"));
        }
        let config = tree.join("config");
        let output = confined(SYSTEM_GIT)
            .unwrap()
            .args(["config", "--file"])
            .arg(&config)
            .args(["test.key", "value"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!config.exists());
        let err = confined("/bin/sh")
            .unwrap()
            .args(["-c", ":"])
            .output()
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        fs::write(config, "parent remains unrestricted").unwrap();
    }
}
