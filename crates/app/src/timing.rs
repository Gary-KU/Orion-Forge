//! FORGETERM_FRAME_TIMING=1 writes numeric timings to redirected stderr only.
//! These are CPU stages up to canvas entry, excluding the compositor.
pub(crate) fn paint(sample: Option<forge_terminal::FrameTiming>) {
    let Some(s) = sample else { return };
    let now = std::time::Instant::now();
    let micros = |end: std::time::Instant, start| end.saturating_duration_since(start).as_micros();
    let (read_wake, wake_pull) = s.wake.map_or((-1, -1), |at| {
        (micros(at, s.read) as i128, micros(s.pull, at) as i128)
    });
    // A render already in progress can pull before the wake task gets scheduled.
    // Mark these intervals missing rather than treating them as zero.
    let _ = std::io::Write::write_fmt(
        &mut std::io::stderr().lock(),
        format_args!(
            "ft-frame-us read_wake={read_wake} wake_pull={wake_pull} update={} ready_canvas={} read_canvas={}\n",
            micros(s.ready, s.pull),
            micros(now, s.ready),
            micros(now, s.read)
        ),
    );
}
