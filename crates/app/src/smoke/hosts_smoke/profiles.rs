//! Only the new, isolated hosts-probe directory. Never select a connection.
use super::*;
use forge_remote::profiles as disk;

fn session_key(s: &mut Workspace, cx: &mut Context<Workspace>, key: &str) {
    assert!(
        matches!(s.prompt.as_ref().map(|p| &p.mode), Some(Mode::Connect(f)) if f.save_on_enter())
    );
    assert!(s.session_key(
        &KeyDownEvent {
            keystroke: Keystroke {
                key: key.into(),
                modifiers: Default::default(),
                key_char: None,
            },
            is_held: false,
        },
        cx,
    ));
}

fn favorite(s: &mut Workspace, cx: &mut Context<Workspace>, target: &str, name: &str) {
    s.insert(target);
    // Advance through the real user and port fields into the display name.
    for _ in 0..3 {
        session_key(s, cx, "tab");
    }
    s.insert(name);
    session_key(s, cx, "tab");
}

async fn wait_for_save(view: &Entity<Workspace>, cx: &mut AsyncApp, count: usize) {
    for _ in 0..500 {
        if !view.update(cx, |s, _| s.session_saving()).unwrap() {
            view.update(cx, |s, _| {
                assert!(!s.session_open() && s.picker.is_none(), "{}", s.status);
                assert_eq!(s.tabs.len(), 2);
                assert!(s.tabs.iter().all(|t| matches!(t.content, Content::Code(_))));
                assert_eq!(s.jobs.file_worker.connections(), 0);
            })
            .unwrap();
            assert_eq!(disk::load().unwrap().len(), count);
            return;
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    panic!("SSH favorite writer did not finish");
}

pub(super) async fn run(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    profile: &Profile,
) {
    assert_eq!(
        env::var_os("FORGETERM_CONFIG_DIR")
            .map(PathBuf::from)
            .as_ref(),
        Some(&profile.0)
    );
    let file = profile.0.join("profiles.tsv");
    let legacy = b"ForgeTerm/1\t1\nssh\tLegacy\tlegacy.invalid\n";
    assert!(!file.try_exists().unwrap());
    fs::write(&file, legacy).unwrap();
    view.update(cx, |s, cx| {
        s.set_host_book(Vec::new(), HostBook::default());
        s.panels.section = Section::Sessions;
        s.paint.motion = Default::default();
        s.act(Action::Favorites, cx);
        assert_eq!(s.picker.as_ref().unwrap().len(), 1);
        assert_eq!(fs::read(&file).unwrap(), legacy.as_slice());
        s.act(Action::AddSsh, cx);
        favorite(s, cx, "root@board.invalid", "调试板");
        s.insert("RK3566/开发板");
    })
    .unwrap();
    show(window, cx, "profile-add-ssh").await;
    view.update(cx, |s, cx| session_key(s, cx, "enter"))
        .unwrap();
    wait_for_save(view, cx, 2).await;
    view.update(cx, |s, cx| {
        s.act(Action::Favorites, cx);
        assert_eq!(s.picker.as_ref().unwrap().len(), 2);
        s.dismiss();
        s.begin_sftp_profile(Some("RK3566/开发板".into()));
        s.insert("板端文件 | board.invalid");
    })
    .unwrap();
    show(window, cx, "profile-add").await;

    view.update(cx, |s, cx| {
        s.submit(cx);
        assert_eq!(s.picker.as_ref().unwrap().len(), 3);
        s.dismiss();
        s.new_ssh_favorite(Some("编译服务器".into()), cx);
        favorite(s, cx, "ci.invalid", "构建机");
        assert_eq!(s.prompt.as_ref().unwrap().value, "编译服务器");
    })
    .unwrap();
    show(window, cx, "profile-select-group").await;
    view.update(cx, |s, cx| s.submit(cx)).unwrap();
    wait_for_save(view, cx, 4).await;
    view.update(cx, |s, cx| {
        let items = disk::load().unwrap();
        assert_eq!(items.len(), 4);
        assert!(items[0].group.is_none());
        assert_eq!(items[1].destination, "root@board.invalid");
        assert_eq!(items[1].group.as_deref(), Some("RK3566/开发板"));
        assert_eq!(items[1].group, items[2].group);
        assert!(items[2].sftp);
        assert_eq!(items[3].group.as_deref(), Some("编译服务器"));
        assert!(
            fs::read_to_string(&file)
                .unwrap()
                .starts_with("ForgeTerm/2\t4\n")
        );
        s.edit_ssh_favorite(items[1].clone(), cx);
        session_key(s, cx, "enter");
    })
    .unwrap();
    wait_for_save(view, cx, 4).await;
    view.update(cx, |s, _| s.saved.toggle("RK3566")).unwrap();
    draw(window, cx);
    view.update(cx, |s, _| {
        s.ask(Mode::FilterProfiles);
        s.insert("rk3566 sftp");
    })
    .unwrap();
    show(window, cx, "profile-filter").await;

    view.update(cx, |s, cx| {
        assert_eq!(s.profile_matches(), "侧栏显示 1 / 4 个收藏会话");
        s.prompt_key("escape", cx);
        s.sync_profile_query();
        s.saved.toggle("RK3566");
    })
    .unwrap();
    show(window, cx, "profile-groups").await;
    // Use the real drop action, App executor and file lock. Never connect.
    for target in [Some("RK3566/开发板"), None] {
        let source = disk::load().unwrap()[0].clone();
        view.update(cx, |s, cx| {
            s.status.clear();
            s.move_profile(&source, target, cx);
        })
        .unwrap();
        for _ in 0..300 {
            if view
                .update(cx, |s, _| s.status.starts_with("Legacy 已移至"))
                .unwrap()
            {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        assert_eq!(disk::load().unwrap()[0].group.as_deref(), target);
        draw(window, cx);
    }
    eprintln!("profiles: drop_to_nested=true drop_to_ungrouped=true reload=true");
    view.update(cx, |s, cx| {
        assert_eq!(s.profile_matches(), "侧栏显示 4 / 4 个收藏会话");
        let before = fs::read(&file).unwrap();
        s.act(Action::AddSsh, cx);
        favorite(s, cx, "bad.invalid", "错误");
        s.insert("RK3566/../开发板");
        s.submit(cx);
        assert!(matches!(
            s.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Connect(f)) if f.save_on_enter() && f.error.is_some()
        ));
        s.prompt_key("escape", cx);
        assert_eq!(fs::read(&file).unwrap(), before);
        assert_eq!(s.tabs.len(), 2);
        assert!(s.tabs.iter().all(|t| matches!(t.content, Content::Code(_))));
        assert_eq!(s.jobs.file_worker.connections(), 0);
        s.status.clear();
    })
    .unwrap();
    eprintln!(
        "profiles: v1_read=true v2_upgrade=true inherited_group=true fold=true live_filter=1/4 cancel=true invalid_preserved=true connections=0 ssh_enter_save_only=true"
    );
}
