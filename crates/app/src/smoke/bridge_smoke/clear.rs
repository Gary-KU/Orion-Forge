//! Windows ConPTY repaints with absolute cursor addresses. A local erase can
//! look correct until the first line-discipline echo arrives at the old row.
use super::*;
use std::path::Path;

const PROMPT: &str = "fixture:kernel $ ";

pub(super) async fn history(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    bash: &Path,
) {
    const COMMAND: &str = "echo workbench-release";
    let filled = format!("{PROMPT}{COMMAND}");
    let at_input = |lines: &[String], cursor: Option<(usize, usize)>| {
        cursor.is_some_and(|(x, y)| x == filled.len() && lines[y] == filled)
    };
    let at_prompt = |lines: &[String], cursor: Option<(usize, usize)>| {
        cursor.is_some_and(|(x, y)| {
            x == PROMPT.len()
                && y > 0
                && lines[y] == PROMPT.trim_end()
                && lines[y - 1] == "workbench-release"
        })
    };
    view.update(cx, |s, cx| {
        assert!(!local(s, bash).recall.enabled);
        assert!(!s.open_history(false, cx));
        s.toggle_recall();
        s.insert(COMMAND);
    })
    .unwrap();
    stable(window, view, cx, "before capture", at_input).await;
    dispatch(window, view, cx, "enter", Modifiers::default(), false);
    stable(window, view, cx, "history saved", at_prompt).await;
    let ctrl = Modifiers {
        control: true,
        ..Default::default()
    };
    for cancel in [true, false] {
        dispatch(window, view, cx, "r", ctrl, false);
        view.update(cx, |s, _| {
            assert!(s.hub_open());
            assert_eq!(local(s, bash).recall.recent, [COMMAND]);
            s.insert("RLS echo");
        })
        .unwrap();
        draw(window, cx);
        if cancel {
            escape(window, view, cx);
            stable(window, view, cx, "cancel search", at_prompt).await;
        } else {
            dispatch(window, view, cx, "down", Modifiers::default(), false);
            dispatch(window, view, cx, "enter", Modifiers::default(), false);
            dispatch(window, view, cx, "enter", Modifiers::default(), true);
            stable(window, view, cx, "fill only", at_input).await;
        }
        view.update(cx, |s, _| assert!(!s.hub_open())).unwrap();
    }
    view.update(cx, |s, _| {
        s.toggle_recall();
        assert!(local(s, bash).recall.recent.is_empty());
    })
    .unwrap();
    dispatch(window, view, cx, "enter", Modifiers::default(), false);
    stable(window, view, cx, "explicit return", at_prompt).await;
    eprintln!(
        "history: local_bash=true ctrl_r=true fuzzy_multi=true cancel=true fill_only=true held_enter_blocked=true cleared=true"
    );
}

fn local<'a>(s: &'a Workspace, bash: &Path) -> &'a Session {
    assert_eq!(s.active, 1);
    let Content::Shell(sh) = &s.tabs[1].content else {
        panic!("missing local Bash fixture")
    };
    let connection = sh.reconnect.as_ref().unwrap();
    assert_eq!(connection.destination, "fixture");
    assert_eq!(Path::new(&connection.command.program), bash);
    assert_eq!(
        connection.command.args,
        [
            "--noediting",
            "--noprofile",
            "--rcfile",
            "./init.bash",
            "-i"
        ]
    );
    assert!(!sh.frame.exited);
    sh
}

fn key(s: &mut Workspace, w: &mut Window, cx: &mut Context<Workspace>, key: &str) {
    s.key(
        &KeyDownEvent {
            keystroke: Keystroke {
                key: key.into(),
                key_char: None,
                modifiers: Modifiers::default(),
            },
            is_held: false,
        },
        w,
        cx,
    );
}

fn text(f: &Frame) -> Vec<String> {
    f.lines
        .iter()
        .map(|line| {
            let mut row = line.iter().map(|r| r.text.as_str()).collect::<String>();
            row.truncate(row.trim_end().len());
            row
        })
        .collect()
}

// Inspect the incrementally painted frame, not just a fresh terminal snapshot.
// A transient home followed by a delayed ConPTY repaint must not pass.
async fn stable(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    stage: &str,
    ready: impl Fn(&[String], Option<(usize, usize)>) -> bool,
) {
    let mut matched = false;
    for _ in 0..200 {
        Timer::after(Duration::from_millis(if matched { 180 } else { 20 })).await;
        draw(window, cx);
        let frame = view
            .update(cx, |s, _| {
                let Content::Shell(sh) = &s.tabs[1].content else {
                    panic!()
                };
                sh.frame.clone()
            })
            .unwrap();
        let lines = text(&frame);
        let ok = ready(&lines, frame.cursor);
        if matched {
            assert!(
                ok,
                "delayed repaint after {stage}: {:?} {lines:?}",
                frame.cursor
            );
            return;
        }
        matched = ok;
    }
    view.update(cx, |s, _| {
        let Content::Shell(sh) = &s.tabs[1].content else {
            panic!()
        };
        panic!(
            "ConPTY {stage}: {:?} {:?}, status={}",
            sh.frame.cursor,
            text(&sh.frame),
            s.status
        )
    })
    .unwrap();
}

pub(super) async fn run(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    bash: &Path,
) {
    draw(window, cx);
    let rows = view.update(cx, |s, _| {
        let rows = local(s, bash).frame.lines.len();
        assert!(rows >= 4);
        // Only Bash builtins in the isolated --rcfile session. No profile,
        // filesystem traversal or external command is needed for the echo.
        s.insert(&format!("qz() {{ builtin printf 'ft-clear-ok\\n'; }}; builtin printf 'ft-row-%d\\n' {{1..{}}}\r", rows * 2));
        rows
    }).unwrap();
    let marker = format!("ft-row-{}", rows * 2);
    stable(window, view, cx, "bottom", |lines, cursor| {
        cursor == Some((PROMPT.len(), rows - 1))
            && lines[rows - 2] == marker
            && lines[rows - 1] == PROMPT.trim_end()
    })
    .await;

    // Use the surface menu's own selection logic. Never invoke clear_view or
    // send Ctrl+L directly, and do not let right-click read the clipboard.
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            local(s, bash);
            let paste = std::mem::replace(&mut s.prefs.right_paste, false);
            s.context_grid(
                &MouseDownEvent {
                    position: s.origin + point(px(26.), px(24.)),
                    button: MouseButton::Right,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                },
                w,
                cx,
            );
            s.prefs.right_paste = paste;
            assert!(s.hub_open());
        });
    })
    .unwrap();
    draw(window, cx);
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            local(s, bash);
            // Copy, paste, find output, clear. Verify the target before dispatch.
            for k in ["down", "down", "down", "enter"] {
                if k == "enter" {
                    assert!(s.clear_menu_selected());
                }
                assert!(s.hub_open());
                key(s, w, cx, k);
            }
            assert!(!s.hub_open());
        });
    })
    .unwrap();

    for (input, echoed) in [("", ""), ("q", "q"), ("z", "qz")] {
        if !input.is_empty() {
            view.update(cx, |s, _| {
                local(s, bash);
                s.insert(input);
            })
            .unwrap();
        }
        let top = format!("{PROMPT}{echoed}");
        stable(window, view, cx, &top, |lines, cursor| {
            cursor == Some((top.len(), 0))
                && lines[0] == top.trim_end()
                && lines[1..].iter().all(String::is_empty)
        })
        .await;
    }
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            local(s, bash);
            key(s, w, cx, "enter");
        });
    })
    .unwrap();
    let command = format!("{PROMPT}qz");
    let continuous = |lines: &[String], cursor| {
        cursor == Some((PROMPT.len(), 2))
            && lines[0] == command
            && lines[1] == "ft-clear-ok"
            && lines[2] == PROMPT.trim_end()
            && lines[3..].iter().all(String::is_empty)
    };
    stable(window, view, cx, "enter", continuous).await;
    for delta in [rows as i32, -(rows as i32)] {
        view.update(cx, |s, _| {
            local(s, bash);
            let Content::Shell(sh) = &mut s.tabs[1].content else {
                panic!()
            };
            sh.term.scroll(delta);
        })
        .unwrap();
        if delta > 0 {
            stable(window, view, cx, "history", |lines, _| {
                lines.contains(&marker)
            })
            .await;
        } else {
            stable(window, view, cx, "return", continuous).await;
        }
    }
    eprintln!(
        "clear: local_bash=true menu=true before_row={rows} q_row=1 qz_row=1 lower_empty=true output_row=2 prompt_row=3 scrollback={marker} restored=true"
    );
}
