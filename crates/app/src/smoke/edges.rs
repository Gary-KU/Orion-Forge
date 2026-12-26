//! Dispatch Win32 wheel events through GPUI in the disposable smoke window.
//! Inspect the visual anchor after every draw, including the first fractional
//! frame that can disappear before a screenshot is taken.
use super::*;

const REPEATS: usize = 16;

#[cfg(windows)]
pub(super) enum Mouse {
    Vertical(i16),
    Horizontal(i16),
    Down,
    Move(bool),
    Up,
}

#[cfg(windows)]
pub(super) fn mouse(
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
    position: Point<Pixels>,
    event: Mouse,
) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::ClientToScreen,
        UI::WindowsAndMessaging::{
            SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        },
    };
    let (hwnd, scale) = cx
        .update_window(window, |_, w, _| {
            let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).unwrap().as_raw()
            else {
                panic!("expected a Win32 smoke window")
            };
            (raw.hwnd.get(), w.scale_factor())
        })
        .unwrap();
    let mut screen = POINT {
        x: (f32::from(position.x) * scale).round() as i32,
        y: (f32::from(position.y) * scale).round() as i32,
    };
    // SAFETY: this HWND belongs to the disposable GPUI window on this UI
    // thread. Send outside update_window so GPUI can borrow it for dispatch.
    // No global cursor movement, focus changes or input to foreground apps.
    unsafe {
        let (msg, flags) = match event {
            Mouse::Vertical(ticks) => (WM_MOUSEWHEEL, (ticks as u16 as usize) << 16),
            Mouse::Horizontal(ticks) => (WM_MOUSEHWHEEL, (ticks as u16 as usize) << 16),
            Mouse::Down => (WM_LBUTTONDOWN, 1),
            Mouse::Move(held) => (WM_MOUSEMOVE, usize::from(held)),
            Mouse::Up => (WM_LBUTTONUP, 0),
        };
        if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
            assert_ne!(ClientToScreen(hwnd as _, &mut screen), 0);
        }
        let coords = (screen.x as u16 as isize) | ((screen.y as u16 as isize) << 16);
        SendMessageW(hwnd as _, msg, flags, coords);
    }
    draw(window, cx);
}

fn wheel(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    position: Point<Pixels>,
    delta: ScrollDelta,
) {
    #[cfg(windows)]
    if let ScrollDelta::Lines(d) = delta {
        // +1 tick is a fractional wheel notch. Reduced motion rounds the
        // nonzero upward delta to one row even at higher wheel sensitivities.
        let ticks = if d.y > 3. {
            30000
        } else if d.y > 0. {
            1
        } else if d.y == -3. {
            -120
        } else {
            -30000
        };
        mouse(window, cx, position, Mouse::Vertical(ticks));
        return;
    }
    // WM_MOUSEWHEEL never carries pixel deltas. Drive the same handlers
    // directly for trackpad samples and for non-Windows builds.
    cx.update_window(window, |_, w, cx| {
        let event = ScrollWheelEvent {
            position,
            delta,
            ..Default::default()
        };
        view.update(cx, |s, cx| {
            if s.paint.motion.scroll.bounds().contains(&position) {
                s.paint.motion.scroll_list(&event);
            } else {
                s.wheel(&event, w, cx);
            }
        });
    })
    .unwrap();
    draw(window, cx);
}

fn lines(y: f32) -> ScrollDelta {
    ScrollDelta::Lines(point(0., y))
}

fn outward(i: usize, direction: f32) -> ScrollDelta {
    if i.is_multiple_of(2) {
        lines(direction * 3.)
    } else {
        ScrollDelta::Pixels(point(px(0.), px(direction * 2.)))
    }
}

fn at_top(s: &mut Workspace) -> bool {
    match &mut s.tabs[s.active].content {
        Content::Shell(sh) => !sh.term.scroll_with_edges(0).can_up,
        Content::Code(ed) => (ed.top, ed.wrap_start, ed.wrap_column) == (0, 0, 0),
        _ => panic!("smoke fixture changed"),
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn position(s: &mut Workspace) -> (usize, usize, usize) {
    match &mut s.tabs[s.active].content {
        Content::Shell(sh) => {
            let (at, _) = sh.term.scroll_position();
            (at, 0, 0)
        }
        Content::Code(ed) => (ed.top, ed.wrap_start, ed.wrap_column),
        _ => panic!("smoke fixture changed"),
    }
}

fn bottom(s: &mut Workspace) -> (usize, usize, usize) {
    match &mut s.tabs[s.active].content {
        Content::Shell(sh) => {
            let state = sh.term.scroll_with_edges(0);
            assert!(!state.can_down && state.can_up, "{state:?}");
            (0, 0, 0)
        }
        Content::Code(ed) => {
            assert!(ed.top > 0);
            (ed.top, ed.wrap_start, ed.wrap_column)
        }
        _ => panic!("smoke fixture changed"),
    }
}

fn check_grid(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    draw(window, cx);
    let position = view
        .update(cx, |s, _| s.origin + point(px(30.), px(42.)))
        .unwrap();
    wheel(window, view, cx, position, lines(-250.));
    let anchor = view.update(cx, |s, _| bottom(s)).unwrap();
    // Require actual movement in the opposite direction. A missed hit target
    // should not count as a successful rejection of excess wheel events.
    wheel(window, view, cx, position, lines(1.));
    view.update(cx, |s, _| {
        match &mut s.tabs[s.active].content {
            Content::Shell(sh) => assert!(sh.term.scroll_with_edges(0).can_down),
            Content::Code(ed) => assert_ne!((ed.top, ed.wrap_start, ed.wrap_column), anchor),
            _ => unreachable!(),
        }
        s.prefs.reduce_motion = false;
    })
    .unwrap();
    // Overshoot the last logical row with a live spring. It must stop on
    // impact and discard all residual travel on that very frame.
    wheel(window, view, cx, position, lines(-120.));
    let origin = view
        .update(cx, |s, _| {
            assert_eq!(bottom(s), anchor);
            assert!(s.board.scroll.is_none());
            s.origin
        })
        .unwrap();
    for i in 0..REPEATS {
        wheel(window, view, cx, position, outward(i, -1.));
        view.update(cx, |s, _| {
            assert_eq!(bottom(s), anchor);
            assert_eq!(s.origin, origin, "visual anchor moved on wheel {i}");
            assert_eq!(s.glide_offset(s.active), 0.);
            assert!(s.board.scroll.is_none(), "wheel {i} restarted a glide");
        })
        .unwrap();
    }
    // A real reverse gesture must move immediately, not spend frames paying
    // back accumulated overscroll. Then hit the other edge and repeat.
    wheel(window, view, cx, position, lines(250.));
    view.update(cx, |s, _| {
        match &mut s.tabs[s.active].content {
            Content::Shell(sh) => assert!(sh.term.scroll_with_edges(0).can_down),
            Content::Code(ed) => assert_ne!((ed.top, ed.wrap_start, ed.wrap_column), anchor),
            _ => unreachable!(),
        }
        s.prefs.reduce_motion = true;
    })
    .unwrap();
    wheel(window, view, cx, position, lines(250.));
    view.update(cx, |s, _| {
        assert!(at_top(s));
        s.prefs.reduce_motion = false;
    })
    .unwrap();
    for i in 0..REPEATS {
        wheel(window, view, cx, position, outward(i, 1.));
        view.update(cx, |s, _| {
            assert!(at_top(s) && s.board.scroll.is_none());
            assert_eq!(s.origin, origin);
            assert_eq!(s.glide_offset(s.active), 0.);
        })
        .unwrap();
    }
    wheel(window, view, cx, position, lines(-250.));
    view.update(cx, |s, _| assert!(!at_top(s))).unwrap();
}

#[cfg(windows)]
fn check_thumb(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let screen = cx
        .update_window(window, |_, w, _| w.viewport_size())
        .unwrap();
    // Both narrow fixture windows have a 32px right tool tab and a 28px
    // footer. Tracks are inset 5px from the pane edges. Let go over the
    // footer, well outside the thumb, and ensure no text gets selected.
    let pane_right = screen.width - px(32.);
    let pane_bottom = screen.height - px(28.);
    let x = pane_right - px(9.);
    let middle = point(x, screen.height / 2.);
    let low = point(x, screen.height - px(4.));
    let high = point(x, px(20.));
    let track_bottom = pane_bottom - px(18.);
    mouse(window, cx, middle, Mouse::Down);
    mouse(window, cx, low, Mouse::Move(true));
    mouse(window, cx, low, Mouse::Up);
    view.update(cx, |s, _| {
        bottom(s);
        assert!(!s.scroll_rows(s.active, 0, s.grid).can_down);
        assert!(
            s.interaction.edit_drag.is_none()
                && s.interaction.selection.is_none()
                && s.board.scroll.is_none()
        );
    })
    .unwrap();
    mouse(window, cx, point(x, track_bottom - px(4.)), Mouse::Down);
    mouse(window, cx, high, Mouse::Up);
    let wrapped = view.update(cx, |s, _| s.prefs.wrap).unwrap();
    let code = view
        .update(cx, |s, _| {
            matches!(s.tabs[s.active].content, Content::Code(_))
        })
        .unwrap();
    if code && !wrapped {
        // The bottom track is inset from the pane and the vertical thumb.
        // Grab the thumb near its left end, drag it to the right edge and back.
        let y = pane_bottom - px(10.);
        let left = px(300.) + px(10.);
        let right = pane_right - px(23.);
        let vertical = view.update(cx, |s, _| position(s)).unwrap();
        mouse(window, cx, point(left, y), Mouse::Down);
        mouse(window, cx, point(right, y), Mouse::Move(true));
        mouse(window, cx, point(right, y), Mouse::Up);
        view.update(cx, |s, _| {
            let Content::Code(ed) = &s.tabs[s.active].content else {
                unreachable!();
            };
            assert!(ed.left > 0);
            assert_eq!(position(s), vertical, "horizontal drag moved vertically");
            assert!(s.interaction.selection.is_none() && s.interaction.edit_drag.is_none());
        })
        .unwrap();
        mouse(window, cx, point(right, y), Mouse::Down);
        mouse(window, cx, point(left, y), Mouse::Move(true));
        mouse(window, cx, point(left, y), Mouse::Up);
        view.update(cx, |s, _| {
            let Content::Code(ed) = &s.tabs[s.active].content else {
                unreachable!();
            };
            assert_eq!(ed.left, 0);
        })
        .unwrap();
    }
    view.update(cx, |s, _| {
        assert!(at_top(s));
        assert!(s.interaction.selection.is_none() && !s.interaction.terminal_drag);
        if let Content::Code(e) = &s.tabs[s.active].content {
            assert_eq!(e.doc.cursor(), (0, 0));
            assert!(e.doc.selection().is_none());
        }
    })
    .unwrap();
}

fn check_sidebar(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let position = view
        .update(cx, |s, _| {
            s.prefs.reduce_motion = true;
            s.paint.motion.scroll.bounds().center()
        })
        .unwrap();
    wheel(window, view, cx, position, lines(-250.));
    let offset = view
        .update(cx, |s, _| {
            let list = &s.paint.motion.scroll;
            let max = f32::from(list.max_offset().height);
            let offset = list.offset().y;
            assert!(max > 0. && (max + f32::from(offset)).abs() <= 1.);
            s.prefs.reduce_motion = false;
            offset
        })
        .unwrap();
    for (direction, expected) in [(-1., offset), (1., px(0.))] {
        if direction > 0. {
            view.update(cx, |s, _| s.prefs.reduce_motion = true)
                .unwrap();
            wheel(window, view, cx, position, lines(250.));
            view.update(cx, |s, _| s.prefs.reduce_motion = false)
                .unwrap();
        }
        for i in 0..REPEATS {
            wheel(window, view, cx, position, outward(i, direction));
            view.update(cx, |s, _| {
                assert_eq!(s.paint.motion.scroll.offset().y, expected)
            })
            .unwrap();
        }
    }
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    // In-memory remote transport only. No SSH session or profile access.
    let (term, mut feed, _input) =
        Terminal::open_remote((80, 24), Terminal::DEFAULT_TERM, false).unwrap();
    feed.feed_remote(&b"test row\r\n".repeat(180));
    view.update(cx, |s, cx| {
        assert_eq!(s.tabs.len(), 1);
        s.attach("Edge fixture".into(), Ok(term), cx);
        s.panels.sidebar_hidden = false;
        s.panels.section = Section::Sessions;
        for i in 2..42 {
            let file = RemoteFile {
                host: "fixture.invalid".into(),
                path: format!("./folder-{i:03}/test.txt"),
            };
            let text = if i == 2 {
                "line\n".repeat(65) + &"中foo ".repeat(80)
            } else {
                String::new()
            };
            s.tabs.push(Tab::from_remote(file, text).unwrap());
        }
    })
    .unwrap();
    for (width, height, zoom) in [(1040., 640., 0), (800., 520., 4)] {
        let target = size(px(width), px(height));
        cx.update_window(window, |_, w, _| w.resize(target))
            .unwrap();
        for _ in 0..100 {
            Timer::after(Duration::from_millis(15)).await;
            let width = cx
                .update_window(window, |_, w, _| w.viewport_size().width)
                .unwrap();
            if f32::from(width - target.width).abs() < 12. {
                break;
            }
        }
        let (actual, scale) = cx
            .update_window(window, |_, w, _| (w.viewport_size(), w.scale_factor()))
            .unwrap();
        assert!(
            f32::from(actual.width - target.width).abs() < 12.,
            "resize: {actual:?}"
        );
        view.update(cx, |s, _| {
            s.prefs.ty.editor.zoom(zoom);
            s.prefs.ty.terminal.zoom(zoom);
        })
        .unwrap();
        for (index, wrap) in [(1, false), (2, false), (2, true)] {
            view.update(cx, |s, _| {
                s.prefs.reduce_motion = true;
                s.prefs.wrap = wrap;
                s.select(index);
                s.layout.reveal_layout = true;
            })
            .unwrap();
            check_grid(window, view, cx);
            // check_grid ends at the bottom and leaves the overlay visible.
            // Drag the bottom thumb back to the top, then exercise horizontal drag.
            #[cfg(windows)]
            check_thumb(window, view, cx);
        }
        check_sidebar(window, view, cx);
        view.update(cx, |s, _| {
            s.prefs.terminal_numbers = false;
            s.select(1);
            s.layout.reveal_layout = true;
        })
        .unwrap();
        draw(window, cx);
        let plain = view.update(cx, |s, _| s.grid.0).unwrap();
        view.update(cx, |s, _| {
            s.prefs.terminal_numbers = true;
            s.layout.reveal_layout = true;
        })
        .unwrap();
        draw(window, cx);
        view.update(cx, |s, _| {
            assert!(
                s.grid.0 < plain,
                "terminal line gutter did not reserve columns"
            );
            let Content::Shell(sh) = &s.tabs[s.active].content else {
                panic!("expected terminal");
            };
            let (first, rows) = sh.term.line_number_range();
            assert!(first >= 1 && rows == usize::from(s.grid.1));
            s.prefs.terminal_numbers = false;
        })
        .unwrap();
        draw(window, cx);
        eprintln!(
            "edges: {actual:?} scale={scale} zoom=+{zoom} terminal/editor/wrap/sidebar top+bottom {REPEATS} draws per edge reverse=OK; transient scrollbars vertical+hover/drag/wrap and horizontal drag=OK"
        );
    }
}
