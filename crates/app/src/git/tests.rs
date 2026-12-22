use super::{Commit, Model, Ordering, PAGE, Patch, Slot};

#[test]
fn reference_is_fixed_and_never_contains_return_or_interpreted_input() {
    use super::actions::reference_command;
    let sha = "a".repeat(40);
    assert_eq!(
        reference_command(&sha).unwrap(),
        format!("git show --no-ext-diff --no-textconv {sha} --")
    );
    for bad in [
        "a".repeat(7),
        format!("{}\n", "f".repeat(39)),
        format!("{};x", "f".repeat(38)),
    ] {
        assert!(reference_command(&bad).is_none())
    }
}
fn entry() -> Commit {
    Commit {
        sha: "f".repeat(40),
        parents: vec![],
        refs: vec![],
        subject: "test".into(),
        author: "Me".into(),
        time: 0,
    }
}

#[test]
fn newest_request_owns_its_slot_and_closed_views_cancel_all_work() {
    let mut slot = Slot::default();
    let old = slot.start();
    let now = slot.start();
    assert!(old.load(Ordering::Acquire));
    assert!(!slot.finish(&old));
    assert!(slot.finish(&now));
    assert!(!slot.finish(&now));
    let waiting = slot.start();
    drop(slot);
    assert!(waiting.load(Ordering::Acquire));
}
#[test]
fn sparse_message_search_advances_by_scanned_count_and_stops_after_five_pages() {
    let mut m = Model {
        search: "needle".into(),
        ..Default::default()
    };
    m.reset();
    for _ in 0..4 {
        m.append(vec![], PAGE);
        assert!(m.next_on_scroll());
    }
    m.append(vec![entry()], PAGE);
    assert_eq!((m.skip, m.rows.len()), (5 * PAGE, 1));
    assert!(m.more);
    assert!(!m.next_on_scroll());
    m.reset();
    m.append(vec![], 2);
    assert!(!m.more);
    assert_eq!(m.skip, 2);
}
#[test]
fn patch_hunks_wrap_and_never_match_added_text_or_file_headers() {
    let mut p = Patch::new(
        "a".into(),
        "--- a/a\n+++ b/a\n@@ -1 +1 @@\n+@@ text\n@@ -9 +9 @@\n-old".into(),
    );
    assert_eq!(p.hunks, vec![2, 4]);
    p.jump(false);
    assert_eq!(p.current, 1);
    p.jump(true);
    assert_eq!(p.current, 0);
    let mut binary = Patch::new("b".into(), "Binary files differ".into());
    binary.jump(true);
    assert!(binary.hunks.is_empty());
}
