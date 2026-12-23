//! Opt-in, read-only live Git exercise on a disposable local profile.
//! Both SSH sessions belong to this window. No writes to the project.
use super::*;
fn safe(path: &str) -> bool {
    path.len() < 512
        && path.split('/').all(|p| {
            !matches!(p, "" | "." | "..")
                && !p.starts_with('-')
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

fn graph(s: &Workspace, dir: &str, head: &str) -> bool {
    let Some(Tab {
        content: Content::Graph(g),
        ..
    }) = s.tabs.get(2)
    else {
        return false;
    };
    let m = g.model.borrow();
    if m.revoked {
        return false;
    }
    if let Some(err) = m.status_error.as_ref() {
        panic!("status: {err}")
    }
    if let Some(err) = m.problem() {
        panic!("log: {err}")
    }
    m.repository.as_deref() == Some(dir)
        && m.status.as_ref().and_then(|v| v.head.as_deref()) == Some(head)
        && !m.rows.is_empty()
        && (dir.is_empty() || (m.rows.len() >= 30 && m.rows.iter().any(|(c, _)| c.sha == head)))
}
async fn navigate(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    path: &str,
    physical: &str,
) {
    assert!(safe(path.strip_prefix('/').unwrap()));
    view.update(cx, |s, _| {
        assert!(s.desk().is_some() && s.prompt.is_none());
        s.insert(&format!(" builtin cd -- {path}\r"));
    })
    .unwrap();
    until(window, view, cx, "SSH physical cwd", |s| {
        matches!(&s.tabs[s.active].content,
        Content::Shell(sh) if sh.term.working_directory().as_deref()==Some(physical))
    })
    .await;
}
pub(super) async fn run(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    host: &str,
    path: &str,
    physical: &str,
) {
    let var = |name: &str| std::env::var(format!("FORGETERM_LIVE_{name}")).unwrap();
    let nested = var("GIT_REPO");
    let deep = var("GIT_SUBDIR");
    let head = var("GIT_HEAD");
    let outer = var("GIT_OUTER");
    assert!(safe(&nested) && safe(&deep) && remote::ssh(host).is_ok() && head != outer);
    assert!(safe(physical.strip_prefix('/').unwrap()));
    for idx in [1usize, 3] {
        view.update(cx, |s, cx| {
            s.act(Action::Host("Git read check".into(), host.into()), cx);
            assert_eq!(s.active, idx);
            assert!(s.auto_ft_enabled());
        })
        .unwrap();
        until(window,view,cx,"new SSH ready",|s|matches!(&s.tabs[idx].content,Content::Shell(sh) if sh.term.working_directory().is_some())).await;
        view.update(cx, |s, _| s.insert(" builtin unset HISTFILE\r"))
            .unwrap();
        navigate(window, view, cx, path, physical).await;
        view.update(cx, |s, _| s.insert("ft .\r")).unwrap();
        if idx == 1 {
            until(window,view,cx,"explicit project consent",|s|matches!(&s.prompt,Some(Prompt{mode:Mode::ConfirmFtProject(req),..}) if req.host()==host)).await;
            bridge_smoke::ft_enter(window, view, cx, true);
        }
        until(window, view, cx, "ft project bound", |s| {
            s.desk()
                .and_then(|d| d.bound_project())
                .is_some_and(|r| r.physical() == physical)
        })
        .await;
        if idx == 3 {
            // Selecting the graph before enabling Git on this new session
            // must not silently resume the previously active SSH owner.
            view.update(cx, |s, cx| s.act(Action::Select(2), cx))
                .unwrap();
            draw(window, cx);
            view.update(cx, |s, cx| {
                let Content::Graph(g) = &s.tabs[2].content else {
                    panic!()
                };
                assert!(g.model.borrow().revoked && g.model.borrow().rows.is_empty());
                assert!(s.git_drawer.is_none());
                s.act(Action::Select(idx), cx);
            })
            .unwrap();
            eprintln!("live_git_unconfirmed_session=cleared");
        }
        view.update(cx, |s, cx| s.act(Action::GitGraph, cx))
            .unwrap();
        until(window, view, cx, "outer project", |s| {
            s.active == 2 && graph(s, "", &outer)
        })
        .await;
        view.update(cx, |s, cx| s.act(Action::Select(1), cx))
            .unwrap();
        if idx == 3 {
            until(window, view, cx, "return to first SSH", |s| {
                s.active == 1 && graph(s, &nested, &head)
            })
            .await;
            view.update(cx, |s, cx| s.act(Action::Select(3), cx))
                .unwrap();
            until(window, view, cx, "return to second SSH", |s| {
                s.active == 3 && graph(s, "", &outer)
            })
            .await;
            break;
        }
        for suffix in [nested.clone(), format!("{nested}/{deep}")] {
            navigate(
                window,
                view,
                cx,
                &format!("{path}/{suffix}"),
                &format!("{physical}/{suffix}"),
            )
            .await;
            until(
                window,
                view,
                cx,
                "nested repo, matching HEAD + >=30 commits",
                |s| s.active == 1 && graph(s, &nested, &head),
            )
            .await;
        }
        view.update(cx, |s, _| s.insert("ft .\r")).unwrap();
        until(window, view, cx, "ft . preserves graph", |s| {
            s.desk()
                .and_then(|d| d.folder.as_ref())
                .is_some_and(|f| f.path == format!("{physical}/{nested}/{deep}"))
                && graph(s, &nested, &head)
        })
        .await;
        view.update(cx, |s, cx| s.act(Action::Select(2), cx))
            .unwrap();
        // A hidden Windows smoke has no presentation callbacks. Mount the
        // drawer before waiting for its model, as in the interactive frame.
        draw(window, cx);
        until(window, view, cx, "rendered nested graph + drawer", |s| {
            s.active == 2
                && s.git_drawer
                    .as_ref()
                    .is_some_and(|g| g.caption().contains(&nested))
                && graph(s, &nested, &head)
        })
        .await;
        view.update(cx, |s, cx| s.act(Action::Select(1), cx))
            .unwrap();
        let home = view
            .update(cx, |s, _| {
                s.desk()
                    .unwrap()
                    .bound_project()
                    .unwrap()
                    .login()
                    .to_owned()
            })
            .unwrap();
        navigate(window, view, cx, &home, &home).await;
        until(window,view,cx,"outside grant clears graph",|s|matches!(&s.tabs[2].content,Content::Graph(g) if g.model.borrow().revoked && g.model.borrow().rows.is_empty()) && s.git_drawer.is_none()).await;
        navigate(
            window,
            view,
            cx,
            &format!("{path}/{nested}"),
            &format!("{physical}/{nested}"),
        )
        .await;
        until(window, view, cx, "back inside grant", |s| {
            graph(s, &nested, &head)
        })
        .await;
    }
    eprintln!(
        "live_git=PASS sessions=2 outer=true nested=true subdir=true ft_dot=true grant_exit=true pinned_head=true"
    );
}
