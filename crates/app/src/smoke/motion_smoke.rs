//! Long samples distinct from the original density workload. Drive the
//! production GPUI code path without awaiting a platform presentation.
use super::*;
use std::{cell::Cell, time::Instant};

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
            s.section = Section::Sessions;
            s.sidebar_hidden = false;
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
                        s.motion.scroll_list(&ScrollWheelEvent {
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
                        .update(cx, |s, _| -f32::from(s.motion.scroll.offset().y))
                        .unwrap();
                    range = (range.0.min(offset), range.1.max(offset));
                }
            }
            if mode == "scroll" {
                let limit = view
                    .update(cx, |s, _| f32::from(s.motion.scroll.max_offset().height))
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
    // Test a hidden sidebar so the full viewport width is the strip input.
    // Settle before each jump and inspect its very first drawn frame.
    let strip = crate::motion::Strip::new(f32::from(size.width), COUNT);
    for (from, to) in [(0, COUNT - 1), (COUNT - 1, 0)] {
        view.update(cx, |s, _| {
            s.sidebar_hidden = true;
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
            .update(cx, |s, _| s.motion.indicator() - s.motion.offset() + 12.)
            .unwrap();
        let visible = left >= 0. && left + 24. <= strip.width;
        eprintln!(
            "marker: from={from} to={to} left={left} width=24 strip={} visible={visible}",
            strip.width
        );
    }
    view.update(cx, |s, _| {
        s.sidebar_hidden = false;
        s.select(1);
    })
    .unwrap();
    draw(window, cx);
    // Hidden windows may not get platform frames. Explicitly allow springs to
    // settle, then observe real entity notifications without forcing any draw.
    for _ in 0..3 {
        Timer::after(Duration::from_millis(320)).await;
        draw(window, cx);
        if !view
            .update(cx, |s, _| s.motion.animating() || s.syntax_jobs != 0)
            .unwrap()
        {
            break;
        }
    }
    Timer::after(Duration::from_millis(80)).await;
    let callbacks = Rc::new(Cell::new(0usize));
    let count = callbacks.clone();
    let subscription = cx
        .update(|app| app.observe(view, move |_, _| count.set(count.get() + 1)))
        .unwrap();
    let start = Instant::now();
    Timer::after(Duration::from_millis(500)).await;
    let idle_ms = start.elapsed().as_millis();
    drop(subscription);
    let pending = view
        .update(cx, |s, _| s.motion.animating() || s.syntax_jobs != 0)
        .unwrap();
    eprintln!(
        "motion: idle_ms={idle_ms} callbacks={} pending={pending}",
        callbacks.get()
    );
    assert!(!pending);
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
