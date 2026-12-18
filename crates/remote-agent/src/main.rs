//! One read-only search per SSH exec channel. No listener and no shell.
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
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--stdio")) || args.next().is_some() {
        return Err(io::Error::other("usage: forge-remote-agent --stdio"));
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
