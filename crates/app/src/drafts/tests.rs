use super::*;
use core::prelude::v1::test;
use std::{
    fs,
    hash::{BuildHasher, RandomState},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "ft-drafts-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0u8)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let dir = self.0.join("drafts-v1");
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let _ = fs::remove_file(entry.path());
        }
        let _ = fs::remove_dir(dir);
        for name in ["workspace.lock", "original.rs", "copy.rs"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn example() -> Body {
    Body {
        id: Identity::Remote(RemoteFile {
            host: "fixture".into(),
            path: "./src/测试.rs".into(),
        }),
        base: digest(b"original\n"),
        cursor: (0, 1),
        text: "草稿\r\nprivate recovery sentinel\n".into(),
    }
}

#[test]
fn only_stale_leases_offer_recovery_and_corruption_is_never_overwritten() {
    let fixture = Fixture::new();
    let dir = store::directory(&fixture.0).unwrap();
    let mut slot = store::Slot::new(&dir).unwrap();
    let mut body = example();
    slot.save(&body).unwrap();
    body.text.push_str("next");
    slot.save(&body).unwrap();
    assert!(store::scan(&dir).unwrap().0.is_empty());
    drop(slot);
    let (mut records, skipped) = store::scan(&dir).unwrap();
    assert_eq!(skipped, 0);
    let (mut slot, recovered) = records.pop().unwrap();
    assert_eq!(recovered, body);
    let path = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "ftd"))
        .unwrap();
    let mut bytes = fs::read(&path).unwrap();
    #[cfg(windows)]
    assert!(!bytes.windows(25).any(|v| v == b"private recovery sentinel"));
    bytes[0] ^= 1;
    fs::write(&path, &bytes).unwrap();
    assert!(slot.save(&body).is_err());
    assert!(slot.clear().is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(store::scan(&dir).unwrap().1, 1);
}

#[test]
fn clearing_a_recovered_slot_does_not_touch_another_session() {
    let fixture = Fixture::new();
    let dir = store::directory(&fixture.0).unwrap();
    let mut first = store::Slot::new(&dir).unwrap();
    let mut second = store::Slot::new(&dir).unwrap();
    first.save(&example()).unwrap();
    second.save(&example()).unwrap();
    drop(first);
    let (mut offered, _) = store::scan(&dir).unwrap();
    assert_eq!(offered.len(), 1);
    offered.pop().unwrap().0.clear().unwrap();
    drop(second);
    assert_eq!(store::scan(&dir).unwrap().0.len(), 1);
}

#[test]
fn local_baseline_conflict_preserves_source_and_copy_never_clobbers() {
    let fixture = Fixture::new();
    let path = fixture.0.join("original.rs");
    fs::write(&path, "original\n").unwrap();
    let mut doc = Document::open(&path).unwrap();
    doc.insert("未保存");
    let tab = Tab::local_document(path.clone(), doc);
    let Content::Code(e) = &tab.content else {
        unreachable!()
    };
    let body = capture(e)().unwrap();
    let mut restored = body.local_source().unwrap().unwrap();
    body.restore(&mut restored).unwrap();
    assert!(restored.dirty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original\n");
    fs::write(&path, "external").unwrap();
    assert!(body.local_source().is_err());
    assert!(body.write_copy(&path).is_err());
    let copy = fixture.0.join("copy.rs");
    body.write_copy(&copy).unwrap();
    assert_eq!(fs::read_to_string(copy).unwrap(), "未保存original\n");
    assert_eq!(fs::read_to_string(path).unwrap(), "external");
}

#[test]
fn remote_identity_and_full_baseline_must_match_even_if_the_name_is_equal() {
    let body = example();
    let Identity::Remote(file) = &body.id else {
        unreachable!()
    };
    let mut other = file.clone();
    other.host = "unrelated".into();
    let mut tabs = vec![Tab::from_remote(other, "original\n".into()).unwrap()];
    assert_eq!(body.index(&tabs), None);
    tabs.push(Tab::from_remote(file.clone(), "changed\n".into()).unwrap());
    assert_eq!(body.index(&tabs), Some(1));
    let Content::Code(e) = &mut tabs[1].content else {
        unreachable!()
    };
    assert!(body.restore(&mut e.doc).is_err());
    assert_eq!(e.doc.export_text().unwrap(), "changed\n");
    let mut clean = Document::from_remote("original\n").unwrap();
    body.restore(&mut clean).unwrap();
    assert_eq!(clean.export_text().unwrap(), body.text);
    assert!(body.restore(&mut clean).is_err());
}

#[test]
fn mounted_draft_round_trips_without_reopening_or_trusting_a_detached_tab() {
    let fixture = Fixture::new();
    let dir = store::directory(&fixture.0).unwrap();
    let file = RemoteFile {
        host: "fixture".into(),
        path: "/mnt/板卡/kernel-6.1/drivers/gpu/drm/msm/msm_drv.c".into(),
    };
    let mut tab = Tab::from_remote(file.clone(), "original\n".into()).unwrap();
    let Content::Code(e) = &mut tab.content else {
        unreachable!()
    };
    e.doc.insert("modified ");
    let body = capture(e)().unwrap();
    let mut slot = store::Slot::new(&dir).unwrap();
    slot.save(&body).unwrap();
    drop(slot);
    let (mut records, skipped) = store::scan(&dir).unwrap();
    assert_eq!(skipped, 0);
    let (_, recovered) = records.pop().unwrap();
    assert_eq!(recovered, body);
    assert!(recovered.local_source().unwrap().is_none());
    assert_eq!(recovered.index(&[]), None);
    let detached = Tab::from_remote(file, "original\n".into()).unwrap();
    assert_eq!(recovered.index(&[detached]), None);
    let mut changed = Document::from_remote("changed\n").unwrap();
    assert!(recovered.restore(&mut changed).is_err());
    let mut clean = Document::from_remote("original\n").unwrap();
    recovered.restore(&mut clean).unwrap();
    assert_eq!(clean.export_text().unwrap(), "modified original\n");
    assert!(recovered.restore(&mut clean).is_err());
}

#[test]
fn absolute_drafts_require_an_ordinary_file_below_a_possible_project_root() {
    let mut body = example();
    for path in [
        "/",
        "/mnt/driver.c",
        "/etc/config/driver.c",
        "/mnt/board/",
        "/mnt/board//driver.c",
        "/mnt/board/../driver.c",
        "/mnt/board/.ssh/config",
        "/mnt/board/.netrc",
        "/mnt/board/id_rsa:1",
        "/mnt/board/.docker/config.json",
        "/mnt/board/dir:alias/driver.c",
        "/mnt/board/driver.c\n",
    ] {
        body.id = Identity::Remote(RemoteFile {
            host: "fixture".into(),
            path: path.into(),
        });
        assert!(body.validate().is_err(), "{path:?}");
    }
    body.id = Identity::Remote(RemoteFile {
        host: "fixture".into(),
        path: "/mnt/board/driver.c:12".into(),
    });
    assert!(body.validate().is_ok());
}

#[test]
fn sensitive_or_oversize_drafts_are_rejected() {
    for value in [
        "a\0b".into(),
        "-----BEGIN PRIVATE KEY-----".into(),
        "x".repeat(LIMIT + 1),
    ] {
        let mut body = example();
        body.text = value;
        assert!(body.validate().is_err());
    }
    let mut body = example();
    body.id = Identity::Remote(RemoteFile {
        host: "fixture".into(),
        path: "./src/.env".into(),
    });
    assert!(body.validate().is_err());
}

#[test]
fn worker_uses_the_captured_revision_then_clears_only_the_closed_buffer() {
    let fixture = Fixture::new();
    let dir = store::directory(&fixture.0).unwrap();
    let Identity::Remote(file) = example().id else {
        unreachable!()
    };
    let mut tab = Tab::from_remote(file, "original\n".into()).unwrap();
    let Content::Code(e) = &mut tab.content else {
        unreachable!()
    };
    e.doc.insert("first ");
    let stamp = Stamp::new(e);
    let job = capture(e);
    e.doc.insert("second ");
    assert!(!stamp.matches(e));
    let key = stamp.key();
    // Pre-allocate under the fixture, never resolve the user's real config.
    let slots = Slots::from([(key, store::Slot::new(&dir).unwrap())]);
    let (slots, warning) = flush(slots, vec![(key, Some(job))]);
    assert_eq!(warning, None);
    drop(slots);
    let (slot, draft) = store::scan(&dir).unwrap().0.pop().unwrap();
    assert_eq!(draft.text, "first original\n");
    assert_eq!(draft.base, digest(b"original\n"));
    let (slots, warning) = flush(Slots::from([(key, slot)]), Vec::new());
    assert!(slots.is_empty() && warning.is_none());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn owner_only_directory_and_record_permissions_are_mandatory() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let dir = store::directory(&fixture.0).unwrap();
    assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    let mut slot = store::Slot::new(&dir).unwrap();
    slot.save(&example()).unwrap();
    for e in fs::read_dir(&dir).unwrap().flatten() {
        assert_eq!(e.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(store::scan(&dir).is_err());
    assert!(slot.save(&example()).is_err());
}
