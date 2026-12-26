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
    let long = format!(
        "\tvalue = \"{}\"; /* 中文注释 */\n",
        "extcon_usb_".repeat(32)
    );
    let mut board = String::from("test\n");
    for i in 0..240 {
        board.push_str(if i % 17 == 0 { &long } else { "\tshort;\n" });
    }
    std::fs::write(dir.join("board.dts"), board).unwrap();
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
        use crate::commands::RightPanel::*;
        let active = s.active;
        for panel in [Sessions, Shortcuts, Sessions] {
            s.set_right_panel(Some(panel), cx);
            assert!(s.right_expanded());
            assert_eq!(s.panels.right_tools, panel == Sessions);
            assert_eq!(s.panels.shortcut_rail, panel == Shortcuts);
            s.set_right_panel(None, cx);
            assert!(!s.right_expanded());
            s.set_right_panel(Some(panel), cx);
            assert!(s.right_expanded() && s.active == active);
            assert_eq!(s.panels.right_tools, panel == Sessions);
            assert_eq!(s.panels.shortcut_rail, panel == Shortcuts);
        }
        eprintln!("right_panel: collapse_restore=true active_preserved=true");
        if !s.panels.shortcut_rail || !s.right_expanded() {
            s.toggle_shortcut_rail(cx);
        }
        assert!(s.panels.shortcut_rail && s.right_expanded());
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
    #[cfg(windows)]
    {
        draw(window, cx);
        let list = view
            .update(cx, |s, _| {
                let repo = s.active_git().unwrap();
                let m = repo.model.borrow();
                m.patch
                    .as_ref()
                    .unwrap()
                    .scroll
                    .0
                    .borrow()
                    .base_handle
                    .clone()
            })
            .unwrap();
        use crate::smoke::edges::{Mouse, mouse};
        let viewport = list.bounds();
        let pos = viewport.center();
        for _ in 0..8 {
            mouse(window, cx, pos, Mouse::Vertical(-120));
            assert_eq!(list.bounds(), viewport);
            assert_eq!(list.offset().x, px(0.), "vertical wheel moved the gutter");
        }
        eprintln!(
            "diff wheel offset={:?} max={:?} bounds={:?}",
            list.offset(),
            list.max_offset(),
            list.bounds()
        );
        assert!(list.offset().y < px(0.) && list.max_offset().width > px(1000.));
        let y = list.offset().y;
        mouse(window, cx, pos, Mouse::Horizontal(120));
        let x = list.offset().x;
        assert!(x < px(0.) && list.offset().y == y);
        for _ in 0..16 {
            mouse(window, cx, pos, Mouse::Vertical(-30000));
            assert_eq!(list.offset(), point(x, -list.max_offset().height));
        }
        let right = viewport.right() - px(9.);
        let base = viewport.bottom() - px(9.);
        let bar = point(right, viewport.bottom() - px(30.));
        mouse(window, cx, bar, Mouse::Move(false));
        Timer::after(Duration::from_millis(5200)).await;
        draw(window, cx);
        mouse(window, cx, bar, Mouse::Down);
        let mid = point(right - px(40.), pos.y);
        mouse(window, cx, mid, Mouse::Move(true));
        assert!(list.offset().y > -list.max_offset().height && list.offset().y < px(-1.));
        mouse(
            window,
            cx,
            point(right, viewport.top() - px(10.)),
            Mouse::Up,
        );
        assert_eq!(list.offset(), point(x, px(0.)));
        mouse(window, cx, point(pos.x, base), Mouse::Down);
        mouse(window, cx, point(viewport.right(), base), Mouse::Move(true));
        mouse(window, cx, point(viewport.right(), base), Mouse::Up);
        assert_eq!(list.offset(), point(-list.max_offset().width, px(0.)));
        mouse(
            window,
            cx,
            point(viewport.left() + px(12.), base),
            Mouse::Down,
        );
        mouse(window, cx, point(viewport.left(), base), Mouse::Up);
        assert_eq!(list.offset(), Point::default());
        assert_eq!(list.bounds(), viewport, "thumb stole a sidebar resize");
        mouse(window, cx, pos, Mouse::Move(false));
        Timer::after(Duration::from_millis(5250)).await;
        draw(window, cx);
        let hidden = point(right, pos.y);
        mouse(window, cx, hidden, Mouse::Down);
        mouse(window, cx, hidden, Mouse::Up);
        assert_eq!(
            list.offset(),
            Point::default(),
            "hidden scrollbar still intercepts clicks"
        );
        eprintln!(
            "diff bars: axes=independent hover=held drag=xy track=ok idle=hidden edges=stable"
        );
    }
    press(window, view, cx, "w", true, true);
    draw(window, cx);
    view.update(cx, |s, _| assert!(s.active_git().is_none()))
        .unwrap();
    eprintln!(
        "git_graph=PASS commits=2 hunks=2 menu=true shortcut_rail=true message_search=true filters=true worktree_diff=true"
    );
}
