//! Drive the actual keyboard router, edit a disposable snapshot, never touch the clipboard.
use super::*;
use crate::hub::{Op, SearchAction};
mod graph;

fn press(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    key: &str,
    control: bool,
    shift: bool,
) {
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            s.key(
                &KeyDownEvent {
                    keystroke: Keystroke {
                        key: key.into(),
                        key_char: None,
                        modifiers: Modifiers {
                            control,
                            shift,
                            ..Default::default()
                        },
                    },
                    is_held: false,
                },
                w,
                cx,
            )
        })
    })
    .unwrap()
}
fn doc(s: &Workspace) -> &Document {
    let Content::Code(ed) = &s.tabs[s.active].content else {
        panic!()
    };
    &ed.doc
}

/// --smoke-editor --key-timing: use the real key dispatcher on a disposable
/// editor. Keep the draw and GPU submission out of each key sample.
fn key_timing(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    use std::time::Instant;
    const WARM: usize = 32;
    const N: usize = 512;
    press(window, view, cx, "home", false, false);
    for (name, keys) in [
        ("cursor", [("right", false), ("left", false)]),
        ("find", [("f", true), ("escape", false)]),
    ] {
        let mut samples = Vec::with_capacity(N);
        for i in 0..WARM + N {
            for (index, (key, ctrl)) in keys.into_iter().enumerate() {
                let start = Instant::now();
                press(window, view, cx, key, ctrl, false);
                let elapsed = start.elapsed();
                if i >= WARM && index == 0 {
                    samples.push(elapsed.as_nanos());
                }
                view.update(cx, |s, _| {
                    let first = index == 0;
                    assert_eq!(s.hub_open(), name == "find" && first);
                    assert_eq!(doc(s).cursor(), (0, usize::from(name == "cursor" && first)));
                })
                .unwrap();
            }
        }
        samples.sort_unstable();
        eprintln!(
            "KEY_TIMING phase={name} n={N} p50_ns={} p95_ns={} draw=false",
            samples[N / 2 - 1],
            samples[(N * 95).div_ceil(100) - 1]
        );
    }
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    #[cfg(windows)]
    {
        view.update(cx, |s, _| {
            s.paste_text("echo RK-one\r\necho RK-two".into());
            assert!(s.prompt.as_ref().is_some_and(Prompt::raw_paste));
        })
        .unwrap();
        draw(window, cx);
        press(window, view, cx, "enter", false, false);
        view.update(cx, |s, _| {
            assert!(s.prompt.as_ref().is_some_and(Prompt::raw_paste))
        })
        .unwrap();
        press(window, view, cx, "escape", false, false);
        view.update(cx, |s, _| assert!(s.prompt.is_none())).unwrap();
        eprintln!("unnegotiated_paste: plain_enter_blocked=true cancel=true");
    }
    view.update(cx, |s, _| {
        let tab = Tab::from_remote(
            RemoteFile {
                host: "fixture".into(),
                path: "./demo.c".into(),
            },
            "int main() {\n\tint 测试 = 1;\n}\n".into(),
        )
        .unwrap();
        s.tabs.push(tab);
        s.select(s.tabs.len() - 1);
    })
    .unwrap();
    draw(window, cx);
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--key-timing")) {
        key_timing(window, view, cx);
        return;
    }
    // Exercise the real settings and keystroke paths with two remote leaves.
    // No connection, clipboard write or user preferences are needed.
    view.update(cx, |s, cx| {
        use crate::appearance::Choice;
        let ty = s.current_typography();
        assert!(ty.auto_indent);
        assert_eq!((ty.tab_width, ty.spaces), (8, false));
        s.open_appearance(cx);
        s.style_choice(Choice::TabWidth(2), cx);
        let ty = s.current_typography();
        assert!(!ty.auto_indent);
        assert_eq!((ty.tab_width, ty.spaces), (2, false));
        s.style_choice(Choice::Spaces, cx);
        assert!(s.current_typography().spaces);
        s.style_choice(Choice::AutoIndent, cx);
        assert_eq!(s.current_typography().tab_width, 8);
        s.undo_settings(cx);
        s.close_settings(cx);
        assert!(s.current_typography().auto_indent);
    })
    .unwrap();
    press(window, view, cx, "home", false, false);
    press(window, view, cx, "tab", false, false);
    view.update(cx, |s, _| assert!(doc(s).line(0).starts_with('\t')))
        .unwrap();
    press(window, view, cx, "z", true, false);
    press(window, view, cx, "/", true, false);
    view.update(cx, |s, _| assert!(doc(s).line(0).starts_with("// ")))
        .unwrap();
    press(window, view, cx, "/", true, false);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "int main() {");
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./board.yaml".into(),
        };
        s.tabs
            .push(Tab::from_remote(file, "x: 1\n".into()).unwrap());
        s.select(s.tabs.len() - 1);
        let ty = s.current_typography();
        assert_eq!((ty.tab_width, ty.spaces), (2, true));
    })
    .unwrap();
    press(window, view, cx, "end", false, false);
    press(window, view, cx, "tab", false, false);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "x: 1  ");
        s.tabs.pop();
        s.select(s.tabs.len() - 1);
        assert_eq!(s.current_typography().tab_width, 8);
    })
    .unwrap();
    eprintln!("indent: c=tab8 yaml=spaces2 manual=true rollback=true comment=true");
    press(window, view, cx, "g", true, false);
    view.update(cx, |s, _| {
        assert!(s.hub_open());
        s.insert("2:6")
    })
    .unwrap();
    press(window, view, cx, "enter", false, false);
    view.update(cx, |s, _| assert_eq!(doc(s).cursor(), (1, 5)))
        .unwrap();
    for _ in 0..2 {
        press(window, view, cx, "right", false, true)
    }
    view.update(cx, |s, _| {
        assert_eq!(doc(s).selected_text().as_deref(), Some("测试"))
    })
    .unwrap();
    draw(window, cx);
    press(window, view, cx, "h", true, false);
    draw(window, cx);
    if std::env::args_os().nth(2).is_some() {
        eprintln!("inspect: replace");
        Timer::after(Duration::from_secs(3)).await;
    }
    press(window, view, cx, "tab", false, false);
    view.update(cx, |s, cx| {
        s.insert("clock");
        s.hub_action(Op::Search(SearchAction::All), cx);
        assert!(doc(s).line(1).contains("clock"), "{}", s.status);
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    press(window, view, cx, "z", true, false);
    view.update(cx, |s, _| assert!(doc(s).line(1).contains("测试")))
        .unwrap();
    press(window, view, cx, "a", true, false);
    press(window, view, cx, "tab", false, false);
    press(window, view, cx, "tab", false, true);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "int main() {");
        assert!(doc(s).selected_text().is_some());
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        s.open_menu(hub::Menu::Surface(None), point(px(410.), px(188.)), cx);
    })
    .unwrap();
    draw(window, cx);
    if std::env::args_os().nth(2).is_some() {
        eprintln!("inspect: menu");
        Timer::after(Duration::from_millis(1450)).await;
    }
    view.update(cx, |s, cx| {
        s.hub_action(Op::GotoLine, cx);
        assert!(s.hub_open());
        s.insert("1:3");
        s.accept_hub(cx);
        assert_eq!(doc(s).cursor(), (0, 2));
    })
    .unwrap();
    press(window, view, cx, "a", true, false);
    view.update(cx, |s, _| {
        s.insert("int rk3566; rk3566 = 0;");
        let Content::Code(e) = &mut s.tabs[s.active].content else {
            panic!()
        };
        e.doc.set_cursor(0, 5);
    })
    .unwrap();
    for _ in 0..2 {
        press(window, view, cx, "d", true, false);
    }
    view.update(cx, |s, _| {
        s.insert("chip");
        assert_eq!(doc(s).line(0), "int chip; chip = 0;");
    })
    .unwrap();
    press(window, view, cx, "z", true, false);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "int rk3566; rk3566 = 0;")
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    draw(window, cx);
    eprintln!("ctrl_d: two_occurrences=true undo_one_step=true");
    // Exercise the field itself. Only an invalid address is ever submitted.
    view.update(cx, |s, cx| {
        s.act(Action::Ssh, cx);
        s.insert("test@127.0.0.1:99999");
    })
    .unwrap();
    press(window, view, cx, "enter", false, false);
    draw(window, cx);
    view.update(cx, |s, _| {
        let p = s.prompt.as_ref().expect("SSH field must stay open");
        assert_eq!(p.value, "test@127.0.0.1:99999");
        assert_eq!(p.ssh_error(), Some("端口必须是 1 到 65535 的整数"));
    })
    .unwrap();
    press(window, view, cx, "backspace", false, false);
    view.update(cx, |s, _| {
        let p = s.prompt.as_ref().unwrap();
        assert_eq!(p.value, "test@127.0.0.1:9999");
        assert!(p.ssh_error().is_none());
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    eprintln!("ssh port=99999 rejected=true retained=true error_cleared_on_edit=true");
    // Invalid inputs and injected device names only. No USB or network access.
    view.update(cx, |s, _| s.smoke_new_session()).unwrap();
    draw(window, cx);
    press(window, view, cx, "enter", false, false);
    view.update(cx, |s, cx| s.smoke_choose_port(cx)).unwrap();
    draw(window, cx);
    press(window, view, cx, "tab", false, false);
    press(window, view, cx, "escape", false, false);
    view.update(cx, |s, cx| s.act(Action::Telnet, cx)).unwrap();
    view.update(cx, |s, _| s.insert("127.0.0.1")).unwrap();
    press(window, view, cx, "tab", false, false);
    view.update(cx, |s, _| s.insert("99999")).unwrap();
    press(window, view, cx, "enter", false, false);
    draw(window, cx);
    view.update(cx, |s, _| {
        let p = s.prompt.as_ref().unwrap();
        assert_eq!(p.value, "99999");
        assert!(p.field_error().is_some());
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    view.update(cx, |s, cx| s.act(Action::ShellDialog, cx))
        .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| s.smoke_ssh_page(cx)).unwrap();
    draw(window, cx);
    press(window, view, cx, "escape", false, false);
    view.update(cx, |s, cx| s.smoke_cancel_opening(cx)).unwrap();
    eprintln!(
        "session_dialog: ssh=true shell=true telnet_invalid_retained=true advanced_uart=true stale_open_ignored=true"
    );
    eprintln!("serial_picker: simulated=true empty_list=true validation=true selection=true");
    press(window, view, cx, "a", true, false);
    view.update(cx, |s, _| s.insert("A👍🏽B")).unwrap();
    press(window, view, cx, "left", false, false);
    press(window, view, cx, "backspace", false, false);
    view.update(cx, |s, _| assert_eq!(doc(s).line(0), "AB"))
        .unwrap();
    press(window, view, cx, "a", true, false);
    view.update(cx, |s, _| {
        s.insert(&format!("\n\n\n\n{}TARGET", "1234567890".repeat(5)));
        let Content::Code(e) = &mut s.tabs[s.active].content else {
            panic!()
        };
        e.doc.set_cursor(0, 0);
    })
    .unwrap();
    press(window, view, cx, "f", true, false);
    view.update(cx, |s, _| s.insert("TARGET")).unwrap();
    press(window, view, cx, "enter", false, false);
    draw(window, cx);
    view.update(cx, |s, _| {
        assert!(s.hub_open());
        assert_eq!(doc(s).cursor(), (4, 56));
        assert_eq!(doc(s).selected_text().as_deref(), Some("TARGET"));
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    eprintln!("grapheme_backspace=true find_line_5_selected=true");
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("reload.txt");
    std::fs::write(&path, "original").unwrap();
    view.update(cx, |s, _| {
        s.tabs.push(Tab::local_document(
            path.clone(),
            Document::open(&path).unwrap(),
        ));
        s.select(s.tabs.len() - 1);
        s.insert("draft");
    })
    .unwrap();
    std::fs::write(&path, "new content").unwrap();
    press(window, view, cx, "s", true, false);
    settle(window, view, cx).await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new content");
    view.update(cx, |s, _| {
        assert!(doc(s).dirty());
        assert!(s.status.contains("重新加载"), "{}", s.status);
    })
    .unwrap();
    press(window, view, cx, "r", true, true);
    draw(window, cx);
    press(window, view, cx, "enter", false, false);
    view.update(cx, |s, _| {
        assert!(matches!(
            s.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::ReloadLocal(_))
        ))
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    view.update(cx, |s, _| {
        assert!(doc(s).dirty() && doc(s).line(0).contains("draft"))
    })
    .unwrap();
    press(window, view, cx, "r", true, true);
    press(window, view, cx, "enter", true, false);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert!(!doc(s).dirty(), "{}", s.status);
        assert_eq!(doc(s).line(0), "new content");
    })
    .unwrap();
    eprintln!("disk_conflict=protected reload_cancel=true reload_confirm=true");
    search_jumps(window, view, cx, folder.path()).await;
    graph::run(window, view, cx, folder.path()).await;
    eprintln!(
        "editor: goto=true shift_unicode=true replace_all=true undo=true select_all=true indent_outdent=true"
    );
}

async fn search_jumps(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    dir: &std::path::Path,
) {
    let readme = dir.join("README.md");
    std::fs::write(
        &readme,
        format!(
            "{}{}file://ForgeTerm{}1. 把 [forgeterm.bash](forgeterm.bash)\r\n{}file://end",
            "\r\n".repeat(18),
            "中".repeat(76),
            "\r\n".repeat(12),
            "x".repeat(268)
        ),
    )
    .unwrap();
    view.update(cx, |s, cx| s.open_project(dir.to_owned(), cx))
        .unwrap();
    settle(window, view, cx).await;
    press(window, view, cx, "f", true, true);
    view.update(cx, |s, _| s.insert("file://")).unwrap();
    press(window, view, cx, "enter", false, false);
    for _ in 0..150 {
        if view.update(cx, |s, _| s.project.hits.len() == 2).unwrap() {
            break;
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    draw(window, cx);
    let tabs = view
        .update(cx, |s, _| {
            assert_eq!(s.project.hits.len(), 2, "{}", s.status);
            s.tabs.len()
        })
        .unwrap();
    for (i, end) in [(0, (18, 83)), (1, (31, 275)), (0, (18, 83))] {
        view.update(cx, |s, cx| s.act(Action::Hit(i), cx)).unwrap();
        settle(window, view, cx).await;
        view.update(cx, |s, _| {
            assert_eq!(s.tabs.len(), tabs + 1);
            assert_eq!(doc(s).cursor(), end);
            assert_eq!(doc(s).selected_text().as_deref(), Some("file://"));
        })
        .unwrap();
    }
    press(window, view, cx, "f", true, false);
    view.update(cx, |s, _| s.insert("FORGETERM")).unwrap();
    for (backward, end) in [
        (false, (18, 92)),
        (false, (30, 15)),
        (false, (30, 31)),
        (true, (30, 15)),
    ] {
        press(window, view, cx, "enter", false, backward);
        draw(window, cx);
        view.update(cx, |s, _| {
            assert_eq!(doc(s).cursor(), end);
            let Content::Code(ed) = &s.tabs[s.active].content else {
                panic!()
            };
            if end == (30, 15) {
                assert!(ed.left <= 7);
            }
        })
        .unwrap();
    }
    press(window, view, cx, "escape", false, false);
    eprintln!("project_hit=19:77 reused_tab=true selected=file:// find_forward_backward=31:16");
}
