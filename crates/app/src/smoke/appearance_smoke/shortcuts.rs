//! Exercise the actual terminal grid and two native client sizes in the isolated smoke window.
use super::*;

async fn resize(window: AnyWindowHandle, target: Size<Pixels>, cx: &mut AsyncApp) {
    cx.update_window(window, |_, w, _| w.resize(target))
        .unwrap();
    for _ in 0..100 {
        Timer::after(Duration::from_millis(15)).await;
        let width = cx
            .update_window(window, |_, w, _| w.viewport_size().width)
            .unwrap();
        if (f32::from(width) - f32::from(target.width)).abs() < 12. {
            draw(window, cx);
            return;
        }
    }
    panic!("shortcut smoke did not receive a resize to {target:?}");
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let initial = cx
        .update_window(window, |_, w, _| w.viewport_size())
        .unwrap();
    draw(window, cx);
    let (active, grid) = view
        .update(cx, |s, cx| {
            assert!(s.panels.shortcut_rail && !s.panels.right_tools && s.right_expanded());
            assert!(matches!(s.tabs[s.active].content, Content::Shell(_)));
            s.toggle_shortcut_rail(cx);
            (s.active, s.grid)
        })
        .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        assert!(!s.right_expanded() && s.grid.0 > grid.0);
        s.toggle_shortcut_rail(cx);
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, _| {
        assert!(s.right_expanded() && s.panels.shortcut_rail && s.grid.0 == grid.0);
        // Existing three-column users start on session tools.
        s.panels.right_tools = true;
        s.panels.shortcut_rail = false;
    })
    .unwrap();
    draw(window, cx);
    for shortcuts in [true, false] {
        view.update(cx, |s, cx| {
            s.toggle_shortcut_rail(cx);
            assert!(
                s.right_expanded() && s.panels.right_tools && s.panels.shortcut_rail == shortcuts
            );
        })
        .unwrap();
        draw(window, cx);
    }
    view.update(cx, |s, _| {
        s.panels.right_tools = false;
        s.panels.shortcut_rail = true;
    })
    .unwrap();
    resize(window, size(px(730.), initial.height), cx).await;
    let left = view
        .update(cx, |s, cx| {
            assert!(!s.right_expanded() && s.panels.shortcut_rail);
            assert!(s.grid.0 > 30 && !s.panels.sidebar_hidden);
            s.toggle_shortcut_rail(cx);
            s.rail_width()
        })
        .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        assert!(s.right_expanded() && s.grid.0 > 30);
        assert_eq!(s.rail_width(), crate::view::ICONS);
        s.toggle_sidebar(cx);
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, _| {
        assert!(!s.right_expanded() && !s.panels.sidebar_hidden);
        assert_eq!(s.rail_width(), left);
    })
    .unwrap();
    resize(window, initial, cx).await;
    view.update(cx, |s, _| {
        assert!(s.panels.shortcut_rail && s.right_expanded());
        assert_eq!(s.active, active);
        assert!(s.prompt.is_none() && s.picker.is_none());
    })
    .unwrap();
    eprintln!("shortcut rail: default=true collapse=true sessions=true narrow=730 restored=true");
}
