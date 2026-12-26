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
/// Explicit read-only boundary test on a split store. Only the specified
/// worktree is in scope; never accept a GitLink or tool-change prompt.
pub(super) async fn review(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    host: &str,
    path: &str,
    physical: &str,
) {
    assert!(remote::ssh(host).is_ok() && path == physical);
    assert!(
        safe(physical.strip_prefix('/').unwrap())
            && remote::browser::valid_project_directory(physical)
    );
    let start = std::time::Instant::now();
    view.update(cx, |s, cx| {
        s.act(Action::Host("SSH Git review".into(), host.into()), cx);
        assert_eq!(s.active, 1);
        assert!(s.auto_ft_enabled());
    })
    .unwrap();
    until(window,view,cx,"SSH ready",|s| matches!(&s.tabs[1].content,Content::Shell(sh) if sh.term.working_directory().is_some())).await;
    view.update(cx, |s, _| s.insert(" builtin unset HISTFILE\r"))
        .unwrap();
    navigate(window, view, cx, path, physical).await;
    eprintln!(
        "review login_cd_ms={} mux={}",
        start.elapsed().as_millis(),
        remote::native_ssh::has_live_mux(host)
    );
    bridge_smoke::shortcut(window, view, cx, "g");
    until(window,view,cx,"Ctrl+Shift+G without ft",|s|matches!(&s.prompt,Some(Prompt{mode:Mode::ConfirmFtProject(req), value}) if req.for_git() && req.host()==host && value.ends_with(physical))).await;
    let opened = std::time::Instant::now();
    bridge_smoke::ft_enter(window, view, cx, true);
    until(
        window,
        view,
        cx,
        "no Git data before external consent",
        |s| {
            s.active_git().is_some_and(|g| {
                let m = g.model.borrow();
                assert!(m.rows.is_empty() && m.status.is_none());
                m.blocked && !m.inspecting()
            })
        },
    )
    .await;
    view.update(cx, |s,_| {
        let desk = s.tabs[1].desk().unwrap();
        assert_eq!(desk.bound_project().unwrap().physical(),physical);
        assert!(desk.git_link.is_none());
        assert!(s.prompt.is_none() || matches!(&s.prompt,Some(Prompt{mode:Mode::GitLink(_),value}) if value.contains(physical)));
        eprintln!("review graph_ms={} candidate={} hint={:?}",opened.elapsed().as_millis(),s.prompt.is_some(),s.active_git().unwrap().model.borrow().problem());
    }).unwrap();
    if view.update(cx, |s, _| s.prompt.is_some()).unwrap() {
        bridge_smoke::escape(window, view, cx);
    }
    bridge_smoke::shortcut(window, view, cx, "i");
    draw(window, cx);
    view.update(cx, |s, _| {
        assert!(s.dev_tools_open() && !s.jobs.tool_change);
        assert_eq!(s.tool_desk_index(), Some(1));
        assert!(s.tabs[1].desk().unwrap().git_link.is_none());
    })
    .unwrap();
    if std::env::args_os().nth(4).as_deref() == Some(std::ffi::OsStr::new("--probe-tools")) {
        view.update(cx, |s, cx| {
            s.style_choice(
                crate::appearance::Choice::Index(language::index::Op::Probe),
                cx,
            )
        })
        .unwrap();
        until(window, view, cx, "read-only tools check", |s| {
            s.tabs[1].desk().unwrap().index.busy.is_none()
        })
        .await;
        view.update(cx, |s, _| {
            let d = s.tabs[1].desk().unwrap();
            let check = d.index.agent.as_ref().expect(&s.status);
            assert_eq!(check.home, d.bound_project().unwrap().login());
            assert!(check.for_host(host) && !s.jobs.tool_change && !d.index.authorized(&d.owner()));
            assert!(d.git_link.is_none() && s.dev_tools_open());
            eprintln!(
                "live_tools_probe arch={} can_install={} paired={} report={}",
                check.arch,
                check.can_install(),
                check.installed.is_some(),
                d.index.catalog.is_some()
            );
        })
        .unwrap();
    }
    bridge_smoke::escape(window, view, cx);
    view.update(cx, |s, _| {
        assert!(!s.dev_tools_open() && !s.jobs.tool_change);
        assert!(
            !s.tabs[1]
                .desk()
                .unwrap()
                .index
                .agent
                .as_ref()
                .is_some_and(|c| c.can_install())
        );
    })
    .unwrap();
    // A remembered project can skip the file-browser prompt on reconnect,
    // never the first review of this session's external Git store.
    view.update(cx, |s, cx| {
        s.act(Action::Host("SSH Git reconnect".into(), host.into()), cx);
        assert_eq!(s.active, 3);
    })
    .unwrap();
    until(window, view, cx, "new SSH ready", |s| {
        matches!(&s.tabs[3].content, Content::Shell(sh) if sh.term.working_directory().is_some())
    }).await;
    view.update(cx, |s, _| s.insert(" builtin unset HISTFILE\r"))
        .unwrap();
    navigate(window, view, cx, path, physical).await;
    let start = std::time::Instant::now();
    bridge_smoke::shortcut(window, view, cx, "g");
    until(window, view, cx, "remembered project, single shortcut to Git review", |s| {
        matches!(&s.prompt, Some(Prompt { mode: Mode::GitLink(req), value }) if req.target() == host && value.contains(physical))
    }).await;
    view.update(cx, |s, _| {
        let d = s.tabs[3].desk().unwrap();
        assert_eq!(d.bound_project().unwrap().physical(), physical);
        assert!(d.git_link.is_none() && d.folder.is_none());
        let g = s.active_git().unwrap();
        let m = g.model.borrow();
        assert!(m.rows.is_empty() && m.status.is_none() && m.blocked);
    })
    .unwrap();
    bridge_smoke::escape(window, view, cx);
    eprintln!(
        "live_git_review=PASS cwd_shortcut=true tools_shortcut=true git_metadata_consent=false no_deploy=true remembered_ms={}",
        start.elapsed().as_millis()
    );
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
        if idx == 1 {
            bridge_smoke::shortcut(window, view, cx, "g");
            until(window,view,cx,"Ctrl+Shift+G without ft, explicit project consent",|s|matches!(&s.prompt,Some(Prompt{mode:Mode::ConfirmFtProject(req),..}) if req.for_git() && req.host()==host)).await;
            bridge_smoke::ft_enter(window, view, cx, true);
        } else {
            view.update(cx, |s, _| s.insert("ft .\r")).unwrap();
        }
        until(window, view, cx, "physical project bound", |s| {
            s.tabs[idx]
                .desk()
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
                assert!(s.panels.git_drawer.is_none());
                s.act(Action::Select(idx), cx);
            })
            .unwrap();
            eprintln!("live_git_unconfirmed_session=cleared");
            bridge_smoke::shortcut(window, view, cx, "g");
        }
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
                && s.panels
                    .git_drawer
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
        until(window,view,cx,"outside grant clears graph",|s|matches!(&s.tabs[2].content,Content::Graph(g) if g.model.borrow().revoked && g.model.borrow().rows.is_empty()) && s.panels.git_drawer.is_none()).await;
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
