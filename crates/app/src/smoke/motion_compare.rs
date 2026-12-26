//! A/B in the disposable smoke window. GPUI draw time excludes Present.
//! Input time ends when the foreground workspace observes the echoed Frame.
use super::*;
use std::{cell::RefCell, time::Instant};

const WARMUP: usize = 6;
const ACTIONS: usize = 48;
const ROWS: usize = 4096;
const ROUNDS: usize = 3;
const KEYS: usize = 20;

fn stats(phase: &str, metric: &str, samples: &mut [u64]) {
    if samples.is_empty() {
        eprintln!("MOTION_AB phase={phase} metric={metric} n=0 insufficient_samples=true");
        return;
    }
    samples.sort_unstable();
    let [p50, p95, p99] = [50, 95, 99].map(|q| samples[(q * samples.len()).div_ceil(100) - 1]);
    eprintln!(
        "MOTION_AB phase={phase} metric={metric} n={} p50_us={p50} p95_us={p95} p99_us={p99} max_us={}",
        samples.len(),
        samples.last().unwrap()
    );
}

// Intentionally avoid Window::refresh, which disables GPUI view caching.
// The second draw samples an in-progress transition, with identical explicit
// work on both arms. OS-scheduled frames between draws are not timed here.
fn draw_us(window: AnyWindowHandle, cx: &mut AsyncApp) -> u64 {
    cx.update_window(window, |_, w, app| {
        let start = Instant::now();
        w.draw(app).clear();
        start.elapsed().as_micros() as u64
    })
    .unwrap()
}

// Includes both the draws above and platform-driven Workspace renders. Reading
// the counter must not notify the entity or schedule an idle frame.
fn paints(view: &Entity<Workspace>, cx: &mut AsyncApp) -> u64 {
    cx.update(|app| view.read(app).paint.motion.paint_count())
        .unwrap()
}

async fn interact(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    eprintln!("INTERACTION_BEGIN");
    let initial_count = paints(view, cx);
    let started = Instant::now();
    for phase in ["tabs", "sidebar", "prompt"] {
        eprintln!("MOTION_AB interaction_begin={phase}");
        let before = paints(view, cx);
        let mut action = Vec::with_capacity(ACTIONS);
        let mut initial = Vec::with_capacity(ACTIONS);
        let mut follow = Vec::with_capacity(ACTIONS);
        for n in 0..WARMUP + ACTIONS {
            let start = Instant::now();
            view.update(cx, |s, cx| match phase {
                "tabs" => s.act(Action::Select(1 + (n * 37) % 99), cx),
                "sidebar" => {
                    s.reveal_section([Section::Project, Section::Tools, Section::Sessions][n % 3]);
                    cx.notify();
                }
                _ if n.is_multiple_of(2) => s.act(Action::Switch, cx),
                _ => s.prompt_key("escape", cx),
            })
            .unwrap();
            let elapsed = start.elapsed().as_micros() as u64;
            let first = draw_us(window, cx);
            Timer::after(Duration::from_millis(14)).await;
            let second = draw_us(window, cx);
            Timer::after(Duration::from_millis(14)).await;
            if n >= WARMUP {
                action.push(elapsed);
                initial.push(first);
                follow.push(second);
            }
        }
        stats(phase, "dispatch", &mut action);
        stats(phase, "gpui_draw_first_no_present", &mut initial);
        stats(phase, "gpui_draw_next_no_present", &mut follow);
        eprintln!(
            "MOTION_AB interaction_end={phase} workspace_renders={} explicit_draws={} warmup_included=true",
            paints(view, cx) - before,
            2 * (WARMUP + ACTIONS)
        );
    }
    eprintln!(
        "INTERACTION_END elapsed_ms={} workspace_renders={}",
        started.elapsed().as_millis(),
        paints(view, cx) - initial_count
    );
}

fn assert_still(s: &Workspace) {
    assert!(!s.paint.motion.animating());
    assert_eq!(s.paint.motion.pane(), 0.);
    assert_eq!(s.paint.motion.side(), 0.);
    assert_eq!(s.paint.motion.overlay_y(), 0.);
}

// Keep this separate from the timed series. All three modes exercise the
// same toggle sequence. No preferences are written to disk.
async fn check_controls(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let (reduce, rich) = view
        .update(cx, |s, cx| {
            let saved = (s.prefs.reduce_motion, s.prefs.rich_motion);
            s.prefs.reduce_motion = true;
            s.prefs.rich_motion = false;
            s.act(Action::Select(1), cx);
            s.reveal_section(Section::Sessions);
            saved
        })
        .unwrap();
    draw_us(window, cx);
    view.update(cx, |s, cx| {
        assert_still(s);
        s.prefs.reduce_motion = false;
        s.act(Action::Search, cx);
    })
    .unwrap();
    draw_us(window, cx);
    view.update(cx, |s, cx| {
        assert_eq!(s.paint.motion.overlay_y(), 0.);
        s.prompt_key("escape", cx);
        s.prefs.rich_motion = true;
    })
    .unwrap();
    draw_us(window, cx);
    for step in 0usize..7 {
        let opening = step.is_multiple_of(2);
        let index = if opening { 2 } else { 1 };
        let section = if opening {
            Section::Tools
        } else {
            Section::Sessions
        };
        view.update(cx, |s, cx| {
            if !opening {
                s.prompt_key("escape", cx);
            }
            s.act(Action::Select(index), cx);
            s.reveal_section(section);
            if opening {
                s.act(Action::Search, cx);
            }
        })
        .unwrap();
        draw_us(window, cx);
        view.update(cx, |s, _| {
            assert_eq!(s.active, index);
            assert!(s.panels.section == section);
            assert_eq!(s.prompt.is_some(), opening);
            let y = s.paint.motion.overlay_y();
            assert!((0.0..=3.0).contains(&y));
            if !opening {
                assert_eq!(y, 0.);
            } else if step == 0 {
                assert!(s.paint.motion.animating() && y > 0.);
            }
        })
        .unwrap();
        Timer::after(Duration::from_millis(8)).await;
    }
    let since = Instant::now();
    while view.update(cx, |s, _| s.paint.motion.animating()).unwrap() {
        assert!(
            since.elapsed() < Duration::from_secs(2),
            "motion did not settle"
        );
        Timer::after(Duration::from_millis(8)).await;
        draw_us(window, cx);
    }
    let settle_ms = since.elapsed().as_millis();
    view.update(cx, |s, cx| {
        assert_still(s);
        assert!(s.prompt.is_some());
        s.prompt_key("escape", cx);
        s.act(Action::Select(1), cx);
        s.reveal_section(Section::Sessions);
    })
    .unwrap();
    draw_us(window, cx);
    view.update(cx, |s, cx| {
        assert!(s.paint.motion.animating());
        s.prefs.reduce_motion = true;
        s.act(Action::Search, cx);
    })
    .unwrap();
    draw_us(window, cx);
    view.update(cx, |s, cx| {
        assert_still(s);
        assert!(s.prompt.is_some());
        s.prompt_key("escape", cx);
        s.prefs.reduce_motion = reduce;
        s.prefs.rich_motion = rich;
    })
    .unwrap();
    draw_us(window, cx);
    eprintln!(
        "MOTION_AB_CONTROLS reversals=6 baseline_overlay_zero=true rich_overlay=true settle_ms={settle_ms} pending=false reduce_immediate=true restored_reduce={reduce} restored_rich={rich}"
    );
}

fn shell(s: &Workspace, i: usize) -> &Session {
    let Content::Shell(sh) = &s.tabs[i].content else {
        panic!("expected local shell")
    };
    assert!(sh.desk.is_none() && sh.reconnect.is_none() && !sh.frame.exited);
    sh
}

fn send(s: &mut Workspace, i: usize, bytes: &[u8]) {
    shell(s, i);
    let Content::Shell(sh) = &mut s.tabs[i].content else {
        unreachable!()
    };
    assert!(sh.term.send(bytes));
}

fn contains_row(frame: &Frame, prefix: &str) -> bool {
    frame.lines.iter().rev().any(|row| {
        row.iter()
            .flat_map(|run| run.text.bytes())
            .take(prefix.len())
            .eq(prefix.bytes())
    })
}

#[derive(Default)]
struct Probe {
    key: String,
    echo: Option<Instant>,
    polled: bool,
    output: String,
    last: String,
    began: Option<Instant>,
    done: Option<Instant>,
}

impl Probe {
    fn sample(&mut self, s: &Workspace, polled: bool) {
        let now = Instant::now();
        if self.echo.is_none()
            && !self.key.is_empty()
            && contains_row(&shell(s, 1).frame, &self.key)
        {
            self.echo = Some(now);
            self.polled = polled;
        }
        if self.done.is_none() && !self.output.is_empty() {
            let frame = &shell(s, 2).frame;
            if self.began.is_none() && contains_row(frame, &self.output) {
                self.began = Some(now);
            }
            if contains_row(frame, &self.last) {
                self.done = Some(now);
            }
        }
    }
}

async fn wait_for(
    hidden: Option<AnyWindowHandle>,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    probe: &RefCell<Probe>,
    field: fn(&Probe) -> Option<Instant>,
    label: &str,
) -> Instant {
    let start = Instant::now();
    loop {
        if let Some(time) = field(&probe.borrow()) {
            return time;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout waiting for {label}"
        );
        Timer::after(Duration::from_millis(2)).await;
        // A hidden smoke window has no compositor driving the pull-based
        // renderer. Consume dirty panes there only, leaving --inspect untouched.
        #[cfg(windows)]
        if let Some(window) = hidden {
            pull_smoke::draw_pending(window, view, cx);
        }
        #[cfg(not(windows))]
        let _ = hidden;
        // A render between PTY wakeups can also consume terminal damage.
        if field(&probe.borrow()).is_none() {
            view.update(cx, |s, _| probe.borrow_mut().sample(s, true))
                .unwrap();
        }
    }
}

async fn echo_phase(
    hidden: Option<AnyWindowHandle>,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    stress: bool,
) {
    let phase = if stress { "PTY_STRESS" } else { "PTY_NORMAL" };
    eprintln!("{phase}_BEGIN");
    let phase_start = Instant::now();
    let probe = Rc::new(RefCell::new(Probe::default()));
    let watch = probe.clone();
    let _subscription = cx
        .update(|app| {
            app.observe(view, move |v, app| {
                watch.borrow_mut().sample(v.read(app), false)
            })
        })
        .unwrap();
    let mut times = Vec::with_capacity(ROUNDS * KEYS);
    let mut polled = Vec::with_capacity(ROUNDS * KEYS);
    let mut loads = Vec::with_capacity(ROUNDS);
    for round in 0..ROUNDS {
        let id = round + if stress { ROUNDS } else { 0 };
        // Give each line a unique prefix. Only one printable key follows
        // per measured sample; the unfinished REM never runs user code.
        *probe.borrow_mut() = Probe {
            key: format!("FT>rem k{id}-"),
            ..Default::default()
        };
        view.update(cx, |s, _| {
            assert_eq!(s.active, 1);
            s.insert(&format!("\rrem k{id}-"));
        })
        .unwrap();
        wait_for(hidden, view, cx, &probe, |p| p.echo, "REM prefix").await;
        let mut launched = None;
        let before = times.len();
        if stress {
            let prefix = format!("FTLOAD{id}-");
            let command = format!(
                "for /L %i in (1,1,{ROWS}) do @echo {prefix}%i:0123456789abcdef0123456789\r"
            );
            {
                let mut p = probe.borrow_mut();
                p.last = format!("{prefix}{ROWS}:");
                p.output = prefix;
            }
            // Read paint counters outside the timed interval; avoid triggering
            // a workspace update or another draw from the measurement itself.
            let frame_start = paints(view, cx);
            let launch = Instant::now();
            view.update(cx, |s, _| {
                assert_eq!(s.other(), Some(2));
                send(s, 2, command.as_bytes());
            })
            .unwrap();
            let first = wait_for(
                hidden,
                view,
                cx,
                &probe,
                |p| p.began,
                "first visible output",
            )
            .await;
            launched = Some((launch, first, frame_start));
        }
        for i in 0..KEYS {
            if stress && probe.borrow().done.is_some() {
                break;
            }
            if stress && i.is_multiple_of(5) {
                view.update(cx, |s, cx| {
                    s.reveal_section(if i.is_multiple_of(10) {
                        Section::Tools
                    } else {
                        Section::Sessions
                    });
                    cx.notify();
                })
                .unwrap();
            }
            {
                let mut p = probe.borrow_mut();
                p.key.push('x');
                p.echo = None;
            }
            let start = Instant::now();
            view.update(cx, |s, _| {
                assert!(s.active == 1 && s.prompt.is_none() && s.picker.is_none());
                s.insert("x");
            })
            .unwrap();
            let seen = wait_for(hidden, view, cx, &probe, |p| p.echo, "PTY echo").await;
            // Exclude keys whose echo landed after the last producer row.
            if probe.borrow().done.is_none_or(|done| seen < done) {
                let elapsed = seen.duration_since(start).as_micros() as u64;
                times.push(elapsed);
                if probe.borrow().polled {
                    polled.push(elapsed);
                }
            }
        }
        if let Some((launch, first, frame_start)) = launched {
            let finish =
                wait_for(hidden, view, cx, &probe, |p| p.done, "last visible output").await;
            let us = finish.duration_since(launch).as_micros() as u64;
            let first_us = first.duration_since(launch).as_micros();
            let stream_us = finish.duration_since(first).as_micros();
            let renders = paints(view, cx) - frame_start;
            loads.push(us);
            eprintln!(
                "MOTION_AB phase={phase} round={round} rows={ROWS} output_us={us} overlap_keys={} first_row_us={first_us} stream_us={stream_us} workspace_renders={renders}",
                times.len() - before
            );
        }
    }
    stats(phase, "key_to_workspace_echo", &mut times);
    // The fallback timer can wake late. Keep the historical, inclusive metric
    // and expose its tail composition instead of subtracting a guessed delay.
    if !times.is_empty() {
        let p95 = times[(95 * times.len()).div_ceil(100) - 1];
        let tail = |values: &[u64]| values.iter().filter(|&&t| t >= p95).count();
        eprintln!(
            "MOTION_AB_ECHO_SOURCE phase={phase} observed={} polled={} at_or_above_p95={} polled_at_or_above_p95={} fallback_ms=2",
            times.len() - polled.len(),
            polled.len(),
            tail(&times),
            tail(&polled)
        );
    }
    if stress {
        stats(phase, "output_to_last_row", &mut loads);
    }
    eprintln!(
        "{phase}_END elapsed_ms={}",
        phase_start.elapsed().as_millis()
    );
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let mode = std::env::var("FORGETERM_MOTION_AB").expect("FORGETERM_MOTION_AB=off/on/trial");
    assert!(matches!(mode.as_str(), "off" | "on" | "trial"));
    let (viewport, scale) = cx
        .update_window(window, |_, w, _| (w.viewport_size(), w.scale_factor()))
        .unwrap();
    eprintln!("MOTION_AB_BEGIN mode={mode} viewport={viewport:?} scale={scale} present=false");
    view.update(cx, |s, cx| {
        assert_eq!(
            s.tabs.len(),
            1,
            "requires the disposable local smoke workspace"
        );
        shell(s, 0);
        s.single();
        s.prefs.reduce_motion = mode == "off";
        s.prefs.rich_motion = mode == "trial";
        s.paint.motion.count_paints();
        s.reveal_section(Section::Sessions);
        let source = "fn sample() { let value = 0x3566; }\n".repeat(40);
        for i in 1..100 {
            // Same synthetic document constructor as motion_smoke. Never connect.
            let file = RemoteFile {
                host: "fixture.invalid".into(),
                path: format!("./src/{i:03}/main.txt"),
            };
            s.tabs.push(Tab::from_remote(file, source.clone()).unwrap());
        }
        s.select(1);
        cx.notify();
    })
    .unwrap();
    draw_us(window, cx);
    Timer::after(Duration::from_millis(500)).await;
    eprintln!("IDLE_BEGIN");
    let idle = motion_idle::sample(window, view, cx, Duration::from_secs(4)).await;
    let idle_renders = idle.renders();
    eprintln!("IDLE_END");
    eprintln!("MOTION_AB phase=idle workspace_renders={idle_renders}");
    idle.report();
    interact(window, view, cx).await;
    check_controls(window, view, cx).await;

    if cfg!(windows) {
        view.update(cx, |s, cx| {
            assert!(s.prompt.is_none() && s.picker.is_none());
            s.select(0);
            s.tabs.truncate(1);
            for i in 1..=2 {
                let (_, spec) = startup::shell(false);
                assert_eq!(spec.args, ["/D"]);
                s.launch(format!("Local probe {i}"), Ok(spec), cx);
                assert_eq!(s.active, i, "{}", s.status);
            }
            s.show_pair(1);
            s.select(1);
            assert_eq!(s.other(), Some(2));
            cx.notify();
        })
        .unwrap();
        draw_us(window, cx);
        Timer::after(Duration::from_millis(250)).await;
        view.update(cx, |s, _| {
            assert!(s.grid.0 >= 36);
            for i in [1, 2] {
                send(s, i, b"prompt FT$G\r");
            }
        })
        .unwrap();
        Timer::after(Duration::from_millis(300)).await;
        let hidden = (!std::env::args_os().any(|arg| arg == "--inspect")).then_some(window);
        eprintln!("MOTION_AB pty_draw_pending={}", hidden.is_some());
        echo_phase(hidden, view, cx, false).await;
        echo_phase(hidden, view, cx, true).await;
    } else {
        eprintln!("MOTION_AB PTY phases require Windows CMD /D");
    }
    eprintln!("MOTION_AB_END mode={mode}");
}
