//! Explicit read-only live check. Never reached by ordinary smoke runs.
//! A fresh throwaway profile, an already known host + key and no save action.
use super::*;
use sha2::{Digest, Sha256};
mod git_cwd;

async fn until(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    stage: &str,
    matches: impl Fn(&Workspace) -> bool,
) {
    for step in 0..720 {
        Timer::after(Duration::from_millis(25)).await;
        if step % 5 == 0 {
            // Hidden smoke windows receive no periodic presentation callbacks.
            draw(window, cx);
        }
        if view
            .update(cx, |s, _| s.jobs.operation.is_none() && matches(s))
            .unwrap()
        {
            draw(window, cx);
            eprintln!("live GPUI frame: {stage}");
            return;
        }
    }
    view.update(cx, |s,_| {
        let Content::Shell(sh) = &s.tabs[1].content else { panic!() };
        let lines = sh.frame.lines.iter().flatten().map(|r|r.text.as_str()).collect::<String>();
        eprintln!("ft_seen={} active={} cwd_match={}",sh.desk.as_ref().unwrap().ft_seen, s.active, sh.term.working_directory()==std::env::var("FORGETERM_LIVE_PHYSICAL").ok());
        panic!("{stage}: status={} exited={} command_missing={} setup_error={} cwd_reported={} prompt={}",
            s.status, sh.frame.exited,lines.contains("command not found"), lines.contains("ft setup failed"),
            sh.term.working_directory().is_some(),s.prompt.is_some());
    }).unwrap();
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    assert!(live_ssh_enabled());
    let _ = bridge_smoke::fixture_path();
    let host = std::env::var("FORGETERM_LIVE_HOST").unwrap();
    let path = std::env::var("FORGETERM_LIVE_CD").unwrap();
    let physical = std::env::var("FORGETERM_LIVE_PHYSICAL").unwrap();
    if std::env::args_os().nth(3).as_deref() == Some(std::ffi::OsStr::new("--git-review")) {
        git_cwd::review(window, view, cx, &host, &path, &physical).await;
        return;
    }
    if std::env::args_os().nth(3).as_deref() == Some(std::ffi::OsStr::new("--git-cwd")) {
        git_cwd::run(window, view, cx, &host, &path, &physical).await;
        return;
    }
    let sub = std::env::var("FORGETERM_LIVE_DIRECTORY").unwrap();
    let sha = std::env::var("FORGETERM_LIVE_MAKEFILE_SHA256").unwrap();
    assert!(remote::ssh(&host).is_ok());
    assert!(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()));
    let safe = |part: &str| {
        !matches!(part, "" | "." | "..")
            && !part.starts_with('-')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    for dir in [&path, &physical] {
        assert!(
            dir.len() < 512
                && dir
                    .strip_prefix('/')
                    .is_some_and(|tail| tail.split('/').all(safe))
        );
    }
    assert!(sub.len() < 128 && safe(&sub));
    let folder = format!("{physical}/{sub}");
    view.update(cx, |s, cx| {
        s.act(Action::Host("SSH live check".into(), host.clone()), cx);
        assert_eq!(s.active, 1, "{}", s.status);
        assert!(s.auto_ft_enabled());
    })
    .unwrap();
    let has = |s: &Workspace, needle: &str| matches!(&s.tabs[1].content,Content::Shell(sh) if sh.frame.lines.iter().flatten().map(|r|r.text.as_str()).collect::<String>().contains(needle));
    Timer::after(Duration::from_millis(900)).await;
    view.update(cx, |s, _| {
        s.insert(" builtin unset HISTFILE; builtin echo __ready_$(builtin type -t ft)_${__forgeterm_transport-}__\r")
    })
    .unwrap();
    until(window, view, cx, "SSH login + Bash integration", |s| {
        has(s, "__ready_function_titlecwd__")
    })
    .await;
    view.update(cx, |s, _| {
        s.insert(&format!(
            " builtin cd -- {path} && builtin echo __physical_$(builtin pwd -P)\r"
        ))
    })
    .unwrap();
    until(window, view, cx, "physical cwd", |s| {
        has(s, &format!("__physical_{physical}"))
    })
    .await;
    view.update(cx, |s, _| {
        s.insert(" builtin command -p sleep 0.15; (exit 37)\r")
    })
    .unwrap();
    until(window,view,cx,"Bash elapsed time + exit code", |s| {
        matches!(&s.tabs[1].content,Content::Shell(sh) if sh.timing.last.is_some_and(|c|c.code==37 && c.elapsed_ms>=100))
    }).await;
    view.update(cx, |s, _| {
        let Content::Shell(sh) = &s.tabs[1].content else {
            unreachable!()
        };
        let c = sh.timing.last.unwrap();
        eprintln!(
            "timing: code={} elapsed_ms={} cwd_retained={}",
            c.code,
            c.elapsed_ms,
            sh.term.working_directory().as_ref() == Some(&physical)
        );
        s.insert(" builtin printf '__previous_%s__\\n' \"$?\"\r");
    })
    .unwrap();
    until(window,view,cx,"original status preserved",|s|has(s,"__previous_37__") && matches!(&s.tabs[1].content,Content::Shell(sh) if sh.timing.last.is_some_and(|c|c.code==0))).await;
    view.update(cx, |s, _| {
        if let Content::Shell(sh) = &s.tabs[1].content {
            eprintln!(
                "cwd_before_ft={}",
                sh.term.working_directory().as_ref() == Some(&physical)
            );
        }
    })
    .unwrap();
    view.update(cx, |s, _| s.insert(&format!("ft {sub}\r")))
        .unwrap();
    until(window,view,cx,"project consent",|s| {
        matches!(&s.prompt,Some(Prompt {mode:Mode::ConfirmFtProject(req), value}) if req.host()==host && value.contains(&folder))
    }).await;
    bridge_smoke::ft_enter(window, view, cx, true);
    let listed = |s: &Workspace| {
        s.panels.section == Section::Remote
            && !s.panels.sidebar_hidden
            && s.prompt.is_none()
            && s.desk()
                .and_then(|d| d.folder.as_ref())
                .is_some_and(|list| {
                    list.path == folder
                        && list
                            .entries
                            .iter()
                            .any(|e| e.name == "Makefile" && !e.is_dir)
                })
    };
    until(window, view, cx, "directory with Makefile", listed).await;
    let first = view
        .update(cx, |s, _| {
            let listing = s.desk().unwrap().folder.clone().unwrap();
            eprintln!("entry_count={}", listing.entries.len());
            s.insert(&format!("ft {sub}\r"));
            listing
        })
        .unwrap();
    until(window, view, cx, "second listing (new SFTP result)", |s| {
        listed(s) && !Rc::ptr_eq(&first, s.desk().unwrap().folder.as_ref().unwrap())
    })
    .await;
    view.update(cx, |s, cx| {
        let listing = s.desk().unwrap().folder.clone().unwrap();
        let idx = listing
            .entries
            .iter()
            .position(|e| e.name == "Makefile")
            .unwrap();
        s.open_entry(&listing, idx, cx);
    })
    .unwrap();
    until(window, view, cx, "editor split", |s| {
        s.active == 2 && s.peer_index() == Some(1)
    })
    .await;
    view.update(cx, |s, _| {
        let tab = &s.tabs[2];
        let file = tab.remote_file().unwrap();
        assert_eq!(file.host, host);
        assert_eq!(file.path, format!("{folder}/Makefile"));
        let Content::Code(ed) = &tab.content else {
            panic!()
        };
        let text = ed.doc.export_text().unwrap();
        assert!(!text.is_empty());
        assert_eq!(format!("{:x}", Sha256::digest(text.as_bytes())), sha);
        eprintln!("editor_bytes={} matches_remote_sha256=true", text.len());
    })
    .unwrap();
    bridge_smoke::escape(window, view, cx);
    until(window,view,cx,"back to live SSH",|s| s.active==1 && matches!(&s.tabs[1].content,Content::Shell(sh) if !sh.frame.exited && sh.term.working_directory().as_ref()==Some(&physical))).await;
    // Reconnect in a fresh tab with no in-memory scope and a new PTY owner.
    // Only the temporary profile can carry this grant across connections.
    view.update(cx, |s, cx| {
        s.act(Action::Host("SSH reconnect".into(), host.clone()), cx);
        assert_eq!(s.active, 3);
        assert!(s.desk().unwrap().folder.is_none());
    })
    .unwrap();
    until(window,view,cx,"second SSH ready",|s|{
        matches!(&s.tabs[3].content,Content::Shell(sh) if sh.term.working_directory().is_some())
    }).await;
    view.update(cx, |s, _| {
        s.insert(&format!(" builtin unset HISTFILE; builtin cd -- {path}\r"))
    })
    .unwrap();
    until(window,view,cx,"second physical cwd",|s|{
        matches!(&s.tabs[3].content,Content::Shell(sh) if sh.term.working_directory().as_ref()==Some(&physical))
    }).await;
    view.update(cx, |s, _| s.insert(&format!("ft {sub}\r")))
        .unwrap();
    until(
        window,
        view,
        cx,
        "restored read grant without a prompt",
        listed,
    )
    .await;
    if path == physical
        && std::env::var_os("FORGETERM_LIVE_NOTICE").as_deref() == Some(std::ffi::OsStr::new("1"))
    {
        view.update(cx, |s, cx| {
            assert_eq!(s.active, 3);
            s.insert(" builtin command -p sleep 10.1; (exit 23)\r");
            s.act(Action::Select(2), cx);
        })
        .unwrap();
        until(
            window,
            view,
            cx,
            "long command finished while editing",
            |s| {
                matches!(&s.tabs[3].content,Content::Shell(sh) if sh.timing.notified.is_some() &&
                sh.timing.last.is_some_and(|c| c.code==23 && c.elapsed_ms>=10_000))
            },
        )
        .await;
        view.update(cx, |s,_|{
            assert_eq!(s.active,2);
            let Content::Shell(sh)=&s.tabs[3].content else {unreachable!()};
            eprintln!("background: exit_code=23 elapsed_ms={} editor_focus_preserved=true windows_notification_history={} popup_suppressed=true",sh.timing.last.unwrap().elapsed_ms,sh.timing.notified.unwrap());
        }).unwrap();
    }
    eprintln!(
        "live_ssh=true logical_alias={} consecutive_opens=2 actual_editor=true returned_to_ssh=true escape=true",
        path != physical
    );
}
