//! Isolated GPUI redraws using deterministic terminal snapshots. No PTY data sent.
use super::*;
use forge_terminal::Run;

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    // The preceding two-pane test has just resized the PTY. Drain its
    // asynchronous ConPTY repaint before installing the synthetic snapshot.
    draw(window, cx);
    Timer::after(Duration::from_millis(600)).await;
    draw(window, cx);
    view.update(cx, |s, _| {
        s.interaction.selection = None;
        let Content::Shell(sh) = &mut s.tabs[s.active].content else {
            panic!()
        };
        let lines = (0..24)
            .map(|i| {
                vec![
                    Run {
                        text: format!("{i:02} e\u{301}中🙂X"),
                        fg: 0xa3b1d3,
                        bg: 0x272b2c,
                    },
                    Run {
                        text: "  driver.c:123".into(),
                        fg: 0xc19e74,
                        bg: 0x272b2c,
                    },
                ]
            })
            .collect();
        sh.frame = Rc::new(Frame {
            lines,
            ..Default::default()
        });
    })
    .unwrap();
    draw(window, cx);
    let stats = |cx: &mut AsyncApp| {
        view.update(cx, |s, _| {
            let grid = s.paint.grid_batches.borrow();
            (grid.prepared, grid.reused, s.paint.shapes.borrow().stats())
        })
        .unwrap()
    };
    let original = stats(cx);
    draw(window, cx);
    let same = stats(cx);
    assert_eq!(same.0, original.0);
    assert_eq!(same.1 - original.1, 24);
    assert_eq!(same.2, original.2);
    #[cfg(windows)]
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, _| s.paint.grid_batches.borrow().verify_display(w));
    })
    .unwrap();
    view.update(cx, |s, _| {
        let Content::Shell(sh) = &mut s.tabs[s.active].content else {
            panic!()
        };
        #[cfg(windows)]
        let frame = Rc::get_mut(&mut sh.frame).expect("terminal canvas must release the snapshot");
        #[cfg(not(windows))]
        let frame = Rc::make_mut(&mut sh.frame);
        frame.lines[8][0].text.push('!');
    })
    .unwrap();
    draw(window, cx);
    let edit = stats(cx);
    assert_eq!((edit.0 - same.0, edit.1 - same.1), (1, 23));
    assert!(edit.2.0 > same.2.0);
    view.update(cx, |s, _| s.interaction.selection = Some(((5, 2), (7, 0))))
        .unwrap();
    draw(window, cx);
    let selection = stats(cx);
    #[cfg(not(windows))]
    assert_eq!(selection.0 - edit.0, 2);
    #[cfg(windows)]
    {
        assert_eq!((selection.0 - edit.0, selection.1 - edit.1), (0, 24));
        view.update(cx, |s, _| {
            let Content::Shell(sh) = &mut s.tabs[s.active].content else {
                panic!()
            };
            let frame = Rc::get_mut(&mut sh.frame).unwrap();
            frame.lines.rotate_left(1);
            frame.lines[23][0].text = "24 log line".into();
        })
        .unwrap();
        draw(window, cx);
        let scroll = stats(cx);
        assert_eq!((scroll.0 - selection.0, scroll.1 - selection.1), (1, 23));
        assert_eq!(scroll.2, selection.2, "ASCII line reached shaping cache");
        let before_colors = stats(cx);
        view.update(cx, |s, _| {
            s.prefs.selection = crate::appearance::SelectionColors {
                bg: Some(0x123456),
                fg: Some(0xABCDEF),
            };
        })
        .unwrap();
        draw(window, cx);
        let colored = stats(cx);
        assert_eq!(
            (colored.0, colored.1 - before_colors.1),
            (before_colors.0, 24)
        );
        view.update(cx, |s, _| s.prefs.selection = Default::default())
            .unwrap();
        draw(window, cx);
    }
    let before_theme = stats(cx);
    view.update(cx, |s, _| {
        s.theme = if s.theme == theme::Theme::ModernLight {
            theme::Theme::ModernDark
        } else {
            theme::Theme::ModernLight
        }
    })
    .unwrap();
    draw(window, cx);
    assert_eq!(stats(cx).0 - before_theme.0, 24);
    #[cfg(not(windows))]
    eprintln!("grid=PASS rows=24 idle_layouts=0 edit=1 reused=23 selection=2 theme=24");
    #[cfg(windows)]
    eprintln!(
        "grid=PASS rows=24 idle_layouts=0 edit=1 reused=23 selection_layouts=0 scroll_reused=23 theme=24 ascii=95 mixed=true"
    );
}
