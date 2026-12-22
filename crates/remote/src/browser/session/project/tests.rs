use super::*;
use crate::browser::Staging;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[test]
fn scope_uses_physical_component_boundaries_and_only_canonical_project_paths() {
    fn send<T: Send>() {}
    send::<ProjectRoot>();
    let root = |path: &str| ProjectRoot::bind("u@host", "/home/dev".into(), "./vd2", path.into());
    for path in [
        "/",
        "/home",
        "/mnt",
        "/etc",
        "/etc/ssh",
        "/proc/self",
        "/home/dev",
        "/home/dev/.ssh/key",
        "/mnt/../dev",
        "relative",
    ] {
        assert!(root(path).is_err(), "{path}");
    }
    let local = root("/home/dev/src").unwrap();
    assert_eq!(local.path(), "./src");
    assert!(local.contains("./src"));
    assert!(local.contains("./src/driver.c:12"));
    assert!(!local.contains("/home/dev/src/x"));
    assert!(!local.contains("./src-2/a.c"));
    let external = root("/mnt/board/kernel-6.1").unwrap();
    assert_eq!(external.path(), "/mnt/board/kernel-6.1");
    assert_eq!(external.physical(), external.path());
    assert_eq!(external.host(), "u@host");
    assert!(external.contains("/mnt/board/kernel-6.1/中文/驱动.c"));
    for tail in [
        "",
        ".",
        "..",
        "x/../other",
        "a/b/",
        "/double",
        "a:1/file",
        "a/.env.prod",
        "id_ed25519",
        "x/secret.PEM",
        ".git/config",
        "a\\b",
        "f:*",
        "f:credentials.json",
        "~user",
        "a\nb",
        "a/\u{202e}file",
    ] {
        assert!(
            !external.contains(&format!("{}/{tail}", external.path())),
            "{tail:?}"
        );
    }
    for path in [
        "/mnt/board/kernel-6.10",
        "/mnt/board",
        "./kernel-6.1",
        "./src",
    ] {
        assert!(!external.contains(path), "{path}");
    }
    assert_eq!(root("/home/dev2/work").unwrap().path(), "/home/dev2/work");
    assert!(
        ProjectRoot::bind(
            "test",
            "/home/team/dev".into(),
            "./vd2",
            "/home/team".into()
        )
        .is_err()
    );
}

#[test]
fn invalid_project_requests_never_open_channels() {
    let mut session = ReadSession::default();
    for hint in [
        "",
        "/",
        "~",
        "~/",
        ".",
        "./",
        "../vd2",
        "~/..",
        "/a/../b",
        "a//b",
        ".ssh",
        "~/private.key",
        "a/credentials",
        "/dev/tty",
        "/mnt/x/.env",
        "x/.git/config",
        "./~user/data",
        "C:/test",
        "x:y",
        "./x\tz",
        "/mnt/abc\u{2067}",
    ] {
        assert!(selection(hint).is_err(), "{hint:?}");
        assert!(session.resolve_project("-reject", hint).is_err());
    }
    for hint in ["~/vd2/kernel-6.1/", "./vd2/kernel-6.1", "vd2/kernel-6.1"] {
        assert_eq!(selection(hint).unwrap(), "./vd2/kernel-6.1");
    }
    let root =
        ProjectRoot::bind("-reject", "/home/a".into(), "./vd2", "/mnt/a/vd2".into()).unwrap();
    assert!(session.project_read(&root, root.path()).is_err());
    assert!(session.project_read(&root, "/mnt/a/vd2/../b").is_err());
    assert!(session.project_list(&root, "/mnt/a/vd20").is_err());
    assert!(session.project_list(&root, "/mnt/a/vd2/x:y").is_err());
    assert_eq!(session.connections(), 0);
}

#[test]
fn persisted_grants_and_untrusted_targets_share_absolute_path_rules() {
    assert!(valid_project_binding("/mnt/user", "/"));
    assert!(valid_project_binding("/home/dev/source", "/home/dev"));
    assert!(!valid_project_binding("/home/dev", "/home/dev"));
    assert!(!valid_project_binding("/home/dev", "/home/dev/login"));
    assert!(!valid_project_binding("/mnt/source", "dev"));
    assert!(!valid_project_directory("/mnt"));
    assert!(!valid_project_directory("./source"));
    assert!(!valid_project_directory("/mnt/src/io.c:12"));
    assert!(valid_project_target("/mnt/src/io.c:12"));
    assert!(!valid_project_target("/mnt/src:key/file"));
    assert!(!valid_project_target("/mnt/src/io.c:id_rsa"));
    assert!(!valid_project_target("/mnt/src/.env"));
}

struct Fixture(Staging);

impl Drop for Fixture {
    fn drop(&mut self) {
        let dir = &self.0.0;
        for name in ["home/vd2", "mnt/work/kernel-6.1/escape"] {
            let _ = remove_link(dir.join(name));
        }
        for name in [
            "home/src/io.c",
            "home/src/new.bin",
            "mnt/work/kernel-6.1/new.bin",
            "mnt/work/kernel-6.1/io.c",
            "mnt/work/kernel-6.1/credentials.json",
            "mnt/work/kernel-6.1/secret.txt",
            "mnt/other/kernel-6.1/io.c",
        ] {
            let _ = fs::remove_file(dir.join(name));
        }
        for path in [
            "home/src",
            "home",
            "mnt/work/kernel-6.1",
            "mnt/work",
            "mnt/other/kernel-6.1",
            "mnt/other",
            "mnt",
        ] {
            let _ = fs::remove_dir(dir.join(path));
        }
    }
}

#[cfg(windows)]
use std::{fs::remove_dir as remove_link, os::windows::fs::symlink_dir as link};
#[cfg(not(windows))]
use std::{fs::remove_file as remove_link, os::unix::fs::symlink as link};

fn server_path(client: &mut ReadSession) -> String {
    client.run("fixture", Channel::login_directory).unwrap()
}

// Only called by the ignored, opt-in local fixture test. Windows developer
// mode can be disabled: an NTFS junction is a separate test, not a symlink.
fn fixture_link(base: &Path, target: &str, alias: &Path) -> bool {
    let parent = alias.parent().unwrap();
    let root = base.canonicalize().unwrap();
    assert!(parent.canonicalize().unwrap().starts_with(&root));
    assert!(
        parent
            .join(target)
            .canonicalize()
            .unwrap()
            .starts_with(&root)
    );
    match link(target, alias) {
        Ok(()) => true,
        #[cfg(windows)]
        Err(e)
            if e.kind() == std::io::ErrorKind::PermissionDenied
                || e.raw_os_error() == Some(1314) =>
        {
            use std::os::windows::process::CommandExt;
            let shell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
            assert!(shell.is_absolute());
            let create = concat!(
                "Set-Location -LiteralPath $env:FORGE_DIR -ErrorAction Stop; ",
                "$ErrorActionPreference='Stop'; ",
                "$t=(Resolve-Path -LiteralPath $env:FORGE_TARGET).ProviderPath; ",
                "New-Item -ItemType Junction -Path . -Name $env:FORGE_LINK -Target $t | Out-Null"
            );
            let output = std::process::Command::new(shell)
                .creation_flags(0x08000000)
                .current_dir(parent)
                .env("FORGE_DIR", parent)
                .env("FORGE_TARGET", target)
                .env("FORGE_LINK", alias.file_name().unwrap())
                .args(["-NoProfile", "-NonInteractive", "-Command", create])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "fixture junction: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            false
        }
        Err(e) => panic!("cannot make fixture symlink: {e}"),
    }
}

#[test]
#[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
fn tool_stage_is_exclusive_and_bound_to_the_sftp_login() {
    let server = PathBuf::from(std::env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
    let fixture = Fixture(Staging::new().unwrap());
    let home = fixture.0.0.join("home");
    let token = "A123456789abcdefghijKLMN";
    let stage = home
        .join(crate::bundle::MANAGED)
        .join(format!(".staging-{token}"));
    fs::create_dir_all(&stage).unwrap();
    let mut session = ReadSession::local_fixture(&server, &home).unwrap();
    let login = server_path(&mut session);
    let payload = stage.join("payload");
    let mut send = |user: &str, id: &str, mut data: &[u8]| {
        let size = data.len() as u64;
        session.upload_tool_stage("fixture", user, id, &mut data, size)
    };
    let bytes = vec![42; 131_099];
    assert!(send("/other", token, &bytes).is_err());
    assert!(send(&login, "../tool", &bytes).is_err());
    assert!(!payload.exists());
    send(&login, token, &bytes).unwrap();
    assert!(send(&login, token, b"replacement").is_err());
    assert_eq!(fs::read(&payload).unwrap(), bytes);
    session.reset();
    fs::remove_file(payload).unwrap();
    // Fixture drops the test home itself. Remove just the now-empty stage
    // and its generated parents, without any recursive deletion.
    for path in stage.ancestors().take_while(|path| *path != home) {
        assert!(path.starts_with(&home));
        fs::remove_dir(path).unwrap();
    }
}

#[test]
#[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
fn project_roots_reconnect_and_revalidate_realpath_in_local_fixture() {
    let server = PathBuf::from(std::env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
    let fixture = Fixture(Staging::new().unwrap());
    let dir = &fixture.0.0;
    let home = dir.join("home");
    let real = dir.join("mnt/work/kernel-6.1");
    let other = dir.join("mnt/other/kernel-6.1");
    for path in [&home.join("src"), &real, &other] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(home.join("src/io.c"), "inside").unwrap();
    fs::write(real.join("io.c"), "outside").unwrap();
    fs::write(real.join("credentials.json"), "{}").unwrap();
    fs::write(
        real.join("secret.txt"),
        "-----BEGIN OPENSSH PRIVATE KEY-----",
    )
    .unwrap();
    fs::write(other.join("io.c"), "wrong").unwrap();
    let open = |path: &Path| ReadSession::local_fixture(&server, path).unwrap();
    let mut session = open(&home);
    let login = server_path(&mut session);
    let physical = server_path(&mut open(&real));
    let local = session.resolve_project("fixture", "~/src/").unwrap();
    assert_eq!(local.login(), login);
    assert_eq!(local.path(), "./src");
    assert_eq!(
        session.project_read(&local, "./src/io.c").unwrap(),
        "inside"
    );
    let external = session.resolve_project("fixture", &physical).unwrap();
    assert_eq!(external.path(), physical);
    assert_eq!(external.physical(), physical);
    let names = session.project_list(&external, &physical).unwrap();
    assert_eq!(
        names.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["io.c", "secret.txt"]
    );
    let file = format!("{physical}/io.c");
    assert_eq!(session.connections(), 1);
    session.pool.entries[0].wire.interrupt_fixture();
    assert_eq!(session.project_read(&external, &file).unwrap(), "outside");
    assert_eq!(session.connections(), 2);
    session.reset();
    assert_eq!(session.project_list(&external, &physical).unwrap(), names);
    assert_eq!(session.connections(), 3);
    assert!(
        session
            .project_read(&external, &format!("{physical}/secret.txt"))
            .is_err()
    );
    assert!(
        session
            .project_read(&external, &format!("{physical}/credentials.json"))
            .is_err()
    );
    assert!(session.project_read(&local, &file).is_err());
    assert!(session.list("fixture", &physical).is_err());
    assert!(session.read_text("fixture", &file).is_err());
    assert!(
        session
            .check_upload_target("fixture", &format!("{physical}/new.c"))
            .is_err()
    );
    assert!(session.resolve_project("fixture", &login).is_err());
    assert!(session.resolve_project("fixture", &file).is_err());
    assert!(open(&other).project_read(&external, &file).is_err());
    let mut wrong = external.clone();
    wrong.host = "different".into();
    assert!(session.project_read(&wrong, &file).is_err());
    // Simulate a stale binding even on systems without symlink support. The
    // server must report the *real* current destination of the selected path.
    let stale = ProjectRoot::bind("fixture", login.clone(), "./src", physical.clone()).unwrap();
    assert_eq!(session.project_read(&stale, &file).unwrap_err(), CHANGED);
    assert_eq!(
        session.project_list(&stale, &physical).unwrap_err(),
        CHANGED
    );
    let target = format!("{physical}/new.bin");
    let path = real.join("new.bin");
    let src = home.join("src/new.bin");
    let bytes = vec![0xa5; 2 * 65536 + 73];
    fs::write(&src, &bytes).unwrap();
    let snapshot = || crate::browser::UploadSnapshot::prepare(&src).unwrap();
    assert!(
        session
            .check_project_upload(&local, "./src/new.bin")
            .is_err()
    );
    assert!(session.check_project_upload(&external, &file).is_err());
    assert!(session.check_project_upload(&stale, &target).is_err());
    let proposal = session.check_project_upload(&external, &target).unwrap();
    assert_eq!(proposal.target(), target);
    assert_eq!(proposal.root(), &external);
    assert!(!path.exists());
    assert!(open(&other).upload_project(proposal, snapshot()).is_err());
    assert!(!path.exists());
    let proposal = session.check_project_upload(&external, &target).unwrap();
    fs::write(&path, "concurrent").unwrap();
    assert!(session.upload_project(proposal, snapshot()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"concurrent");
    fs::remove_file(&path).unwrap();
    let proposal = session.check_project_upload(&external, &target).unwrap();
    let saved = snapshot();
    fs::write(&src, "unconfirmed replacement").unwrap();
    open(&home).upload_project(proposal, saved).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(&real).unwrap().count(), 4);
    assert!(session.check_project_upload(&external, &target).is_err());
    fs::remove_file(&path).unwrap();
    eprintln!(
        "SFTP mounted upload: preflight_read_only=true stale_login_blocked=true collision_blocked=true snapshot_bytes={} stage_clean=true",
        bytes.len()
    );

    let alias = home.join("vd2");
    let native = fixture_link(dir, "../mnt/work", &alias);
    let resolves = session
        .run("fixture", |wire| wire.project_realpath("./vd2/kernel-6.1"))
        .is_ok_and(|path| path == physical);
    // Some MSYS builds expose junctions as ordinary mount points.
    if native || resolves {
        let via = session
            .resolve_project("fixture", "~/vd2/kernel-6.1/")
            .unwrap();
        assert_eq!(via.physical(), physical);
        assert_eq!(session.project_read(&via, &file).unwrap(), "outside");
        fixture_link(dir, "../../other/kernel-6.1", &real.join("escape"));
        assert!(
            session
                .project_read(&via, &format!("{physical}/escape/io.c"))
                .is_err()
        );
        assert!(
            session
                .project_list(&via, &format!("{physical}/escape"))
                .is_err()
        );
        assert!(
            session
                .check_project_upload(&via, &format!("{physical}/escape/new.bin"))
                .is_err()
        );
        let proposal = session.check_project_upload(&via, &target).unwrap();
        remove_link(&alias).unwrap();
        fixture_link(dir, "../mnt/other", &alias);
        session.reset();
        assert!(session.upload_project(proposal, snapshot()).is_err());
        assert!(!path.exists() && !other.join("new.bin").exists());
        assert!(session.project_read(&via, &file).is_err());
        assert!(session.project_list(&via, &physical).is_err());
        assert_eq!(session.project_read(&external, &file).unwrap(), "outside");
    }
    eprintln!(
        "SFTP project: login_relative=true external=true reconnect=true login_change_rejected=true stale_binding_rejected=true native_symlink={native} junction_created={} realpath_resolved={resolves}",
        !native
    );
}
