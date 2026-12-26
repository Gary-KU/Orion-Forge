//! Simulated publish acknowledgement; real local SFTP listing and GPUI tabs.
use super::*;
use std::rc::Rc;

pub(super) async fn run(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    project: &std::path::Path,
) {
    const NAME: &str = "README.ft-rev-00000000000000000000000000000001.md";
    const EXTRA: &str = "independent-change.txt";
    let before = view
        .update(cx, |s, cx| {
            let f = s.desk().unwrap().folder.clone().unwrap();
            let idx = f
                .entries
                .iter()
                .position(|e| e.name == "README.md")
                .unwrap();
            s.open_entry(&f, idx, cx);
            f
        })
        .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.active, 2);
        s.insert("revision\n");
        s.act(Action::ReviewRemote, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Some(Prompt {
            mode: Mode::Publish(review),
            ..
        }) = s.prompt.take()
        else {
            panic!("{}", s.status);
        };
        s.smoke_revision_receipt(&review, Err("fixture: write failed".into()), cx);
        assert!(Rc::ptr_eq(
            s.desk().unwrap().folder.as_ref().unwrap(),
            &before
        ));
        assert!(s.tabs[2].dirty());
        fs::write(project.join(NAME), review.edited.as_deref().unwrap()).unwrap();
        // This change is not in the receipt. It can only arrive over SFTP.
        fs::write(project.join(EXTRA), "extra\n").unwrap();
        s.smoke_revision_receipt(&review, Ok(format!("./kernel/{NAME}")), cx);
        assert_eq!(s.active, 2);
        assert_eq!(s.tabs.len(), 3);
        assert!(!s.tabs[2].dirty());
        assert_eq!(
            s.tabs[2].remote_file().unwrap().path,
            format!("./kernel/{NAME}")
        );
        let folder = s.desk().unwrap().folder.as_ref().unwrap();
        assert_eq!(folder.entries.len(), before.entries.len() + 1);
        assert!(
            folder
                .entries
                .iter()
                .any(|e| e.name == NAME && e.size == review.edited.as_ref().unwrap().len() as u64)
        );
        s.open_entry(&before, 0, cx);
        assert!(s.jobs.operation.is_none());
        // A different desk on the same alias must not receive the update.
        s.tabs[0].desk_mut().unwrap().folder = Some(before.clone());
        s.select(0);
    })
    .unwrap();
    for _ in 0..200 {
        if view
            .update(cx, |s, _| {
                s.tabs[1]
                    .desk()
                    .unwrap()
                    .folder
                    .as_ref()
                    .unwrap()
                    .entries
                    .iter()
                    .any(|e| e.name == EXTRA)
            })
            .unwrap()
        {
            break;
        }
        Timer::after(Duration::from_millis(20)).await;
    }
    view.update(cx, |s, cx| {
        assert_eq!(s.active, 0);
        assert!(Rc::ptr_eq(
            s.desk().unwrap().folder.as_ref().unwrap(),
            &before
        ));
        s.tabs[0].desk_mut().unwrap().folder = None;
        s.select(2);
        let folder = s.desk().unwrap().folder.as_ref().unwrap();
        assert_eq!(folder.entries.len(), before.entries.len() + 2);
        assert!(folder.entries.iter().any(|e| e.name == NAME));
        assert!(folder.entries.iter().any(|e| e.name == EXTRA));
        assert_eq!(s.jobs.file_worker.connections(), 1);
        s.act(Action::Close, cx);
        s.select(1);
    })
    .unwrap();
    assert_eq!(
        fs::read_to_string(project.join("README.md")).unwrap(),
        "本地隔离测试\n"
    );
    for name in [NAME, EXTRA] {
        fs::remove_file(project.join(name)).unwrap();
    }
    // Restore the listing for the following smoke cases.
    view.update(cx, |s, _| {
        s.tabs[1].desk_mut().unwrap().folder = Some(before)
    })
    .unwrap();
    eprintln!(
        "revision_refresh: simulated_ack=true local_sftp=true owner_only=true failed_unchanged=true same_tab=true original_kept=true"
    );
}
