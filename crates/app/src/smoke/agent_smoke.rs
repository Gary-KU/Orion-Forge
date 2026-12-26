//! Explicit offline integration test. Both processes see only synthetic data.
use super::*;
use std::{env, fs};

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let server =
        PathBuf::from(env::var_os("FORGETERM_TEST_SFTP_SERVER").expect("local sftp-server"));
    let root = agent::fixture_root();
    let project = root.join("project");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(project.join("file.txt"), "first\n目标 🌱\n").unwrap();
    fs::write(project.join(".env"), "目标").unwrap();
    let worker = files::Worker::local_fixture(&server, &root).unwrap();
    view.update(cx, |s, cx| {
        s.jobs.file_worker = worker;
        s.browse("fixture".into(), ".".into(), cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        s.picker_key("f", cx);
        assert!(s.prompt.is_none() && s.picker.is_some());
        s.picker_key("down", cx);
        s.picker_key("enter", cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    lsp::press(window, view, "f", false, cx);
    lsp::press(window, view, "escape", false, cx);
    view.update(cx, |s, cx| {
        assert!(s.picker.is_some() && s.prompt.is_none());
        s.picker_key("f", cx);
        s.insert("目标");
        s.submit(cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let p = s.picker.as_ref().expect("missing results");
        assert!(
            matches!(p.items, picker::Choices::RemoteHits(_)),
            "{}",
            s.status
        );
        assert_eq!(p.len(), 1);
        assert!(p.label(0).0.starts_with("file.txt:2"));
        s.picker_key("enter", cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx,|s,cx|{
        assert!(matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor()==(1,0) && e.doc.line(1)=="目标 🌱"),"{}",s.status);
        assert_eq!(s.jobs.file_worker.connections(),1);
        s.reveal_remote_match(Some(agent::RemoteLocation::Search(0,"changed".into())));
        assert!(matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor()==(1,0)));
        s.disconnect_files(cx);
    }).unwrap();
    settle(window, view, cx).await;
    fs::remove_file(project.join("file.txt")).unwrap();
    fs::remove_file(project.join(".env")).unwrap();
    fs::remove_dir(project).unwrap();
    fs::remove_dir(root).unwrap();
    eprintln!(
        "remote agent UI: root_blocked=true cancel=true hidden=true hits=1 line=2 stale=true reused_sftp=1"
    );
}
