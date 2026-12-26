//! A local SFTP login at <fixture>/home and a separate project below
//! <fixture>/mnt. No mount, SSH daemon, host credentials or network required.
use super::*;
use crate::project_grants;

const SOURCE: &str = "/* RK3566 */\nint ticks(void)\n{\n    return 3566;\n}\n";
const OPEN: &str = "ft kernel-6.1/timer.c:4:5";

pub(in crate::smoke) fn fixture_path() -> PathBuf {
    let dir = layout::config_directory().unwrap();
    assert_eq!(
        env::var_os("FORGETERM_CONFIG_DIR")
            .map(PathBuf::from)
            .as_ref(),
        Some(&dir)
    );
    assert_eq!(dir.file_name().unwrap(), "bridge-probe-profile");
    let parent = dir.parent().unwrap();
    assert!(dir.is_absolute() && parent.parent() == Some(env::temp_dir().as_path()));
    assert!(
        parent
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("bridge-probe-"))
            .is_some_and(|suffix| !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    );
    layout::inspect(&dir, false, true).expect("ordinary local profile path");
    fs::create_dir(&dir).expect("bridge smoke requires a fresh profile");
    // The launcher owns this private parent and can clean up after a panic.
    parent.join("ft-bridge")
}

fn clear_scope(s: &mut Workspace) {
    assert_eq!(s.active, 1);
    assert!(s.jobs.operation.is_none() && s.prompt.is_none());
    let desk = s.tabs[1].desk_mut().unwrap();
    assert_eq!(desk.host, "fixture");
    desk.scope = None;
    desk.folder = None;
}

async fn cd(view: &Entity<Workspace>, cx: &mut AsyncApp, path: &str, expected: &str) {
    view.update(cx, |s, _| {
        assert!(s.active == 1 && s.prompt.is_none());
        s.insert(&format!("builtin cd -- {path}\r"));
    })
    .unwrap();
    assert_eq!(wait_path(view, cx, expected).await, expected);
}

// Invoke the explorer's actual row handler with an index from the live listing.
fn click(s: &mut Workspace, cx: &mut Context<Workspace>, path: &str, name: &str, dir: bool) {
    assert!(s.panels.section == Section::Remote && !s.panels.sidebar_hidden);
    let listing = s.desk().unwrap().folder.clone().unwrap();
    assert_eq!(listing.path, path);
    let index = listing
        .entries
        .iter()
        .position(|e| e.name == name && e.is_dir == dir)
        .expect("missing SFTP entry");
    s.open_entry(&listing, index, cx);
}

fn check_file(s: &mut Workspace, cx: &mut Context<Workspace>, file: &str, position: bool) {
    assert_eq!(s.active, 2, "{}", s.status);
    assert!(s.prompt.is_none() && s.peer_index() == Some(1));
    let remote = s.tabs[2].remote_file().unwrap();
    assert_eq!(remote.host, "fixture");
    assert_eq!(remote.path, file);
    let Content::Code(ed) = &s.tabs[2].content else {
        panic!()
    };
    assert_eq!(ed.doc.export_text().unwrap(), SOURCE);
    if position {
        assert_eq!(ed.doc.cursor(), (3, 4));
    }
    s.act(Action::Close, cx);
    assert_eq!(s.active, 1);
}

fn shell_line(s: &Workspace, matches: impl Fn(&str) -> bool) -> bool {
    let Content::Shell(sh) = &s.tabs[1].content else {
        panic!()
    };
    sh.frame.lines.iter().any(|row| {
        let text = row.iter().map(|run| run.text.as_str()).collect::<String>();
        matches(text.trim_end())
    })
}

async fn mounted_drop(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    source: &std::path::Path,
    cwd: &str,
) {
    for cancel in [true, false] {
        view.update(cx, |s, cx| {
            let owner = s.desk().unwrap().owner();
            s.prepare_drop(1, Some(&owner), &[source.to_owned()], cx)
                .unwrap();
        })
        .unwrap();
        settle(window, view, cx).await;
        view.update(cx, |s, _| {
            let p = s.prompt.as_ref().expect("missing mounted drop");
            assert!(p.editable() && !p.mount_consent());
            assert_eq!(p.value, format!("{cwd}/timer.c"));
        })
        .unwrap();
        ft_enter(window, view, cx, true);
        settle(window, view, cx).await;
        // The same key twice must not authorize a mounted write.
        ft_enter(window, view, cx, true);
        view.update(cx, |s, _| {
            let p = s.prompt.as_ref().expect("missing mount consent");
            assert!(p.mount_consent() && !p.editable(), "{}", p.value);
            assert_eq!(p.value, format!("{cwd}/timer.c"));
            assert_eq!(s.jobs.transfers.pending(), 0);
        })
        .unwrap();
        if cancel {
            escape(window, view, cx);
        } else {
            shortcut(window, view, cx, "enter");
        }
        view.update(cx, |s, _| {
            assert!(
                s.prompt.is_none() && s.jobs.transfers.pending() == 0,
                "{}",
                s.status
            );
            if !cancel {
                assert!(s.status.contains("桥接测试禁止上传"), "{}", s.status);
            }
        })
        .unwrap();
        assert!(
            !source
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("timer.c")
                .exists()
        );
    }
    eprintln!(
        "mount_drop: physical=true read_grant_only=true repeat_blocked=true cancel=true explicit_consent=true real_upload=false"
    );
}

async fn msm(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    mount: &std::path::Path,
    home_project: &str,
) {
    const DRM: &str = "alps/kernel-6.1/drivers/gpu/drm";
    const PENDING: &str = "builtin echo msm-input-ok";
    const CODE: &str =
        "/* isolated msm fixture */\nint msm_probe(void) { return 0; }\nint x = foo-bar;\n";
    let disk = mount.join(DRM).join("msm");
    let mut dirs = Vec::new();
    let mut child = mount.to_owned();
    for component in DRM.split('/').chain(["msm", "disp"]) {
        child.push(component);
        fs::create_dir(&child).unwrap();
        dirs.push(child.clone());
    }
    fs::write(disk.join("msm_drv.h"), "int msm_probe(void);\n").unwrap();
    let base = home_project.strip_suffix("/home/kernel").unwrap();
    let cwd = format!("{base}/mnt/{DRM}");
    let folder = format!("{cwd}/msm");
    cd(view, cx, &format!("../../mnt/{DRM}"), &cwd).await;
    eprintln!("ft_msm: first ft msm from {DRM}");
    command(window, view, cx, "ft msm", ft_pending).await;
    view.update(cx, |s, _| {
        let p = s.prompt.as_ref().unwrap();
        assert!(p.value.contains(&format!("{cwd}\n")) && p.value.contains(&folder));
        assert!(s.desk().unwrap().scope.is_none());
    })
    .unwrap();
    ft_enter(window, view, cx, true);
    settle(window, view, cx).await;
    let owner = view
        .update(cx, |s, _| {
            assert_eq!(s.active, 1, "{}", s.status);
            let desk = s.desk().unwrap();
            assert!(s.panels.section == Section::Remote && !s.panels.sidebar_hidden);
            let list = desk
                .folder
                .as_ref()
                .unwrap_or_else(|| panic!("{}", s.status));
            assert_eq!(list.path, folder);
            assert_eq!(list.entries.len(), 2);
            assert!(list.entries.iter().any(|e| e.is_dir && e.name == "disp"));
            assert!(
                list.entries
                    .iter()
                    .any(|e| !e.is_dir && e.name == "msm_drv.h")
            );
            desk.owner()
        })
        .unwrap();

    // No intervening PTY input. Only a new SFTP listing can contain this row.
    fs::write(disk.join("msm_drv.c"), CODE).unwrap();
    eprintln!("ft_msm: repeating ft msm after changing fixture");
    command(window, view, cx, "ft msm", |s| {
        s.desk()
            .and_then(|d| d.folder.as_ref())
            .is_some_and(|list| {
                list.path == folder
                    && list
                        .entries
                        .iter()
                        .any(|e| !e.is_dir && e.name == "msm_drv.c")
            })
    })
    .await;
    view.update(cx, |s, _| {
        assert!(s.prompt.is_none() && !s.panels.sidebar_hidden);
        assert_eq!(s.desk().unwrap().folder.as_ref().unwrap().entries.len(), 3);
        s.insert(PENDING);
    })
    .unwrap();
    for _ in 0..200 {
        #[cfg(windows)]
        pull_smoke::draw_pending(window, view, cx);
        if view
            .update(cx, |s, _| shell_line(s, |line| line.ends_with(PENDING)))
            .unwrap()
        {
            break;
        }
        Timer::after(Duration::from_millis(20)).await;
    }
    view.update(cx, |s, cx| {
        assert!(
            shell_line(s, |line| line.ends_with(PENDING)),
            "missing pending input"
        );
        assert!(!shell_line(s, |line| line == "msm-input-ok"));
        click(s, cx, &folder, "msm_drv.c", false);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert_eq!(s.active, 2, "{}", s.status);
        assert_eq!(s.peer_index(), Some(1));
        let remote = s.tabs[2].remote_file().unwrap();
        assert_eq!(remote.host, "fixture");
        assert_eq!(remote.path, format!("{folder}/msm_drv.c"));
        let Content::Code(ed) = &s.tabs[2].content else {
            panic!()
        };
        assert_eq!(ed.doc.export_text().unwrap(), CODE);
    })
    .unwrap();
    // Preserve a multi-token selection until the user actually chooses a
    // symbol action. The hit on `bar` must not resolve to `foo` or the caret.
    draw(window, cx);
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            let face = s.face(s.active);
            let Content::Code(ed) = &mut s.tabs[s.active].content else {
                panic!()
            };
            ed.doc.set_cursor(2, 8);
            ed.doc.extend_cursor(2, 15);
            let gutter = input::gutter(ed.typography(s.prefs.ty).numbers, s.grid.0);
            let position = s.origin
                + point(
                    px((gutter as f32 + 13.5) * face.cell()),
                    px(2.5 * f32::from(face.height)),
                );
            s.context_grid(
                &MouseDownEvent {
                    position,
                    button: MouseButton::Right,
                    click_count: 1,
                    modifiers: Modifiers::default(),
                    first_mouse: false,
                },
                w,
                cx,
            );
            assert!(s.hub_open());
            let Content::Code(ed) = &s.tabs[s.active].content else {
                panic!()
            };
            assert_eq!(ed.doc.selected_text().as_deref(), Some("foo-bar"));
        });
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        s.hub_action(hub::Op::Symbol(language::index::Op::Rename), cx);
        let Some(Mode::Index(req)) = s.prompt.as_ref().map(|p| &p.mode) else {
            panic!()
        };
        assert!(req.target().ends_with(" ·   bar"), "{}", req.target());
        let Content::Code(ed) = &s.tabs[s.active].content else {
            panic!()
        };
        assert_eq!(ed.doc.cursor(), (2, 13));
        assert!(s.jobs.operation.is_none());
        s.prompt_key("escape", cx);
        eprintln!("right_click_selection=preserved symbol=bar rename_cancelled=true");
        s.smoke_recorded_navigation(cx);
    })
    .unwrap();
    #[cfg(debug_assertions)]
    {
        view.update(cx, |s, cx| {
            if !s.panels.shortcut_rail || !s.right_expanded() {
                s.toggle_shortcut_rail(cx);
            }
            assert!(s.panels.shortcut_rail && s.right_expanded() && s.prompt.is_none());
        })
        .unwrap();
        draw(window, cx);
        view.update(cx, |s, cx| {
            s.toggle_shortcut_rail(cx);
            assert!(!s.panels.shortcut_rail && s.active == 2);
        })
        .unwrap();
        view.update(cx, |s, cx| s.smoke_index_settings(cx)).unwrap();
        draw(window, cx);
        escape(window, view, cx);
        shortcut(window, view, cx, "o");
        view.update(cx, |s, _| {
            assert!(
                matches!(s.prompt.as_ref().map(|p| &p.mode), Some(Mode::Index(_))),
                "{}",
                s.status
            )
        })
        .unwrap();
        escape(window, view, cx);
        dispatch(
            window,
            view,
            cx,
            "t",
            Modifiers {
                control: true,
                ..Default::default()
            },
            false,
        );
        view.update(cx, |s, _| {
            assert!(
                s.prompt
                    .as_ref()
                    .is_some_and(|p| matches!(p.mode, Mode::Index(_)) && p.editable()),
                "{}",
                s.status
            )
        })
        .unwrap();
        escape(window, view, cx);
        dispatch(window, view, cx, "f12", Modifiers::default(), false);
        view.update(cx, |s, cx| s.smoke_index_hits(cx)).unwrap();
        draw(window, cx);
        dispatch(window, view, cx, "enter", Modifiers::default(), false);
        view.update(cx, |s, _| {
            assert!(
                matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor().0==1),
                "{}",
                s.status
            )
        })
        .unwrap();
        dispatch(
            window,
            view,
            cx,
            "left",
            Modifiers {
                alt: true,
                ..Default::default()
            },
            false,
        );
        view.update(cx, |s, _| {
            assert!(matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor()==(0,4)))
        })
        .unwrap();
        eprintln!(
            "index GUI: project bound, settings/cancel, Ctrl+Shift+O, Ctrl+T, F12, mock candidates, Enter, Alt+Left OK"
        );
    }
    shortcut(window, view, cx, "j");
    draw(window, cx);
    view.update(cx, |s, _| {
        assert_eq!(s.active, 1);
        assert!(s.desk().unwrap().owner().ptr_eq(&owner));
        let Content::Shell(sh) = &s.tabs[1].content else {
            panic!()
        };
        assert_eq!(sh.term.working_directory().as_deref(), Some(cwd.as_str()));
        assert!(shell_line(s, |line| line.ends_with(PENDING)));
        assert!(!shell_line(s, |line| line == "msm-input-ok"));
    })
    .unwrap();
    // Send only Enter. An echoed command is not proof of preserved PTY input.
    command(window, view, cx, "", |s| {
        shell_line(s, |line| line == "msm-input-ok")
    })
    .await;
    shortcut(window, view, cx, "j");
    view.update(cx, |s, cx| {
        assert_eq!(s.active, 2);
        s.act(Action::Close, cx);
        clear_scope(s);
    })
    .unwrap();
    project_grants::forget("fixture").unwrap();
    cd(view, cx, "../../../../../../home/kernel", home_project).await;
    fs::remove_file(disk.join("msm_drv.c")).unwrap();
    fs::remove_file(disk.join("msm_drv.h")).unwrap();
    for dir in dirs.iter().rev() {
        fs::remove_dir(dir).unwrap();
    }
    eprintln!(
        "ft_msm: cwd={DRM} no_slash=true consecutive=2 entries=2->3 clicked=msm_drv.c return_same_pty=true pending_input_preserved=true"
    );
}

pub(super) async fn outside_home(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    fixture: &std::path::Path,
    home_project: &str,
) {
    let mount = fixture.join("mnt");
    let project = mount.join("RK3566");
    let kernel = project.join("kernel-6.1");
    for dir in [&mount, &project, &kernel] {
        fs::create_dir(dir).unwrap();
    }
    fs::write(kernel.join("timer.c"), SOURCE).unwrap();
    let base = home_project.strip_suffix("/home/kernel").unwrap();
    let cwd = format!("{base}/mnt/RK3566");
    let folder = format!("{cwd}/kernel-6.1");
    let file = format!("{folder}/timer.c");
    let owner = view
        .update(cx, |s, _| {
            clear_scope(s);
            s.desk().unwrap().owner()
        })
        .unwrap();
    cd(view, cx, "../../mnt/RK3566", &cwd).await;
    assert!(
        project_grants::find("fixture", &cwd, &file)
            .unwrap()
            .is_none()
    );
    command(window, view, cx, "ft kernel-6.1/", ft_pending).await;
    draw(window, cx);
    view.update(cx, |s, _| {
        let Some(Prompt {
            mode: Mode::ConfirmFtProject(request),
            value,
        }) = &s.prompt
        else {
            panic!("missing explicit consent for external project")
        };
        assert_eq!(request.host(), "fixture");
        assert!(value.contains(&format!("{cwd}\n")) && value.contains(&folder));
        assert!(s.desk().unwrap().scope.is_none());
    })
    .unwrap();
    assert!(
        project_grants::find("fixture", &cwd, &file)
            .unwrap()
            .is_none()
    );
    ft_enter(window, view, cx, true);
    settle(window, view, cx).await;
    mounted_drop(window, view, cx, &kernel.join("timer.c"), &cwd).await;
    view.update(cx, |s, cx| {
        let scope = s
            .desk()
            .unwrap()
            .scope
            .as_ref()
            .unwrap_or_else(|| panic!("{}", s.status));
        assert_eq!(scope.root(), cwd);
        assert!(!scope.enabled);
        click(s, cx, &folder, "timer.c", false);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| check_file(s, cx, &file, false))
        .unwrap();
    command(window, view, cx, "ft .", |s| {
        s.desk()
            .and_then(|desk| desk.folder.as_ref())
            .is_some_and(|f| f.path == cwd)
    })
    .await;
    view.update(cx, |s, cx| click(s, cx, &cwd, "kernel-6.1", true))
        .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        let desk = s.desk().unwrap();
        assert_eq!(desk.folder.as_ref().unwrap().path, folder);
        assert_eq!(desk.scope.as_ref().unwrap().root(), cwd);
    })
    .unwrap();
    eprintln!("ft_external: opening with live scope · {OPEN}");
    command(window, view, cx, OPEN, |s| s.active == 2 || ft_pending(s)).await;
    view.update(cx, |s, cx| {
        check_file(s, cx, &file, true);
        clear_scope(s);
    })
    .unwrap();

    // Re-open from the persisted grant only. Neither an unrelated host nor
    // a sibling with a common prefix may match it.
    assert!(
        project_grants::find("fixture", &cwd, &file)
            .unwrap()
            .is_some()
    );
    assert!(
        project_grants::find("other.invalid", &cwd, &file)
            .unwrap()
            .is_none()
    );
    let sibling = format!("{cwd}-other");
    assert!(
        project_grants::find("fixture", &sibling, &sibling)
            .unwrap()
            .is_none()
    );
    eprintln!("ft_external: repeating from saved grant · {OPEN}");
    command(window, view, cx, OPEN, |s| s.active == 2 || ft_pending(s)).await;
    view.update(cx, |s, cx| {
        check_file(s, cx, &file, true);
        let desk = s.desk().unwrap();
        assert!(owner.ptr_eq(&desk.owner()));
        assert_eq!(desk.scope.as_ref().unwrap().root(), cwd);
        clear_scope(s);
    })
    .unwrap();
    project_grants::forget("fixture").unwrap();
    assert!(
        project_grants::find("fixture", &cwd, &file)
            .unwrap()
            .is_none()
    );
    eprintln!("ft_external: repeating after revocation · {OPEN}");
    command(window, view, cx, OPEN, ft_pending).await;
    view.update(cx, |s, cx| {
        s.prompt_key("escape", cx);
        assert!(s.desk().unwrap().scope.is_none() && s.tabs.len() == 2);
    })
    .unwrap();
    cd(view, cx, "../../home/kernel", home_project).await;
    msm(window, view, cx, &mount, home_project).await;
    fs::remove_file(kernel.join("timer.c")).unwrap();
    for dir in [&kernel, &project, &mount] {
        fs::remove_dir(dir).unwrap();
    }
    eprintln!(
        "ft_external: outside_home=true first=kernel-6.1/ ctrl_enter=true expanded=kernel-6.1 clicked=timer.c cursor=4:5 restored=true same_owner=true wrong_host_rejected=true sibling_rejected=true revoked_prompt=true"
    );
}
