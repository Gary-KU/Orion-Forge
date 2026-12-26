//! Exercise the exact SSH exec string locally, without a login daemon or a
//! forge-remote-agent installation. All repositories are disposable fixtures.
use super::*;
use forge_tools::transport::ToolProcess;
use std::{os::unix::fs::symlink, time::Duration};

fn request(home: &Path, root: &Path, cwd: &str, pin: Option<(&Path, &str)>, args: &str) -> String {
    let script = forge_remote::git_read("fixture")
        .unwrap()
        .args
        .pop()
        .unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear()
        .env("HOME", home)
        .current_dir(home)
        .args(["-c", &script]);
    let tool = ToolProcess::spawn(&mut cmd).unwrap();
    let (expected, store, raw) = match pin {
        None => ("/", "", ""),
        Some((path, raw)) => ("", path.to_str().unwrap(), raw),
    };
    let input = format!(
        "{}\n{}\n{cwd}\n{expected}\n{store}\n{raw}\n{args}\n",
        home.display(),
        root.display()
    );
    tool.send(input.into_bytes()).unwrap();
    String::from_utf8(tool.recv(Duration::from_secs(5)).unwrap()).unwrap()
}

const LOG: &str = "read\nlog\n-z\n--format=%s\n--max-count=1\n--";

#[test]
fn git_read_ssh_uses_real_git_preserves_literals_and_refuses_redirects() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = home.join("my project");
    let tree = root.join("kernel");
    fs::create_dir_all(tree.join("src")).unwrap();
    let ask = |args: &str| request(&home, &root, "kernel/src", None, args);
    if rustix::process::geteuid().is_root() {
        assert_eq!(ask(LOG), "error login");
        return;
    }
    assert_eq!(ask(LOG), "error missing");
    git(&tree, &["init", "-q", "-b", "main"]);
    let file = "src/a '$HOME' ; 驱动.c";
    fs::write(tree.join(file), "line one\n").unwrap();
    git(&tree, &["add", "--", file]);
    git(&tree, &["commit", "-q", "-m", "revision 1"]);
    let before = fs::read(tree.join(".git/index")).unwrap();
    assert_eq!(ask(&format!("{LOG}\n{file}")), "read\nkernel\nrevision 1\0");
    assert_eq!(fs::read(tree.join(".git/index")).unwrap(), before);
    let meta = root.join("independent name");
    let marker = tree.join(".git");
    fs::rename(&marker, &meta).unwrap();
    symlink("../independent name", &marker).unwrap();
    assert_eq!(ask(LOG), "read\nkernel\nrevision 1\0");
    fs::remove_file(&marker).unwrap();
    fs::write(&marker, "gitdir: ../independent name\n").unwrap();
    assert_eq!(ask(LOG), "read\nkernel\nrevision 1\0");
    let config = meta.join("config");
    let saved = fs::read(&config).unwrap();
    for invalid in [
        "[InCLude]\npath = bad",
        "[filter.bad]\nclean = bad",
        "[core]\nworktree = /other",
        "[includeIf \"gitdir:./\"]\npath = missing",
        "[core]\n\0bad",
    ] {
        fs::write(&config, invalid).unwrap();
        assert_eq!(ask(LOG), "error unsafe", "{invalid:?}");
    }
    fs::write(config, saved).unwrap();
    fs::write(meta.join("objects/info/alternates"), "redirect").unwrap();
    assert_eq!(ask(LOG), "error unsafe");
    fs::write(&marker, "gitdir: ../../elsewhere").unwrap();
    assert_eq!(ask(LOG), "error outside");
}

#[test]
fn git_read_ssh_discovers_an_ancestor_repository_without_reading_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = home.join("project/leaf");
    fs::create_dir_all(&root).unwrap();
    let ask = || request(&home, &root, "", None, "discover");
    if rustix::process::geteuid().is_root() {
        assert_eq!(ask(), "error login");
        return;
    }
    assert_eq!(ask(), "none\n");
    let repo = home.join("project");
    git(&repo, &["init", "-q", "-b", "main"]);
    assert_eq!(ask(), format!("discover\n{}\n", repo.to_str().unwrap()));
    // Discovery only changes the offer; the existing missing error is still
    // returned until the desktop authorizes a wider project root.
    assert_eq!(ask(), format!("discover\n{}\n", repo.to_str().unwrap()));
}

#[test]
fn git_read_ssh_external_requires_an_exact_match_and_rechecks_nearest() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = home.join("operation/android/kernel");
    let meta = home.join("operation/.allgitrepositories/board.git");
    fs::create_dir_all(root.join("drivers")).unwrap();
    let raw = "../../.allgitrepositories/board.git";
    let marker = root.join(".git");
    symlink(raw, &marker).unwrap();
    let ask = |pin, op| request(&home, &root, "drivers", pin, op);
    if rustix::process::geteuid().is_root() {
        assert_eq!(ask(None, LOG), "error login");
        return;
    }
    // Even a dangling marker can be reviewed, without inspecting its target.
    assert_eq!(ask(None, "link"), format!("link\n\n{raw}"));
    assert_eq!(ask(None, LOG), "error outside");
    fs::remove_file(&marker).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "board"]);
    fs::create_dir_all(meta.parent().unwrap()).unwrap();
    fs::rename(&marker, &meta).unwrap();
    symlink(raw, &marker).unwrap();
    assert_eq!(ask(Some((&meta, "../wrong")), LOG), "error changed");
    let pin = Some((meta.as_path(), raw));
    let result = ask(pin, LOG);
    assert!(
        matches!(result.as_str(), "read\n\nboard\0" | "error isolation"),
        "{result:?}"
    );
    assert_eq!(ask(None, LOG), "error outside");
    symlink(raw, root.join("drivers/.git")).unwrap();
    assert_eq!(ask(pin, LOG), "error changed");
    fs::remove_file(root.join("drivers/.git")).unwrap();
    fs::write(meta.join("commondir"), "..").unwrap();
    assert_eq!(ask(pin, LOG), "error worktree");
}
