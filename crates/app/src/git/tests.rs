use super::{
    Commit, DETAIL, DIFF, LOG, Model, Op, Ordering, PAGE, Patch, STATUS, Slot, WINDOW,
    remote_git_error, safe_rel_path,
};

#[test]
fn safe_rel_path_rejects_traversal_and_absolute_paths() {
    assert_eq!(
        safe_rel_path("base/core/java/UsbManager.java"),
        Some("base/core/java/UsbManager.java")
    );
    assert_eq!(safe_rel_path("Makefile"), Some("Makefile"));
    assert_eq!(safe_rel_path(""), None);
    assert_eq!(safe_rel_path("/etc/passwd"), None);
    assert_eq!(safe_rel_path("../secret"), None);
    assert_eq!(safe_rel_path("a/../../b"), None);
    assert_eq!(safe_rel_path("a/./b"), None);
    assert_eq!(safe_rel_path("a//b"), None);
    assert_eq!(safe_rel_path("a\\b"), None);
    assert_eq!(safe_rel_path("a\0b"), None);
}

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
    let timeout = remote_git_error("Git 查询超时，请缩小查询范围".into());
    assert!(timeout.contains("Git 查询超时") && !timeout.contains("公钥"));
    let denied = "仅支持项目根下的普通 .git 目录";
    assert_eq!(remote_git_error(denied.into()), denied);
    let outside = remote_git_error("Git 元数据超出项目授权。需自行确认".into());
    assert!(outside.contains("核对此仓库"));
    assert!(!outside.contains("Ctrl+Shift+E") && !outside.contains("公共目录"));
    assert!(!outside.contains("公钥"));
    for msg in [
        "找不到系统 Git",
        "无权读取 Git 仓库",
        "Git worktree 的公共目录或反向指针不匹配",
    ] {
        assert_eq!(remote_git_error(msg.into()), msg);
    }
    for old in ["不受支持或越界的 .git 链接", "不支持或越界的 .git 链接"] {
        let hint = remote_git_error(old.into());
        assert!(hint.contains("越界"));
        assert!(!hint.contains("代理") && !hint.contains("Ctrl+Shift+I"));
    }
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
fn ordinary_retry_cancels_inspection_and_invalidates_confirmation() {
    let mut m = Model {
        blocked: true,
        ..Default::default()
    };
    let pending = m.inspection.start();
    let review = std::rc::Rc::new(());
    let weak = std::rc::Rc::downgrade(&review);
    m.review = Some(review);
    m.start(STATUS);
    assert!(!m.blocked && !m.inspecting());
    assert!(pending.load(Ordering::Acquire));
    assert!(!m.inspection.finish(&pending));
    assert!(weak.upgrade().is_none());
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

#[test]
#[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
fn ssh_graph_identity_tracks_cwd_owner_and_binding_in_local_fixture() {
    use super::{Repo, Source, within};
    use crate::bridge::Desk;
    use forge_remote::browser::ReadSession;
    use forge_terminal::Terminal;
    use std::{env, fs, path::PathBuf};

    // Resolve an actual project capability without a network or SSH credentials.
    let server = PathBuf::from(env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
    let home = tempfile::tempdir().unwrap();
    let kernel = "alps/kernel/kernel-5.10";
    let project = home.path().join("operation");
    fs::create_dir_all(project.join(kernel).join("drivers")).unwrap();
    fs::create_dir(project.join("tools")).unwrap();
    let mut channel = ReadSession::local_fixture(&server, home.path()).unwrap();
    let root = channel.resolve_project("fixture", "./operation").unwrap();
    drop(channel);

    // Feed OSC 7 into in-memory terminals only. A host in OSC is not an owner.
    let open = || Terminal::open_remote((80, 24), Terminal::DEFAULT_TERM, true).unwrap();
    let (a, mut out_a, _input_a) = open();
    let (b, mut out_b, _input_b) = open();
    let report = |suffix: &str| format!("\x1b]7;file://ignored{}{suffix}\x07", root.physical());
    let mut first = Desk::new(root.host().into());
    let second = Desk::new(root.host().into());
    let source = |desk: &Desk, term: &Terminal| {
        let cwd = within(root.physical(), &term.working_directory()?)?;
        Some(Source::Remote(
            root.clone(),
            desk.owner(),
            desk.index.binding_id(),
            super::RemoteLocation::Shell(cwd),
        ))
    };
    out_a.feed_remote(report(&format!("/{kernel}")).as_bytes());
    out_b.feed_remote(report(&format!("/{kernel}")).as_bytes());
    let initial = source(&first, &a).unwrap();
    // A file opened through ft can be below a nested repo while the shell
    // moves elsewhere. Wait for discovery before sending the history filter.
    let file = super::RemoteLocation::File(format!("{kernel}/drivers/probe.c"));
    assert_eq!(file.cwd(), format!("{kernel}/drivers"));
    assert!(file.file_in("alps/kernel/kernel-5").is_none());
    let editor = Source::Remote(root.clone(), first.owner(), first.index.binding_id(), file);
    assert!(!editor.follows() && !editor.same(&initial));
    let mut history = Model {
        waiting_history: true,
        ..Default::default()
    };
    assert!(history.bind_repo(kernel.into(), editor.location()).unwrap());
    assert_eq!(history.path.as_deref(), Some("drivers/probe.c"));
    assert!(!history.bind_repo(kernel.into(), editor.location()).unwrap());
    assert!(history.bind_repo("alps".into(), editor.location()).is_err());
    assert_eq!(history.repository.as_deref(), Some(kernel));
    assert!(initial.same(&source(&first, &a).unwrap()));
    assert!(!initial.same(&source(&second, &b).unwrap()));
    assert!(!editor.follows_binding(&first));
    // A late response can reach check() before the next sync_ssh_graph frame.
    // It must clear the visible data, not the identity of the following tab.
    let following = Repo::new(initial.clone());
    following.model.borrow_mut().append(vec![entry()], 1, PAGE);
    following.revoke(super::REVOKED);
    assert!(following.model.borrow().rows.is_empty());
    assert!(following.can_follow(&first) && !following.can_follow(&second));
    following.pause(Some(&first), super::OUTSIDE);
    assert!(following.can_follow(&first));
    following.pause(Some(&second), super::OUTSIDE);
    assert!(!following.can_follow(&first) && !following.can_follow(&second));
    following.pause(None, super::NO_ROOT);
    assert!(!following.can_follow(&first));
    // Isolate the owner comparison from the binding generation comparison.
    let mut other_owner = initial.clone();
    let Source::Remote(_, owner, ..) = &mut other_owner else {
        unreachable!()
    };
    *owner = second.owner();
    assert!(!initial.same(&other_owner));

    out_a.feed_remote(report(&format!("/{kernel}/drivers")).as_bytes());
    let child = source(&first, &a).unwrap();
    assert!(!initial.same(&child));
    let repo = Repo::new(child);
    repo.model.borrow_mut().repository = Some(kernel.into());
    assert!(repo.caption().starts_with("kernel-5.10 "));
    out_a.feed_remote(report("/tools").as_bytes());
    assert!(!repo.source.same(&source(&first, &a).unwrap()));
    out_a.feed_remote(report("-other/tools").as_bytes());
    assert!(source(&first, &a).is_none());
    out_a.feed_remote(report(&format!("/{kernel}")).as_bytes());
    first.index = Default::default();
    assert!(!repo.can_follow(&first));
    assert!(!initial.same(&source(&first, &a).unwrap()));
}

#[test]
fn revoked_graph_clears_old_repository_and_rejects_inflight_results() {
    let repo = super::Repo::new(super::Source::Local("fixture".into()));
    let mut m = repo.model.borrow_mut();
    m.repository = Some("alps/kernel/kernel-5.10".into());
    m.append(vec![entry()], 1, PAGE);
    m.selected = Some(entry().sha);
    let pending = [STATUS, LOG, DETAIL, DIFF].map(|kind| (kind, m.start(kind)));
    drop(m);
    repo.revoke(super::REVOKED);
    let mut m = repo.model.borrow_mut();
    assert!(m.revoked && m.rows.is_empty() && m.selected.is_none() && m.repository.is_none());
    assert_eq!(m.problem(), Some(super::REVOKED));
    for (kind, token) in pending {
        assert!(token.load(Ordering::Acquire));
        assert!(!m.jobs[kind].finish(&token));
    }
}

#[test]
fn editor_history_paths_are_relative_to_the_discovered_repository() {
    use super::RemoteLocation;
    let file = RemoteLocation::File("tools/app/lib/core.rs".into());
    assert_eq!(file.cwd(), "tools/app/lib");
    assert_eq!(file.file_in("").as_deref(), Some("tools/app/lib/core.rs"));
    assert_eq!(file.file_in("tools/app").as_deref(), Some("lib/core.rs"));
    assert!(file.file_in("tools/ap").is_none());
    assert!(file.file_in("tools/other").is_none());
    assert_eq!(RemoteLocation::File("build.rs".into()).cwd(), "");
    assert!(
        RemoteLocation::Shell("tools/app".into())
            .file_in("tools")
            .is_none()
    );
}

#[test]
fn file_history_can_resolve_while_status_is_slow_or_too_large() {
    use super::{Query, RemoteLocation, SSH_FIRST_PAGE};
    let location = RemoteLocation::File("a/project/src/foo.c".into());
    for failed in [false, true] {
        let mut m = Model {
            waiting_history: true,
            ..Default::default()
        };
        let status = m.start(STATUS);
        m.reset();
        assert_eq!(
            m.next_query(true),
            Some(Query::Log {
                reference: None,
                path: None,
                skip: 0,
                limit: 1
            })
        );
        let probe = m.start(LOG);
        if failed {
            assert!(m.jobs[STATUS].finish(&status));
            m.fail(STATUS, "status too large".into());
        }
        assert!(m.loading() && m.problem().is_none());
        assert!(m.jobs[LOG].finish(&probe));
        assert!(m.bind_repo("a/project".into(), Some(&location)).unwrap());
        assert!(m.rows.is_empty() && m.skip == 0 && m.selected.is_none());
        assert_eq!(
            m.next_query(true),
            Some(Query::Log {
                reference: None,
                path: Some("src/foo.c".into()),
                skip: 0,
                limit: SSH_FIRST_PAGE
            })
        );
        assert!(m.problem().is_none());
        assert_eq!(m.status_error.is_some(), failed);
    }
}

#[test]
fn status_first_cancels_the_probe_and_ordinary_graph_skips_discovery() {
    use super::{Query, RemoteLocation, SSH_FIRST_PAGE};
    let location = RemoteLocation::File("a/project/src/foo.c".into());
    let mut m = Model::default();
    m.reset();
    for (remote, limit) in [(true, SSH_FIRST_PAGE), (false, PAGE)] {
        assert_eq!(
            m.next_query(remote),
            Some(Query::Log {
                reference: None,
                path: None,
                skip: 0,
                limit
            })
        );
    }
    m.waiting_history = true;
    let probe = m.start(LOG);
    assert!(m.bind_repo("a/other".into(), Some(&location)).is_err());
    assert!(m.waiting_history && m.path.is_none() && !probe.load(Ordering::Acquire));
    assert!(m.bind_repo("a/project".into(), Some(&location)).unwrap());
    assert!(probe.load(Ordering::Acquire));
    let history = m.start(LOG);
    assert!(!m.jobs[LOG].finish(&probe));
    assert!(!m.bind_repo("a/project".into(), Some(&location)).unwrap());
    assert!(m.jobs[LOG].finish(&history));
    assert_eq!(m.path.as_deref(), Some("src/foo.c"));
}
