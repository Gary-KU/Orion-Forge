//! The local shell and GPUI have independent initialization paths.
//! Only the session (never a Window or Entity) crosses the thread boundary.
use super::{CommandSpec, PathBuf, Terminal};
use std::{path::Path, thread, time::Instant};

pub const GRID: (u16, u16) = (108, 32);

#[cfg(windows)]
pub fn shell(powershell: bool) -> (&'static str, CommandSpec) {
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
            .join("System32");
    let (name, program, flag) = if powershell {
        (
            "PowerShell",
            r"WindowsPowerShell\v1.0\powershell.exe",
            "-NoLogo",
        )
    } else {
        ("CMD", "cmd.exe", "/D")
    };
    (
        name,
        CommandSpec {
            program: system.join(program).to_string_lossy().into_owned(),
            args: vec![flag.into()],
        },
    )
}
#[cfg(not(windows))]
pub fn shell(powershell: bool) -> (&'static str, CommandSpec) {
    let (name, program) = if powershell {
        ("PowerShell", "pwsh".into())
    } else {
        (
            "Shell",
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()),
        )
    };
    (
        name,
        CommandSpec {
            program,
            args: vec![],
        },
    )
}

pub struct Metrics {
    pub start: Instant,
    pub app_us: u128,
    pub window_us: u128,
    pub pty_begin_us: u128,
    pub pty_ready_us: u128,
    pub attached_us: u128,
}

pub struct FirstShell {
    pub name: &'static str,
    pub cwd: PathBuf,
    pub terminal: Result<Terminal, String>,
    pub metrics: Metrics,
}
struct Spawned {
    terminal: Result<Terminal, String>,
    begin: u128,
    end: u128,
}
fn create(cwd: &Path, cmd: &CommandSpec, start: Instant) -> Spawned {
    let begin = start.elapsed().as_micros();
    let terminal = Terminal::spawn(&cmd.program, &cmd.args, cwd, GRID.0, GRID.1);
    Spawned {
        terminal,
        begin,
        end: start.elapsed().as_micros(),
    }
}
pub struct Startup {
    start: Instant,
    cwd: PathBuf,
    powershell: bool,
    job: Option<thread::JoinHandle<Spawned>>,
}
impl Startup {
    pub fn begin(start: Instant, parallel: bool, powershell: bool) -> Self {
        let cwd = std::env::current_dir().unwrap_or_default();
        let job = if parallel {
            let dir = cwd.clone();
            thread::Builder::new()
                .name("first-pty".into())
                .spawn(move || create(&dir, &shell(powershell).1, start))
                .ok()
        } else {
            None
        };
        Self {
            start,
            cwd,
            powershell,
            job,
        }
    }
    pub fn finish(self, app_us: u128) -> FirstShell {
        let Self {
            start,
            cwd,
            powershell,
            job,
        } = self;
        let window_us = start.elapsed().as_micros();
        let (name, cmd) = shell(powershell);
        let ready = match job {
            Some(job) => job.join().unwrap_or_else(|_| Spawned {
                terminal: Err("创建初始终端的工作线程异常退出".into()),
                begin: 0,
                end: start.elapsed().as_micros(),
            }),
            None => create(&cwd, &cmd, start),
        };
        FirstShell {
            name,
            cwd,
            terminal: ready.terminal,
            metrics: Metrics {
                start,
                app_us,
                window_us,
                pty_begin_us: ready.begin,
                pty_ready_us: ready.end,
                attached_us: 0,
            },
        }
    }
}
