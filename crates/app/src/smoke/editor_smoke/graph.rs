//! A real two-commit repository within editor_smoke's disposable directory.
use super::*;
use crate::git::{Model, Op as GitOp};
use std::{path::Path, process::Command};

fn git(root: &Path, args: &[&str]) -> bool {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=ForgeTerm Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success())
}

async fn ready(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    done: impl Fn(&Model) -> bool,
) {
    for _ in 0..400 {
        draw(window, cx);
        if view
            .update(cx, |s, _| {
                let repo = s
                    .active_git()
                    .unwrap_or_else(|| panic!("Git Graph tab missing: {}", s.status));
                let m = repo.model.borrow();
                assert!(
                    m.problem().is_none() && m.status_error.is_none(),
                    "{:?} / {:?}",
                    m.problem(),
                    m.status_error
                );
                done(&m)
            })
            .unwrap()
        {
            return;
        }
        Timer::after(Duration::from_millis(20)).await;
    }
    panic!("Git Graph request timed out")
}
pub(super) async fn run(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    dir: &Path,
) {
    assert!(dir.starts_with(std::env::temp_dir()));
    if !git(dir, &["--version"]) {
        eprintln!("git_graph=SKIP (Git missing)");
        return;
    }
    assert!(git(dir, &["init", "--quiet", "--template="]));
    let path = dir.join("README.md");
    assert!(git(dir, &["add", "--", "README.md"]));
    assert!(git(dir, &["commit", "-qm", "initial"]));
    let old = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("first\n{old}\nlast\n")).unwrap();
    assert!(git(
        dir,
        &["commit", "-qam", "driver update", "-m", "Rockchip probe"]
    ));
    std::fs::write(dir.join("board.dts"), "test\n").unwrap();
    press(window, view, cx, "k", true, false);
    draw(window, cx);
    view.update(cx, |s, _| assert!(s.hub_open())).unwrap();
    press(window, view, cx, "escape", false, false);
    press(window, view, cx, "g", true, true);
    ready(window, view, cx, |m| {
        m.rows.len() == 2 && m.status.is_some() && m.detail.is_some()
    })
    .await;
    view.update(cx, |s, cx| {
        if !s.shortcut_rail || !s.right_expanded() {
            s.toggle_shortcut_rail(cx);
        }
        assert!(s.shortcut_rail && s.right_expanded());
        let r = s.active_git().unwrap();
        let m = r.model.borrow();
        assert_eq!(m.file.as_deref(), Some("README.md"));
        assert!(
            m.status
                .as_ref()
                .unwrap()
                .files
                .iter()
                .any(|c| c.path == "board.dts")
        );
        let d = m.detail.as_ref().unwrap();
        assert_eq!(d.files[0].path, "README.md");
        let sha = d.commit.sha.clone();
        drop(m);
        s.git_op(&r, GitOp::Patch(Some(sha), "README.md".into()), cx);
    })
    .unwrap();
    ready(window, view, cx, |m| m.patch.is_some()).await;
    press(window, view, cx, "f7", false, false);
    draw(window, cx);
    view.update(cx, |s, cx| {
        let r = s.active_git().unwrap();
        let m = r.model.borrow();
        let patch = m.patch.as_ref().unwrap();
        assert_eq!((patch.hunks.len(), patch.current), (2, 1));
        s.toggle_shortcut_rail(cx);
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    press(window, view, cx, "f", true, false);
    view.update(cx, |s, _| s.insert("Rockchip probe")).unwrap();
    press(window, view, cx, "enter", false, false);
    ready(window, view, cx, |m| {
        m.rows.len() == 1 && m.detail.is_some() && m.skip == 2
    })
    .await;
    view.update(cx, |s, cx| {
        let r = s.active_git().unwrap();
        s.git_op(&r, GitOp::Branch, cx);
        s.git_op(&r, GitOp::Path(Some("README.md".into())), cx);
    })
    .unwrap();
    ready(window, view, cx, |m| {
        m.rows.len() == 1 && m.current_branch && m.detail.is_some()
    })
    .await;
    view.update(cx, |s, cx| {
        let r = s.active_git().unwrap();
        s.git_op(&r, GitOp::Patch(None, "board.dts".into()), cx);
    })
    .unwrap();
    ready(window, view, cx, |m| {
        m.patch
            .as_ref()
            .is_some_and(|p| p.lines.iter().any(|l| l == "+test"))
    })
    .await;
    press(window, view, cx, "w", true, true);
    draw(window, cx);
    view.update(cx, |s, _| assert!(s.active_git().is_none()))
        .unwrap();
    eprintln!(
        "git_graph=PASS commits=2 hunks=2 menu=true shortcut_rail=true message_search=true filters=true worktree_diff=true"
    );
}
