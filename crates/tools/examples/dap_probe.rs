//! Real local LLDB probe. Execute only an authorized, deterministic fixture
//! with one reachable source breakpoint followed by a distinct statement.
use forge_tools::debug::{Launch, Outcome, Pause, Session};
use std::{
    env,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

const USAGE: &str =
    "usage: dap_probe <absolute lldb-dap> <absolute program> <absolute source> <one-based line>";

fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        let key = |p: &Path| {
            p.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('/', "\\")
                .to_lowercase()
        };
        key(a) == key(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn paused(outcome: Outcome, stage: &str, elapsed: Duration) -> Result<Pause, String> {
    let Outcome::Paused(snapshot) = outcome else {
        return Err(format!("program exited before {stage}"));
    };
    println!(
        "stage={stage} reason={} line={} frames={} locals={} elapsed_ms={}",
        snapshot.reason,
        snapshot.line,
        snapshot.frames.len(),
        snapshot.variables.len(),
        elapsed.as_millis()
    );
    if snapshot.frames.is_empty() || snapshot.line == 0 {
        return Err(format!("missing source or stack at {stage}"));
    }
    Ok(snapshot)
}

fn probe(launch: Launch, cancel: Arc<AtomicBool>) -> Result<(), String> {
    let start = Instant::now();
    let (mut session, outcome) = Session::start_cancellable(launch.clone(), cancel)?;
    let result = (|| {
        let first = paused(outcome, "breakpoint", start.elapsed())?;
        if first.reason != "breakpoint"
            || first.line != launch.lines[0]
            || !first
                .source
                .as_ref()
                .is_some_and(|p| same_file(p, &launch.source))
        {
            return Err("did not stop at the requested source breakpoint".into());
        }
        let start = Instant::now();
        let stepped = paused(session.resume(true)?, "next", start.elapsed())?;
        if stepped.reason != "step"
            || (stepped.line == first.line && stepped.source == first.source)
        {
            return Err("next did not reach a new source location".into());
        }
        let start = Instant::now();
        if !matches!(session.resume(false)?, Outcome::Exited) {
            return Err("expected program exit after continue".into());
        }
        println!(
            "stage=continue exited=true elapsed_ms={}",
            start.elapsed().as_millis()
        );
        Ok(())
    })();
    let stopped = session.stop();
    result.and(stopped)
}

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let launch = Launch {
        adapter: PathBuf::from(args.next().ok_or(USAGE)?),
        program: PathBuf::from(args.next().ok_or(USAGE)?),
        source: PathBuf::from(args.next().ok_or(USAGE)?),
        lines: vec![
            args.next()
                .and_then(|s| s.to_str()?.parse().ok())
                .ok_or(USAGE)?,
        ],
    };
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    // This deadline belongs to the automated fixture, never interactive users.
    let cancel = Arc::new(AtomicBool::new(false));
    let timeout = cancel.clone();
    let (done, rx) = mpsc::channel::<()>();
    let watchdog = thread::Builder::new()
        .name("dap-fixture-timer".into())
        .spawn(move || {
            if let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_secs(60)) {
                timeout.store(true, Ordering::Release);
            }
        })
        .map_err(|e| e.to_string())?;
    let result = probe(launch, cancel);
    drop(done);
    watchdog.join().map_err(|_| "probe timer failed")?;
    result
}
