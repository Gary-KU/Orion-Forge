//! A hidden smoke window does not receive compositor redraws. In a test
//! waiting for visible output, explicitly drive only a dirty visible pane.
use super::*;

pub(super) fn draw_pending(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    if view.update(cx, |s, _| {
        s.visible().into_iter().flatten().any(|i| {
            matches!(s.tabs.get(i).map(|t| &t.content), Some(Content::Shell(sh)) if sh.term.is_dirty())
        })
    }).unwrap() {
        draw(window, cx);
    }
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    draw(window, cx);
    Timer::after(Duration::from_millis(320)).await;
    draw(window, cx);
    view.update(cx, |s, _| {
        s.tabs.push(
            Tab::from_remote(
                RemoteFile {
                    host: "fixture".into(),
                    path: "./park.rs".into(),
                },
                String::new(),
            )
            .unwrap(),
        );
        s.select(1);
    })
    .unwrap();
    draw(window, cx);
    let ptr = view
        .update(cx, |s, _| {
            let Content::Shell(sh) = &mut s.tabs[0].content else {
                panic!()
            };
            assert!(sh.term.send(b"set /a 731*53\r"));
            Rc::as_ptr(&sh.frame)
        })
        .unwrap();
    let mut received = false;
    for _ in 0..150 {
        Timer::after(Duration::from_millis(20)).await;
        if view
            .update(cx, |s, _| {
                let Content::Shell(sh) = &s.tabs[0].content else {
                    panic!()
                };
                sh.term.recent_rows().iter().any(|l| l.contains("38743"))
            })
            .unwrap()
        {
            received = true;
            break;
        }
    }
    assert!(received);
    draw(window, cx);
    let contains = |frame: &Frame| {
        frame
            .lines
            .iter()
            .flatten()
            .any(|r| r.text.contains("38743"))
    };
    view.update(cx, |s, _| {
        let Content::Shell(sh) = &s.tabs[0].content else {
            panic!()
        };
        assert!(sh.term.is_dirty() && !contains(&sh.frame));
        s.select(0);
        s.tabs.pop();
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, _| {
        let Content::Shell(sh) = &s.tabs[0].content else {
            panic!()
        };
        assert_eq!(ptr, Rc::as_ptr(&sh.frame));
        assert!(contains(&sh.frame));
        s.paint.motion.count_paints();
    })
    .unwrap();
    Timer::after(Duration::from_millis(380)).await;
    draw(window, cx);
    Timer::after(Duration::from_millis(120)).await;
    let idle = motion_idle::sample(window, view, cx, Duration::from_millis(500)).await;
    idle.report();
    assert_eq!(idle.renders(), 0, "idle terminal redrew");
    assert_eq!(idle.callbacks, 0, "idle terminal notified");
    eprintln!("pull=PASS hidden_dirty=true reselect=true frame_reused=true idle_renders=0");
}
