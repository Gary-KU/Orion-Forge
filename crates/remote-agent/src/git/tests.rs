use super::*;
use std::{fs, process::Command};

#[cfg(target_os = "linux")]
mod direct;

fn query() -> Query {
    Query::Log {
        reference: None,
        path: None,
        skip: 0,
        limit: 200,
    }
}

#[test]
fn git_request_whitelist_rejects_options_revision_expressions_and_private_paths() {
    for name in [
        "--output=file",
        "HEAD^",
        "HEAD..main",
        "foo.lock",
        "@{1}",
        "HEAD:secret",
        "refs/heads/a;cmd",
        "a b",
        "x\u{202e}.rs",
        "x/../y",
        "a//b",
        "refs/heads/",
    ] {
        let q = Query::Log {
            reference: Some(name.to_string()),
            path: None,
            skip: 0,
            limit: 300,
        };
        assert!(!q.valid(), "{name}");
    }
    for name in [
        "main",
        "refs/heads/feature/main",
        "HEAD",
        "refs/remotes/origin/开发",
        "v1.1-rc1",
    ] {
        assert!(reference_valid(name), "{name}");
    }
    for invalid in [
        "",
        ".",
        "x/../y",
        "/etc/passwd",
        ".git/objects",
        "foo/.env",
        "key.pem",
        "secret/id_rsa",
        "a\u{202e}.c",
        "--help",
        "a\\b",
        "c:/",
        "src/LpT1.txt",
        "com9",
        "conin$",
        "nul",
        "src//*",
        ":(top)foo",
    ] {
        assert!(
            !Query::Diff {
                sha: None,
                path: invalid.into()
            }
            .valid(),
            "{invalid}"
        );
    }
    for value in [
        "",
        "abcdef",
        "head1234",
        "abcdef01234567890123456789012345678901234",
        "1234567^",
        "1234567\n",
    ] {
        assert!(!Query::Detail { sha: value.into() }.valid(), "{value}");
    }
    for (limit, skip) in [(0, 0), (301, 0), (1, usize::MAX)] {
        assert!(
            !Query::Log {
                limit,
                skip,
                reference: None,
                path: None
            }
            .valid()
        );
    }
    assert!(
        Query::Detail {
            sha: "ABCDEF0".into()
        }
        .valid()
    );
    assert!(
        Query::Log {
            limit: 300,
            skip: 200,
            reference: Some("HEAD".into()),
            path: Some("drivers/gpu/drm".into())
        }
        .valid()
    );
    assert!(
        serde_json::from_str::<Query>(
            r#"{"Diff":{"sha":null,"path":"a.c","options":["--ext-diff"]}}"#
        )
        .is_err()
    );
    assert!(serde_json::from_str::<Query>(r#"{"Reset":{"sha":"ab12345"}}"#).is_err());
}

#[test]
fn wire_checks_match_query_type_size_sha_and_printable_text() {
    let q = Query::Diff {
        sha: None,
        path: "foo.c".into(),
    };
    assert!(!Reply::Log(Vec::new()).valid_for(&q));
    for text in [
        "\u{1b}]52;abc\u{7}",
        "a\u{202e}b",
        "SECRET PRIVATE KEY-----",
        &"x".repeat(DIFF + 1),
    ] {
        assert!(!Reply::Diff(text.into()).valid_for(&q));
    }
    assert!(Reply::Diff("diff --git\n+\tprint\n".into()).valid_for(&q));
    let commit = Commit {
        sha: "b".repeat(40),
        subject: "hello".into(),
        author: "me".into(),
        time: 42,
        parents: vec![],
        refs: vec![],
    };
    let detail = Reply::Detail(Detail {
        commit: commit.clone(),
        message: "ok".into(),
        files: vec![],
    });
    assert!(!detail.valid_for(&Query::Detail { sha: "c".repeat(7) }));
    assert!(detail.valid_for(&Query::Detail { sha: "b".repeat(7) }));
    assert!(!Reply::Log(vec![commit.clone(); 201]).valid_for(&query()));
    let mut unsafe_commit = commit;
    unsafe_commit.parents.push("-bad".into());
    assert!(!Reply::Log(vec![unsafe_commit]).valid_for(&query()));
}

#[test]
fn truncated_or_inconsistent_records_are_invalid() {
    assert!(parse::log("abc\0\0", 1, None).is_err());
    assert!(parse::log("no-trailing-nul", 1, None).is_err());
    assert!(parse::status("# branch.head main\0").is_err());
    assert!(parse::detail("abc\0\0\0s\0a\x001\0msg\0\n:foo A\0doc\x001\t0\tother\0").is_err());
}

#[test]
fn porcelain_v2_preserves_conflicts_deletions_and_renames_with_spaces() {
    let header = "# branch.oid (initial)\0# branch.head main\0";
    let rows = concat!(
        "u UU N... 100644 100644 100644 100644 a b c src/conflict file.c\0",
        "1 .D N... 100644 100644 000000 a b src/deleted file.c\0",
        "2 R. N... 100644 100644 100644 a b R100 after.c\0before.c\0",
    );
    let status = parse::status(&format!("{header}{rows}")).unwrap();
    let changes: Vec<_> = status
        .files
        .iter()
        .map(|ch| (ch.status, ch.path.as_str(), ch.old_path.as_deref()))
        .collect();
    assert_eq!(
        changes,
        vec![
            ('U', "src/conflict file.c", None),
            ('D', "src/deleted file.c", None),
            ('R', "after.c", Some("before.c"))
        ]
    );
}

#[test]
fn search_cursor_cannot_overrun_requested_page_or_smuggle_fields() {
    let q = |search: &str| Query::Search {
        reference: Some("HEAD".into()),
        path: None,
        skip: 0,
        limit: 2,
        search: search.into(),
    };
    for bad in [" \t", "\u{1b}A", "\u{202e}A", &"a".repeat(257)] {
        assert!(!q(bad).valid());
    }
    let query = q("probe");
    assert!(query.valid());
    assert!(
        !Reply::Search {
            entries: vec![],
            scanned: 3
        }
        .valid_for(&query)
    );
    assert!(
        Reply::Search {
            entries: vec![],
            scanned: 2
        }
        .valid_for(&query)
    );
    assert!(!Reply::Log(vec![]).valid_for(&query));
}

fn git(root: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).env_clear();
    for key in ["PATH", "SystemRoot", "WINDIR", "TEMP", "TMP", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let out = cmd
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", root)
        .args([
            "-c",
            "user.name=Local Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    d
}

#[test]
fn search_filters_full_messages_author_and_sha_by_page_without_git_patterns() {
    let d = repo();
    let root = d.path();
    git(
        root,
        &[
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            "first",
            "-m",
            "body\nRockChip 驱动",
        ],
    );
    git(root, &["commit", "--allow-empty", "-q", "-m", "second"]);
    let page = |skip: usize, limit: usize, needle: &str| {
        let q = Query::Search {
            reference: None,
            path: None,
            skip,
            limit,
            search: needle.into(),
        };
        let Reply::Search { entries, scanned } = local(root, &q, || false).unwrap() else {
            panic!()
        };
        (entries, scanned)
    };
    assert_eq!(page(0, 1, "rockchip"), (vec![], 1));
    let (matches, scanned) = page(1, 2, "rockchip 驱动");
    assert_eq!(scanned, 1);
    assert_eq!(matches[0].subject, "first");
    assert_eq!(page(0, 2, "local fixture").0.len(), 2);
    let sha = &matches[0].sha;
    assert_eq!(page(0, 2, &sha[..10].to_uppercase()).0, matches);
    assert_eq!(page(0, 2, ".*"), (vec![], 2));
    assert_eq!(page(0, 2, "--output=sentinel"), (vec![], 2));
    assert!(!root.join("sentinel").exists());
    let Reply::Detail(d) = local(root, &Query::Detail { sha: sha.clone() }, || false).unwrap()
    else {
        panic!()
    };
    assert!(d.files.is_empty());
}

#[test]
fn merge_topology_and_first_parent_changes_agree() {
    let d = repo();
    let root = d.path();
    let add = |path: &str| {
        fs::write(root.join(path), "int value;\n").unwrap();
        git(root, &["add", "--", path]);
        git(root, &["commit", "-q", "-m", path]);
    };
    add("base.c");
    git(root, &["checkout", "-q", "-b", "feature"]);
    add("feature.c");
    git(root, &["checkout", "-q", "main"]);
    add("other.c");
    git(root, &["merge", "-q", "--no-ff", "-m", "merge", "feature"]);
    let Reply::Log(log) = local(root, &query(), || false).unwrap() else {
        panic!()
    };
    assert_eq!(log[0].parents.len(), 2);
    assert_eq!(log.len(), 4);
    let sha = log[0].sha.clone();
    let Reply::Detail(detail) = local(root, &Query::Detail { sha: sha.clone() }, || false).unwrap()
    else {
        panic!()
    };
    assert_eq!(detail.commit.parents, log[0].parents);
    assert_eq!(detail.files.len(), 1);
    assert_eq!(detail.files[0].path, "feature.c");
    let Reply::Diff(diff) = local(
        root,
        &Query::Diff {
            sha: Some(sha),
            path: "feature.c".into(),
        },
        || false,
    )
    .unwrap() else {
        panic!()
    };
    assert!(diff.contains("+int value;"), "{diff}");
}

#[test]
fn real_git_reads_pages_status_renames_and_diffs_without_changing_index() {
    let d = repo();
    let root = d.path();
    let get = |q: Query| local(root, &q, || false).unwrap();
    let Reply::Status(empty) = get(Query::Status) else {
        panic!()
    };
    assert_eq!(empty.branch, "main");
    assert!(empty.head.is_none());
    fs::create_dir(root.join("src")).unwrap();
    let file = "src/a file.c";
    let renamed = "src/驱动.c";
    fs::write(root.join(file), "first\nsecond\nthird\n").unwrap();
    git(root, &["add", "--", file]);
    git(root, &["commit", "-q", "-m", "initial", "-m", "body"]);
    git(root, &["mv", "--", file, renamed]);
    git(root, &["commit", "-q", "-m", "renamed"]);
    fs::write(root.join(renamed), "first\nchanged\nthird\n").unwrap();
    git(root, &["add", "--", renamed]);
    git(root, &["commit", "-q", "-m", "modified"]);
    fs::write(root.join(renamed), "first\nworking\nthird\n").unwrap();
    fs::write(root.join("new.c"), "new text\n").unwrap();
    fs::write(root.join(".env"), "private\n").unwrap();
    let before = fs::read(root.join(".git/index")).unwrap();
    let Reply::Status(status) = get(Query::Status) else {
        panic!()
    };
    assert_eq!(status.files.len(), 2, "{status:?}");
    assert!(
        status
            .files
            .iter()
            .any(|c| c.status == 'M' && c.path == renamed)
    );
    assert!(
        status
            .files
            .iter()
            .any(|c| c.status == 'A' && c.path == "new.c")
    );
    let Reply::Log(log) = get(query()) else {
        panic!()
    };
    assert_eq!(log.len(), 3);
    assert_eq!(status.head.as_ref(), Some(&log[0].sha));
    assert!(log[0].refs.iter().any(|r| r.contains("HEAD")));
    let q = Query::Log {
        reference: Some("HEAD".into()),
        path: Some("src".into()),
        skip: 1,
        limit: 1,
    };
    let Reply::Log(page) = get(q) else { panic!() };
    assert_eq!(page[0].sha, log[1].sha);
    for (i, expected) in ['M', 'R', 'A'].into_iter().enumerate() {
        let sha = log[i].sha[..10].to_string();
        let Reply::Detail(detail) = get(Query::Detail { sha: sha.clone() }) else {
            panic!()
        };
        assert_eq!(detail.files.len(), 1);
        let change = &detail.files[0];
        assert_eq!(change.status, expected);
        assert_eq!(change.added, Some([1, 0, 3][i]));
        assert_eq!(change.deleted, Some([1, 0, 0][i]));
        if i == 1 {
            assert_eq!(change.old_path.as_deref(), Some(file));
        }
        if i == 2 {
            assert!(detail.message.contains("body"));
        }
        let Reply::Diff(diff) = get(Query::Diff {
            sha: Some(sha),
            path: change.path.clone(),
        }) else {
            panic!()
        };
        assert!(
            diff.contains(["+changed", "rename from", "+first"][i]),
            "{diff}"
        );
    }
    for (path, expected) in [(renamed, "+working"), ("new.c", "+new text")] {
        let Reply::Diff(diff) = get(Query::Diff {
            sha: None,
            path: path.into(),
        }) else {
            panic!()
        };
        assert!(diff.contains(expected), "{diff}");
    }
    assert_eq!(before, fs::read(root.join(".git/index")).unwrap());
    assert!(!root.join(".git/index.lock").exists());
}

#[test]
fn config_redirects_alternates_and_filters_are_rejected_before_git() {
    let tmp = repo();
    let root = tmp.path();
    let config = root.join(".git/config");
    let original = fs::read(&config).unwrap();
    for text in [
        "[includeIf \"gitdir:./\"]\npath=outside\n",
        "[InClUde]\npath=../config",
        "[filter.foo]\nclean=bad",
        "[FILTER \"any\"]\nprocess=bad",
        "[core]\nworktree=/outside",
    ] {
        fs::write(&config, text).unwrap();
        assert!(
            local(root, &Query::Status, || false)
                .unwrap_err()
                .contains("不允许")
        );
    }
    fs::write(config, original).unwrap();
    fs::write(root.join(".git/objects/info/alternates"), "outside").unwrap();
    assert!(local(root, &query(), || false).is_err());
    assert!(local(root, &query(), || true).unwrap_err().contains("取消"));
}

#[test]
fn external_renderers_are_disabled_and_large_or_undeclared_diffs_refused() {
    let tmp = repo();
    let root = tmp.path();
    fs::write(root.join("main.c"), "original\n").unwrap();
    git(root, &["add", "main.c"]);
    git(root, &["commit", "-q", "-m", "base"]);
    fs::write(root.join(".gitattributes"), "*.c diff=external\n").unwrap();
    fs::write(root.join("main.c"), "working\n").unwrap();
    fs::write(root.join("large.c"), vec![b'a'; DIFF + 1]).unwrap();
    let path = root.join(".git/config");
    let mut config = fs::read_to_string(&path).unwrap();
    // These executables intentionally do not exist. Neither an external diff
    // nor a textconv call could return the native patch asserted below.
    config.push_str(concat!(
        "\n[diff \"external\"]\n",
        "command = unavailable-forge-diff\n",
        "textconv = unavailable-forge-converter\n",
        "[core]\nfsmonitor = unavailable-forge-monitor\n"
    ));
    fs::write(path, config).unwrap();
    let diff = |path: &str| {
        local(
            root,
            &Query::Diff {
                sha: None,
                path: path.into(),
            },
            || false,
        )
    };
    let Reply::Diff(body) = diff("main.c").unwrap() else {
        panic!()
    };
    assert!(body.contains("+working"), "{body}");
    assert!(diff("absent.c").is_err());
    assert_eq!(diff("large.c").unwrap_err(), LARGE);
}

#[cfg(unix)]
#[test]
fn link_ancestors_are_rejected() {
    let tmp = repo();
    let root = tmp.path();
    std::os::unix::fs::symlink(root.parent().unwrap(), root.join("link")).unwrap();
    let q = Query::Log {
        path: Some("link/target".into()),
        reference: None,
        skip: 0,
        limit: 1,
    };
    assert!(local(root, &q, || false).is_err());
}

fn location(path: &str) -> Target {
    Target {
        cwd: path.into(),
        tracked_only: true,
        expected: None,
    }
}
#[test]
fn ssh_literal_round_trips_only_for_the_original_host_and_repository() {
    let root = "/mnt/disk/dev/operation/android/kernel";
    let raw = "../../.allgitrepositories/android-kernel.git";
    let target = location("drivers");
    let mut grant = External::from_literal(root, "/home/user", &target, "", raw).unwrap();
    grant.pin_host("build");
    assert!(!grant.clone().take_host("other"));
    assert!(grant.take_host("build"));
    assert_eq!(
        grant.literal(&location("drivers/net")).as_deref(),
        Some(raw)
    );
    assert!(grant.literal(&location("../other")).is_none());
    let mut nested = location("drivers/net");
    nested.expected = Some("drivers".into());
    assert!(grant.literal(&nested).is_none());
    let target = location("src/child");
    let grant = External::from_literal(
        root,
        "/home/user",
        &target,
        "src",
        "../../../.allgitrepositories/archive.git",
    )
    .unwrap();
    assert_eq!(
        grant.literal(&target).as_deref(),
        Some("../../../.allgitrepositories/archive.git")
    );
}

#[test]
fn git_cwd_stops_at_nearest_repo_and_never_crosses_grant() {
    let tmp = repo();
    let top = tmp.path();
    let nested = top.join("alps/kernel");
    fs::create_dir_all(nested.join("drivers/gpu")).unwrap();
    let mut target = location("alps/kernel/drivers/gpu");
    let read = |base: &Path, t: &Target| scoped(base, t, &Query::Status, || false);
    assert!(
        read(&top.join("alps"), &location("kernel"))
            .unwrap_err()
            .contains("没有 Git")
    );
    assert_eq!(read(top, &target).unwrap().0, "");
    git(&nested, &["init", "-q", "-b", "kernel"]);
    fs::write(nested.join("untracked.c"), "untracked").unwrap();
    let (dir, Reply::Status(stat)) = read(top, &target).unwrap() else {
        panic!()
    };
    assert_eq!(dir, "alps/kernel");
    assert_eq!(stat.branch, "kernel");
    assert!(stat.files.is_empty());
    target.tracked_only = false;
    let (_, Reply::Status(all)) = read(top, &target).unwrap() else {
        panic!()
    };
    assert_eq!(all.files[0].path, "untracked.c");
    target.expected = Some(String::new());
    assert!(read(top, &target).is_err());
    fs::write(nested.join("drivers/.git"), "gitdir: /tmp/fake").unwrap();
    assert!(read(top, &location("alps/kernel/drivers")).is_err());
    for invalid in [
        "..",
        "a//b",
        "/abs",
        "x/../kernel",
        ".git",
        "alps/unknown",
        "a\\b",
        "--git-dir",
    ] {
        assert!(read(top, &location(invalid)).is_err());
    }
}
#[cfg(unix)]
#[test]
fn git_cwd_uses_actual_in_grant_link_not_the_name_of_the_worktree() {
    use std::os::unix::fs::symlink;
    let tmp = repo();
    let top = tmp.path();
    let inner = top.join("alps/kernel-5.10");
    fs::create_dir_all(inner.join("drivers")).unwrap();
    git(&inner, &["init", "-q", "-b", "board"]);
    git(&inner, &["commit", "-q", "--allow-empty", "-m", "kernel"]);
    let store = top.join(".allgitrepositories");
    fs::create_dir(&store).unwrap();
    let real = store.join("alps-kernel-5.10.git");
    let link = inner.join(".git");
    fs::rename(&link, &real).unwrap();
    symlink("../../.allgitrepositories/alps-kernel-5.10.git", &link).unwrap();
    let target = location("alps/kernel-5.10/drivers");
    let (dir, Reply::Log(page)) = scoped(top, &target, &query(), || false).unwrap() else {
        panic!()
    };
    assert_eq!(dir, "alps/kernel-5.10");
    assert_eq!(page[0].subject, "kernel");
    assert!(scoped(&inner, &location("drivers"), &query(), || false).is_err());
    symlink("alps", top.join("alias")).unwrap();
    assert!(scoped(top, &location("alias/kernel-5.10"), &query(), || false).is_err());
    fs::rename(&real, store.join("other.git")).unwrap();
    symlink("other.git", &real).unwrap();
    assert!(scoped(top, &target, &query(), || false).is_err());
    fs::remove_file(&link).unwrap();
    symlink("../../.allgitrepositories/other.git", &link).unwrap();
    // A different name is legitimate. The target must itself be a real
    // repository, not just an existing directory (or a second redirect).
    assert_eq!(
        scoped(top, &target, &query(), || false).unwrap().1,
        Reply::Log(page)
    );
    fs::rename(store.join("other.git"), store.join("archive")).unwrap();
    fs::create_dir(store.join("other.git")).unwrap();
    assert!(scoped(top, &target, &query(), || false).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn android_external_grant_is_explicit_and_rechecked_at_each_query() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let top = tmp
        .path()
        .canonicalize()
        .unwrap()
        .join("RK356x/AN14/operation");
    let tree = top.join("android/kernel-6.1");
    let marker = tree.join(".git");
    let store = top.join(".allgitrepositories");
    let real = store.join("android-kernel-6.1.git");
    let target = location("drivers/gpu");
    let base = tmp.path().canonicalize().unwrap();
    let login = base.to_str().unwrap();
    fs::create_dir_all(tree.join(&target.cwd)).unwrap();
    git(&tree, &["init", "-q", "-b", "board"]);
    git(&tree, &["commit", "-q", "--allow-empty", "-m", "android"]);
    let saved = top.join("saved");
    fs::rename(&marker, &saved).unwrap();
    let raw = "../../.allgitrepositories/android-kernel-6.1.git";
    symlink(raw, &marker).unwrap();
    // Even a dangling link can be inspected. No target is required until approval.
    let grant = inspect(&tree, login, &target).unwrap();
    assert_eq!(grant.repo, "");
    assert_eq!(grant.metadata, real.to_str().unwrap());
    let read = || run(&tree, &target, &query(), Some(&grant), || false);
    assert!(read().is_err());
    fs::create_dir(&store).unwrap();
    fs::rename(&saved, &real).unwrap();
    let denied = scoped(&tree, &target, &query(), || false).unwrap_err();
    assert!(denied.starts_with("Git 元数据超出项目授权"));
    // A deep redirect in an unused bucket must not cause a whole-store
    // preflight walk. Actual opens are confined by the child policy.
    let bucket = real.join("objects/ab");
    fs::create_dir_all(&bucket).unwrap();
    symlink(&top, bucket.join("unused")).unwrap();
    let first = read();
    let isolated = match first {
        Ok((_, Reply::Log(rows))) => {
            assert_eq!(rows[0].subject, "android");
            assert!(
                run(&tree, &location("drivers"), &query(), Some(&grant), || {
                    false
                })
                .is_ok()
            );
            assert!(run(&tree, &target, &Query::Status, Some(&grant), || false).is_ok());
            let sha = &rows[0].sha;
            let commit = real.join("objects").join(&sha[..2]).join(&sha[2..]);
            let outside = top.join("outside-object");
            fs::rename(&commit, &outside).unwrap();
            symlink(&outside, &commit).unwrap();
            assert!(read().is_err());
            fs::remove_file(&commit).unwrap();
            fs::rename(outside, commit).unwrap();
            true
        }
        Err(error) => {
            assert!(error.contains("Landlock"), "{error}");
            false
        }
        _ => panic!(),
    };
    assert!(local(&tree, &query(), || false).is_err());
    let nested = tree.join("drivers/.git");
    symlink(
        "../../../.allgitrepositories/android-kernel-6.1.git",
        &nested,
    )
    .unwrap();
    assert!(
        run(&tree, &location("drivers"), &query(), Some(&grant), || {
            false
        })
        .is_err()
    );
    assert!(read().is_err());
    fs::remove_file(nested).unwrap();
    let alias = real.join("refs/heads/alias");
    symlink("board", &alias).unwrap();
    assert!(read().unwrap_err().contains("不安全"));
    fs::remove_file(alias).unwrap();
    for redirect in [
        "commondir",
        "gitdir",
        "objects/info/alternates",
        "config.worktree",
    ] {
        let path = real.join(redirect);
        fs::write(&path, "../other.git").unwrap();
        assert!(read().is_err(), "{redirect}");
        fs::remove_file(path).unwrap();
    }
    fs::rename(&store, &saved).unwrap();
    symlink("saved", &store).unwrap();
    assert_eq!(inspect(&tree, login, &target).unwrap(), grant);
    assert!(read().is_err());
    fs::remove_file(&store).unwrap();
    fs::rename(&saved, &store).unwrap();
    fs::rename(&real, store.join("other.git")).unwrap();
    fs::remove_file(&marker).unwrap();
    symlink("../../.allgitrepositories/other.git", &marker).unwrap();
    assert!(read().is_err());
    let next = inspect(&tree, login, &target).unwrap();
    let result = run(&tree, &target, &query(), Some(&next), || false);
    if isolated {
        assert!(result.is_ok());
    } else {
        assert!(result.unwrap_err().contains("Landlock"));
    }
    fs::remove_file(&marker).unwrap();
    fs::write(&marker, format!("gitdir: {raw}\n")).unwrap();
    assert!(inspect(&tree, login, &target).is_err());
}

#[test]
fn external_candidate_requires_a_strict_relative_link_and_safe_common_project() {
    let valid = "../../.allgitrepositories/unrelated-name.git";
    let target = location("drivers");
    let candidate = |base: &str, raw: &str| {
        External::from_literal(
            &format!("{base}/android/kernel"),
            "/home/user",
            &target,
            "",
            raw,
        )
    };
    let base = "/home/user/operation";
    assert!(candidate(base, valid).is_some());
    for unsafe_base in [
        "",
        "/home",
        "/home/user",
        "/etc/project",
        "/proc/self",
        "/root/src",
    ] {
        assert!(candidate(unsafe_base, valid).is_none());
    }
    for bad in [
        "/home/user/operation/.allgitrepositories/a.git",
        "./../../.allgitrepositories/a.git",
        "../.././.allgitrepositories/a.git",
        "../..//.allgitrepositories/a.git",
        "../../other/../.allgitrepositories/a.git",
        "../../.allgitrepositories/a.git/",
        "../../.allgitrepositories/a/b.git",
        "../../.allgitrepositories/../b.git",
        "../../.allgitrepositories/.git",
        "../../.allgitrepositories/b.git\n",
        "../../.allgitrepositories/b.git\\c.git",
        "../../../.allgitrepositories/a.git",
    ] {
        assert!(candidate(base, bad).is_none(), "{bad:?}");
    }
}

#[cfg(unix)]
#[test]
fn git_cwd_nested_split_store_needs_common_grant_even_for_subdirectories() {
    use std::os::unix::fs::symlink;
    let tmp = repo();
    let top = tmp.path();
    let tree = top.join("alps/kernel/kernel-5.10");
    fs::create_dir_all(tree.join("drivers/gpu")).unwrap();
    git(&tree, &["init", "-q", "-b", "board"]);
    git(&tree, &["commit", "-q", "--allow-empty", "-m", "nested"]);
    let store = top.join(".allgitrepositories");
    fs::create_dir(&store).unwrap();
    let real = store.join("alps-kernel-5.10.git");
    let marker = tree.join(".git");
    fs::rename(&marker, &real).unwrap();
    symlink("../../../.allgitrepositories/alps-kernel-5.10.git", &marker).unwrap();
    let target = location("alps/kernel/kernel-5.10/drivers/gpu");
    let (dir, Reply::Log(rows)) = scoped(top, &target, &query(), || false).unwrap() else {
        panic!()
    };
    assert_eq!(dir, "alps/kernel/kernel-5.10");
    assert_eq!(rows[0].subject, "nested");
    let result = scoped(&tree, &location("drivers/gpu"), &query(), || false);
    assert!(result.unwrap_err().contains("超出项目授权"));
    fs::remove_file(&marker).unwrap();
    symlink(&real, &marker).unwrap();
    assert!(scoped(top, &target, &Query::Status, || false).is_ok());
    assert!(
        local(&tree, &Query::Status, || false)
            .unwrap_err()
            .contains("超出项目授权")
    );
    fs::write(real.join("objects/info/alternates"), "../elsewhere").unwrap();
    assert!(scoped(top, &target, &query(), || false).is_err());
}

#[test]
fn gitfile_accepts_real_independent_names_and_rejects_escapes_and_malformed_files() {
    let tmp = repo();
    let top = tmp.path();
    let tree = top.join("service");
    fs::create_dir(&tree).unwrap();
    git(&tree, &["init", "-q", "-b", "app"]);
    git(&tree, &["commit", "-q", "--allow-empty", "-m", "service"]);
    let marker = tree.join(".git");
    let store = top.join("pool 37");
    fs::rename(&marker, &store).unwrap();
    let target = location("service");
    let read = || scoped(top, &target, &query(), || false);
    for raw in [
        "../pool 37".to_owned(),
        store.to_str().unwrap().replace('\\', "/"),
    ] {
        fs::write(&marker, format!("gitdir: {raw}\r\n")).unwrap();
        let (dir, Reply::Log(page)) = read().unwrap() else {
            panic!()
        };
        assert_eq!(dir, "service");
        assert_eq!(page[0].subject, "service");
        assert!(
            local(&tree, &query(), || false)
                .unwrap_err()
                .contains("超出项目授权")
        );
    }
    for bad in [
        "gitdir: ",
        "gitdir: ../",
        "gitdir: ../missing/../pool 37",
        "gitdir: ../pool 37\nignored",
        "gitdir: ../pool 37\0",
        "gitdir: ../pool 37\u{202e}",
        "gitdir: .git",
        "gitdir: ../pool 37/objects",
        "other: ../pool 37",
    ] {
        fs::write(&marker, bad).unwrap();
        assert!(read().is_err(), "{bad:?}");
    }
    fs::write(&marker, format!("gitdir: {}", "x".repeat(4097))).unwrap();
    assert!(read().is_err());
    fs::write(&marker, "gitdir: ../../not-even-present").unwrap();
    assert!(read().unwrap_err().contains("超出项目授权"));
}

#[test]
fn linked_worktree_requires_both_pointers_and_checks_common_config() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let main = root.join("main");
    let linked = root.join("checkout");
    fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "initial"]);
    git(
        &main,
        &["worktree", "add", "-q", "-b", "feature", "../checkout"],
    );
    git(
        &linked,
        &["commit", "-q", "--allow-empty", "-m", "feature-only"],
    );
    let target = location("checkout");
    let read = || scoped(root, &target, &query(), || false);
    let (_, Reply::Log(page)) = read().unwrap() else {
        panic!()
    };
    assert_eq!(page[0].subject, "feature-only");
    let (_, Reply::Status(status)) = scoped(root, &target, &Query::Status, || false).unwrap()
    else {
        panic!()
    };
    assert_eq!(status.branch, "feature");
    assert!(
        local(&linked, &query(), || false)
            .unwrap_err()
            .contains("超出项目授权")
    );
    let common = main.join(".git");
    let admin = common.join("worktrees/checkout");
    let back = admin.join("gitdir");
    let before = fs::read(&back).unwrap();
    fs::write(&back, "wrong/.git").unwrap();
    assert!(read().unwrap_err().contains("worktree"));
    fs::write(&back, before).unwrap();
    fs::write(common.join("config"), "[include]\npath=../untrusted").unwrap();
    assert!(read().is_err());
    fs::write(admin.join("commondir"), "../../../../../../outside").unwrap();
    assert!(read().unwrap_err().contains("超出项目授权"));
}
