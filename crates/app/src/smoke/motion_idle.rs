//! Passive idle sampling. Entity notifications and Workspace renders are
//! separate counters. Neither measures GPU presentation.
use super::*;
use std::{cell::Cell, time::Instant};

struct Snapshot {
    paints: u64,
    animating: bool,
    syntax_jobs: usize,
    context: String,
}

fn snapshot(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) -> Snapshot {
    cx.update_window(window, |_, w, app| {
        let s = view.read(app);
        Snapshot {
            paints: s.paint.motion.paint_count(),
            animating: s.paint.motion.animating(),
            syntax_jobs: s.jobs.syntax_jobs,
            context: format!(
                "tab={} grid_scroll={} viewport={:?} active={} hovered={} pointer={:?}",
                s.active,
                s.board.scroll.is_some(),
                w.viewport_size(),
                w.is_window_active(),
                w.is_window_hovered(),
                w.mouse_position(),
            ),
        }
    })
    .expect("smoke window")
}

pub(super) struct Sample {
    pub elapsed_ms: u128,
    pub callbacks: usize,
    before: Snapshot,
    after: Snapshot,
}

impl Sample {
    pub fn renders(&self) -> u64 {
        self.after.paints - self.before.paints
    }

    pub fn pending(&self) -> bool {
        self.after.animating || self.after.syntax_jobs != 0
    }

    pub fn report(&self) {
        eprintln!(
            "motion_idle: elapsed_ms={} notifications={} workspace_renders={}",
            self.elapsed_ms,
            self.callbacks,
            self.renders()
        );
        for (phase, s) in [("before", &self.before), ("after", &self.after)] {
            eprintln!(
                "motion_idle: {phase} animating={} syntax_jobs={} {}",
                s.animating, s.syntax_jobs, s.context
            );
        }
    }
}

pub(super) async fn sample(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    duration: Duration,
) -> Sample {
    let before = snapshot(window, view, cx);
    let callbacks = Rc::new(Cell::new(0usize));
    let count = callbacks.clone();
    let subscription = cx
        .update(|app| app.observe(view, move |_, _| count.set(count.get() + 1)))
        .unwrap();
    let start = Instant::now();
    Timer::after(duration).await;
    let elapsed_ms = start.elapsed().as_millis();
    drop(subscription);
    Sample {
        elapsed_ms,
        callbacks: callbacks.get(),
        before,
        after: snapshot(window, view, cx),
    }
}
