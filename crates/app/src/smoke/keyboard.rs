use super::*;
use crate::focus::{Region, Route};

pub(super) fn regions(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let active = view
        .update(cx, |s, _| {
            assert!(!s.tabs.is_empty());
            s.active
        })
        .unwrap();
    draw(window, cx);
    use Region::*;
    for (key, expected) in [
        ("ctrl-f6", Left),
        ("down", Left),
        ("ctrl-f6", Right),
        ("tab", Right),
        ("ctrl-f6", Tabs),
        ("home", Tabs),
        ("end", Tabs),
        ("escape", Content),
        ("ctrl-shift-f6", Tabs),
        ("ctrl-shift-f6", Right),
        ("ctrl-shift-f6", Left),
        ("ctrl-shift-f6", Content),
    ] {
        cx.update_window(window, |_, w, cx| {
            view.update(cx, |s, cx| {
                let event = KeyDownEvent {
                    keystroke: Keystroke::parse(key).unwrap(),
                    is_held: false,
                };
                s.key(&event, w, cx);
                assert_eq!(s.panels.region, expected, "{key}");
                assert_eq!(s.focus_route(), Route::Workspace);
                assert_eq!(s.active, active);
                if key == "escape" {
                    assert!(s.region_input(
                        Route::Workspace,
                        &KeyDownEvent {
                            is_held: true,
                            ..event
                        },
                        w,
                        cx
                    ));
                }
            });
        })
        .unwrap();
        draw(window, cx);
    }
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            s.ask(Mode::SerialTools(Box::new(
                crate::serial_tools::Tools::new(std::rc::Weak::new()),
            )));
            s.key(
                &KeyDownEvent {
                    keystroke: Keystroke::parse("escape").unwrap(),
                    is_held: false,
                },
                w,
                cx,
            );
            assert_eq!(s.focus_route(), Route::Workspace);
        });
    })
    .unwrap();
    eprintln!("keyboard regions: forward/reverse, preview and held Escape passed");
}
