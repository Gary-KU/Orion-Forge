//! Exercise the real host editor and disk writer with synthetic aliases only.
//! Run with FORGETERM_CONFIG_DIR=$TEMP/hosts-probe-<unique suffix>. The
//! launcher must set both variables before GPUI starts its worker threads.
use super::*;
use crate::{
    hosts::{HostBook, HostEntry},
    hub::{Menu, Op, Page},
};
use std::{env, fs};

mod profiles;

const TELEMETRY: &str = "use std::time::Duration;

const INTERVAL: Duration = Duration::from_millis(50);

pub fn sample(values: &[f32]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    let sum: f32 = values.iter().sum();
    Some(sum / values.len() as f32)
}
";
const DASHBOARD: &str = ".panel {
    display: grid;
    gap: 16px;
    padding: 24px;
    color: #dce2eb;
}

.panel > header {
    font-weight: 500;
    letter-spacing: 0.03em;
}
";

pub(super) struct Profile(PathBuf);

impl Profile {
    pub(super) fn create() -> Self {
        let dir = env::var_os("FORGETERM_CONFIG_DIR")
            .map(PathBuf::from)
            .expect(
                "set FORGETERM_CONFIG_DIR to a new hosts-probe-* under the temporary directory",
            );
        let temp = env::temp_dir();
        assert!(dir.is_absolute() && dir.parent() == Some(temp.as_path()));
        assert!(
            dir.file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("hosts-probe-"))
                .is_some_and(
                    |s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                )
        );
        assert_eq!(layout::config_directory().unwrap(), dir);
        layout::inspect(&dir, false, true).expect("ordinary local profile path");
        fs::create_dir(&dir).expect("probe directory must not exist");
        Self(dir)
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        for name in [
            "ssh-hosts-v1",
            "profiles.tsv",
            "devices-v1",
            "profiles.lock",
            "theme-v1",
            "background-v1",
            "ambience-v1",
            "shortcuts-v2",
            "shortcuts-v3",
            "shortcuts-v4",
            "shortcuts-v5",
            "workbench-v2",
            "workbench-v3",
            "workbench-v4",
            "workbench-v5",
            "workbench-v6",
            "workbench-v7",
            "updates-v1",
            "resume.layout",
            "workspace.lock",
        ] {
            let file = self.0.join(name);
            if layout::inspect(&file, true, false).is_ok() {
                let _ = fs::remove_file(file);
            }
        }
        if let Err(e) = fs::remove_dir(&self.0) {
            eprintln!("probe cleanup failed: {e}");
        }
    }
}

async fn show(window: AnyWindowHandle, cx: &mut AsyncApp, name: &str) {
    draw(window, cx);
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--inspect")) {
        eprintln!("scene: {name}");
        Timer::after(Duration::from_millis(1400)).await;
    }
}

// Wait for the application's background commit, then verify its full result,
// including stable ids, visibility and order, using an independent read.
async fn saved(view: &Entity<Workspace>, cx: &mut AsyncApp, aliases: &[String]) -> Vec<HostEntry> {
    for _ in 0..500 {
        if !view.update(cx, |s, _| s.hub.busy).unwrap() {
            let disk = HostBook::load().unwrap().entries(aliases);
            view.update(cx, |s, _| assert_eq!(s.hub.entries, disk, "{}", s.status))
                .unwrap();
            return disk;
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    panic!("host writer did not finish");
}

fn press(s: &mut Workspace, cx: &mut Context<Workspace>, key: &str, control: bool) {
    assert!(s.hub_open());
    s.hub_key(
        &KeyDownEvent {
            keystroke: Keystroke {
                key: key.into(),
                modifiers: Modifiers {
                    control,
                    ..Default::default()
                },
                key_char: None,
            },
            is_held: false,
        },
        cx,
    );
}

// A separate Windows probe drives this isolated window using native mouse
// messages. The normal smoke test stays independent of screen geometry.
async fn drag_host(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    index: usize,
    id: &str,
) {
    draw(window, cx);
    let top = view
        .update(cx, |s, _| {
            let sc = &s.paint.motion.scroll;
            let title = motion::SESSION_HEADER + s.tabs.len() as f32 * motion::SESSION_ROW + 41.;
            f32::from(sc.bounds().top() + sc.offset().y) + title + 17.
        })
        .unwrap();
    let scale = cx
        .update_window(window, |_, w, _| w.scale_factor())
        .unwrap();
    eprintln!(
        "drag: x={} from={} to={}",
        ((view::ICONS + 27.) * scale).round(),
        ((top + 35. * index as f32) * scale).round(),
        (top * scale).round()
    );
    for _ in 0..180 {
        if view
            .update(cx, |s, _| {
                assert_eq!(s.tabs.len(), 2);
                s.hub.entries[0].id == id
            })
            .unwrap()
        {
            eprintln!("drag: reordered=true connected=false");
            return;
        }
        Timer::after(Duration::from_millis(25)).await;
        draw(window, cx);
    }
    panic!("No host drag arrived");
}

// Only invoked with the freshly created, isolated profile held by run().
async fn saved_device(view: &Entity<Workspace>, cx: &mut AsyncApp, _: &Profile) {
    use crate::devices::{Device, Library, Target};
    let tabs = view.update(cx, |s, _| s.tabs.len()).unwrap();
    let mut expected: Option<Device> = None;
    for port in [23, 2323, 0] {
        view.update(cx, |s, cx| {
            if port == 0 {
                s.remove_saved_device(expected.take().unwrap(), cx);
            } else {
                s.smoke_save_telnet(expected.take(), cx);
                expected = Some(Device {
                    extras: Default::default(),
                    name: "测试板".into(),
                    group: Some("实验室/设备".into()),
                    target: Target::Telnet {
                        host: "board.invalid".into(),
                        port,
                    },
                });
            }
        })
        .unwrap();
        for _ in 0..500 {
            if view
                .update(cx, |s, _| s.can_edit_device() && !s.session_open())
                .unwrap()
            {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        view.update(cx, |s, _| {
            assert!(s.can_edit_device() && !s.session_open(), "{}", s.status);
            assert_eq!(s.tabs.len(), tabs);
            assert_eq!(s.devices.entries(), expected.as_slice());
        })
        .unwrap();
        assert_eq!(Library::load().entries(), expected.as_slice());
    }
    eprintln!("sessions: create_edit_delete=true disk_reload=true save_without_connect=true");
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let _profile = Profile::create();
    let aliases = [
        "arm-lab",
        "build-07",
        "ci",
        "dev-01",
        "edge-08",
        "gateway",
        "kernel-cross-compile-aarch64-staging",
        "nas",
        "qa-02",
        "sensor-03",
    ]
    .map(String::from);
    let mut book = HostBook::default();
    for (alias, label) in [
        ("arm-lab", "开发板 · ARM64"),
        ("gateway", "实验室网关"),
        ("sensor-03", "遥测站 03"),
    ] {
        book.upsert(Some(&format!("alias:{alias}")), label, alias, &aliases)
            .unwrap();
    }
    let initial = book.entries(&aliases);
    assert_eq!(initial.len(), 10);
    let original = initial
        .iter()
        .find(|e| e.destination == "build-07")
        .unwrap()
        .clone();
    view.update(cx, |s, cx| {
        s.tabs.clear();
        s.single();
        s.panels.section = Section::Sessions;
        s.panels.sidebar_hidden = false;
        s.paint_theme(theme::Theme::Graphite);
        s.set_host_book(aliases.to_vec(), book);
        for (path, src) in [
            ("./src/telemetry.rs", TELEMETRY),
            ("./src/dashboard.css", DASHBOARD),
        ] {
            s.tabs.push(
                Tab::from_remote(
                    RemoteFile {
                        host: "build.invalid".into(),
                        path: path.into(),
                    },
                    src.into(),
                )
                .unwrap(),
            );
        }
        s.select(0);
        cx.notify();
    })
    .unwrap();
    settle(window, view, cx).await;
    show(window, cx, "hosts").await;

    let escape = KeyDownEvent {
        keystroke: Keystroke {
            key: "escape".into(),
            modifiers: Modifiers::default(),
            key_char: None,
        },
        is_held: false,
    };
    view.update(cx, |s, cx| {
        s.focus_drawer_filter();
        assert!(s.drawer_focused());
        s.insert("开发板");
        assert_eq!(s.drawer_query(), Some("开发板"));
        assert!(s.drawer_matches(&["开发板 · ARM64"]));
        assert!(!s.drawer_matches(&["PowerShell"]));
        // A pasted command must remain outside the editor and PTY.
        s.paste_text("echo bad\nexit".into());
        assert_eq!(s.drawer_query(), Some("开发板"));
        assert!(!s.tabs[0].dirty());
        cx.notify();
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        s.drawer_key(&escape, cx);
        assert!(s.drawer_focused() && s.drawer_query().is_none());
        s.insert("powershell");
        assert!(s.drawer_matches(&["本机", "PowerShell"]));
        assert!(!s.drawer_matches(&["SSH 主机"]));
        s.drawer_key(&escape, cx);
        s.drawer_key(&escape, cx);
        assert!(s.panels.sidebar_hidden && !s.drawer_focused());
        s.toggle_sidebar(cx);
        assert!(!s.drawer_focused());
    })
    .unwrap();
    settle(window, view, cx).await;

    const NAME: &str = "编译节点 07";
    const TARGET: &str = "dev@build.invalid:2222";
    view.update(cx, |s, cx| {
        s.hub_action(Op::Edit(Some(original.clone())), cx);
        press(s, cx, "a", true);
        s.insert(NAME);
        s.interaction.marked = "候选".into();
        press(s, cx, "enter", false);
        assert!(s.hub_open() && !s.hub.busy);
        s.interaction.marked.clear();
        press(s, cx, "tab", false);
        assert_eq!(s.prompt.as_ref().unwrap().value, original.destination);
        press(s, cx, "a", true);
        s.insert(TARGET);
        press(s, cx, "tab", false);
        assert_eq!(s.prompt.as_ref().unwrap().value, NAME);
        press(s, cx, "tab", false);
        assert_eq!(s.prompt.as_ref().unwrap().value, TARGET);
    })
    .unwrap();
    show(window, cx, "edit").await;
    view.update(cx, |s, cx| press(s, cx, "enter", false))
        .unwrap();
    let mut ordered = saved(view, cx, &aliases).await;
    let i = ordered.iter().position(|h| h.id == original.id).unwrap();
    let edited = ordered[i].clone();
    assert!(
        edited.imported && edited.modified && edited.label == NAME && edited.destination == TARGET
    );
    assert_ne!(i, 0);
    if env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--drag")) {
        drag_host(window, view, cx, i, &edited.id).await;
    } else {
        view.update(cx, |s, cx| s.move_host(&edited.id, &ordered[0].id, cx))
            .unwrap();
    }
    ordered.remove(i);
    ordered.insert(0, edited.clone());
    assert_eq!(saved(view, cx, &aliases).await, ordered);
    view.update(cx, |s, cx| s.hub_action(Op::Directory(false), cx))
        .unwrap();
    show(window, cx, "manager").await;
    view.update(cx, |s, cx| {
        s.hub_action(Op::Remove(edited.clone()), cx);
        s.accept_hub(cx);
    })
    .unwrap();
    let mut hidden = ordered.clone();
    hidden[0].hidden = true;
    assert_eq!(saved(view, cx, &aliases).await, hidden);
    view.update(cx, |s, cx| s.hub_action(Op::Directory(true), cx))
        .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| s.hub_action(Op::Restore(edited.id.clone()), cx))
        .unwrap();
    assert_eq!(saved(view, cx, &aliases).await, ordered);
    view.update(cx, |s, cx| {
        s.hub_action(Op::Edit(None), cx);
        s.insert("临时节点");
        s.accept_hub(cx);
        assert!(s.prompt.as_ref().unwrap().value.is_empty());
        s.insert("edge.invalid");
        s.accept_hub(cx);
    })
    .unwrap();
    let added = saved(view, cx, &aliases).await;
    assert_eq!(added.len(), 11);
    let local = added.into_iter().find(|h| !h.imported).unwrap();
    assert!(local.label == "临时节点" && local.destination == "edge.invalid");
    view.update(cx, |s, cx| {
        s.hub_action(Op::Remove(local), cx);
        s.accept_hub(cx);
    })
    .unwrap();
    assert_eq!(saved(view, cx, &aliases).await, ordered);

    view.update(cx, |s, cx| {
        s.show_hub(
            Page::Menu {
                kind: Menu::Bar(4),
                at: point(px(439.), px(32.)),
            },
            String::new(),
            cx,
        );
        assert!(s.hub_open());
    })
    .unwrap();
    show(window, cx, "window").await;
    let viewport = cx
        .update_window(window, |_, w, _| w.viewport_size())
        .unwrap();
    view.update(cx, |s, cx| {
        s.hub_action(Op::Split(false), cx);
        assert!(!s.hub_open() && !s.stack() && s.visible_all()[0] == Some(s.active));
        assert_eq!((s.active, s.other()), (0, Some(1)));
    })
    .unwrap();
    draw(window, cx);
    let (side, first, right) = view
        .update(cx, |s, cx| {
            let [left, right] = s.smoke_pair_grids(viewport, false);
            assert_eq!(s.grid, left);
            s.hub_action(Op::FocusPeer, cx);
            assert_eq!((s.active, s.other()), (1, Some(0)));
            assert!(s.visible_all()[1] == Some(s.active));
            (s.grid, s.origin, right)
        })
        .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        assert_eq!(s.grid, right);
        assert_eq!(s.grid.1, side.1);
        assert!(s.grid.0.abs_diff(side.0) <= 1);
        assert!(s.origin.x > first.x);
        s.hub_action(Op::Split(true), cx);
        assert!(s.stack() && s.visible_all()[1] == Some(s.active));
    })
    .unwrap();
    show(window, cx, "stack").await;
    let (stack, last, upper) = view
        .update(cx, |s, cx| {
            let [upper, lower] = s.smoke_pair_grids(viewport, true);
            assert_eq!(s.grid, lower);
            assert!(s.grid.0 > side.0 && s.grid.1 < side.1);
            s.act(Action::Select(0), cx);
            assert_eq!((s.active, s.other()), (0, Some(1)));
            assert!(s.visible_all()[0] == Some(s.active));
            (s.grid, s.origin, upper)
        })
        .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        assert_eq!(s.grid, upper);
        assert_eq!(s.grid.0, stack.0);
        assert!(s.grid.1.abs_diff(stack.1) <= 1);
        assert!(s.origin.y < last.y);
        s.hub_action(Op::Split(false), cx);
        assert!(!s.stack());
        s.hub_action(Op::Settings, cx);
        assert!(s.appearance_open());
        assert_eq!(s.theme, theme::Theme::Graphite);
    })
    .unwrap();
    show(window, cx, "themes").await;
    view.update(cx, |s, cx| s.close_settings(cx)).unwrap();
    saved_device(view, cx, &_profile).await;
    profiles::run(window, view, cx, &_profile).await;
    eprintln!(
        "hosts: entries=10 edit=true reorder_reload=true hide_restore=true local_create_delete=true side={side:?} stack={stack:?} focus_swap=true theme=graphite"
    );
}
