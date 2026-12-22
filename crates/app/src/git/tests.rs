use super::{
    Commit, DETAIL, DIFF, LOG, Model, Op, Ordering, PAGE, Patch, STATUS, Slot, WINDOW,
    remote_git_error,
};

#[test]
fn status_retry_keeps_the_active_commit_and_patch() {
    let mut m = Model::default();
    m.append(vec![entry()], 1, PAGE);
    m.selected = Some(entry().sha);
    m.patch = Some(Patch::new("file.c".into(), "+line".into()));
    assert!(matches!(m.status_action(true), ("刷新", Op::Refresh)));
    assert!(matches!(m.status_action(false), ("刷新", Op::Status)));
    m.fail(STATUS, "status failed".into());
    assert!(matches!(m.status_action(true), ("重试", Op::Status)));
    let token = m.start(STATUS);
    assert!(matches!(m.status_action(true), (_, Op::Status)));
    assert!(m.jobs[STATUS].finish(&token));
    assert_eq!((m.rows.len(), m.skip), (1, 1));
    assert_eq!(m.selected, Some(entry().sha));
    assert_eq!(m.patch.as_ref().unwrap().path, "file.c");
}

fn full_window() -> Model {
    let mut m = Model::default();
    m.reset();
    for _ in 0..WINDOW / PAGE {
        m.append(vec![entry(); PAGE], PAGE, PAGE);
    }
    m.selected = Some(entry().sha);
    m
}

#[test]
fn full_window_survives_failure_and_an_empty_final_page() {
    let mut m = full_window();
    assert!(!m.next_on_scroll());
    assert!(matches!(m.page_action(), Some((_, Op::More))));
    let token = m.start(LOG);
    assert_eq!(m.rows.len(), WINDOW);
    assert!(m.jobs[LOG].finish(&token));
    m.fail(LOG, "page unavailable".into());
    assert_eq!((m.rows.len(), m.skip), (WINDOW, WINDOW));
    assert!(matches!(m.page_action(), Some(("重试", Op::More))));
    let token = m.start(LOG);
    assert!(m.jobs[LOG].finish(&token));
    m.append(vec![], 0, PAGE);
    assert_eq!((m.rows.len(), m.skip), (WINDOW, WINDOW));
    assert_eq!(m.selected, Some(entry().sha));
    assert!(m.empty_message().is_none());
    assert!(m.page_action().is_none());
}

#[test]
fn sparse_search_rolls_only_on_hits_and_rejects_late_responses() {
    let mut m = full_window();
    m.search = "needle".into();
    m.rows.pop();
    let capacity = m.rows.capacity();
    let pending = m.start(LOG);
    let detail = m.start(DETAIL);
    assert!(pending.load(Ordering::Acquire));
    assert!(!m.jobs[LOG].finish(&pending));
    let diff = m.start(DIFF);
    m.append(vec![], PAGE, PAGE);
    assert_eq!(m.rows.len(), WINDOW - 1);
    assert!(!m.next_on_scroll());
    assert_eq!(m.selected, Some(entry().sha));
    let mut next = entry();
    next.sha = "a".repeat(40);
    m.append(vec![next.clone(), entry()], PAGE, PAGE);
    assert_eq!((m.rows.len(), m.skip), (2, WINDOW + 2 * PAGE));
    assert_eq!(m.rows[0].0, next);
    assert_eq!(m.rows.capacity(), capacity);
    assert!(m.selected.is_none());
    assert!(!m.jobs[DETAIL].finish(&detail));
    assert!(!m.jobs[DIFF].finish(&diff));
}

#[test]
fn initial_failure_never_claims_empty_results_and_retry_clears_only_pending_errors() {
    let mut m = Model::default();
    m.reset();
    m.fail(STATUS, "status unavailable".into());
    m.fail(LOG, "log unavailable".into());
    assert_eq!(m.empty_message(), None);
    assert_eq!(m.footer(), "提交读取失败");
    assert!(matches!(m.page_action(), Some(("重试", Op::Refresh))));
    assert!(!m.next_on_scroll());

    let token = m.start(LOG);
    assert!(m.status_error.is_some());
    assert_eq!(m.problem(), None);
    assert_eq!(m.empty_message(), Some("正在读取提交…"));
    assert!(m.page_action().is_none());
    m.start(STATUS);
    assert!(m.status_error.is_none());
    assert!(m.jobs[LOG].finish(&token));
    m.append(vec![], 0, PAGE);
    assert_eq!(m.empty_message(), Some("未找到提交"));
    assert_eq!(m.footer(), "0 条提交");
    assert!(m.page_action().is_none());
}

#[test]
fn paging_error_survives_selection_and_retries_from_last_successful_offset() {
    let mut m = Model {
        search: "foo".into(),
        ..Default::default()
    };
    m.reset();
    m.append(vec![entry()], PAGE, PAGE);
    m.fail(LOG, "connection lost".into());
    m.clear_selection();
    m.error = None;
    assert_eq!(m.problem(), Some("connection lost"));
    assert!(!m.next_on_scroll());
    assert!(matches!(m.page_action(), Some(("重试", Op::More))));
    let retry = m.start(LOG);
    assert_eq!((m.skip, m.rows.len()), (PAGE, 1));
    assert!(m.jobs[LOG].finish(&retry));
    m.append(vec![], 7, PAGE);
    assert_eq!(m.skip, PAGE + 7);
    assert!(m.problem().is_none());
    assert!(m.page_action().is_none());
}

#[test]
fn ssh_guidance_does_not_blame_credentials_for_other_git_errors() {
    let hint = remote_git_error("索引代理不可用，请核对 SSH 公钥".into());
    for part in ["后台 SSH", "公钥", "不复用终端密码", "--index-stdio v2"] {
        assert!(hint.contains(part));
    }
    let timeout = remote_git_error("索引代理响应超时，请缩小模块范围或检查工具".into());
    assert!(timeout.contains("Git 查询超时") && !timeout.contains("公钥"));
    assert!(remote_git_error("索引请求或响应无效".into()).contains("v2"));
    let denied = "仅支持项目根下的普通 .git 目录";
    assert_eq!(remote_git_error(denied.into()), denied);
}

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
        m.append(vec![], PAGE, PAGE);
        assert!(m.next_on_scroll());
    }
    m.append(vec![entry()], PAGE, PAGE);
    assert_eq!((m.skip, m.rows.len()), (5 * PAGE, 1));
    assert!(m.more);
    assert!(!m.next_on_scroll());
    m.reset();
    m.append(vec![], 2, PAGE);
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

#[test]
fn ssh_first_page_continues_from_actual_length_and_rejects_similar_prefixes() {
    let root = "/mnt/alice/operation";
    assert_eq!(super::within(root, root).as_deref(), Some(""));
    assert_eq!(
        super::within(root, "/mnt/alice/operation/kernel/drivers").as_deref(),
        Some("kernel/drivers")
    );
    assert!(super::within(root, "/mnt/alice/operation-old/kernel").is_none());
    let mut m = Model::default();
    m.append(
        vec![entry(); super::SSH_FIRST_PAGE],
        super::SSH_FIRST_PAGE,
        super::SSH_FIRST_PAGE,
    );
    assert!(m.more);
    assert_eq!(m.skip, 30);
    m.append(vec![entry(); 17], 17, PAGE);
    assert!(!m.more);
    assert_eq!(m.skip, 47);
}
