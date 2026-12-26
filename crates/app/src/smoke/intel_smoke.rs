//! Explicit real CSS server exercise via a separate local agent. No SSH.
use super::*;

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    view.update(cx, |s, cx| {
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./project/theme.css".into(),
        };
        let source =
            "/*中🙂*/ :root { --accent: red; }\r\n/*中🙂*/ .card { color: var(--accent); }";
        s.tabs.push(Tab::from_remote(file, source.into()).unwrap());
        let desk = bridge::Desk::new("fixture".into());
        let owner = desk.owner();
        let Content::Shell(sh) = &mut s.tabs[0].content else {
            panic!()
        };
        sh.desk = Some(Box::new(desk));
        s.activate_remote(1, Some(owner));
        let Content::Code(e) = &mut s.tabs[1].content else {
            panic!()
        };
        e.doc.set_cursor(1, 29);
        s.act(Action::RemoteIntel(true), cx);
        assert!(
            s.jobs.operation.is_none()
                && matches!(s.prompt.as_ref().map(|p| &p.mode), Some(Mode::Intel(_)))
        );
        s.prompt_key("escape", cx);
        assert!(s.prompt.is_none() && s.jobs.operation.is_none());
        s.act(Action::RemoteIntel(true), cx);
        s.submit(cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Content::Code(e) = &s.tabs[1].content else {
            panic!()
        };
        assert_eq!(e.doc.cursor(), (0, 15), "{}", s.status);
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./project/card.css".into(),
        };
        s.tabs
            .push(Tab::from_remote(file, "/*🙂*/ .a { ".into()).unwrap());
        s.activate_remote(2, s.remote_owner("fixture"));
        let Content::Code(e) = &mut s.tabs[2].content else {
            panic!()
        };
        e.doc.set_cursor(0, usize::MAX);
        s.insert("col");
        s.act(Action::RemoteIntel(false), cx);
        s.submit(cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Some(picker::Choices::Completions { items, prefix, .. }) =
            s.picker.as_ref().map(|p| &p.items)
        else {
            panic!("{}", s.status)
        };
        assert_eq!(*prefix, 3);
        let index = items.iter().position(|i| i == "color").unwrap();
        s.picker.as_mut().unwrap().selected = index;
        s.picker_key("enter", cx);
        let Content::Code(e) = &s.tabs[2].content else {
            panic!()
        };
        assert_eq!(e.doc.line(0), "/*🙂*/ .a { color");
        assert!(e.doc.dirty());
        s.act(Action::RemoteIntel(false), cx);
        s.insert("ignored");
        s.submit(cx);
        s.act(Action::Select(0), cx);
        assert!(s.jobs.operation.is_none() && s.picker.is_none());
    })
    .unwrap();
    settle(window, view, cx).await;
    eprintln!(
        "remote language UI: explicit_consent=true cancelled=true definition_scalar=15 completion=color dirty=true switch_cancelled=true"
    );
}
