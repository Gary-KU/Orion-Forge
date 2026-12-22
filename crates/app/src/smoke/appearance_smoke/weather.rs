use super::*;
use crate::weather::Sky;
use std::time::Instant;

fn key(window: AnyWindowHandle, cx: &mut AsyncApp, key: &str) {
    cx.update_window(window, |_, w, cx| {
        assert!(w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx));
    })
    .unwrap();
}

fn click(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    cx.update_window(window, |_, w, cx| {
        let position = point(px(64.), px(116.));
        // GPUI 0.2.2's raw mouse dispatch has a private return type. Exercise
        // the installed click handler directly on the rendered native window.
        let event = ClickEvent::Mouse(MouseClickEvent {
            down: MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            },
            up: MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            },
        });
        view.update(cx, |s, cx| s.click_weather_preview(&event, w, cx));
    })
    .unwrap();
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let original = view
        .update(cx, |s, _| {
            let scroll = &s.appearance.appearance_scroll;
            scroll.set_offset(point(px(0.), -scroll.max_offset().height));
            s.prefs
        })
        .unwrap();
    draw(window, cx);
    let offset = view
        .update(cx, |s, _| s.appearance.appearance_scroll.offset())
        .unwrap();
    for (i, sky) in [Sky::Aurora, Sky::Cloud, Sky::Aurora]
        .into_iter()
        .enumerate()
    {
        view.update(cx, |s, cx| {
            assert!(s.appearance_open());
            if i == 1 {
                s.focus_settings_search(cx);
                s.insert("极光");
            }
            s.prefs.reduce_motion = i == 2;
            s.style_choice(Choice::Sky(sky), cx);
            assert_eq!(s.weather.preview_sky(), Some(sky));
        })
        .unwrap();
        draw(window, cx);
        let start = Instant::now();
        let image = loop {
            if let Some((actual, image)) =
                view.update(cx, |s, _| s.weather.texture_probe()).unwrap()
            {
                assert_eq!(actual, sky);
                break image;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "preview texture timeout"
            );
            Timer::after(Duration::from_millis(12)).await;
        };
        draw(window, cx);
        assert!(image.upgrade().is_some());
        #[cfg(target_os = "linux")]
        present_frame(window, cx).await;
        key(window, cx, "enter");
        view.update(cx, |s, _| {
            s.insert("unexpected");
            s.paste_text("unexpected".into());
            assert!(s.appearance_open());
            assert_eq!(s.weather.preview_sky(), Some(sky));
        })
        .unwrap();
        match i {
            0 => key(window, cx, "escape"),
            1 => click(window, view, cx),
            _ => {
                // No synthesized frame callbacks: a static preview finishes
                // on its own, even if the smoke window is hidden.
                let wait = Instant::now();
                while view
                    .update(cx, |s, _| s.weather.preview_sky().is_some())
                    .unwrap()
                {
                    assert!(
                        wait.elapsed() < Duration::from_secs(5),
                        "static preview never closed"
                    );
                    Timer::after(Duration::from_millis(20)).await;
                }
            }
        }
        draw(window, cx);
        draw(window, cx);
        view.update(cx, |s, _| {
            assert!(s.appearance_open());
            assert!(s.weather.preview_sky().is_none());
            assert_eq!(s.appearance.page, 0);
            if i == 0 {
                assert_eq!(s.appearance.appearance_scroll.offset(), offset);
                assert!(s.appearance.search.is_empty());
            } else {
                assert_eq!(s.appearance.search, "极光");
                assert!(s.appearance.search_focused);
            }
            s.prefs = original;
        })
        .unwrap();
        assert!(image.upgrade().is_none(), "preview texture retained");
    }
    eprintln!(
        "weather preview: aurora=true cloud=true escape=true click_handler=true reduced_auto_return=true sheet_state=true"
    );
}
