//! Render real preferences and a dense strip with synthetic documents.
//! No user configuration writes, no playback, no hosts.
use super::*;
use appearance::{Choice, MotionLevel};
mod shortcuts;
mod weather;

/// Requires the clangd and JDT LS bundles; Ctags is optional.
/// The normal smoke launcher supplies a private, throwaway configuration.
pub(super) fn check_tools(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    use welcome::kits;
    assert!(std::env::var_os("FORGETERM_BRIDGE_PROBE").is_some());
    assert_eq!(kits::preferred().unwrap(), 0);
    view.update(cx, |s, cx| {
        s.welcome = Some(welcome::Guide::new(s.powershell, false));
        cx.notify();
    })
    .unwrap();
    draw(window, cx);
    // Exercise the Ctags toggle (or missing-bundle notice) without changing
    // the legacy selection. Finish on the SSH form without submitting it.
    for key in ["enter", "t", "t", "c", "j", "right", "enter"] {
        cx.update_window(window, |_, w, cx| {
            view.update(cx, |s, cx| {
                s.guide_key(
                    &KeyDownEvent {
                        keystroke: Keystroke {
                            key: key.into(),
                            key_char: None,
                            modifiers: Modifiers::default(),
                        },
                        is_held: false,
                    },
                    w,
                    cx,
                );
                if key == "t" {
                    assert!(s.welcome.is_some() && !s.jobs.tool_change);
                    assert_eq!(kits::preferred().unwrap(), 0);
                }
            })
        })
        .unwrap();
        draw(window, cx);
    }
    view.update(cx, |s, _| {
        assert!(s.welcome.is_none() && s.prompt.take().is_some());
        assert_eq!(kits::preferred().unwrap(), kits::CLANG | kits::JAVA);
        assert!(!s.jobs.tool_change);
    })
    .unwrap();
    eprintln!("welcome_kits=PASS default=off persisted=clangd,jdtls ssh_form=unsubmitted");
}

async fn show(window: AnyWindowHandle, cx: &mut AsyncApp, name: &str) {
    draw(window, cx);
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--inspect")) {
        eprintln!("scene: {name}");
        Timer::after(Duration::from_millis(1450)).await;
    }
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    if std::env::args().nth(1).as_deref() == Some("--smoke-appearance") {
        shortcuts::run(window, view, cx).await;
    }
    view.update(cx, |s, cx| {
        s.tabs.clear();
        s.active = 0;
        s.split = None;
        s.open_appearance(cx);
        assert!(s.appearance_open());
        s.style_choice(Choice::Theme(theme::Theme::Pine), cx);
        s.style_choice(Choice::Scene(0), cx);
    })
    .unwrap();
    for _ in 0..1000 {
        if view.update(cx, |s, _| !s.appearance.busy()).unwrap() {
            break;
        }
        Timer::after(Duration::from_millis(15)).await;
    }
    view.update(cx, |s, cx| {
        assert_eq!(
            s.appearance.backdrop.preset(),
            Some(0),
            "{}",
            s.appearance.error
        );
        s.style_choice(Choice::Strength(20), cx);
    })
    .unwrap();
    show(window, cx, "gallery").await;
    wait_settings(view, cx).await;
    assert_eq!(theme::Theme::read(), theme::Theme::Pine);
    assert_eq!(backdrop::Backdrop::read().unwrap().opacity(), 20);
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-appearance")) {
        weather::run(window, view, cx).await;
    }
    for query in [
        "字号",
        "Tab",
        "极光",
        "提示音",
        "木琴",
        "clangd",
        "回滚",
        "快捷键",
    ] {
        view.update(cx, |s, cx| {
            s.focus_settings_search(cx);
            s.appearance.search.clear();
            s.insert(query);
            assert_eq!(s.appearance.search, query);
            assert_eq!(s.appearance.page, 0);
        })
        .unwrap();
        draw(window, cx);
    }
    view.update(cx, |s, cx| s.style_choice(Choice::Page(0), cx))
        .unwrap();
    eprintln!("sheet: search_queries=8 autosave_while_open=true");
    view.update(cx, |s, cx| {
        let columns = s.appearance.gallery_columns();
        s.style_choice(Choice::Theme(theme::Theme::ModernDark), cx);
        s.appearance_key("up", cx);
        assert_eq!(
            s.theme as usize + columns,
            theme::Theme::ModernDark as usize
        );
        s.appearance_key("down", cx);
        assert_eq!(s.theme, theme::Theme::ModernDark);
    })
    .unwrap();
    show(window, cx, "modern").await;
    view.update(cx, |s, cx| {
        s.appearance_key("right", cx);
        assert_eq!(s.theme, theme::Theme::ModernLight);
    })
    .unwrap();
    show(window, cx, "light").await;
    view.update(cx, |s, cx| s.style_choice(Choice::Page(6), cx))
        .unwrap();
    show(window, cx, "about").await;
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Page(0), cx);
        s.appearance_key("left", cx);
        assert_eq!(s.theme, theme::Theme::ModernDark);
        s.style_choice(Choice::Page(3), cx);
        assert_eq!(s.prefs.ty.terminal, appearance::Face::TERMINAL);
    })
    .unwrap();
    show(window, cx, "defaultfont").await;
    view.update(cx, |s, cx| {
        let face = appearance::Face::COMPACT;
        s.style_choice(Choice::Face(false, face), cx);
        assert_eq!(s.prefs.ty.terminal, face);
    })
    .unwrap();
    show(window, cx, "fonts").await;
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Page(4), cx);
        assert_eq!(s.prefs.ty.terminal, appearance::Face::COMPACT);
        assert_eq!(s.prefs.ty.editor, appearance::Face::default());
    })
    .unwrap();
    show(window, cx, "codefont").await;
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Theme(theme::Theme::Pine), cx);
        s.style_choice(Choice::Page(1), cx);
        s.style_choice(Choice::Option(3), cx);
        s.style_choice(Choice::Minimal(true), cx);
        assert!(s.prefs.dense);
    })
    .unwrap();
    show(window, cx, "options").await;
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Page(2), cx);
        s.insert("标签");
        assert_eq!(s.prompt.as_ref().unwrap().value, "标签");
        s.prompt.as_mut().unwrap().value.clear();
        assert!(s.keys.assign(4, "t", true, false).is_err());
        s.keys.assign(4, "k", true, false).unwrap();
        s.save_settings(cx);
    })
    .unwrap();
    show(window, cx, "keys").await;
    wait_settings(view, cx).await;
    assert!(bindings::Bindings::read().unwrap() != bindings::Bindings::default());
    view.update(cx, |s, cx| {
        let scene = s.appearance.backdrop.clone();
        s.undo_settings(cx);
        s.close_settings(cx);
        assert!(!s.prefs.dense && !s.appearance.backdrop.minimal_tabs);
        assert!(s.keys == bindings::Bindings::default());
        assert_eq!(s.appearance.backdrop.preset(), None);
        assert!(!s.appearance.backdrop.chime);
        s.paint_theme(theme::Theme::Pine);
        s.appearance.backdrop = scene;
        s.status.clear();
        s.recents.project(&s.cwd);
        s.home_key("down", false, cx);
        assert_eq!(s.paint.motion.home_index, Some(0));
        s.home_key("right", false, cx);
        assert_eq!(s.paint.motion.home_index, Some(1));
    })
    .unwrap();
    wait_settings(view, cx).await;
    assert!(bindings::Bindings::read().unwrap() == bindings::Bindings::default());
    assert_eq!(backdrop::Backdrop::read().unwrap().preset(), None);
    show(window, cx, "home").await;
    let previous = view
        .update(cx, |s, cx| {
            cx.notify();
            s.welcome.replace(welcome::Guide::new(s.powershell, false))
        })
        .unwrap();
    show(window, cx, "welcome").await;
    view.update(cx, |s, cx| {
        s.welcome.as_mut().unwrap().preview_start();
        cx.notify();
    })
    .unwrap();
    show(window, cx, "begin").await;
    let guide_key = |key: &str, cx: &mut AsyncApp| {
        cx.update_window(window, |_, w, cx| {
            view.update(cx, |s, cx| {
                s.guide_key(
                    &KeyDownEvent {
                        keystroke: Keystroke {
                            key: key.into(),
                            key_char: None,
                            modifiers: Modifiers::default(),
                        },
                        is_held: false,
                    },
                    w,
                    cx,
                );
                assert_eq!(s.hub_open(), key == "f1");
                assert!(!s.can_enable_ft());
            });
        })
        .unwrap();
    };
    guide_key("f1", cx);
    show(window, cx, "guide").await;
    guide_key("escape", cx);
    view.update(cx, |s, cx| {
        s.welcome = previous;
        cx.notify();
    })
    .unwrap();
    let tabs = [
        "node-dev-113",
        "node-dev-113-2",
        "node-dev-112",
        "board-05",
        "board-06",
        "project-a",
        "project-b",
        "board-09",
        "COM5",
        "unit-test",
        "trace",
        "board-110",
    ];
    view.update(cx, |s, cx| {
        for name in tabs {
            let file = RemoteFile {
                host: "fixture".into(),
                path: format!("./src/{name}"),
            };
            let tab = Tab::from_remote(
                file,
                "// Local example\n\nfn main() {\n    println!(\"ready\");\n}\n".into(),
            )
            .unwrap();
            s.tabs.push(tab);
        }
        s.appearance.backdrop.minimal_tabs = false;
        s.select(1);
        s.act(Action::Select(1), cx);
    })
    .unwrap();
    show(window, cx, "rail").await;
    view.update(cx, |s, _| {
        s.appearance.backdrop.minimal_tabs = true;
        s.select(2);
    })
    .unwrap();
    show(window, cx, "minimal").await;
    view.update(cx, |s, cx| {
        s.act(Action::Switch, cx);
        s.insert("node-dev");
    })
    .unwrap();
    show(window, cx, "switch").await;
    view.update(cx, |s, cx| {
        s.prompt.as_mut().unwrap().value = "#12".into();
        s.submit(cx);
        assert_eq!(s.active, 11);
        s.act(Action::Switch, cx);
        s.insert("never-matches");
        s.submit(cx);
        assert_eq!(s.active, 11);
        assert!(s.prompt.is_some());
        s.prompt_key("escape", cx);
    })
    .unwrap();
    eprintln!(
        "appearance: themes={} preset=forest preview_rollback=true keys_conflict=true tabs=12 switch_12=true no_match_kept=true silent=true",
        theme::Theme::ALL.len()
    );
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--density")) {
        density(window, view, cx);
    } else if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--motion"))
        || std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-motion"))
    {
        super::motion_smoke::run(window, view, cx).await;
    }
}

/// Drive the same GPUI draw path for both loads. The timings cover selection,
/// layout and scene recording only, never display presentation or network I/O.
fn density(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let (size, scale) = cx
        .update_window(window, |_, w, _| (w.viewport_size(), w.scale_factor()))
        .unwrap();
    eprintln!("density: viewport={size:?} scale={scale}");
    for count in [12, 100] {
        view.update(cx, |s, _| {
            s.panels.section = Section::Sessions;
            s.panels.sidebar_hidden = false;
            s.prefs.reduce_motion = false;
            s.appearance.backdrop.minimal_tabs = false;
            for i in s.tabs.len()..count {
                let file = RemoteFile {
                    host: "fixture".into(),
                    path: format!("./板卡-{i:03}/src/main.rs"),
                };
                s.tabs
                    .push(Tab::from_remote(file, "fn main() {}\n".into()).unwrap());
            }
            s.select(0);
        })
        .unwrap();
        for theme in theme::Theme::ALL {
            view.update(cx, |s, _| s.paint_theme(theme)).unwrap();
            draw(window, cx);
        }
        view.update(cx, |s, _| s.paint_theme(theme::Theme::Pine))
            .unwrap();
        let mut samples = Vec::with_capacity(120);
        for i in 0..140 {
            let index = (i * 37) % count;
            let start = std::time::Instant::now();
            view.update(cx, |s, _| s.select(index)).unwrap();
            draw(window, cx);
            if i >= 20 {
                samples.push(start.elapsed().as_micros());
            }
        }
        samples.sort_unstable();
        let p = |q: usize| samples[(samples.len() * q).div_ceil(100) - 1];
        eprintln!(
            "density: tabs={count} samples={} p50_us={} p95_us={} p99_us={}",
            samples.len(),
            p(50),
            p(95),
            p(99)
        );
    }

    view.update(cx, |s, cx| {
        s.prefs.reduce_motion = true;
        s.act(Action::Switch, cx);
        s.insert("#100");
        s.submit(cx);
        assert_eq!(s.active, 99);
    })
    .unwrap();
    for section in [Section::Sessions, Section::Tools, Section::Sessions] {
        view.update(cx, |s, _| s.panels.section = section).unwrap();
        for _ in 0..3 {
            draw(window, cx);
        }
        view.update(cx, |s, _| {
            let scroll = &s.paint.motion.scroll;
            let h = f32::from(scroll.bounds().size.height);
            let offset = -f32::from(scroll.offset().y);
            let max = f32::from(scroll.max_offset().height);
            let top = motion::SESSION_HEADER + motion::SESSION_ROW * s.active as f32;
            let visible = offset <= top && top + motion::SESSION_ROW <= offset + h;
            if section == Section::Sessions {
                eprintln!(
                    "density: session=100 offset={offset} max={max} h={h} active_visible={visible}"
                );
                let rows = s.paint.motion.session_rows(s.tabs.len());
                assert!(visible && rows.contains(&s.active));
                eprintln!("density: mounted={} total={}", rows.len(), s.tabs.len());
            }
        })
        .unwrap();
    }

    // The spacers must preserve both scroll limits as the offscreen command
    // groups become visible. Check the exact same layout in both densities.
    for dense in [false, true] {
        view.update(cx, |s, _| s.prefs.dense = dense).unwrap();
        draw(window, cx);
        let max = view
            .update(cx, |s, _| s.paint.motion.scroll.max_offset().height)
            .unwrap();
        for dy in [-500., 500., -500.] {
            view.update(cx, |s, _| {
                s.paint.motion.scroll_list(&gpui::ScrollWheelEvent {
                    delta: gpui::ScrollDelta::Lines(gpui::point(0., dy)),
                    ..Default::default()
                });
            })
            .unwrap();
            draw(window, cx);
            view.update(cx, |s, _| {
                let scroll = &s.paint.motion.scroll;
                assert_eq!(scroll.max_offset().height, max);
                assert_eq!(scroll.offset().y, if dy < 0. { -max } else { gpui::px(0.) });
            })
            .unwrap();
        }
        eprintln!("density: dense={dense} stable_scroll=true max={max:?}");
    }
}

async fn wait_settings(view: &Entity<Workspace>, cx: &mut AsyncApp) {
    for _ in 0..300 {
        if view.update(cx, |s, _| !s.appearance.saving).unwrap() {
            return;
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    panic!("settings commit did not finish");
}

pub(super) async fn settings(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    use appearance::{Log, Sound};
    let _profile = super::hosts_smoke::Profile::create();
    if std::env::args().nth(2).as_deref() == Some("--page-timing") {
        view.update(cx, |s, cx| s.open_appearance(cx)).unwrap();
        let mut frames = Vec::new();
        for &page in crate::view::gallery::PAGE_ORDER {
            view.update(cx, |s, cx| {
                s.style_choice(Choice::Page(page), cx);
                assert_eq!(s.appearance.page, page);
            })
            .unwrap();
            draw(window, cx);
            for _ in 0..10 {
                let start = std::time::Instant::now();
                draw(window, cx);
                frames.push(start.elapsed().as_micros());
                Timer::after(Duration::from_millis(8)).await;
            }
        }
        frames.sort_unstable();
        eprintln!(
            "settings CPU layout+paint (without Present): frames={} median={}us p95={}us",
            frames.len(),
            frames[frames.len() / 2],
            frames[(frames.len() - 1) * 95 / 100]
        );
        Timer::after(Duration::from_millis(220)).await;
        view.update(cx, |s, cx| {
            assert_eq!(s.page_position().1, 0.);
            s.close_settings(cx);
        })
        .unwrap();
        return;
    }
    let press =
        |s: &mut Workspace, cx: &mut Context<Workspace>, key: &str, control: bool, shift: bool| {
            s.settings_key(
                &KeyDownEvent {
                    keystroke: Keystroke {
                        key: key.into(),
                        key_char: None,
                        modifiers: Modifiers {
                            control,
                            shift,
                            ..Default::default()
                        },
                    },
                    is_held: false,
                },
                cx,
            );
        };
    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        s.style_choice(Choice::Page(0), cx);
    })
    .unwrap();
    for &page in crate::view::gallery::PAGE_ORDER {
        draw(window, cx);
        view.update(cx, |s, cx| {
            assert_eq!(s.appearance.page, page);
            press(s, cx, "tab", false, false);
            assert!(
                s.appearance.controls.focused(),
                "no mounted controls on settings page {page}"
            );
            if page == 0 {
                press(s, cx, "right", false, false);
                press(s, cx, "space", false, false);
                assert_eq!(s.appearance.theme_filter, 1);
                press(s, cx, "left", false, false);
                press(s, cx, "enter", false, false);
                assert_eq!(s.appearance.theme_filter, 0);
            }
            press(s, cx, "tab", false, true);
            assert!(!s.appearance.controls.focused());
            press(s, cx, "tab", true, false);
        })
        .unwrap();
    }
    view.update(cx, |s, cx| {
        assert_eq!(s.appearance.page, 0);
        press(s, cx, "tab", true, true);
        assert_eq!(
            Some(&s.appearance.page),
            crate::view::gallery::PAGE_ORDER.last()
        );
        press(s, cx, "tab", true, false);
        press(s, cx, "f", true, false);
        assert!(s.appearance.search_focused);
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| press(s, cx, "tab", false, false))
        .unwrap();
    show(window, cx, "settings-focus").await;
    eprintln!("settings keyboard: categories=true focus_cycle=true activate=true search=true");
    // Smoke workspaces have no output worker. Render the live pages and
    // exercise the same choices as the switches without audible playback.
    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        for op in [
            Choice::Page(7),
            Choice::Sound(Sound::Scene(0)),
            Choice::Sound(Sound::Scene(2)),
            Choice::Sound(Sound::Scene(4)),
        ] {
            s.style_choice(op, cx);
        }
        assert!(!s.appearance.error.is_empty());
        assert_eq!(
            s.appearance.audio.enabled,
            [true, false, true, false, false]
        );
    })
    .unwrap();
    show(window, cx, "ambience").await;
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Page(3), cx);
        s.style_choice(Choice::Log(Log::Edit), cx);
        s.style_choice(Choice::Log(Log::Palette(0)), cx);
    })
    .unwrap();
    show(window, cx, "log-colors").await;
    view.update(cx, |s, cx| {
        s.undo_settings(cx);
        assert_eq!(s.appearance.audio, ambience::Preferences::default());
        assert_eq!(s.appearance.audio.master, 30);
        s.style_choice(Choice::Page(7), cx);
        s.style_choice(Choice::Sound(Sound::Success), cx);
        assert_eq!(
            (s.appearance.audio.minutes, s.appearance.audio.break_minutes),
            (25, 5)
        );
        s.style_choice(Choice::Sound(Sound::PickDuration(false)), cx);
        s.style_choice(Choice::Sound(Sound::SetDuration(false, 45)), cx);
        assert_eq!(s.appearance.audio.minutes, 45);
        assert!(s.appearance.duration_picker.is_none());
        s.style_choice(Choice::Sound(Sound::Minutes(50)), cx);
        assert_eq!(s.appearance.audio.break_minutes, 10);
        s.style_choice(Choice::Sound(Sound::Adjust(true, -1)), cx);
        s.style_choice(Choice::Sound(Sound::Mute), cx);
        s.style_choice(Choice::Sound(Sound::Scene(0)), cx);
        s.style_choice(
            Choice::Sound(Sound::FocusScene(Some(ambience::FocusSource::Nature(2)))),
            cx,
        );
        s.style_choice(Choice::Sound(Sound::Focus), cx);
        assert!(s.audio.focus == ambience::Focus::Running);
        assert!(s.audio.timer_text(true).is_some());
        s.style_choice(Choice::Sound(Sound::Pause), cx);
        assert!(s.audio.paused());
        let before = s.audio.timer_text(true);
        s.style_choice(
            Choice::Sound(Sound::FocusScene(Some(ambience::FocusSource::Nature(4)))),
            cx,
        );
        assert!(s.audio.paused());
        assert_eq!(s.audio.timer_text(true), before);
        assert_eq!(
            s.appearance.audio.focus_scene,
            Some(ambience::FocusSource::Nature(4))
        );
        #[cfg(windows)]
        {
            let minecraft = Some(ambience::FocusSource::Minecraft);
            s.style_choice(Choice::Sound(Sound::FocusScene(minecraft)), cx);
            assert_eq!(s.appearance.audio.focus_scene, minecraft);
            assert!(s.audio.paused());
            assert_eq!(s.audio.timer_text(true), before);
            s.style_choice(Choice::Sound(Sound::MusicVolume(false, -1)), cx);
            s.style_choice(Choice::Sound(Sound::MusicVolume(true, 1)), cx);
            assert_eq!(s.appearance.audio.music_levels(), [19, 8]);
            assert_eq!(s.audio.timer_text(true), before);
            s.style_choice(Choice::Sound(Sound::ToggleMusic), cx);
            assert!(s.audio.music_playing.is_none());
        }
        s.style_choice(Choice::Sound(Sound::Scene(3)), cx);
        assert!(!s.appearance.audio.enabled.contains(&true));
        s.style_choice(Choice::Sound(Sound::Pause), cx);
        assert!(!s.audio.paused());
        s.style_choice(Choice::Sound(Sound::Scene(1)), cx);
        let frozen = s.appearance.audio;
        assert!(!frozen.enabled.contains(&true));
        s.style_choice(Choice::Sound(Sound::Volume(Some(1), 5)), cx);
        assert_eq!(s.appearance.audio, frozen);
        s.style_choice(Choice::Sound(Sound::FocusScene(None)), cx);
        assert_eq!(s.appearance.audio.focus_scene, None);
        assert!(s.audio.focus == ambience::Focus::Running && !s.audio.paused());
        s.style_choice(
            Choice::Sound(Sound::FocusScene(Some(ambience::FocusSource::Nature(2)))),
            cx,
        );
        s.advance_pomodoro(ambience::Focus::Break, cx);
        assert!(s.audio.break_decision.is_some() && s.audio.paused());
        assert_eq!(s.audio.timer_text(true).as_deref(), Some("专注结束"));
        s.choose_focus_break(false, cx);
        assert!(s.audio.break_decision.is_none() && s.audio.focus == ambience::Focus::Running);
        s.advance_pomodoro(ambience::Focus::Break, cx);
        s.choose_focus_break(true, cx);
        assert!(s.audio.break_decision.is_none() && !s.audio.paused());
        assert!(s.audio.focus == ambience::Focus::Break);
        s.style_choice(Choice::Sound(Sound::Scene(1)), cx);
        assert!(!s.appearance.audio.enabled.contains(&true));
        s.style_choice(Choice::Sound(Sound::Stop), cx);
        assert!(s.audio.timer_text(true).is_none());
        s.style_choice(Choice::Sound(Sound::Mute), cx);
        s.close_settings(cx);
    })
    .unwrap();
    wait_settings(view, cx).await;
    let audio = ambience::Preferences::read().unwrap();
    assert_eq!(audio.focus_scene, Some(ambience::FocusSource::Nature(2)));
    assert!(!audio.enabled.contains(&true));
    assert!(audio.success && audio.minutes == 50 && audio.break_minutes == 9 && !audio.failure);
    eprintln!("audio: undo=true limit=2 prefs_reload=true output=disabled");
    let original = view
        .update(cx, |s, cx| {
            let before = s.prefs;
            s.open_appearance(cx);
            s.style_choice(Choice::Page(1), cx);
            assert_eq!(before.motion_level(), MotionLevel::Standard);
            for level in [
                MotionLevel::Rich,
                MotionLevel::Reduced,
                MotionLevel::Standard,
                MotionLevel::Rich,
            ] {
                s.style_choice(Choice::Motion(level), cx);
                assert_eq!(s.prefs.motion_level(), level);
                assert!(!(s.prefs.rich_motion && s.prefs.reduce_motion));
            }
            before
        })
        .unwrap();
    show(window, cx, "workspace-motion").await;
    wait_settings(view, cx).await;
    assert_eq!(
        appearance::Options::read().unwrap().motion_level(),
        MotionLevel::Rich
    );
    assert!(view.update(cx, |s, _| s.appearance_open()).unwrap());
    view.update(cx, |s, cx| {
        for choice in [
            Choice::Page(3),
            Choice::Cursor(2),
            Choice::RightPaste,
            Choice::AutoCopy,
            Choice::History(2_000),
            Choice::Face(
                false,
                appearance::Face {
                    family: 0,
                    custom: None,
                    size: 18,
                    height: 25,
                },
            ),
        ] {
            s.style_choice(choice, cx)
        }
        assert_eq!(s.prefs.history, 2_000);
    })
    .unwrap();
    show(window, cx, "terminal").await;
    view.update(cx, |s, cx| {
        for choice in [
            Choice::Page(4),
            Choice::Wrap,
            Choice::TabWidth(8),
            Choice::Crlf,
            Choice::Numbers,
            Choice::Spaces,
        ] {
            s.style_choice(choice, cx)
        }
    })
    .unwrap();
    show(window, cx, "editor").await;
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Page(5), cx);
    })
    .unwrap();
    show(window, cx, "remote").await;
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Page(6), cx);
        s.style_choice(Choice::Support(crate::support::Command::Automatic), cx);
        assert!(s.appearance.updates.auto && !s.support.prefs.auto);
    })
    .unwrap();
    draw(window, cx);
    wait_settings(view, cx).await;
    assert!(crate::support::Preferences::load().unwrap().auto);
    view.update(cx, |s, cx| {
        s.settings_key(
            &KeyDownEvent {
                keystroke: Keystroke {
                    key: "z".into(),
                    key_char: None,
                    modifiers: Modifiers {
                        control: true,
                        ..Default::default()
                    },
                },
                is_held: false,
            },
            cx,
        );
        assert_eq!(s.prefs, original);
        assert!(s.appearance_open());
    })
    .unwrap();
    wait_settings(view, cx).await;
    assert!(!crate::support::Preferences::load().unwrap().auto);
    assert_eq!(appearance::Options::read().unwrap(), original);
    let expected = view
        .update(cx, |s, cx| {
            for choice in [
                Choice::Motion(MotionLevel::Rich),
                Choice::Support(crate::support::Command::Automatic),
                Choice::TabWidth(2),
                Choice::AutoCopy,
                Choice::Restore,
                Choice::Wrap,
                Choice::Face(false, appearance::Face::COMPACT),
                Choice::Face(
                    true,
                    appearance::Face {
                        family: 0,
                        custom: None,
                        size: 20,
                        height: 27,
                    },
                ),
                Choice::SelectionSet(appearance::SelectionPart::Background, Some(0x123456)),
                Choice::SelectionSet(appearance::SelectionPart::Foreground, Some(0xABCDEF)),
                Choice::History(2_000),
            ] {
                s.style_choice(choice, cx)
            }
            #[cfg(windows)]
            {
                s.style_choice(Choice::FontEdit(true), cx);
                s.prompt.as_mut().unwrap().value = "Consolas".into();
                s.style_choice(Choice::FontCommit(true), cx);
                assert!(s.appearance.error.is_empty(), "{}", s.appearance.error);
                assert_eq!(s.prefs.ty.editor.custom, Some("Consolas"));
            }
            s.appearance_key("escape", cx);
            assert!(!s.appearance_open());
            s.prefs
        })
        .unwrap();
    wait_settings(view, cx).await;
    assert_eq!(appearance::Options::read().unwrap(), expected);
    assert_eq!(expected.motion_level(), MotionLevel::Rich);
    assert_eq!(expected.ty.terminal, appearance::Face::COMPACT);
    assert_eq!(expected.ty.terminal.cell(), 7.);
    assert_eq!(
        (expected.ty.editor.size, expected.ty.editor.height),
        (20, 27)
    );
    assert_eq!(expected.selection.bg, Some(0x123456));
    assert_eq!(expected.selection.fg, Some(0xABCDEF));
    #[cfg(windows)]
    assert_eq!(expected.ty.editor.custom, Some("Consolas"));
    eprintln!(
        "fonts: terminal=Consolas:13/15 cell=7x15 editor=Consolas:20/27 independent=true reload=true"
    );
    assert!(crate::support::Preferences::load().unwrap().auto);
    eprintln!(
        "updates: opt_in=true undo_restored_off=true autosave_reload=true network_requested=false"
    );
    assert!(!expected.ty.auto_indent);
    assert_eq!(expected.ty.tab_width, 2);
    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        s.style_choice(Choice::Defaults, cx);
        assert_eq!(s.theme, theme::Theme::ModernDark);
        assert_eq!(s.prefs, original);
        assert_eq!(s.prefs.ty.terminal, appearance::Face::TERMINAL);
        s.undo_settings(cx);
        assert_eq!(s.prefs, expected);
        s.save_resume().unwrap();
        assert!(layout::load_resume().unwrap().unwrap().files.is_empty());
    })
    .unwrap();
    // Later edits must still persist independent theme and typography
    // preferences without resetting the motion level saved in the first pass.
    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        s.style_choice(Choice::Theme(theme::Theme::Pine), cx);
        s.style_choice(Choice::Face(false, appearance::Face::TERMINAL), cx);
        s.style_choice(
            Choice::SelectionSet(appearance::SelectionPart::Background, None),
            cx,
        );
        s.close_settings(cx);
    })
    .unwrap();
    wait_settings(view, cx).await;
    let mut updated = expected;
    updated.ty.terminal = appearance::Face::TERMINAL;
    updated.selection.bg = None;
    assert_eq!(appearance::Options::read().unwrap(), updated);
    assert_eq!(ambience::Preferences::read().unwrap(), audio);
    assert_eq!(theme::Theme::read(), theme::Theme::Pine);
    // Simulate a different window committing a valid file while this one is open.
    view.update(cx, |s, cx| s.open_appearance(cx)).unwrap();
    let external = crate::support::Preferences::load().unwrap();
    let mut newer = external;
    newer.cli = !newer.cli;
    newer.save(external).unwrap();
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Support(crate::support::Command::Automatic), cx)
    })
    .unwrap();
    wait_settings(view, cx).await;
    view.update(cx, |s, cx| {
        assert!(
            s.appearance.error.contains("其他窗口"),
            "{}",
            s.appearance.error
        );
        assert_eq!(s.appearance.updates.auto, external.auto);
        s.close_settings(cx);
    })
    .unwrap();
    assert!(crate::support::Preferences::load().unwrap() == newer);
    eprintln!("sheet: concurrent_update_preserved=true failed_toggle_rolled_back=true");
    eprintln!(
        "settings-motion: preview=rich/reduced/standard ctrl_z_rollback=true esc_keeps=true autosave_reload=rich second_save=theme+font"
    );
    eprintln!(
        "settings: preview=true ctrl_z_rollback=true esc_keeps=true autosave_reload=true defaults_undo=true history=2000 resume_local_only=true"
    );
}

async fn backdrop_result(view: &Entity<Workspace>, cx: &mut AsyncApp) -> Result<(), String> {
    for _ in 0..1500 {
        let finished = view
            .update(cx, |s, _| {
                (!s.appearance.busy() && !s.appearance.saving).then(|| s.appearance.error.clone())
            })
            .unwrap();
        if let Some(error) = finished {
            return if error.is_empty() { Ok(()) } else { Err(error) };
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    panic!("background preview or settings write timed out");
}

async fn backdrop_idle(view: &Entity<Workspace>, cx: &mut AsyncApp) {
    backdrop_result(view, cx).await.unwrap();
}

struct PictureFile(PathBuf);
impl PictureFile {
    fn create(path: PathBuf, write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>)) -> Self {
        use std::io::{BufWriter, Write};
        let output = std::fs::File::create_new(&path).unwrap();
        let fixture = Self(path);
        let mut out = BufWriter::new(output);
        write(&mut out);
        out.flush().unwrap();
        fixture
    }
}
impl Drop for PictureFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn picture_files(dir: PathBuf) -> [PictureFile; 4] {
    use ::image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use std::io::Write;

    let png = PictureFile::create(dir.join("缓存样本.png"), |out| {
        RgbaImage::from_fn(64, 36, |x, y| Rgba([78 + x as u8, 96 + y as u8, 127, 255]))
            .write_to(out, ImageFormat::Png)
            .unwrap();
    });
    let jpeg = PictureFile::create(dir.join("水岸.jpg"), |out| {
        // A cool sky and a warm, asymmetric horizon reflected in the water.
        RgbImage::from_fn(3840, 2160, |x, y| {
            let glow = 1320 - y.abs_diff(1320);
            let west = (3839 - x) / 180;
            Rgb([
                (72 + glow / 13 + west) as u8,
                (106 + glow / 17 + west) as u8,
                (108 + glow / 21 + (2159 - y) / 50) as u8,
            ])
        })
        .write_to(out, ImageFormat::Jpeg)
        .unwrap();
    });
    let other = PictureFile::create(dir.join("改选.png"), |out| {
        RgbImage::from_pixel(32, 18, Rgb([62, 87, 70]))
            .write_to(out, ImageFormat::Png)
            .unwrap();
    });
    let invalid = PictureFile::create(dir.join("损坏.jpg"), |out| {
        out.write_all(b"\xff\xd8\xff").unwrap();
    });
    [png, jpeg, other, invalid]
}

/// Exercise live cache identity, scene scheduling and persisted settings in
/// a newly created disposable profile. Never invoke the picker or play audio.
pub(super) async fn backdrop(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    use crate::backdrop::Backdrop;
    use std::sync::Arc;
    let profile = super::hosts_smoke::Profile::create();
    let dir = layout::config_directory().unwrap();
    let fixtures = cx
        .background_executor()
        .spawn({
            let dir = dir.clone();
            async move { picture_files(dir) }
        })
        .await;
    let [png, jpeg, other, invalid] = &fixtures;
    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        assert!(s.appearance_open());
        assert!(!s.appearance.backdrop.chime);
        s.preview_local_path(png.0.clone(), cx);
        assert!(s.appearance.busy());
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    let original = view
        .update(cx, |s, cx| {
            assert_eq!(s.appearance.backdrop.label(), "缓存样本.png");
            let image = s.appearance.backdrop.image().unwrap();
            assert_eq!(&image.as_bytes(0).unwrap()[..4], &[127, 96, 78, 255]);
            s.style_choice(Choice::Strength(35), cx);
            image
        })
        .unwrap();

    assert!(theme::Theme::ALL.contains(&theme::Theme::ModernDark));
    assert!(theme::Theme::ALL.contains(&theme::Theme::ModernLight));
    for theme in theme::Theme::ALL {
        view.update(cx, |s, cx| s.style_choice(Choice::Theme(theme), cx))
            .unwrap();
        draw(window, cx);
        view.update(cx, |s, _| {
            assert_eq!(s.theme, theme);
            assert_eq!(s.appearance.backdrop.opacity(), 35);
            assert!(Arc::ptr_eq(
                &original,
                &s.appearance.backdrop.image().unwrap()
            ));
        })
        .unwrap();
    }
    view.update(cx, |s, cx| {
        s.style_choice(Choice::Theme(theme::Theme::Pine), cx);
        s.close_settings(cx);
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    let check_png = || {
        let disk = Backdrop::read().unwrap();
        assert_eq!(disk.label(), "缓存样本.png");
        assert_eq!(disk.opacity(), 35);
        assert_eq!(disk.image().unwrap().as_bytes(0), original.as_bytes(0));
        assert_eq!(theme::Theme::read(), theme::Theme::Pine);
        assert!(!disk.chime && !disk.minimal_tabs);
    };
    check_png();

    // Fixture generation, inspection and the explicit GPUI draw are outside
    // this request-to-idle interval. The 10 ms readiness polling is included.
    let started = view
        .update(cx, |s, cx| {
            s.open_appearance(cx);
            let start = std::time::Instant::now();
            s.preview_local_path(jpeg.0.clone(), cx);
            assert!(s.appearance.busy());
            start
        })
        .unwrap();
    backdrop_idle(view, cx).await;
    let request_ms = started.elapsed().as_secs_f64() * 1000.;
    view.update(cx, |s, _| {
        let bg = &s.appearance.backdrop;
        assert_eq!(bg.label(), "水岸.jpg");
        assert_eq!(bg.opacity(), 35);
        let image = bg.image().unwrap();
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (2560, 1440));
        assert!(!Arc::ptr_eq(&original, &image));
    })
    .unwrap();
    eprintln!(
        "backdrop: JPEG 3840x2160 -> 2560x1440 request_to_idle={request_ms:.1} ms (includes 10 ms polling, not GPU timing)"
    );
    show(window, cx, "backdrop-jpeg").await;
    view.update(cx, |s, cx| {
        s.undo_settings(cx);
        assert!(Arc::ptr_eq(
            &original,
            &s.appearance.backdrop.image().unwrap()
        ));
        // Stop just the pending load. Theme and visibility remain reversible.
        s.open_appearance(cx);
        let alternate = theme::Theme::ALL
            .into_iter()
            .find(|v| *v != s.theme)
            .unwrap();
        s.style_choice(Choice::Theme(alternate), cx);
        s.style_choice(Choice::Strength(20), cx);
        s.preview_local_path(jpeg.0.clone(), cx);
        s.style_choice(Choice::StopPreview, cx);
        assert!(s.appearance_open() && !s.appearance.busy());
        assert_eq!(s.theme, alternate);
        assert_eq!(s.appearance.backdrop.opacity(), 20);
        assert!(Arc::ptr_eq(
            &original,
            &s.appearance.backdrop.image().unwrap()
        ));
        // Undo restores the opening snapshot. An intercepted close must
        // cancel the pending decoder without discarding the dirty editor.
        s.undo_settings(cx);
        s.preview_local_path(jpeg.0.clone(), cx);
        let tab = Tab::from_remote(
            RemoteFile {
                host: "fixture".into(),
                path: "./demo.c".into(),
            },
            "int main() {}\n".into(),
        )
        .unwrap();
        s.tabs.push(tab);
        let index = s.tabs.len() - 1;
        if let Content::Code(ed) = &mut s.tabs[index].content {
            ed.doc.insert("// edit\n");
        }
        assert!(s.tabs[index].dirty());
        s.reveal_unsaved(index, cx);
        assert!(s.tabs[index].dirty() && !s.appearance_open() && !s.appearance.busy());
        assert_eq!(s.theme, theme::Theme::Pine);
        assert_eq!(s.appearance.backdrop.opacity(), 35);
        s.tabs.pop();
        s.active = 0;
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    view.update(cx, |s, cx| {
        // Cancel another request before the first callback, then reopen.
        s.open_appearance(cx);
        s.preview_local_path(jpeg.0.clone(), cx);
        assert!(s.appearance.busy());
        s.close_settings(cx);
        assert!(!s.appearance.busy() && !s.appearance_open());
        assert!(Arc::ptr_eq(
            &original,
            &s.appearance.backdrop.image().unwrap()
        ));
        s.open_appearance(cx);
        s.preview_local_path(jpeg.0.clone(), cx);
        assert!(s.appearance.busy());
        s.preview_local_path(other.0.clone(), cx);
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    let replacement = view
        .update(cx, |s, cx| {
            assert_eq!(s.appearance.backdrop.label(), "改选.png");
            let image = s.appearance.backdrop.image().unwrap();
            assert_eq!(&image.as_bytes(0).unwrap()[..4], &[70, 87, 62, 255]);
            s.preview_local_path(invalid.0.clone(), cx);
            image
        })
        .unwrap();
    assert!(!backdrop_result(view, cx).await.unwrap_err().is_empty());
    view.update(cx, |s, cx| {
        assert_eq!(s.appearance.backdrop.label(), "改选.png");
        assert_eq!(s.appearance.backdrop.opacity(), 35);
        assert!(Arc::ptr_eq(
            &replacement,
            &s.appearance.backdrop.image().unwrap()
        ));
        s.undo_settings(cx);
        assert!(Arc::ptr_eq(
            &original,
            &s.appearance.backdrop.image().unwrap()
        ));
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    check_png();

    // A single dispatch turn deliberately gives the first worker no chance
    // to update the window before the last click.
    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        for index in 0..=2 {
            s.style_choice(Choice::Scene(index), cx);
        }
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    show(window, cx, "backdrop-burst").await;
    view.update(cx, |s, cx| {
        assert_eq!(s.appearance.backdrop.preset(), Some(2));
        assert_eq!(s.appearance.backdrop.opacity(), 35);
        let scene = s.appearance.backdrop.image().unwrap();
        s.style_choice(Choice::Strength(20), cx);
        s.style_choice(Choice::Scene(2), cx);
        assert!(!s.appearance.busy());
        assert_eq!(s.appearance.backdrop.opacity(), 20);
        assert!(Arc::ptr_eq(&scene, &s.appearance.backdrop.image().unwrap()));
        s.style_choice(Choice::Minimal(true), cx);
        s.style_choice(Choice::Original, cx);
        assert!(!s.appearance.busy());
        assert!(s.appearance.backdrop.minimal_tabs);
        assert_eq!(s.appearance.backdrop.opacity(), 35);
        assert!(Arc::ptr_eq(
            &original,
            &s.appearance.backdrop.image().unwrap()
        ));
        s.style_choice(Choice::Theme(theme::Theme::Paper), cx);
        s.style_choice(Choice::Plain, cx);
        assert!(s.appearance.backdrop.image().is_none());
        s.undo_settings(cx);
        s.close_settings(cx);
        assert!(!s.appearance_open());
        assert_eq!(s.theme, theme::Theme::Pine);
        assert!(!s.appearance.backdrop.minimal_tabs);
        assert_eq!(s.appearance.backdrop.opacity(), 35);
        assert!(Arc::ptr_eq(
            &original,
            &s.appearance.backdrop.image().unwrap()
        ));
    })
    .unwrap();
    draw(window, cx);
    backdrop_idle(view, cx).await;
    check_png();

    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        s.style_choice(Choice::Scene(2), cx);
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    let saved = view
        .update(cx, |s, cx| {
            assert_eq!(s.appearance.backdrop.preset(), Some(2));
            s.style_choice(Choice::Strength(20), cx);
            s.style_choice(Choice::Theme(theme::Theme::Paper), cx);
            s.close_settings(cx);
            s.appearance.backdrop.image().unwrap()
        })
        .unwrap();
    backdrop_idle(view, cx).await;
    let disk = cx
        .background_executor()
        .spawn(async { Backdrop::read() })
        .await
        .unwrap();
    assert_eq!(disk.preset(), Some(2));
    assert_eq!(disk.opacity(), 20);
    assert_eq!(theme::Theme::read(), theme::Theme::Paper);
    assert!(!disk.chime && disk.warning().is_none());

    view.update(cx, |s, cx| {
        s.open_appearance(cx);
        s.style_choice(Choice::Scene(1), cx);
    })
    .unwrap();
    backdrop_idle(view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.appearance.backdrop.preset(), Some(1));
        assert!(!Arc::ptr_eq(
            &saved,
            &s.appearance.backdrop.image().unwrap()
        ));
        s.style_choice(Choice::Scene(2), cx);
        assert!(!s.appearance.busy());
        assert_eq!(s.appearance.backdrop.preset(), Some(2));
        assert!(Arc::ptr_eq(&saved, &s.appearance.backdrop.image().unwrap()));
        s.undo_settings(cx);
    })
    .unwrap();
    draw(window, cx);
    backdrop_idle(view, cx).await;
    view.update(cx, |s, cx| s.close_settings(cx)).unwrap();
    drop(fixtures);
    drop(profile);
    assert!(!dir.exists(), "temporary backdrop profile was not removed");
    eprintln!(
        "backdrop: stop_preserves_edits=true close_cancels_decode=true png=true async_files=true cancel_inflight=true reselect=true invalid_kept=true themes={} same_arc=true strength=35 burst=0,1,2 latest=2 repeat_reused=true original_restored=true undo_rollback=true autosave_reload=true saved_preset_reused=true cleanup=true",
        theme::Theme::ALL.len()
    );
}
