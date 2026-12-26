//! Long samples distinct from the original density workload. Drive the
//! production GPUI code path without awaiting a platform presentation.
use super::*;
use std::time::Instant;

const COUNT: usize = 100;
const WARMUP: usize = 32;
const SAMPLES: usize = 640;

fn percentiles(values: &mut [u64]) -> [u64; 3] {
    values.sort_unstable();
    [50, 95, 99].map(|q| values[(values.len() * q).div_ceil(100) - 1])
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let (size, scale) = cx
        .update_window(window, |_, w, _| (w.viewport_size(), w.scale_factor()))
        .unwrap();
    eprintln!("motion: viewport={size:?} scale={scale}");
    let forest = view
        .update(cx, |s, _| {
            assert_eq!(s.appearance.backdrop.preset(), Some(0));
            assert!(s.appearance.backdrop.work_opacity(s.theme) > 0);
            s.panels.section = Section::Sessions;
            s.panels.sidebar_hidden = false;
            s.prefs.reduce_motion = false;
            s.appearance.backdrop.minimal_tabs = false;
            for i in s.tabs.len()..COUNT {
                let file = RemoteFile {
                    host: "fixture".into(),
                    path: format!("./板卡-{i:03}/src/main.rs"),
                };
                s.tabs
                    .push(Tab::from_remote(file, "fn main() {}\n".into()).unwrap());
            }
            assert_eq!(s.tabs.len(), COUNT);
            std::mem::take(&mut s.appearance.backdrop)
        })
        .unwrap();

    for bg in ["plain", "forest"] {
        if bg == "forest" {
            view.update(cx, |s, _| s.appearance.backdrop = forest.clone())
                .unwrap();
        }
        for mode in ["select", "scroll"] {
            view.update(cx, |s, _| s.select(0)).unwrap();
            draw(window, cx);
            let mut actions = Vec::with_capacity(SAMPLES);
            let mut frames = Vec::with_capacity(SAMPLES);
            let mut totals = Vec::with_capacity(SAMPLES);
            let mut range = (f32::MAX, f32::MIN);
            for i in 0..(SAMPLES + WARMUP) {
                // Let pending syntax work reach the foreground between batches.
                // The explicit yield is outside the measured interval.
                if i % 32 == 0 {
                    Timer::after(Duration::from_millis(1)).await;
                }
                let start = Instant::now();
                view.update(cx, |s, _| {
                    if mode == "select" {
                        s.select((37 * i) % COUNT);
                    } else {
                        let delta = if (i / 160).is_multiple_of(2) {
                            -24.
                        } else {
                            24.
                        };
                        s.paint.motion.scroll_list(&ScrollWheelEvent {
                            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                            ..Default::default()
                        });
                    }
                })
                .unwrap();
                let after_action = Instant::now();
                draw(window, cx);
                let end = Instant::now();
                if i >= WARMUP {
                    actions.push((after_action - start).as_nanos() as u64);
                    frames.push((end - after_action).as_micros() as u64);
                    totals.push((end - start).as_micros() as u64);
                }
                if mode == "scroll" {
                    let offset = view
                        .update(cx, |s, _| -f32::from(s.paint.motion.scroll.offset().y))
                        .unwrap();
                    range = (range.0.min(offset), range.1.max(offset));
                }
            }
            if mode == "scroll" {
                let limit = view
                    .update(cx, |s, _| {
                        f32::from(s.paint.motion.scroll.max_offset().height)
                    })
                    .unwrap();
                assert!(
                    range.0 <= 7. && range.1 > 2000. && range.1 >= limit - 7.,
                    "insufficient traversal {range:?}"
                );
                eprintln!("traversal: bg={bg} min={} max={}", range.0, range.1);
            }
            let [a, b, c] = percentiles(&mut actions);
            let [d, e, f] = percentiles(&mut frames);
            let [g, h, j] = percentiles(&mut totals);
            eprintln!(
                "motion: mode={mode} bg={bg} tabs={COUNT} samples={SAMPLES} action_p50_ns={a} action_p95_ns={b} action_p99_ns={c} draw_p50_us={d} draw_p95_us={e} draw_p99_us={f} total_p50_us={g} total_p95_us={h} total_p99_us={j}"
            );
        }
    }
    let (lookups, hits) = view
        .update(cx, |s, _| s.paint.shapes.borrow().stats())
        .unwrap();
    #[cfg(windows)]
    {
        let (spans, builds) = view
            .update(cx, |s, _| s.paint.shapes.borrow().ascii_stats())
            .unwrap();
        assert!(spans > builds && builds > 0, "expected a warm ASCII table");
        eprintln!("motion: ASCII spans={spans} tables={builds}");
    }
    assert!(
        (cfg!(windows) && lookups == 0) || (lookups > hits && hits > 0),
        "expected both first layout and reuse"
    );
    eprintln!("motion: shaped spans lookups={lookups} hits={hits}");
    // Test the collapsed drawer with the persistent activity rail.
    // Settle before each jump and inspect its very first drawn frame.
    let strip = crate::motion::Strip::new(f32::from(size.width) - view::ICONS, COUNT);
    for (from, to) in [(0, COUNT - 1), (COUNT - 1, 0)] {
        view.update(cx, |s, _| {
            s.panels.sidebar_hidden = true;
            s.prefs.reduce_motion = true;
            s.select(from);
        })
        .unwrap();
        draw(window, cx);
        view.update(cx, |s, _| {
            s.prefs.reduce_motion = false;
            s.select(to);
        })
        .unwrap();
        draw(window, cx);
        let left = view
            .update(cx, |s, _| {
                s.paint.motion.indicator() - s.paint.motion.offset() + 12.
            })
            .unwrap();
        let visible = left >= 0. && left + 24. <= strip.width;
        assert!(visible, "marker outside strip on first frame {from}->{to}");
        eprintln!(
            "marker: from={from} to={to} left={left} width=24 strip={} visible={visible}",
            strip.width
        );
    }
    view.update(cx, |s, _| {
        s.panels.sidebar_hidden = false;
        s.select(1);
        s.paint.motion.count_paints();
    })
    .unwrap();
    draw(window, cx);
    // Hidden windows may not get platform frames. Explicitly allow springs to
    // settle, then observe real entity notifications without forcing any draw.
    for _ in 0..3 {
        Timer::after(Duration::from_millis(320)).await;
        draw(window, cx);
        if !view
            .update(cx, |s, _| {
                s.paint.motion.animating() || s.jobs.syntax_jobs != 0
            })
            .unwrap()
        {
            break;
        }
    }
    Timer::after(Duration::from_millis(80)).await;
    let idle = motion_idle::sample(window, view, cx, Duration::from_millis(500)).await;
    let idle_ms = idle.elapsed_ms;
    let pending = idle.pending();
    eprintln!(
        "motion: idle_ms={idle_ms} callbacks={} pending={pending}",
        idle.callbacks
    );
    idle.report();
    assert!(!pending);
    weather_frames(window, view, cx).await;
}

// Drive the actual GPUI paint + background executor and verify that replaced
// images lose their last strong reference, even on a hidden smoke window.
async fn weather_frames(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    use crate::weather::Sky;
    let mut previous: Option<std::sync::Weak<RenderImage>> = None;
    for sky in [Sky::Aurora, Sky::Cloud] {
        view.update(cx, |s, _| s.weather.trigger(sky)).unwrap();
        let started = Instant::now();
        draw(window, cx);
        let dispatch_us = started.elapsed().as_micros();
        assert!(
            view.update(cx, |s, _| s.weather.texture_probe().is_none())
                .unwrap()
        );
        let image = loop {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "weather did not finish"
            );
            Timer::after(Duration::from_millis(8)).await;
            if let Some((actual, image)) =
                view.update(cx, |s, _| s.weather.texture_probe()).unwrap()
            {
                assert_eq!(actual, sky);
                break image;
            }
        };
        let ready_ms = started.elapsed().as_millis();
        draw(window, cx);
        draw(window, cx);
        #[cfg(target_os = "linux")]
        present_frame(window, cx).await;
        if let Some(old) = previous.replace(image) {
            assert!(old.upgrade().is_none(), "stale weather texture retained");
        }
        eprintln!("weather: sky={sky:?} first_draw_us={dispatch_us} ready_ms={ready_ms}");
    }
    view.update(cx, |s, _| s.prefs.reduce_motion = true)
        .unwrap();
    for _ in 0..3 {
        draw(window, cx);
    }
    assert!(previous.unwrap().upgrade().is_none());
    eprintln!("weather: replaced_and_reduced_released=true");
}

#[cfg(test)]
mod tests {
    use super::percentiles;
    #[test]
    fn nearest_rank_is_computed_per_series() {
        assert_eq!(
            percentiles(&mut (1..=640).rev().collect::<Vec<_>>()),
            [320, 608, 634]
        );
    }
}
