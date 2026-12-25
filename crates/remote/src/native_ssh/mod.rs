//! Pure-Rust in-process SSH2 client (`russh`) with direct VT streaming into
//! `forge_terminal::Terminal` (zero ConPTY / zero external `ssh.exe` on the
//! hot path) and single-TCP SSH2 channel multiplexing for SFTP and remote agents.

mod config;
mod known_hosts;
mod mux;
mod session;
#[cfg(test)]
mod tests;

pub use config::{LaunchPlan, NativeConfig, StrictHostKey, plan_interactive};
pub use mux::{
    MuxStreams, exec_stdout, has_live_mux, open_exec_tool, open_sftp_streams, try_mux_ssh_command,
};

/// Bound the lifetime of an idle, unconfirmed exec channel without a
/// dedicated thread or a dependency on the desktop's repaint schedule.
pub(crate) fn on_timeout(delay: std::time::Duration, close: impl FnOnce() + Send + 'static) {
    mux::runtime().spawn(async move {
        tokio::time::sleep(delay).await;
        close();
    });
}
pub use session::connect_terminal;
