//! Local by default. Live probes require explicit flags and a configured target.
//! --smoke-grid --ssh-vim uses a disposable Vim buffer over a real SSH PTY.
use super::*;
use std::time::Duration;
fn draw(window: AnyWindowHandle, cx: &mut AsyncApp) {
    // Headless/hidden windows may get no presentation callbacks. Drive GPUI
    // explicitly in the test harness, never in the interactive paint loop.
    cx.update_window(window, |_, w, cx| {
        w.refresh();
        w.draw(cx).clear();
    })
    .expect("smoke window");
}
// A manual draw queues atlas uploads without presenting. Linux's Blade
// renderer must submit those uploads before a test releases the texture.
#[cfg(target_os = "linux")]
async fn present_frame(window: AnyWindowHandle, cx: &mut AsyncApp) {
    let presented = std::rc::Rc::new(std::cell::Cell::new(false));
    let ready = presented.clone();
    cx.update_window(window, |_, w, _| {
        w.on_next_frame(move |_, _| ready.set(true));
        w.refresh();
    })
    .expect("smoke window");
    let start = std::time::Instant::now();
    while !presented.get() {
        assert!(start.elapsed() < Duration::from_secs(5), "no Linux frame");
        Timer::after(Duration::from_millis(10)).await;
    }
}

pub fn run(
    window: AnyWindowHandle,
    view: Entity<Workspace>,
    cx: &mut App,
    metrics: startup::Metrics,
    measure: bool,
) {
    cx.spawn(async move |cx| {
        if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-config")) {
            crate::config_file::smoke::run(window, &view, cx).await;
            let _ = cx.update(|cx| cx.quit());
            return;
        }
        let started=metrics.start;
        let event_loop_us=started.elapsed().as_micros();
        for _ in 0..100 {
            #[cfg(windows)]
            if !measure {
                pull_smoke::draw_pending(window, &view, cx);
            }
            let ready = view
                .update(cx, |s, _| {
                    let Some(Tab {
                        content: Content::Shell(sh),
                        ..
                    }) = s.tabs.first()
                    else {
                        return false;
                    };
                    sh.frame
                        .lines
                        .iter()
                        .flatten()
                        .any(|r| !r.text.trim().is_empty())
                })
                .unwrap_or(false);
            if ready {
                break;
            }
            Timer::after(Duration::from_millis(5)).await;
        }
        let prompt_us=started.elapsed().as_micros();
        let sent = view.update(cx, |s, cx| {
            #[cfg(windows)]
            s.insert("set /a 173*391\r");
            #[cfg(not(windows))]
            s.insert("echo $((173*391))\r");
            cx.notify();
        });
        if sent.is_err() {
            std::process::exit(21)
        }
        for _ in 0..500 {
            Timer::after(Duration::from_millis(5)).await;
            #[cfg(windows)]
            if !measure {
                pull_smoke::draw_pending(window, &view, cx);
            }
            let ready = view
                .update(cx, |s, _| {
                    let Some(Tab {
                        content: Content::Shell(shell),
                        ..
                    }) = s.tabs.first()
                    else {
                        return false;
                    };
                    s.grid.0 >= 10
                        && s.origin.x != px(0.)
                        && shell
                            .frame
                            .lines
                            .iter()
                            .flatten()
                            .any(|r| r.text.contains("67643"))
                })
                .unwrap_or(false);
            if !ready {
                continue;
            }
            let result_us=started.elapsed().as_micros();
            draw(window, cx);
            if std::env::args().skip(1).eq(["--smoke-grid","--ssh-vim"]) {
                ssh_vim::run(window,&view,cx).await;
                let _=cx.update(|cx|cx.quit());
                return;
            }
            if std::env::args().skip(1).eq(["--smoke-appearance", "--kits"]) {
                appearance_smoke::check_tools(window, &view, cx);
                let _ = cx.update(|cx| cx.quit());
                return;
            }
            if std::env::args().skip(1).eq(["--smoke-motion", "--edges"]) {
                edges::run(window, &view, cx).await;
                let _ = cx.update(|cx| cx.quit());
                return;
            }
            if measure {
                let first_result_us=started.elapsed().as_micros();
                println!("first_result_us={first_result_us}");
                println!("app_us={} window_us={} pty_begin_us={} pty_ready_us={} attached_us={} event_loop_us={event_loop_us} prompt_us={prompt_us} result_us={result_us}",metrics.app_us,metrics.window_us,metrics.pty_begin_us,metrics.pty_ready_us,metrics.attached_us);
                if std::env::args_os().nth(2).as_deref()!=Some(std::ffi::OsStr::new("--brief")){
                    Timer::after(Duration::from_secs(8)).await;
                }
            }
            let ok = view
                .update(cx, |s, cx| {
                    // Exercise the destination hand-off on the disposable local PTY.
                    // Cancel before submission. No test data goes on the network.
                    let Some(Tab{content:Content::Shell(shell),..})=s.tabs.first_mut() else{return false;};
                    let destination="dev@build.invalid:2944";
                    shell.reconnect=Some(Connection {command:remote::ssh(destination).unwrap(),destination:destination.to_owned(),term:Terminal::DEFAULT_TERM.into()});
                    s.act(Action::Browse,cx);
                    let valid=matches!(s.prompt.take(), Some(Prompt{mode:Mode::Browse,value}) if value==destination);
                    if let Content::Shell(shell)=&mut s.tabs[0].content { shell.reconnect=None; }
                    if !valid {return false;}
                    eprintln!("SFTP destination prefill verified, no connection submitted");
                    s.act(Action::Split, cx);
                    s.tabs.len() == 2 && s.other() == Some(0)
                })
                .unwrap_or(false);
            if !ok {
                std::process::exit(24)
            }
            Timer::after(Duration::from_millis(250)).await;
            draw(window, cx);
            let ok = view
                .update(cx, |s, cx| {
                    eprintln!(
                        "split view {:?}, origin {:?}, tabs {}, split {:?}",
                        s.grid,
                        s.origin,
                        s.tabs.len(),
                        s.split
                    );
                    if s.grid.0 > 80 {
                        return false;
                    }
                    s.act(Action::Select(0), cx);
                    if s.other() != Some(1) {
                        return false;
                    }
                    s.act(Action::Close, cx);
                    s.act(Action::Ssh, cx);
                    // Submit only the invalid address. Never start SSH in this smoke test.
                    s.insert("user@localhost:");
                    s.prompt_key("enter", cx);
                    if s.tabs.len() != 1 || !s.prompt.as_ref().is_some_and(|p| {
                        p.value == "user@localhost:"
                            && p.ssh_error() == Some("端口必须是 1 到 65535 的整数")
                    }) {
                        return false;
                    }
                    s.insert("2222");
                    let valid = s
                        .prompt
                        .as_ref()
                        .is_some_and(|p| p.value == "user@localhost:2222" && p.ssh_error().is_none());
                    s.prompt_key("escape", cx);
                    valid && s.prompt.is_none() && s.tabs.len() == 1 && s.split.is_none()
                })
                .unwrap_or(false);
            if !ok {
                std::process::exit(25)
            }
            if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--smoke-grid")){
                #[cfg(windows)]
                pull_smoke::run(window,&view,cx).await;
                grid_smoke::run(window,&view,cx).await;
                let _ = cx.update(|cx| cx.quit());
                return;
            }
            if std::env::args().nth(1).as_deref()==Some("--smoke-settings") {
                keyboard::regions(window,&view,cx);
            }
            remote_workflow(window, &view, cx).await;
            if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--smoke-backdrop")){
                appearance_smoke::backdrop(window,&view,cx).await;
            }
            if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--smoke-settings")){
                appearance_smoke::settings(window,&view,cx).await;
            }
            if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--smoke-editor")){
                editor_smoke::run(window,&view,cx).await;
            }
            if matches!(std::env::args().nth(1).as_deref(), Some("--smoke-appearance" | "--smoke-motion")) {
                if std::env::args_os().nth(2).as_deref()==Some(std::ffi::OsStr::new("--motion-compare")) {
                    motion_compare::run(window,&view,cx).await;
                } else {
                    appearance_smoke::run(window,&view,cx).await;
                }
            }
            if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--smoke-hosts")){
                hosts_smoke::run(window,&view,cx).await;
            }
            if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--smoke-intel")){
                intel_smoke::run(window,&view,cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-bridge")) {
                if live_ssh_enabled() {
                    live_ssh::run(window,&view,cx).await;
                } else {
                    bridge_smoke::run(window,&view,cx).await;
                }
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-clang")) {
                lsp::clang(window, &view, cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-sftp")) {
                platform::sftp(window, &view, cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-agent")) {
                agent_smoke::run(window, &view, cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-dap")) {
                platform::debugger(window, &view, cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-lsp")) {
                lsp::run(window, &view, cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-navigation")) {
                navigation(window, &view, cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-workspace")) {
                workspace(window,&view,cx).await;
            }
            if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-css")) {
                css(window, &view, cx).await;
            }
            let _ = cx.update(|cx| cx.quit());
            return;
        }
        std::process::exit(23);
    })
    .detach();
}

mod lsp;
mod platform;

async fn navigation(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let root = std::env::args_os()
        .nth(2)
        .map(PathBuf::from)
        .and_then(|p| std::path::absolute(p).ok())
        .expect("navigation fixture directory");
    let source = root.join("panel.css");
    let target = root.join("tokens.css");
    let mut doc = Document::open(&source).expect("panel.css");
    let line = doc.line(1);
    let col = line
        .split_once("--accent")
        .expect("var(--accent)")
        .0
        .chars()
        .count()
        + 4;
    doc.set_cursor(1, col);
    let press = |key: &'static str, alt: bool, cx: &mut AsyncApp| {
        cx.update_window(window, |_, w, cx| {
            view.update(cx, |s, cx| {
                s.key(
                    &KeyDownEvent {
                        keystroke: Keystroke {
                            key: key.into(),
                            modifiers: Modifiers {
                                alt,
                                ..Default::default()
                            },
                            key_char: None,
                        },
                        is_held: false,
                    },
                    w,
                    cx,
                )
            });
        })
        .unwrap();
    };
    view.update(cx, |s, _| {
        s.navigation.set_root(root.clone());
        s.cwd = root;
        s.tabs.push(Tab::local_document(source, doc));
        s.select(s.tabs.len() - 1);
    })
    .unwrap();
    press("f12", false, cx);
    settle(window, view, cx).await;
    let ok = view
        .update(cx, |s, _| {
            eprintln!("project jump: {}", s.status);
            if s.tabs.len() != 3 || s.tabs[s.active].local_key() != Some(layout::local_key(&target))
            {
                return false;
            }
            let Content::Code(e) = &mut s.tabs[s.active].content else {
                return false;
            };
            if e.doc.cursor() != (1, 2) || e.doc.dirty() {
                return false;
            }
            e.doc.set_cursor(0, 0);
            e.doc.insert(".preview { --accent: coral; }\n");
            true
        })
        .unwrap_or(false);
    if !ok {
        std::process::exit(41)
    }
    press("left", true, cx);
    let back = view
        .update(cx, |s, _| {
            matches!(&s.tabs[s.active].content, Content::Code(e)
        if s.active==1 && e.doc.cursor()==(1,col))
        })
        .unwrap_or(false);
    if !back {
        std::process::exit(42)
    }
    press("f12", false, cx);
    settle(window, view, cx).await;
    let multiple = view
        .update(cx, |s, _| {
            matches!(&s.picker,Some(picker::Picker{
        items:picker::Choices::Definitions(list),..
    }) if list.entries.len()==2)
        })
        .unwrap_or(false);
    if !multiple {
        std::process::exit(43)
    }
    press("down", false, cx);
    press("enter", false, cx);
    settle(window, view, cx).await;
    let dirty=view.update(cx, |s,_| matches!(&s.tabs[s.active].content,Content::Code(e)
        if s.tabs.len()==3 && e.doc.cursor()==(2,2) && e.doc.dirty() && e.doc.line(0).contains("coral"))).unwrap_or(false);
    if !dirty {
        std::process::exit(44)
    }
    lsp::press(window, view, "f12", true, cx);
    settle(window, view, cx).await;
    let references = view.update(cx, |s,_| matches!(&s.picker, Some(picker::Picker {
        items: picker::Choices::Definitions(list), ..
    }) if list.entries.len()==1 && list.entries[0].row==1 && list.entries[0].column == col-4 && list.title().contains("引用"))).unwrap_or(false);
    if !references {
        std::process::exit(46);
    }
    press("enter", false, cx);
    settle(window, view, cx).await;
    let landed = view
        .update(cx, |s, _| {
            matches!(&s.tabs[s.active].content, Content::Code(e)
        if s.active == 1 && e.doc.cursor() == (1,col-4))
        })
        .unwrap_or(false);
    if !landed {
        std::process::exit(47);
    }
    eprintln!("css references: picker={references} unicode_jump={landed}");
    press("left", true, cx);
    press("left", true, cx);
    // Mutate the source caret within the same event turn as the request.
    view.update(cx, |s, cx| {
        s.act(Action::Definition, cx);
        if let Content::Code(e) = &mut s.tabs[s.active].content {
            e.doc.set_cursor(0, 0);
        }
    })
    .unwrap();
    settle(window, view, cx).await;
    let stale = view
        .update(cx, |s, cx| {
            let discarded = s.picker.is_none() && s.active == 1;
            if let Content::Code(e) = &mut s.tabs[s.active].content {
                e.doc.set_cursor(1, col);
            }
            s.act(Action::Definition, cx);
            s.act(Action::Select(0), cx);
            discarded
        })
        .unwrap_or(false);
    Timer::after(Duration::from_millis(75)).await;
    let cancelled = view
        .update(cx, |s, _| {
            s.picker.is_none() && s.active == 0 && s.jobs.operation.is_none()
        })
        .unwrap_or(false);
    eprintln!(
        "navigation: back={back} multiple={multiple} dirty_reused={dirty} stale_discarded={stale} cancelled={cancelled}"
    );
    if !stale || !cancelled {
        std::process::exit(45)
    }
}

// Opt-in: exercise the actual picker, request generation and one-step undo
// against a trusted local server. This path never saves the sample file.
async fn css(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let Some(path) = std::env::args_os().nth(2).map(PathBuf::from) else {
        std::process::exit(26)
    };
    let definition = path.with_file_name("definition.css");
    let mut doc = Document::open(&path).expect("CSS fixture");
    if doc.line(0) != "/*🙂*/ .a { col" {
        std::process::exit(27)
    }
    doc.set_cursor(0, 14);
    view.update(cx, |s, cx| {
        s.tabs.push(Tab {
            name: "fixture.css".into(),
            content: Content::Code(Box::new(Editor {
                log: Default::default(),
                colors: Default::default(),
                doc,
                folding: Default::default(),
                origin: Origin::Local(path),
                read_id: Rc::new(()),
                jump_mark: None,
                left: 0,
                wrap_start: 0,
                wrap_column: 0,
                top: 0,
            })),
        });
        s.select(s.tabs.len() - 1);
        s.act(Action::Complete, cx);
    })
    .expect("open fixture");
    for _ in 0..400 {
        Timer::after(Duration::from_millis(25)).await;
        if view
            .update(cx, |s, _| s.jobs.operation.is_none())
            .unwrap_or(true)
        {
            break;
        }
    }
    draw(window, cx);
    let ok = view
        .update(cx, |s, cx| {
            let Some(picker::Picker {
                items: picker::Choices::Completions { items, .. },
                ..
            }) = &s.picker
            else {
                eprintln!("no completion: {}", s.status);
                return false;
            };
            let Some(index) = items.iter().position(|name| name == "color") else {
                return false;
            };
            s.pick(index, cx);
            let Content::Code(e) = &mut s.tabs[s.active].content else {
                return false;
            };
            if e.doc.line(0) != "/*🙂*/ .a { color" {
                return false;
            }
            e.doc.undo();
            e.doc.line(0) == "/*🙂*/ .a { col" && !e.doc.dirty()
        })
        .unwrap_or(false);
    if !ok {
        std::process::exit(28)
    }
    // A local CSS language server must not receive an offline SSH snapshot.
    let definition = definition.canonicalize().expect("local CSS fixture");
    let doc = Document::open(&definition).expect("definition.css");
    let mut tab = Tab::local_document(definition, doc);
    let Content::Code(e) = &mut tab.content else {
        unreachable!()
    };
    e.doc.set_cursor(1, 28);
    view.update(cx, |s, _| {
        s.tabs.push(tab);
        s.select(s.tabs.len() - 1);
    })
    .unwrap();
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            s.key(
                &KeyDownEvent {
                    keystroke: Keystroke {
                        key: "f12".into(),
                        modifiers: Modifiers::default(),
                        key_char: None,
                    },
                    is_held: false,
                },
                w,
                cx,
            );
        });
    })
    .unwrap();
    for _ in 0..400 {
        Timer::after(Duration::from_millis(25)).await;
        if view
            .update(cx, |s, _| s.jobs.operation.is_none())
            .unwrap_or(true)
        {
            break;
        }
    }
    draw(window, cx);
    let result=view.update(cx,|s,_|{
        eprintln!("definition: {}",s.status);
        matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor()==(0,14) && e.visible_mark().is_some() && e.doc.selection().is_none() && !e.doc.dirty())
    }).unwrap_or(false);
    if !result {
        std::process::exit(29);
    }
    view.update(cx,|s,_|{
        let file=RemoteFile{host:"-fixture".into(),path:"./demo.c".into()};
        s.tabs.push(Tab::from_remote(file,"void init_more();\nint init() {}".into()).unwrap());
        s.select(s.tabs.len()-1);
        s.reveal_remote_match(Some(agent::RemoteLocation::Definition(1,"init".into())));
        assert!(matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor()==(1,4) && e.visible_mark().is_some_and(|m|m.start==4&&m.end==8) && e.doc.selection().is_none()));
        eprintln!("remote definition fixture: target=true selection=false");
    }).unwrap();
}

// Exercise GPUI panel navigation, publication failure, tab protection and
// stale-response handling without a reachable destination or an SSH process.
async fn remote_workflow(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    view.update(cx, |s, _| {
        let file = RemoteFile {
            host: "-invalid".into(),
            path: "./example.css".into(),
        };
        assert!(remote::sftp(&file.host).is_err());
        let tab = Tab::from_remote(file, "a {}".into()).unwrap();
        s.tabs.push(tab);
        s.picker = Some(picker::Picker {
            items: picker::Choices::Files {
                host: "-invalid".into(),
                dir: ".".into(),
                entries: vec![remote::browser::Entry {
                    name: "example.css".into(),
                    is_dir: false,
                    size: 4,
                }],
            },
            selected: 1,
        });
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        s.picker_key("e", cx);
        assert_eq!(s.active, 1);
        s.insert("x");
        s.act(Action::Save, cx);
        assert!(s.prompt.is_none() && s.tabs[s.active].dirty() && s.jobs.transfers.pending() == 0);
        s.act(Action::ReviewRemote, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert!(matches!(
            s.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Publish(_))
        ));
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        s.submit(cx);
        s.act(Action::Close, cx);
        assert!(s.is_publishing() && s.prompt.is_none() && s.tabs.len() == 2);
        s.insert("y");
        s.act(Action::Select(0), cx);
        s.act(Action::Transfers, cx);
    })
    .unwrap();
    draw(window, cx);
    for _ in 0..150 {
        Timer::after(Duration::from_millis(10)).await;
        if view
            .update(cx, |s, _| s.jobs.transfers.pending() == 0)
            .unwrap_or(true)
        {
            break;
        }
    }
    draw(window, cx);
    let ok=view.update(cx,|s,cx|{
        let failed=s.picker.as_ref().is_some_and(|p|p.label(0).1=="失败");
        let intact=matches!(&s.tabs[1].content,Content::Code(e) if e.doc.dirty() && e.doc.line(0)=="xya {}");
        s.act(Action::Select(1),cx);
        s.act(Action::Close,cx);
        let protected=matches!(s.prompt.as_ref().map(|p|&p.mode),Some(Mode::Discard(_)));
        s.submit(cx);
        eprintln!("remote fixture: failure={failed} intact={intact} protected={protected}");
        failed && intact && protected && s.tabs.len()==1
    }).unwrap_or(false);
    if !ok {
        std::process::exit(30);
    }
}

mod agent_smoke;
mod appearance_smoke;
mod bridge_smoke;
mod grid_smoke;
mod keyboard;
mod live_ssh;
#[cfg(windows)]
mod pull_smoke;
mod ssh_vim;
pub(crate) fn live_ssh_enabled() -> bool {
    std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-bridge"))
        && std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--live-read-only"))
}
mod edges;
mod editor_smoke;
mod hosts_smoke;
mod intel_smoke;
mod motion_compare;
mod motion_idle;
mod motion_smoke;
async fn settle(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    for _ in 0..300 {
        draw(window, cx);
        if view
            .update(cx, |s, _| {
                !s.layout.saving_layout
                    && s.jobs.operation.is_none()
                    && !s.project.tree_busy()
                    && s.jobs.syntax_jobs == 0
            })
            .unwrap_or(false)
        {
            return;
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    std::process::exit(31);
}

// The launcher creates a fresh case directory. Never exercise the save path
// against a real profile, or a state directory that already exists.
async fn workspace(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let dir = std::env::current_dir().unwrap();
    let profile = dir.join("state");
    if dir.parent() != Some(std::env::temp_dir().as_path())
        || !dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .starts_with("ft-layout-")
        || std::env::var_os("FORGETERM_CONFIG_DIR")
            .map(PathBuf::from)
            .as_ref()
            != Some(&profile)
        || profile.try_exists().unwrap_or(true)
    {
        std::process::exit(32);
    }
    let files = [dir.join("open.rs"), dir.join("theme.css")];
    view.update(cx, |s, cx| {
        for (path, col) in files.iter().zip([4, 2]) {
            let mut doc = Document::open(path).unwrap();
            doc.set_cursor(1, col);
            s.tabs.push(Tab::local_document(path.clone(), doc));
        }
        s.select(1);
        s.act(Action::Split, cx);
        assert_eq!(s.other(), Some(2));
        s.act(Action::SaveLayout, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        eprintln!("save: {}", s.status);
        assert!(s.status.starts_with("已保存布局"));
        assert!(profile.join("workspace.layout").is_file());
        s.act(Action::Close, cx);
        s.act(Action::Close, cx);
        assert_eq!(s.tabs.len(), 1);
        s.act(Action::RestoreLayout, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert!(
            matches!(s.prompt.as_ref().map(|p| &p.mode), Some(Mode::Restore(_))),
            "{}",
            s.status
        );
        s.submit(cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!((s.tabs.len(), s.active, s.other()), (3, 1, Some(2)));
        for (index, col) in [(1, 4), (2, 2)] {
            let Content::Code(e) = &s.tabs[index].content else {
                unreachable!()
            };
            assert_eq!(e.doc.cursor(), (1, col));
            let tree = e.colors.at(e.doc.stamp().0).unwrap();
            assert!(!tree.is_incremental());
            if index == 1 {
                let runs = tree.line(1);
                assert_eq!(runs, vec![("inside".to_owned(), 0x8298ad)]);
            }
        }
        s.insert("中");
        s.insert("a");
        s.insert("b");
        cx.notify();
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Content::Code(e) = &s.tabs[1].content else {
            unreachable!()
        };
        let tree = e.colors.at(e.doc.stamp().0).unwrap();
        assert!(tree.is_incremental());
        assert_eq!(tree.line(1), vec![("insi中abde".to_owned(), 0x8298ad)]);
        s.act(Action::RestoreLayout, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| s.submit(cx)).unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        let Content::Code(e) = &s.tabs[1].content else {
            unreachable!()
        };
        assert_eq!(s.tabs.len(), 3);
        assert_eq!(e.doc.cursor(), (1, 7));
        assert_eq!(e.doc.line(1), "insi中abde");
        assert!(e.doc.dirty());
        eprintln!(
            "layout: local=2 shell=1 split=2 dirty_preserved=true syntax=rust,css incremental=true"
        );
    })
    .unwrap();
}
