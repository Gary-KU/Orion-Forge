use super::*;
use crate::board::{Saved, Snapshot};
use std::{fs, rc::Rc};

fn sample(role: &str, value: &str) -> Option<String> {
    Some(fingerprint(
        "alice@board\n./kernel",
        role,
        &[value.as_bytes()],
    ))
}

#[test]
fn nested_four_preserve_ratios_focus_and_zoom_across_tab_reordering() {
    let tabs = [
        sample("desk", "alice@board"),
        sample("linked", "drivers/rtc/foo.c"),
        sample("serial", "COM4 115200"),
        sample("linked", "drivers/net/foo.c"),
        sample("local", "build-log.txt"),
    ];
    let reordered = [
        tabs[3].clone(),
        tabs[4].clone(),
        tabs[1].clone(),
        tabs[2].clone(),
        tabs[0].clone(),
    ];
    for (shape, restored) in [
        ("h64,v28,1,3,v77,0,2", "h64,v28,2,0,v77,4,3"),
        ("v45,1,h68,0,v34,3,2", "v45,2,h68,4,v34,0,3"),
        ("h60,1,v27,0,2", "h60,2,v27,4,3"),
    ] {
        let tree = Tree::decode(shape).unwrap();
        let Tree::Cut { pct, .. } = tree else {
            unreachable!()
        };
        for maximized in [false, true] {
            let snapshot = Snapshot {
                percent: pct,
                tree: 9,
                tab: 18,
                panes: Saved::Exact(Plan::capture(&tabs, Some(&tree), 2, maximized).unwrap()),
            };
            let payload = String::from_utf8(snapshot.bytes()).unwrap();
            assert!(payload.starts_with("board2 "));
            for raw in ["alice", "board\n", "drivers", "foo.c", "COM4", "115200"] {
                assert!(!payload.contains(raw));
            }
            let parsed = Snapshot::parse(payload.as_bytes()).unwrap();
            assert_eq!(parsed, snapshot);
            let Saved::Exact(plan) = parsed.panes else {
                unreachable!()
            };
            let resolved = plan.resolve(&reordered).unwrap();
            assert_eq!(resolved.tree.encode(), restored);
            assert_eq!(resolved.active, 3);
            assert_eq!(resolved.maximized, maximized);
            assert!(plan.resolve(&reordered[..3]).is_err());
        }
    }
}

#[test]
fn duplicate_shells_need_the_same_count_and_disconnected_tabs_do_not_match() {
    let shell = sample("shell", "CMD");
    let serial = sample("serial", "COM5 9600");
    let tabs = [shell.clone(), serial.clone(), shell.clone(), None];
    let plan = Plan::capture(&tabs, Some(&Tree::pair(2, 0, true, 44)), 2, false).unwrap();
    assert_eq!(plan.resolve(&tabs).unwrap().tree.encode(), "v44,2,0");
    assert!(plan.resolve(&tabs[..2]).is_err());
    assert!(Plan::capture(&tabs, Some(&Tree::pair(0, 3, true, 50)), 0, false).is_err());
    let plan = Plan::capture(&tabs, None, 1, false).unwrap();
    let parsed = Plan::parse(&plan.encode(), 50).unwrap();
    assert_eq!(parsed.resolve(&[serial]).unwrap().tree, Tree::Leaf(0));
    assert!(parsed.resolve(&[None]).unwrap_err().contains("串口"));
}

#[test]
fn linked_files_are_scoped_to_the_project_and_current_desk() {
    let owner = Rc::new(());
    let other = Rc::new(());
    let mut tab = Tab::from_remote(
        crate::RemoteFile {
            host: "board".into(),
            path: "./kernel/main.c".into(),
        },
        "code".into(),
    )
    .unwrap();
    let Content::Code(editor) = &mut tab.content else {
        unreachable!()
    };
    let Origin::Remote { owner: link, .. } = &mut editor.origin else {
        unreachable!()
    };
    *link = Rc::downgrade(&owner);
    let tabs = [tab];
    let known = keys(&tabs, &Rc::downgrade(&owner), "board\n./kernel");
    let plan = Plan::capture(&known, None, 0, false).unwrap();
    assert!(
        plan.resolve(&keys(&tabs, &Rc::downgrade(&other), "board\n./kernel"))
            .is_err()
    );
    assert!(
        plan.resolve(&keys(&tabs, &Rc::downgrade(&owner), "board\n./other"))
            .is_err()
    );
    assert!(plan.resolve(&known).is_ok());
}

#[test]
fn valid_checksums_do_not_allow_bad_slot_ids_shapes_or_focus() {
    let a = format!("{}:0:1", sample("desk", "A").unwrap());
    let b = format!("{}:0:1", sample("serial", "B").unwrap());
    for body in [
        format!("2 0 h40,0,1 {a} {b}"),
        format!("1 0 h40,0,0 {a} {b}"),
        format!("1 0 h40,0,1 {a} {a}"),
        format!("1 0 h40,0,1 {a}"),
        format!("1 0 h40,0,1 {a} {b} {a}"),
        format!("1 0 h39,0,1 {a} {b}"),
        format!("1 0 h40,0,1 {a} ./kernel/file.c:0:1"),
        format!("0 1 0 {a}"),
        format!("0 0 0 {a}:1"),
    ] {
        let data = format!("board2 40 1 4 {body}");
        let text = format!("{data}\n{:x}", Sha256::digest(data.as_bytes()));
        assert!(Snapshot::parse(text.as_bytes()).is_err(), "{body}");
    }
}

#[test]
fn legacy_file_is_read_in_place_and_damage_blocks_the_next_save() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = "board\n./kernel";
    let file = root.join(format!("board-{:x}.v1", Sha256::digest(project.as_bytes())));
    let data = "board1 58 3 1 8 COM4 115200";
    let text = format!("{data}\n{:x}", Sha256::digest(data.as_bytes()));
    fs::write(&file, &text).unwrap();
    let old = Snapshot::access(root, project, None).unwrap();
    assert!(matches!(old.panes, Saved::Legacy { split: 3, .. }));
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    let current = Snapshot {
        percent: 52,
        tree: 1,
        tab: 8,
        panes: Saved::Exact(Plan::capture(&[sample("desk", "board")], None, 0, false).unwrap()),
    };
    let saved = Snapshot::access(root, project, Some(current)).unwrap();
    assert_eq!(Snapshot::access(root, project, None).unwrap(), saved);
    let mut bytes = fs::read(&file).unwrap();
    bytes[8] ^= 1;
    fs::write(&file, &bytes).unwrap();
    assert!(Snapshot::access(root, project, Some(saved)).is_err());
    assert_eq!(fs::read(&file).unwrap(), bytes);
}
