//! Real PTY and real SFTP subsystem, isolated from SSH hosts, login profiles
//! and user files. The only SSH substitute is a local interactive Bash.
use super::*;
use std::{env, fs};

#[cfg(windows)]
mod clear;
mod grants;
mod revisions;
#[cfg(all(windows, debug_assertions))]
mod save_probe;
pub(super) use grants::fixture_path;

pub(super) fn shortcut(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    key: &str,
) {
    let modifiers = Modifiers {
        control: true,
        shift: true,
        ..Default::default()
    };
    dispatch(window, view, cx, key, modifiers, false);
}

pub(super) fn escape(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    dispatch(window, view, cx, "escape", Modifiers::default(), false);
}

pub(super) fn dispatch(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    key: &str,
    modifiers: Modifiers,
    is_held: bool,
) {
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            s.key(
                &KeyDownEvent {
                    keystroke: Keystroke {
                        key: key.into(),
                        key_char: None,
                        modifiers,
                    },
                    is_held,
                },
                w,
                cx,
            )
        });
    })
    .unwrap();
}

async fn wait_path(view: &Entity<Workspace>, cx: &mut AsyncApp, ending: &str) -> String {
    let mut latest = None;
    for _ in 0..240 {
        latest = view
            .update(cx, |s, _| {
                let Content::Shell(sh) = &s.tabs[1].content else {
                    panic!()
                };
                sh.term.working_directory()
            })
            .unwrap();
        if let Some(path) = &latest
            && path.ends_with(ending)
        {
            return path.clone();
        }
        Timer::after(Duration::from_millis(20)).await;
    }
    view.update(cx, |s, _| {
        let Content::Shell(sh) = &s.tabs[1].content else {
            panic!()
        };
        let frame = sh.term.snapshot();
        eprintln!(
            "screen {:?} active={} exited={} prompt={} picker={} status={} tracking={:?}",
            frame
                .lines
                .iter()
                .flatten()
                .map(|r| r.text.trim_end())
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>(),
            s.active,
            frame.exited,
            s.prompt.is_some(),
            s.picker.is_some(),
            s.status,
            sh.term.working_directory()
        );
    })
    .unwrap();
    panic!("missing interactive Bash prompt {ending}, last report {latest:?}")
}

async fn command(
    _window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    cmd: &str,
    ready: impl Fn(&Workspace) -> bool,
) {
    view.update(cx, |s, _| {
        assert_eq!(s.active, 1);
        s.status.clear();
        s.insert(&format!("{cmd}\r"));
    })
    .unwrap();
    for _ in 0..200 {
        Timer::after(Duration::from_millis(20)).await;
        #[cfg(windows)]
        pull_smoke::draw_pending(_window, view, cx);
        if view
            .update(cx, |s, _| s.jobs.operation.is_none() && ready(s))
            .unwrap()
        {
            return;
        }
    }
    view.update(cx, |s, _| {
        panic!(
            "{cmd} timeout: active={} status={} modal={} busy={}",
            s.active,
            s.status,
            s.prompt.is_some(),
            s.jobs.operation.is_some()
        )
    })
    .unwrap()
}

async fn drop_offer(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    local: PathBuf,
    cwd: &str,
) {
    let before = fs::read(&local).unwrap();
    for confirm in [false, true] {
        view.update(cx, |s, cx| {
            assert_eq!(s.active, 1);
            let owner = s.desk().unwrap().owner();
            let paths = std::slice::from_ref(&local);
            assert!(s.prepare_drop(0, Some(&owner), paths, cx).is_err());
            s.prepare_drop(1, Some(&owner), paths, cx).unwrap();
        })
        .unwrap();
        settle(window, view, cx).await;
        view.update(cx, |s, cx| {
            assert_eq!(
                s.jobs.file_worker.connections(),
                0,
                "network before consent"
            );
            assert_eq!(s.jobs.transfers.pending(), 0);
            let Some(Prompt {
                mode: Mode::DropUpload(offer),
                value,
            }) = s.prompt.as_mut()
            else {
                panic!("missing upload confirmation · {}", s.status)
            };
            assert_eq!(*value, format!("{cwd}/timer.rs"));
            let summary = offer.summary(value);
            assert!(
                summary.contains("fixture") && summary.contains(&format!("{} B", before.len()))
            );
            if confirm {
                *value = "./kernel/README.md".into();
                s.prompt_key("enter", cx);
            } else {
                s.prompt_key("escape", cx);
                assert!(s.prompt.is_none() && s.jobs.operation.is_none());
            }
        })
        .unwrap();
    }
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Some(Prompt {
            mode: Mode::DropUpload(offer),
            value,
        }) = &s.prompt
        else {
            panic!("missing collision warning · {}", s.status)
        };
        assert!(offer.note().contains("目标已存在"), "{}", offer.note());
        assert_eq!(value, "./kernel/README.md");
        assert_eq!(s.jobs.transfers.pending(), 0);
        assert_eq!(s.jobs.file_worker.connections(), 1);
        s.prompt_key("escape", cx);
    })
    .unwrap();
    assert_eq!(fs::read(&local).unwrap(), before);
    assert_eq!(
        fs::read_to_string(local.with_file_name("README.md")).unwrap(),
        "本地隔离测试\n"
    );
    eprintln!(
        "drop: cwd=true owner=true cancel=true editable=true collision_blocked=true queued=0"
    );
}

pub(super) fn ft_enter(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    control: bool,
) {
    let modifiers = Modifiers {
        control,
        ..Default::default()
    };
    dispatch(window, view, cx, "enter", modifiers, false);
}

fn escape_round_trip(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    view.update(cx, |s, cx| {
        assert_eq!((s.active, s.other()), (2, Some(1)));
        s.insert("draft");
        s.act(Action::Find, cx);
        assert!(s.prompt.is_some());
    })
    .unwrap();
    escape(window, view, cx);
    view.update(cx, |s, _| {
        assert!(s.prompt.is_none() && s.active == 2);
        s.interaction.marked = "候选".into();
    })
    .unwrap();
    escape(window, view, cx);
    view.update(cx, |s, _| {
        assert!(s.interaction.marked.is_empty() && s.active == 2);
        let Content::Code(ed) = &mut s.tabs[2].content else {
            panic!()
        };
        ed.doc.extend_cursor(2, 6);
        assert!(ed.doc.selection().is_some());
    })
    .unwrap();
    escape(window, view, cx);
    dispatch(window, view, cx, "escape", Modifiers::default(), true);
    let draft = view
        .update(cx, |s, _| {
            assert_eq!(s.active, 2);
            let Content::Code(ed) = &s.tabs[2].content else {
                panic!()
            };
            assert!(ed.doc.dirty() && ed.doc.selection().is_none());
            (ed.doc.cursor(), ed.doc.export_text().unwrap())
        })
        .unwrap();
    escape(window, view, cx);
    dispatch(window, view, cx, "escape", Modifiers::default(), true);
    view.update(cx, |s, _| {
        assert_eq!((s.active, s.other()), (1, Some(2)));
        assert_eq!(s.visible(), [Some(2), Some(1), None, None]);
        assert!(!s.tab_strip_entries().contains(&1));
        assert_eq!(s.tabs.len(), 3);
        assert!(s.returning_escape(true));
    })
    .unwrap();
    shortcut(window, view, cx, "j");
    let layout = view
        .update(cx, |s, _| {
            assert_eq!(s.active, 2);
            let Content::Code(ed) = &s.tabs[2].content else {
                panic!()
            };
            assert!(ed.doc.dirty());
            assert_eq!((ed.doc.cursor(), ed.doc.export_text().unwrap()), draft);
            s.single();
            // The next tile is a different SSH desk on the very same host.
            let layout = tiles::Tree::branch(
                tiles::Tree::pair(2, 0, false, 41),
                tiles::Tree::Leaf(1),
                true,
                61,
            );
            s.split = Some(layout.clone());
            assert_eq!(s.other(), Some(0));
            layout
        })
        .unwrap();
    shortcut(window, view, cx, "j");
    view.update(cx, |s, _| {
        assert_eq!(s.active, 1);
        assert_eq!(s.split.as_ref(), Some(&layout));
    })
    .unwrap();
    shortcut(window, view, cx, "j");
    view.update(cx, |s, _| {
        assert_eq!(s.active, 2);
        assert_eq!(s.split.as_ref(), Some(&layout));
        s.single();
        let Content::Code(ed) = &mut s.tabs[2].content else {
            panic!()
        };
        ed.doc.undo();
        assert!(!ed.doc.dirty());
    })
    .unwrap();
    eprintln!(
        "ft_escape: prompt=true ime=true selection=true terminal_pinned=true repeat_blocked=true dirty_cursor_kept=true three_pane_owner=true"
    );
}

async fn tree_panes(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let click = |s: &mut Workspace, cx: &mut Context<Workspace>, path: &str, new_tab: bool| {
        let rows = s.desk().unwrap().tree_rows().unwrap();
        let index = rows.iter().position(|row| row.path() == path).unwrap();
        s.open_tree_row(&rows, index, false, new_tab, cx);
    };
    let a = "./kernel/drivers/Makefile";
    let b = "./kernel/include/Makefile";
    let c = "./kernel/README.md";
    view.update(cx, |s, cx| {
        assert_eq!(s.active, 1);
        assert!(s.other().is_none());
        click(s, cx, a, false);
    })
    .unwrap();
    settle(window, view, cx).await;
    let first = view
        .update(cx, |s, cx| {
            let first = s.active;
            assert_eq!(s.tabs[first].remote_file().unwrap().path, a);
            assert_eq!(s.visible_all(), [Some(first), Some(1), None, None]);
            assert!(!s.tab_strip_entries().contains(&1));
            assert_eq!(s.peer_index(), Some(1));
            s.insert("# unsaved fixture");
            click(s, cx, b, false);
            first
        })
        .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.active, first + 1);
        assert_eq!(s.tabs[s.active].remote_file().unwrap().path, b);
        assert!(s.tabs[first].dirty());
        assert_eq!(s.visible_all(), [Some(first + 1), Some(1), None, None]);
        click(s, cx, b, true);
        assert_eq!(s.visible_all(), [Some(first + 1), Some(1), None, None]);
        assert_eq!(s.tabs.len(), first + 2);
        s.select(first);
        s.split_here(false);
        s.select(first + 1);
        assert_eq!(
            s.visible_all(),
            [Some(first), Some(first + 1), Some(1), None]
        );
        click(s, cx, c, false);
    })
    .unwrap();
    settle(window, view, cx).await;
    let editors = view
        .update(cx, |s, cx| {
            assert_eq!(s.active, first + 1);
            assert_eq!(s.tabs.len(), first + 2);
            assert_eq!(s.tabs[s.active].remote_file().unwrap().path, c);
            assert_eq!(
                s.visible_all(),
                [Some(first), Some(first + 1), Some(1), None]
            );
            click(s, cx, c, true);
            assert_eq!(s.active, first + 2);
            assert_eq!(s.tabs[first + 1].remote_file().unwrap().path, b);
            assert_eq!(
                s.visible_all(),
                [Some(first), Some(first + 2), Some(1), None]
            );
            s.select(first + 1);
            s.split_here(false);
            s.select(first + 2);
            assert_eq!(
                s.visible_all(),
                [Some(first), Some(first + 1), Some(first + 2), Some(1)]
            );
            assert!(s.tabs[first].dirty());
            s.split.clone().unwrap()
        })
        .unwrap();
    draw(window, cx);
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--inspect-dock")) {
        view.update(cx, |s, _| s.reveal_section(Section::Tools))
            .unwrap();
        draw(window, cx);
        eprintln!("inspect: code panes");
        Timer::after(Duration::from_secs(8)).await;
    }
    shortcut(window, view, cx, "j");
    view.update(cx, |s, _| {
        assert_eq!(s.active, 1);
        assert_eq!(s.project_terminal(), Some(1));
        assert!(!s.tab_strip_entries().contains(&1));
        assert_eq!(s.split.as_ref(), Some(&editors));
        assert_eq!(
            s.visible_all(),
            [Some(first), Some(first + 1), Some(first + 2), Some(1)]
        );
    })
    .unwrap();
    draw(window, cx);
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--inspect-dock")) {
        eprintln!("inspect: terminal tools");
        Timer::after(Duration::from_secs(8)).await;
        view.update(cx, |s, _| s.reveal_section(Section::Remote))
            .unwrap();
    }
    shortcut(window, view, cx, "j");
    view.update(cx, |s, cx| {
        assert_eq!(s.active, first + 2);
        assert_eq!(s.split.as_ref(), Some(&editors));
        // Visit the middle pane last. Neither creation order nor the
        // hostname (also used by desk 0) identifies the return target.
        s.select(first + 1);
        s.select_session(0);
        assert_eq!(s.visible_all(), [Some(0), None, None, None]);
        s.select_session(1);
        assert_eq!(s.active, first + 1);
        assert_eq!(s.tabs[s.active].remote_file().unwrap().path, b);
        assert_eq!(s.split.as_ref(), Some(&editors));
        assert!(s.tabs[first].dirty());
        assert!(!s.tab_strip_entries().contains(&1));

        // Focusing the current session for compilation must not discard
        // the last editor or the placement of the three upper panes.
        s.select_session(1);
        assert_eq!(s.active, 1);
        assert_eq!(s.split.as_ref(), Some(&editors));
        let background = s.tabs.len();
        let (_, spec) = startup::shell(false);
        s.launch_local("Fixture secondary shell", spec, cx);
        let Some(desk_tab) = s.tabs.get_mut(background) else {
            panic!("{}", s.status)
        };
        let Content::Shell(session) = &mut desk_tab.content else {
            panic!()
        };
        session.desk = Some(Box::new(bridge::Desk::new("fixture-secondary".into())));
        assert_eq!(s.visible_all(), [Some(background), None, None, None]);
        s.select_session(1);
        assert_eq!(s.active, first + 1);
        assert_eq!(s.split.as_ref(), Some(&editors));
        s.select(first + 2);
        s.select_session(background);
        assert_eq!(s.visible_all(), [Some(background), None, None, None]);
        assert!(!s.tab_strip_entries().contains(&1));
        assert!(s.tab_strip_entries().contains(&background));
        // Two editing sessions with identical paths must swap both panes
        // together, even when closing a background editor afterwards.
        let mut other = Tab::from_remote(
            RemoteFile {
                host: "fixture-secondary".into(),
                path: c.into(),
            },
            String::new(),
        )
        .unwrap();
        let Content::Code(ed) = &mut other.content else {
            unreachable!()
        };
        let Origin::Remote { owner, .. } = &mut ed.origin else {
            unreachable!()
        };
        *owner = s.tabs[background].desk().unwrap().owner();
        s.tabs.push(other);
        s.pin_project_session(background);
        s.select(background + 1);
        assert_eq!(s.project_terminal(), Some(background));
        assert!(!s.tab_strip_entries().contains(&1));
        assert!(!s.tab_strip_entries().contains(&background));
        // Forward and reverse cycling must skip both embedded terminals,
        // including when the keyboard is in the lower pane.
        s.select(background);
        s.cycle_tab(true);
        assert_eq!(s.active, first + 2);
        assert_eq!(s.split.as_ref(), Some(&editors));
        s.cycle_tab(false);
        assert_eq!(s.active, background + 1);
        assert_eq!(s.project_terminal(), Some(background));
        s.select_session(1);
        assert_eq!(s.split.as_ref(), Some(&editors));
        s.select_session(background);
        assert_eq!(s.active, background + 1);
        assert_eq!(
            s.visible_all(),
            [Some(background + 1), Some(background), None, None]
        );
        s.select_session(1);
        s.close_tab(background + 1, cx);
        assert_eq!(s.active, first + 2);
        assert_eq!(s.project_terminal(), Some(1));
        s.reveal_section(Section::Remote);
        s.close_tab(background, cx);
        assert!(s.panels.section == Section::Remote);
        assert_eq!(s.active, first + 2);
        assert_eq!(s.tabs.len(), background);
        assert_eq!(s.split.as_ref(), Some(&editors));

        // A background code close must not focus it, change the dock, or
        // bypass the existing unsaved-changes confirmation.
        s.close_tab(first, cx);
        assert_eq!(s.active, first + 2);
        assert!(matches!(
            s.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Discard(_))
        ));
        s.prompt_key("escape", cx);
        assert!(s.tabs[first].dirty());
        s.close_tab(first + 1, cx);
        assert_eq!(s.active, first + 1);
        assert_eq!(
            s.visible_all(),
            [Some(first), Some(first + 1), Some(1), None]
        );
        s.act(Action::Close, cx);
        assert_eq!(s.active, first);
        assert_eq!(s.visible_all(), [Some(first), Some(1), None, None]);
        assert!(!s.tab_strip_entries().contains(&1));
        let Content::Code(editor) = &mut s.tabs[first].content else {
            panic!()
        };
        editor.doc.undo();
        assert!(!editor.doc.dirty());
        s.act(Action::Close, cx);
        s.select_session(0);
        s.select_session(1);
        assert_eq!(s.visible_all(), [Some(1), None, None, None]);
        assert!(s.tab_strip_entries().contains(&1));
        s.reveal_section(Section::Remote);
    })
    .unwrap();
    for path in [a, b, c, a] {
        view.update(cx, |s, cx| click(s, cx, path, false)).unwrap();
        settle(window, view, cx).await;
        view.update(cx, |s, _| {
            assert_eq!(s.tabs.len(), first + 1);
            assert_eq!(s.tabs[first].remote_file().unwrap().path, path);
            assert_eq!(s.visible_all(), [Some(first), Some(1), None, None]);
        })
        .unwrap();
    }
    // A late SFTP response cannot bring back a pane closed from the shell.
    view.update(cx, |s, cx| {
        s.select(1);
        click(s, cx, b, false);
        assert!(s.jobs.operation.is_some());
        s.close_tab(first, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.tabs.len(), first, "late read reopened a closed pane");
        assert_eq!(s.visible_all(), [Some(1), None, None, None]);
        click(s, cx, a, false);
    })
    .unwrap();
    settle(window, view, cx).await;
    // Second click before the async read finishes must also create a separate tab.
    for path in [b, c] {
        view.update(cx, |s, cx| {
            click(s, cx, path, false);
            click(s, cx, path, true);
        })
        .unwrap();
        settle(window, view, cx).await;
    }
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--inspect-tabs")) {
        draw(window, cx);
        eprintln!("inspect: independent tabs");
        Timer::after(Duration::from_secs(6)).await;
    }
    view.update(cx, |s, cx| {
        assert_eq!(s.tabs.len(), first + 3);
        assert_eq!(s.visible_all(), [Some(first + 2), Some(1), None, None]);
        for (i, path) in [a, b, c].into_iter().enumerate() {
            assert_eq!(s.tabs[first + i].remote_file().unwrap().path, path);
            assert!(s.tab_strip_entries().contains(&(first + i)));
        }
        s.select(first);
        s.split_here(false);
        s.select(first + 1);
        s.split_here(false);
        s.select(first + 2);
        assert_eq!(
            s.visible_all(),
            [Some(first), Some(first + 1), Some(first + 2), Some(1)]
        );
        s.hub_action(hub::Op::Split(true), cx);
        assert_eq!(s.project_terminal(), Some(1));
        s.hub_action(hub::Op::Split(false), cx);
        assert_eq!(s.project_terminal(), Some(1));
        s.hub_action(hub::Op::Single, cx);
        assert_eq!(s.visible_all(), [Some(first + 2), Some(1), None, None]);
        s.detach_pane();
        assert_eq!(s.visible_all(), [Some(first + 2), Some(1), None, None]);
        s.hub_action(hub::Op::Split(false), cx);
        assert_eq!(s.project_terminal(), Some(1));
        s.adjust_tiles(-8);
        let ratio = s.split_ratio();
        click(s, cx, b, true);
        assert_eq!(s.tabs.len(), first + 3);
        assert_eq!(s.visible_all(), [Some(first + 1), Some(1), None, None]);
        s.split_here(false);
        assert_eq!(
            s.visible_all(),
            [Some(first + 1), Some(first + 2), Some(1), None]
        );
        s.select(1);
        s.select_session(0);
        s.select(first);
        assert_eq!(
            s.visible_all(),
            [Some(first), Some(first + 2), Some(1), None]
        );
        assert_eq!(s.split_ratio(), ratio);
        s.select_session(0);
        s.select(1);
        assert_eq!(s.active, 1);
        assert_eq!(
            s.visible_all(),
            [Some(first), Some(first + 2), Some(1), None]
        );
        s.select(first + 2);
        s.act(Action::Split, cx);
        s.select_session(0);
        s.close_tab(first + 2, cx);
        assert_eq!(s.active, 0);
        s.select_session(1);
        assert_eq!(s.active, first + 1);
        assert_eq!(s.tabs[s.active].remote_file().unwrap().path, b);
        assert_eq!(s.visible_all(), [Some(first + 1), Some(1), None, None]);
        assert_eq!(s.split_ratio(), ratio);
        assert!(!s.tab_strip_entries().contains(&1));
        s.select(1);
        s.close_tab(first + 1, cx);
        assert_eq!(s.active, 1);
        assert_eq!(s.peer_index(), Some(first));
        s.select_session(first);
        assert_eq!(s.active, first);
        assert_eq!(s.tabs[s.active].remote_file().unwrap().path, a);
        assert_eq!(s.visible_all(), [Some(first), Some(1), None, None]);
        assert_eq!(s.split_ratio(), ratio);
        assert!(!s.tab_strip_entries().contains(&1));
        s.close_tab(first, cx);
        assert_eq!(s.visible_all(), [Some(1), None, None, None]);
        assert!(s.tab_strip_entries().contains(&1));
    })
    .unwrap();
    eprintln!(
        "session lifecycle: cycle_visible_only=true stale_read_ignored=true dock_split_protected=true parked_close=true focus_return=true"
    );
    eprintln!(
        "single pane: single_reuses_tab=true double_before_and_after_read=true inactive_terminal_hidden=true three_tabs=true dock_until_last_close=true ratio_preserved=true"
    );
    eprintln!(
        "session return: last_editor=true same_host_isolated=true split_restored=true empty_full_terminal=true"
    );
    eprintln!(
        "tree panes: single_replaces=true double_separate_tab=true explicit_split=true unsaved_preserved=true terminal_tab_hidden=true focus_only=true close_editor_keeps_dock=true close_other_session_keeps_dock=true"
    );
}

fn ft_pending(s: &Workspace) -> bool {
    matches!(
        s.prompt.as_ref().map(|p| &p.mode),
        Some(Mode::ConfirmFtProject(_))
    )
}

async fn first_ft(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    path: &str,
    local: PathBuf,
) {
    command(window, view, cx, "ft timer.rs:3:5", ft_pending).await;
    draw(window, cx);
    ft_enter(window, view, cx, false);
    view.update(cx, |s, cx| {
        let Some(Prompt {
            mode: Mode::ConfirmFtProject(request),
            value,
        }) = &s.prompt
        else {
            panic!("unmodified Enter must not grant access")
        };
        assert_eq!(request.host(), "fixture");
        assert!(value.contains(&format!("{path}\n")));
        assert!(value.contains(&format!("{path}/timer.rs")));
        assert!(value.contains("行 3") && value.contains("列 5"));
        s.prompt_key("escape", cx);
        assert!(s.prompt.is_none() && s.jobs.operation.is_none());
        assert!(s.desk().unwrap().scope.is_none());
        assert_eq!(s.jobs.file_worker.connections(), 0);
    })
    .unwrap();
    command(window, view, cx, "ft ..", |s| {
        s.status.contains("Ctrl+Shift+E")
    })
    .await;
    view.update(cx, |s, _| {
        assert!(s.prompt.is_none() && s.desk().unwrap().scope.is_none());
        assert_eq!(s.jobs.file_worker.connections(), 0);
    })
    .unwrap();
    // The existing upload fixture needs a disconnected worker and leaves a
    // connected one. A connection alone must never stand in for consent.
    drop_offer(window, view, cx, local, path).await;
    command(window, view, cx, "ft drivers", ft_pending).await;
    ft_enter(window, view, cx, true);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert_eq!(s.active, 1);
        let desk = s.tabs[1].desk_mut().unwrap();
        assert_eq!(
            desk.folder.as_ref().map(|folder| folder.path.as_str()),
            Some("./kernel/drivers"),
            "ft drivers: status={} prompt={} bound={}",
            s.status,
            s.prompt.is_some(),
            desk.scope.is_some()
        );
        let scope = desk.scope.as_ref().unwrap();
        assert_eq!(scope.root(), "./kernel");
        assert!(!scope.enabled);
        // Repeat the first-use path with a file, keeping the same local PTY.
        desk.scope = None;
        desk.folder = None;
    })
    .unwrap();
    crate::project_grants::forget("fixture").unwrap();
    command(window, view, cx, "ft timer.rs:3:5", ft_pending).await;
    ft_enter(window, view, cx, true);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert_eq!(s.active, 2, "{}", s.status);
        assert_eq!(s.peer_index(), Some(1));
        let Content::Code(ed) = &s.tabs[2].content else {
            panic!()
        };
        assert_eq!(ed.doc.cursor(), (2, 4));
        assert_eq!(s.tabs[2].remote_file().unwrap().path, "./kernel/timer.rs");
        assert!(s.tabs[0].desk().unwrap().scope.is_none());
        assert_eq!(s.jobs.file_worker.connections(), 1);
    })
    .unwrap();
    escape_round_trip(window, view, cx);
    view.update(cx, |s, cx| {
        s.act(Action::Close, cx);
        assert_eq!(s.active, 1);
    })
    .unwrap();
    // Commit the restored terminal geometry before dispatching the next
    // user command, including the pending ConPTY resize after closing code.
    draw(window, cx);
    command(window, view, cx, "ft ..", |s| {
        s.status.contains("Ctrl+Shift+E")
    })
    .await;
    view.update(cx, |s, _| {
        assert!(s.prompt.is_none());
        assert_eq!(s.desk().unwrap().scope.as_ref().unwrap().root(), "./kernel");
    })
    .unwrap();
    eprintln!(
        "ft_consent: enter_blocked=true escape=true outside_blocked=true folder=true file=3:5 owner=true"
    );
}

async fn open_targets(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    command(window, view, cx, "ft drivers", |s| {
        s.desk().is_some_and(|d| {
            d.folder
                .as_ref()
                .is_some_and(|f| f.path == "./kernel/drivers")
        })
    })
    .await;
    command(window, view, cx, "ft", |s| {
        s.desk()
            .is_some_and(|d| d.folder.as_ref().is_some_and(|f| f.path == "./kernel"))
    })
    .await;
    command(window, view, cx, "ft timer.rs:3:5", |s| s.active == 2).await;
    view.update(cx, |s, _| {
        assert_eq!(s.visible_all(), [Some(s.active), Some(1), None, None]);
        assert_eq!(s.project_terminal(), Some(1));
        let Content::Code(ed) = &s.tabs[2].content else {
            panic!()
        };
        assert_eq!(ed.doc.cursor(), (2, 4));
        assert_eq!(s.peer_index(), Some(1));
    })
    .unwrap();
    shortcut(window, view, cx, "j");
    command(window, view, cx, "ft timer.rs:8", |s| s.active == 2).await;
    view.update(cx, |s, _| {
        assert_eq!(s.tabs.len(), 3);
        let Content::Code(ed) = &s.tabs[2].content else {
            panic!()
        };
        assert_eq!(ed.doc.cursor(), (7, 0));
        assert_eq!(s.project_terminal(), Some(1));
    })
    .unwrap();
    shortcut(window, view, cx, "j");
    draw(window, cx);
    command(
        window,
        view,
        cx,
        "printf 'timer.rs:3:9: error: test\\n'",
        |s| {
            let Content::Shell(sh) = &s.tabs[1].content else {
                return false;
            };
            sh.frame.lines.iter().any(|line| {
                line.iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
                    .starts_with("timer.rs:3:9: error: test")
            })
        },
    )
    .await;
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            let Content::Shell(sh) = &s.tabs[1].content else {
                panic!()
            };
            let row = sh
                .frame
                .lines
                .iter()
                .position(|line| {
                    line.iter()
                        .map(|r| r.text.as_str())
                        .collect::<String>()
                        .starts_with("timer.rs:3:9: error: test")
                })
                .unwrap();
            let font = s.face(1);
            let position = s.origin + point(px(font.cell() * 1.5), px(row as f32 * f32::from(font.height) + 2.));
            let modifiers = Modifiers {
                control: true,
                ..Default::default()
            };
            s.drag(
                &MouseMoveEvent {
                    position,
                    modifiers,
                    pressed_button: None,
                },
                w,
                cx,
            );
            assert!(s.interaction.link_hover.is_some());
            s.click_grid(
                &MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                },
                w,
                cx,
            );
            assert_eq!(s.active, 2, "{}", s.status);
            let Content::Code(ed) = &s.tabs[2].content else {
                panic!()
            };
            assert_eq!(ed.doc.cursor(), (2, 8));
            s.travel(false);
            assert_eq!(s.active,1);
            s.travel(true);
            assert_eq!(s.active,2);
            for reverse in [false,true] {
                assert!(s.diagnostic(reverse,cx));
                assert_eq!(s.active,2,"{}",s.status);
                assert!(matches!(&s.tabs[2].content,Content::Code(ed) if ed.doc.cursor()==(2,8)));
            }
            s.quick_files(cx);
            assert!(matches!(&s.prompt,Some(Prompt{mode:Mode::Quick(_),..})));
            s.insert("tmr");
            s.submit(cx);
            assert_eq!(s.active,2);
            assert_eq!(s.tabs.len(),3);
            eprintln!("links: pty_diagnostic=true hover=true ctrl_click=3:9 reused=true history=true f8=true shift_f8=true ctrl_p_remote=true");
        })
    })
    .unwrap();
    shortcut(window, view, cx, "j");
    command(window, view, cx, "ft", |s| s.active == 2).await;
    escape(window, view, cx);
    view.update(cx, |s, _| assert_eq!((s.active, s.other()), (1, Some(2))))
        .unwrap();
    shortcut(window, view, cx, "j");
    view.update(cx, |s, cx| {
        assert_eq!(s.active, 2);
        assert_eq!(s.project_terminal(), Some(1));
        assert_eq!(s.jobs.file_worker.connections(), 1);
        s.act(Action::Close, cx);
        assert_eq!(s.active, 1);
    })
    .unwrap();
    eprintln!(
        "ft: before_confirm=0 folder=true terminal_pinned=true cursor=3:5 reuse=true focus=true tab=true sftp_connections=1"
    );
}

fn press_save(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    dispatch(
        window,
        view,
        cx,
        "s",
        Modifiers {
            control: true,
            ..Default::default()
        },
        false,
    );
    view.update(cx, |s, _| assert!(s.prompt.is_none() && s.picker.is_none()))
        .unwrap();
}

async fn fast_save(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    path: &std::path::Path,
    baseline: &str,
) {
    // The fixture has two desks with the same hostname. Only the owner of
    // this editor can authorize it. The file is still externally modified.
    let owner = view
        .update(cx, |s, cx| {
            assert_eq!(s.desk_index(), Some(1));
            // Reordering two shells with identical host names must not change
            // which physical session owns this file. Restore the fixture before rendering.
            s.tabs.swap(0, 1);
            assert_eq!(s.desk_index(), Some(0));
            s.tabs.swap(0, 1);
            assert!(s.fast_save_enabled(1));
            let other = s.fast_save_enabled(0);
            let owner = s.desk().unwrap().owner();
            s.open_appearance(cx);
            s.style_choice(appearance::Choice::FastSave, cx);
            assert!(
                s.appearance
                    .fast_save
                    .as_ref()
                    .is_some_and(|(pending, on)| pending.ptr_eq(&owner) && !*on)
            );
            // The explicit switch is live and scoped to the original owner.
            assert!(!s.fast_save_enabled(1) && s.fast_save_enabled(0) == other);
            s.undo_settings(cx);
            assert!(s.fast_save_enabled(1) && s.fast_save_enabled(0) == other);
            s.close_settings(cx);
            owner
        })
        .unwrap();
    press_save(window, view, cx);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert!(
            s.prompt.is_none() && s.status.contains("远端原文已变化"),
            "{}",
            s.status
        );
        assert!(s.fast_save_enabled(1) && s.tabs[s.active].dirty());
        assert_eq!(s.jobs.transfers.pending(), 0);
    })
    .unwrap();
    assert_ne!(fs::read_to_string(path).unwrap(), baseline);
    fs::write(path, baseline).unwrap();
    // With a matching baseline the real replacement job reaches the fixture's
    // network guard. Its refusal must not silently publish a new revision.
    view.update(cx, |s, _| s.apply_fast_save(&owner, false))
        .unwrap();
    press_save(window, view, cx);
    view.update(cx, |s, _| {
        assert!(
            s.tabs[s.active].dirty()
                && s.jobs.operation.is_none()
                && s.jobs.transfers.pending() == 0
        );
        s.apply_fast_save(&owner, true);
    })
    .unwrap();
    press_save(window, view, cx);
    settle(window, view, cx).await;
    for _ in 0..100 {
        if view
            .update(cx, |s, _| s.jobs.transfers.pending() == 0)
            .unwrap()
        {
            break;
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    view.update(cx, |s, cx| {
        assert!(
            s.prompt.is_none() && s.status.contains("已阻止 SSH 写入"),
            "{}",
            s.status
        );
        assert!(s.fast_save_enabled(1) && s.tabs[s.active].dirty());
        assert_eq!(s.jobs.transfers.pending(), 0);
        s.act(Action::ReviewRemote, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        s.review_action(review::Choice::Verify, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Some(Mode::Publish(r)) = s.prompt.as_ref().map(|p| &p.mode) else {
            panic!("{}", s.status)
        };
        assert!(r.allowed(true));
        s.prompt_key("escape", cx);
        let Content::Code(editor) = &mut s.tabs[s.active].content else {
            panic!()
        };
        let draft = editor.doc.export_text().unwrap();
        editor.doc.insert(&"x".repeat(1024 * 1024));
        s.apply_fast_save(&owner, true);
        s.act(Action::Save, cx);
        assert!(s.prompt.is_none() && s.tabs[s.active].dirty());
        s.act(Action::ReviewRemote, cx);
        let Some(Mode::Publish(r)) = s.prompt.as_ref().map(|p| &p.mode) else {
            panic!("{}", s.status)
        };
        assert!(r.state == review::State::Blocked && r.edited.is_none());
        assert!(s.fast_save_enabled(1));
        for op in [
            review::Choice::Verify,
            review::Choice::Replace,
            review::Choice::Publish,
        ] {
            s.review_action(op, cx);
            assert!(
                s.jobs.operation.is_none() && s.prompt.is_some() && s.jobs.transfers.pending() == 0
            );
        }
        s.prompt_key("escape", cx);
        let Content::Code(editor) = &mut s.tabs[s.active].content else {
            panic!()
        };
        editor.doc.undo();
        assert_eq!(editor.doc.export_text().unwrap(), draft);
    })
    .unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), baseline);
    eprintln!(
        "fast_save: default_on=true no_modal=true conflict_stopped=true ssh_write_blocked=true recheck_manual=true oversize_read_only=true draft_kept=true"
    );
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let fixture = grants::fixture_path();
    #[cfg(all(windows, debug_assertions))]
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--save-probe")) {
        save_probe::run(window, view, cx).await;
        return;
    }
    let server =
        PathBuf::from(env::var_os("FORGETERM_TEST_SFTP_SERVER").expect("trusted sftp-server"));
    let shell = PathBuf::from(env::var_os("FORGETERM_TEST_BASH").expect("trusted bash"));
    assert!(shell.is_absolute() && shell.is_file());
    fs::create_dir(&fixture).unwrap();
    let root = fixture.join("home");
    let project = root.join("kernel");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&project).unwrap();
    for dir in ["drivers", "include", "scripts", "tools"] {
        fs::create_dir(project.join(dir)).unwrap();
    }
    let source = "const CLOCK_HZ: u32 = 48_000_000;\n\npub fn ticks_per_ms() -> u32 {\n    CLOCK_HZ / 1_000\n}\n\n#[test]\nfn timer_frequency() {\n    assert_eq!(ticks_per_ms(), 48_000);\n}\n";
    fs::write(project.join("timer.rs"), source).unwrap();
    fs::write(project.join("README.md"), "本地隔离测试\n").unwrap();
    fs::write(root.join("init.bash"),"unset HISTFILE PROMPT_COMMAND\nPS1='fixture:\\W $ '\nunset -f ft\ncd kernel\nprintf 'Local Bash / SFTP fixture\\n'\n").unwrap();
    let worker = files::Worker::local_fixture(&server, &root).unwrap();
    view.update(cx, |s, cx| {
        assert_eq!(s.tabs.len(), 1);
        let Content::Shell(other) = &mut s.tabs[0].content else {
            panic!()
        };
        other.desk = Some(Box::new(bridge::Desk::new("fixture".into())));
        s.jobs.file_worker = worker;
        let before = std::mem::replace(&mut s.cwd, root.clone());
        // On MSYS, Readline may swallow the first key on a ConPTY resize.
        // Disable line editing in this local fixture only. Bash still reads
        // the PTY, executes cd, and reports each prompt via the real hook.
        let spec = CommandSpec {
            program: shell.to_string_lossy().into_owned(),
            args: [
                "--noediting",
                "--noprofile",
                "--rcfile",
                "./init.bash",
                "-i",
            ]
            .map(String::from)
            .into(),
        };
        // This isolated profile deliberately uses a local Bash fixture for
        // the legacy manual setup flow. Never wrap a non-SSH program.
        s.set_auto_ft("fixture".into(), false, None, cx);
        assert!(!s.ft_hosts.enabled("fixture"));
        s.launch_session(
            "Bash · fixture".into(),
            Ok(spec),
            Some(("fixture".into(), bridge::Protocol::Ssh)),
            cx,
        );
        s.cwd = before;
        assert_eq!(s.active, 1, "{}", s.status);
    })
    .unwrap();
    // Start with no uploaded script. Use the actual confirmation path, including cancel.
    for _ in 0..250 {
        let ready = view
            .update(cx, |s, _| {
                let Content::Shell(sh) = &s.tabs[1].content else {
                    panic!()
                };
                sh.term
                    .snapshot()
                    .lines
                    .iter()
                    .flatten()
                    .any(|r| r.text.contains("fixture:kernel $"))
            })
            .unwrap();
        if ready {
            break;
        }
        Timer::after(Duration::from_millis(20)).await;
    }
    view.update(cx, |s, cx| {
        assert!(s.can_enable_ft());
        let Content::Shell(sh) = &s.tabs[1].content else {
            panic!()
        };
        assert!(
            sh.term
                .snapshot()
                .lines
                .iter()
                .flatten()
                .any(|r| r.text.contains("fixture:kernel $"))
        );
        assert!(sh.term.working_directory().is_none());
        assert!(!root.join("forgeterm.bash").exists());
        s.confirm_ft(cx);
        assert!(matches!(
            s.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::EnableFt(_))
        ));
        s.prompt_key("escape", cx);
        assert!(s.prompt.is_none());
        s.confirm_ft(cx);
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| s.prompt_key("enter", cx)).unwrap();
    let path = wait_path(view, cx, "/kernel").await;
    eprintln!(
        "bootstrap: script_uploaded=false confirmed=true cwd=true bytes={}",
        ft_bootstrap::session_command().len()
    );
    #[cfg(windows)]
    clear::run(window, view, cx, &shell).await;
    #[cfg(windows)]
    clear::history(window, view, cx, &shell).await;
    first_ft(window, view, cx, &path, project.join("timer.rs")).await;
    grants::outside_home(window, view, cx, &fixture, &path).await;
    shortcut(window, view, cx, "e");
    view.update(cx, |s, cx| {
        let p = s.prompt.as_ref().unwrap();
        assert_eq!(p.value, path);
        assert!(matches!(&p.mode,Mode::RemoteDirectory{host,reported:true} if host=="fixture"));
        assert_eq!(s.jobs.file_worker.connections(), 1);
        s.submit(cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    open_targets(window, view, cx).await;
    revisions::run(window, view, cx, &project).await;
    fs::write(
        project.join("drivers/Makefile"),
        "drivers fixture
",
    )
    .unwrap();
    fs::write(
        project.join("include/Makefile"),
        "include fixture
",
    )
    .unwrap();
    for parent in ["drivers", "include"] {
        let expected = format!("./kernel/{parent}/Makefile");
        view.update(cx, |s, cx| {
            let rows = s.desk().unwrap().tree_rows().unwrap();
            let index = rows
                .iter()
                .position(|r| r.depth == 0 && r.entry().name == parent)
                .unwrap();
            s.open_tree_row(&rows, index, false, true, cx);
        })
        .unwrap();
        let mut loaded = false;
        for _ in 0..150 {
            loaded = view
                .update(cx, |s, _| {
                    let desk = s.desk().unwrap();
                    assert_eq!(desk.folder.as_ref().unwrap().path, "./kernel");
                    desk.tree_rows()
                        .unwrap()
                        .iter()
                        .any(|r| r.depth == 1 && r.path() == expected)
                })
                .unwrap();
            if loaded {
                break;
            }
            Timer::after(Duration::from_millis(20)).await;
        }
        assert!(loaded, "tree expansion did not expose {expected}");
    }
    draw(window, cx);
    view.update(cx, |s, cx| {
        let rows = s.desk().unwrap().tree_rows().unwrap();
        let index = rows
            .iter()
            .position(|r| r.path() == "./kernel/drivers")
            .unwrap();
        s.open_tree_row(&rows, index, false, true, cx);
        let rows = s.desk().unwrap().tree_rows().unwrap();
        assert!(rows.iter().all(|r| r.path() != "./kernel/drivers/Makefile"));
        assert!(rows.iter().any(|r| r.path() == "./kernel/include/Makefile"));
        s.open_tree_row(&rows, index, false, true, cx);
        assert!(
            s.desk()
                .unwrap()
                .tree_rows()
                .unwrap()
                .iter()
                .any(|r| r.path() == "./kernel/drivers/Makefile")
        );
    })
    .unwrap();
    eprintln!(
        "remote tree: both Makefiles identified by full path; collapse and cached re-expand passed"
    );
    tree_panes(window, view, cx).await;
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--inspect-tree")) {
        draw(window, cx);
        eprintln!("inspect: tree");
        Timer::after(Duration::from_secs(12)).await;
    }

    let listing = view
        .update(cx, |s, cx| {
            let f = s
                .desk()
                .unwrap()
                .folder
                .clone()
                .unwrap_or_else(|| panic!("{}: {}", path, s.status));
            assert_eq!(f.path, "./kernel");
            let idx = f.entries.iter().position(|e| e.name == "timer.rs").unwrap();
            s.open_entry(&f, idx, cx);
            f
        })
        .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.active, 2, "{}", s.status);
        assert_eq!(s.peer_index(), Some(1));
        assert_eq!(s.tabs[2].remote_file().unwrap().path, "./kernel/timer.rs");
        s.act(Action::Follow, cx);
        assert!(matches!(
            s.prompt,
            Some(Prompt {
                mode: Mode::ConfirmFollow,
                ..
            })
        ));
        s.prompt_key("enter", cx);
        assert_eq!(s.project_terminal(), Some(1));
    })
    .unwrap();
    draw(window, cx);
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--inspect")) {
        eprintln!("inspect: paired");
        Timer::after(Duration::from_secs(4)).await;
    }
    view.update(cx, |s, cx| {
        s.insert("// unsaved\n");
        s.act(Action::ReviewRemote, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Some(Mode::Publish(r)) = s.prompt.as_ref().map(|p| &p.mode) else {
            panic!("{}", s.status)
        };
        assert_eq!(r.diff.added, 1);
        assert!(!r.allowed(true));
        s.review_action(review::Choice::Verify, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    draw(window, cx);
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--review")) {
        eprintln!("inspect: review");
        Timer::after(Duration::from_secs(4)).await;
    }
    view.update(cx, |s, cx| {
        let Some(Mode::Publish(r)) = s.prompt.as_ref().map(|p| &p.mode) else {
            panic!("{}", s.status)
        };
        assert!(r.allowed(true));
        s.review_action(review::Choice::Replace, cx);
        assert!(matches!(
            &s.prompt,
            Some(Prompt {
                mode: Mode::Replace(_),
                ..
            })
        ));
        s.insert("wrong");
        s.submit(cx);
        assert_eq!(s.jobs.transfers.pending(), 0);
        s.act(Action::ReviewRemote, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    fs::write(
        project.join("timer.rs"),
        source.replace("48_000_000", "96_000_000"),
    )
    .unwrap();
    view.update(cx, |s, cx| s.review_action(review::Choice::Verify, cx))
        .unwrap();
    settle(window, view, cx).await;
    draw(window, cx);
    view.update(cx,|s,cx|{
        let Some(Mode::Publish(r))=s.prompt.as_ref().map(|p|&p.mode) else{panic!("{}",s.status)};
        assert!(r.state==review::State::Conflict);
        assert!(!r.allowed(true) && !r.allowed(false));
        s.review_action(review::Choice::Replace,cx);
        s.review_action(review::Choice::Publish,cx);
        assert_eq!(s.jobs.transfers.pending(),0);
        s.prompt_key("escape",cx);
        assert!(s.tabs[s.active].dirty());
        eprintln!("review: diff=true sftp_verified=true invalid_confirmation_blocked=true conflict_both_writes_blocked=true draft_kept=true");
    })
    .unwrap();
    assert_eq!(
        fs::read_to_string(project.join("timer.rs")).unwrap(),
        source.replace("48_000_000", "96_000_000")
    );
    fast_save(window, view, cx, &project.join("timer.rs"), source).await;
    escape(window, view, cx);
    view.update(cx, |s, _| {
        assert_eq!((s.active, s.other()), (1, Some(2)));
        s.insert("cd drivers\r");
    })
    .unwrap();
    wait_path(view, cx, "/kernel/drivers").await;
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(
            s.desk().unwrap().folder.as_ref().unwrap().path,
            "./kernel/drivers"
        );
        s.open_entry(&listing, 0, cx);
        assert!(s.jobs.operation.is_none(), "stale row");
        s.insert("cd ../..\r");
    })
    .unwrap();
    let parent = path.strip_suffix("/kernel").unwrap();
    wait_path(view, cx, parent).await;
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert!(!s.desk().unwrap().scope.as_ref().unwrap().enabled);
        assert_eq!(
            s.desk().unwrap().folder.as_ref().unwrap().path,
            "./kernel/drivers"
        );
        s.open_directory("fixture".into(), "../outside".into(), cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert!(!s.status.is_empty());
        assert_eq!(
            s.desk().unwrap().folder.as_ref().unwrap().path,
            "./kernel/drivers"
        );
        assert_eq!(s.jobs.file_worker.connections(), 1);
    })
    .unwrap();
    shortcut(window, view, cx, "j");
    view.update(cx, |s, cx| {
        assert!(s.active == 2 && s.tabs[2].dirty());
        assert_eq!(s.project_terminal(), Some(1));
        s.act(Action::Select(1), cx);
        s.open_directory("fixture".into(), ".".into(), cx);
        s.act(Action::Select(0), cx);
        assert!(s.peer_index().is_none() && s.jobs.operation.is_none());
        s.act(Action::Close, cx);
        assert_eq!(s.active, 1);
        assert_eq!(s.project_terminal(), Some(0));
        assert!(s.tabs[1].dirty());
        s.select(0);
        assert_eq!(s.peer_index(), Some(1));
        s.act(Action::Close, cx);
        assert!(s.peer_index().is_none());
        assert!(s.tabs[0].dirty());
        s.quick_files(cx);
        assert!(s.prompt.is_none() && s.status.contains("原 SSH 已断开"));
        eprintln!("ssh: undo_fast_save=true orphan_quick_open_blocked=true");
        s.disconnect_files(cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    assert_eq!(
        fs::read_to_string(project.join("timer.rs")).unwrap(),
        source
    );
    for file in [
        "timer.rs",
        "README.md",
        "drivers/Makefile",
        "include/Makefile",
    ] {
        fs::remove_file(project.join(file)).unwrap();
    }
    for dir in ["drivers", "include", "scripts", "tools"] {
        fs::remove_dir(project.join(dir)).unwrap();
    }
    fs::remove_file(root.join("init.bash")).unwrap();
    fs::remove_dir(project).unwrap();
    fs::remove_dir(root).unwrap();
    fs::remove_dir(fixture).unwrap();
    eprintln!(
        "bridge: bash_cwd=true before_confirm=0 follow_cd=kernel/drivers out_of_scope_stopped=true sftp_connections=1 editor_switch=true split=true identical_host=true dirty_kept=true cancel_save=true traversal_rejected=true stale_rejected=true"
    );
}
