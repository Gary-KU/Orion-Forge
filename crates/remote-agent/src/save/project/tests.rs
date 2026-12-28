use super::*;
use crate::save::{LIMIT, Save};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[test]
fn project_path_remains_relative_beneath_the_exact_confirmed_scope() {
    let root = "/mnt/user/工程";
    assert_eq!(
        address(root, "/mnt/user/工程/main.c"),
        Some(("/mnt/user", "./工程/main.c".into()))
    );
    assert_eq!(
        address(root, "/mnt/user/工程/src/main.c"),
        Some((root, "./src/main.c".into()))
    );
    for file in [
        root,
        "/mnt/user/工程-old/main.c",
        "/mnt/User/工程/main.c",
        "/mnt/user/工程/../main.c",
        "/mnt/user/工程//main.c",
        "/mnt/user/工程/src/\nmain.c",
        "/mnt/user/工程/src/.env",
        "/mnt/user/工程/src/.cache/main.c",
        "/mnt/user/工程/src/id_rsa",
        "/mnt/user/工程/src/main.c:4",
        "/mnt/user/工程/.ft-backup-something",
        "./src/main.c",
    ] {
        assert!(!eligible_project(root, file, "a", "b"), "{file}");
    }
    for bad in [
        "/mnt",
        "/mnt/.config/source",
        "/mnt/.ssh",
        "/mnt/d\ne",
        "/mnt/d\u{202e}e",
    ] {
        assert!(!eligible_project(
            bad,
            &format!("{bad}/src/main.c"),
            "a",
            "b"
        ));
    }
    let file = "/mnt/user/工程/main.c";
    for (base, text) in [
        ("x", "x"),
        ("x", "y\0"),
        ("x", "BEGIN PGP PRIVATE KEY"),
        ("x", &"a".repeat(LIMIT + 1)),
    ] {
        assert!(!eligible_project(root, file, base, text));
    }
    assert!(eligible_project(root, file, "x", "y"));
    assert!(eligible_project(
        root,
        "/mnt/user/工程/src/main.c",
        "x",
        "y"
    ));
}

// Local protocol fixture. Only this fake agent uses dd and od to capture the
// original FTS1 binary request and reply with its unpredictable nonce.
const FAKE: &str = r#"#!/bin/sh
set -efu
[ "$#" = 1 ] && [ "$1" = --save-stdio ] || exit 1
bin=${0%/*}
cwd=$(pwd -P)
if [ -e "$bin/wrong" ]; then cwd="$cwd/wrong"; fi
printf "Content-Length: %s\r\n\r\nFTS1%s" "$((4+${#cwd}))" "$cwd"
IFS= read -r header
IFS= read -r blank
size=${header#Content-Length: }
size=${size%?}
dd bs=1 count="$size" of="$bin/request.bin" 2>/dev/null
if [ -e "$bin/lost" ]; then exit 1; fi
set -- $(od -An -v -tu1 -j4 -N16 "$bin/request.bin")
IFS=,
reply=$(printf "{\"nonce\":[%s],\"status\":{\"Ok\":null}}" "$*")
printf "Content-Length: %s\r\n\r\n%s" "${#reply}" "$reply"
"#;

fn shell(bash: &Path, home: &Path, script: &str) -> Command {
    let mut cmd = Command::new(bash);
    cmd.current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .args(["--noprofile", "--norc", "-c", script]);
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd
}

#[test]
#[ignore = "requires an absolute FORGETERM_TEST_BASH (Git Bash or local Bash)"]
fn project_launcher_checks_both_physical_roots_before_sending_a_document() {
    let bash = PathBuf::from(env::var_os("FORGETERM_TEST_BASH").expect("local Bash path"));
    assert!(bash.is_absolute() && bash.is_file());
    let tmp = tempfile::Builder::new()
        .prefix("forge project ")
        .tempdir()
        .unwrap();
    let home = tmp.path().join("login");
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let agent = bin.join("forge-remote-agent");
    fs::write(&agent, FAKE).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mounted = tmp.path().join("mnt");
    let project = mounted.join("工程 $(touch injected);src");
    fs::create_dir_all(project.join("src")).unwrap();
    let pwd = |path: &Path| {
        let out = shell(&bash, path, "pwd -P").output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    };
    let login = pwd(&home);
    let root = pwd(&project);
    let launch = || shell(&bash, &home, &project_command());
    let capture = bin.join("request.bin");
    let base = "initial\r\n";
    let text = "新版本\n";
    let direct = format!("{root}/main.c");
    let nested = format!("{root}/src/main.c");
    let bad = save_project(launch(), &format!("{login}2"), &root, &direct, base, text).unwrap_err();
    assert_eq!(bad, ENTER_ERROR);
    fs::write(bin.join("wrong"), b"").unwrap();
    let bad = save_project(launch(), &login, &root, &nested, base, text).unwrap_err();
    assert!(bad.contains("物理目录不一致"), "{bad}");
    assert!(!capture.exists());
    fs::remove_file(bin.join("wrong")).unwrap();
    for (file, relative) in [
        (&direct, "./工程 $(touch injected);src/main.c"),
        (&nested, "./src/main.c"),
    ] {
        let backup = save_project(launch(), &login, &root, file, base, text).unwrap();
        let raw = fs::read(&capture).unwrap();
        let request = Save::decode(&raw).unwrap();
        assert_eq!(request.path, relative);
        assert_eq!((request.base, request.text), (base, text));
        assert_eq!(
            backup,
            format!(
                "{}/.ft-backup-{:032x}",
                file.rsplit_once('/').unwrap().0,
                u128::from_be_bytes(request.nonce)
            )
        );
        fs::remove_file(&capture).unwrap();
    }
    fs::write(bin.join("lost"), b"").unwrap();
    let unknown = save_project(launch(), &login, &root, &nested, base, text).unwrap_err();
    assert!(unknown.contains("勿直接重试"));
    assert!(unknown.contains(&format!("{root}/src/.ft-backup-")));
    assert!(capture.is_file());
    for dir in [&home, &mounted, &project] {
        assert!(!dir.join("injected").exists());
    }
}

#[test]
fn project_command_selects_verified_sidecar_or_legacy_agent_with_detail_env() {
    let hash = "a".repeat(64);
    let sidecar_cmd = project_command_for(Some(&hash));
    assert!(
        sidecar_cmd.contains(&format!("/.local/share/forgeterm/agents/{hash}")),
        "{sidecar_cmd}"
    );
    assert!(sidecar_cmd.contains("sha256sum"), "{sidecar_cmd}");
    assert!(
        sidecar_cmd.contains("FORGETERM_SAVE_DETAIL=1"),
        "{sidecar_cmd}"
    );

    let fallback_cmd = project_command_for(None);
    assert!(
        fallback_cmd.contains("/.local/bin/forge-remote-agent"),
        "{fallback_cmd}"
    );
    assert!(
        fallback_cmd.contains("FORGETERM_SAVE_DETAIL=1"),
        "{fallback_cmd}"
    );
    assert!(
        !fallback_cmd.contains("/.local/share/forgeterm/agents/"),
        "{fallback_cmd}"
    );
    assert_eq!(
        project_command_for(Some("not-a-valid-sha256")),
        fallback_cmd
    );
}
