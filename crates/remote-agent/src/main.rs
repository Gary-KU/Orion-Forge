//! One capability per SSH exec channel. No listener or shell interpolation.
use forge_tools::transport::{read_frame, write_frame};
use std::{
    io::{self, Read},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if args.next().is_some() {
        return Err(io::Error::other("expected one operation"));
    }
    match mode.as_deref().and_then(|m| m.to_str()) {
        Some("--save-stdio") => return forge_remote_agent::save::serve(),
        Some("--intel-stdio") => return forge_remote_agent::intel::serve(),
        Some("--install-stdio") => return forge_remote_agent::install::serve(),
        Some("--index-stdio") => return forge_remote_agent::index::serve(),
        Some("--stdio") => {}
        _ => {
            return Err(io::Error::other(
                "unknown or missing ForgeTerm agent operation",
            ));
        }
    }
    let request = read_frame(&mut io::stdin().take(16 * 1024))?;
    let closed = Arc::new(AtomicBool::new(false));
    let signal = closed.clone();
    // The requester keeps stdin open until a reply or cancellation. Any
    // further input (or hangup) terminates this one-shot operation.
    std::thread::Builder::new()
        .name("agent-close".into())
        .spawn(move || {
            let _ = io::stdin().read_exact(&mut [0]);
            signal.store(true, Ordering::Release);
        })?;
    let response = forge_remote_agent::respond(&std::env::current_dir()?, &request, || {
        closed.load(Ordering::Acquire)
    });
    write_frame(&mut io::stdout().lock(), &response)
}
