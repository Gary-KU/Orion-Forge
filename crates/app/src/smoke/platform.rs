//! Test only a newly created SFTP directory or the explicitly configured
//! debugger fixture. Ordinary application startup never enters these paths.
use super::*;
use std::{env, fs};

pub(super) async fn sftp(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let server =
        PathBuf::from(env::var_os("FORGETERM_TEST_SFTP_SERVER").expect("local sftp-server"));
    let root = env::temp_dir().join(format!("ft-sftp-ui-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), "One").unwrap();
    fs::write(root.join("b.txt"), "工作区 🌱").unwrap();
    let worker = files::Worker::local_fixture(&server, &root).unwrap();
    view.update(cx, |s, cx| {
        s.file_worker = worker;
        s.browse("fixture".into(), ".".into(), cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert!(s.picker.is_some(), "list: {}", s.status);
        assert_eq!(s.file_worker.connections(), 1);
        s.picker_key("s", cx);
        let p = s.picker.as_ref().unwrap();
        assert_eq!(p.label(1).0, "b.txt");
        assert_eq!(p.label(2).0, "a.txt");
        s.picker_key("n", cx);
        s.insert("../invalid");
        s.submit(cx);
        assert!(matches!(
            s.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Mkdir(_))
        ));
        s.prompt.as_mut().unwrap().value = "release files".into();
        s.submit(cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert!(root.join("release files").is_dir(), "mkdir: {}", s.status);
        let p = s.picker.as_ref().unwrap();
        assert_eq!(p.label(p.selected).0, "release files/");
        s.picker_key("enter", cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.picker.as_ref().unwrap().len(), 1);
        s.picker_key("enter", cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let p = s.picker.as_mut().unwrap();
        assert_eq!(p.label(2).0, "b.txt");
        p.selected = 2;
        s.picker_key("e", cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert!(
            matches!(&s.tabs[s.active].content,Content::Code(ed) if ed.doc.line(0)=="工作区 🌱"),
            "read: {}",
            s.status
        );
        s.act(Action::RemoteParent, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.file_worker.connections(), 1);
        assert_eq!(s.picker.as_ref().unwrap().len(), 4);
        s.picker_key("d", cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert!(s.picker.is_none());
        s.act(Action::RemoteParent, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.file_worker.connections(), 2);
        assert!(s.picker.is_some());
        s.picker_key("d", cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    fs::remove_file(root.join("a.txt")).unwrap();
    fs::remove_file(root.join("b.txt")).unwrap();
    fs::remove_dir(root.join("release files")).unwrap();
    fs::remove_dir(root).unwrap();
    eprintln!(
        "sftp UI: sorted=true traversal_rejected=true mkdir=true read_utf8=true parent=true reused=1 after_disconnect=2"
    );
}

async fn wait_for_dap(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    exit: bool,
) {
    for _ in 0..1200 {
        if view
            .update(cx, |s, _| {
                !s.debugger.active() || (!exit && s.debugger.paused().is_some())
            })
            .unwrap()
        {
            draw(window, cx);
            return;
        }
        Timer::after(Duration::from_millis(20)).await;
    }
    view.update(cx, |s, _| s.end_debug()).unwrap();
    panic!("debug fixture timed out");
}

pub(super) async fn debugger(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let path = |key| PathBuf::from(env::var_os(key).expect("trusted fixture path"));
    let adapter = path("FORGETERM_LLDB_DAP");
    let program = path("FORGETERM_TEST_DEBUGGEE");
    let source = path("FORGETERM_TEST_SOURCE");
    let contents = fs::read_to_string(&source).unwrap();
    assert_eq!(
        contents.replace("\r\n", "\n"),
        include_str!("../../../../benchmarks/debuggee.rs").replace("\r\n", "\n")
    );
    let row = contents
        .lines()
        .position(|s| s.ends_with("// breakpoint"))
        .unwrap();
    let second = contents
        .lines()
        .position(|s| s.ends_with("// second breakpoint"))
        .unwrap();
    let expected = [row as u32 + 1, second as u32 + 1];
    let mut doc = Document::open(&source).unwrap();
    doc.set_cursor(second, 0);
    view.update(cx, |s, _| {
        s.tabs.push(Tab::local_document(source, doc));
        s.select(s.tabs.len() - 1);
    })
    .unwrap();
    lsp::press(window, view, "f9", false, cx);
    view.update(cx, |s, _| {
        let Content::Code(ed) = &mut s.tabs[s.active].content else {
            unreachable!()
        };
        ed.doc.set_cursor(row, 0);
    })
    .unwrap();
    lsp::press(window, view, "f9", false, cx);
    view.update(cx, |s, _| {
        let Content::Code(ed) = &s.tabs[s.active].content else {
            unreachable!()
        };
        assert_eq!(s.debugger.lines(ed), expected);
    })
    .unwrap();
    for allow in [false, true] {
        view.update(cx, |s, cx| {
            s.confirm_debug_fixture(adapter.clone(), program.clone(), cx)
        })
        .unwrap();
        settle(window, view, cx).await;
        view.update(cx, |s, _| {
            assert!(
                matches!(
                    &s.picker,
                    Some(picker::Picker {
                        items: picker::Choices::Launch(request),
                        selected: 0
                    }) if request.paths()[2].ends_with(&format!("{}, {}", expected[0], expected[1]))
                ),
                "{}",
                s.status
            )
        })
        .unwrap();
        if allow {
            lsp::press(window, view, "down", false, cx);
        }
        lsp::press(window, view, "enter", false, cx);
        if !allow {
            assert!(!view.update(cx, |s, _| s.debugger.active()).unwrap());
        }
    }
    wait_for_dap(window, view, cx, false).await;
    view.update(cx, |s, _| {
        let p = s
            .debugger
            .paused()
            .unwrap_or_else(|| panic!("start: {}", s.status));
        eprintln!(
            "DAP breakpoint: reason={} line={} stack={} variables={}",
            p.reason,
            p.line,
            p.frames.len(),
            p.variables.len()
        );
        assert_eq!(p.line as usize, row + 1);
        assert_eq!(p.reason, "breakpoint");
        assert!(!p.frames.is_empty());
        assert!(
            p.variables
                .iter()
                .any(|s| s.contains("left") && s.contains('7'))
        );
    })
    .unwrap();
    lsp::press(window, view, "f10", false, cx);
    wait_for_dap(window, view, cx, false).await;
    view.update(cx, |s, _| {
        let p = s.debugger.paused().unwrap_or_else(|| panic!("step: {}",s.status));
        assert!(p.line > expected[0] && p.line < expected[1]);
        assert_eq!(p.reason, "step");
        assert!(matches!(&s.tabs[s.active].content,Content::Code(ed) if ed.doc.cursor().0+1==p.line as usize));
        eprintln!("DAP next: reason={} line={} source_cursor=true", p.reason,p.line);
    }).unwrap();
    lsp::press(window, view, "f5", false, cx);
    wait_for_dap(window, view, cx, false).await;
    view.update(cx, |s, _| {
        let p = s
            .debugger
            .paused()
            .unwrap_or_else(|| panic!("second: {}", s.status));
        assert_eq!(p.reason, "breakpoint");
        assert_eq!(p.line, expected[1]);
        let Content::Code(ed) = &s.tabs[s.active].content else {
            unreachable!()
        };
        assert_eq!(ed.doc.cursor().0, second);
        eprintln!(
            "DAP second: reason={} line={} source_cursor=true",
            p.reason, p.line
        );
    })
    .unwrap();
    lsp::press(window, view, "f5", false, cx);
    wait_for_dap(window, view, cx, true).await;
    view.update(cx, |s, _| {
        assert_eq!(s.status, "调试程序已结束");
        eprintln!("DAP UI: default_cancel=true continue=true exited=true");
    })
    .unwrap();
    // Both saved breakpoints remain armed. Stop a second live debugger
    // while the owned target is paused and wait for teardown to complete.
    view.update(cx, |s, cx| s.confirm_debug_fixture(adapter, program, cx))
        .unwrap();
    settle(window, view, cx).await;
    lsp::press(window, view, "down", false, cx);
    lsp::press(window, view, "enter", false, cx);
    wait_for_dap(window, view, cx, false).await;
    assert!(
        view.update(cx, |s, _| s.debugger.paused().is_some())
            .unwrap()
    );
    lsp::press(window, view, "f5", true, cx);
    wait_for_dap(window, view, cx, true).await;
    view.update(cx, |s, _| {
        assert_eq!(s.status, "已停止调试");
        eprintln!("DAP UI: relaunch=true shift_f5=true stopped=true");
    })
    .unwrap();
    lsp::press(window, view, "f9", true, cx);
    view.update(cx, |s, _| {
        let Content::Code(ed) = &s.tabs[s.active].content else {
            unreachable!()
        };
        assert!(s.debugger.lines(ed).is_empty());
        eprintln!("DAP UI: multiple=true shift_f9=true cleared=true");
    })
    .unwrap();
}
