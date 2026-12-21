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

/// Discover executables without invoking a shell, running a profile or
/// starting WSL. A saved id is never interpreted as a command or PATH entry.
pub(crate) fn available_shells() -> Vec<(u8, &'static str)> {
    static CHOICES: std::sync::OnceLock<Vec<(u8, &'static str)>> = std::sync::OnceLock::new();
    CHOICES
        .get_or_init(|| {
            let mut choices = vec![(0, "跟随欢迎设置")];
            for id in 1..=4 {
                if let Some((name, _)) = extra_shell(id) {
                    choices.push((id, name));
                }
            }
            choices
        })
        .clone()
}

#[cfg(windows)]
fn git_bash() -> Option<PathBuf> {
    use std::env;
    let roots = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|p| PathBuf::from(p).join("Git"))
        .chain(env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs/Git")));
    // Also recognize a custom Git installation already exposed as Git/cmd
    // or Git/bin. Never take a bare bash.exe from the working directory.
    let path = env::var_os("PATH").unwrap_or_default();
    let custom = env::split_paths(&path).filter_map(|bin| {
        let name = bin.file_name()?.to_str()?;
        if !bin.is_absolute()
            || !(name.eq_ignore_ascii_case("cmd") || name.eq_ignore_ascii_case("bin"))
        {
            return None;
        }
        let root = bin.parent()?;
        root.file_name()?
            .eq_ignore_ascii_case("Git")
            .then(|| root.to_owned())
    });
    roots.chain(custom)
        .filter(|root| matches!(root.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_))) && root.is_absolute())
        .map(|root|root.join("bin/bash.exe"))
        .find(|file|file.is_file())
}

#[cfg(windows)]
pub(crate) fn extra_shell(id: u8) -> Option<(&'static str, CommandSpec)> {
    let pair = match id {
        1 | 2 => shell(id == 2),
        3 => (
            "Git Bash",
            CommandSpec {
                program: git_bash()?.to_str()?.to_owned(),
                args: vec!["--login".into(), "-i".into()],
            },
        ),
        4 => (
            "WSL",
            CommandSpec {
                program: Path::new(&shell(false).1.program)
                    .with_file_name("wsl.exe")
                    .to_str()?
                    .to_owned(),
                args: Vec::new(),
            },
        ),
        _ => return None,
    };
    let path = Path::new(&pair.1.program);
    (path.is_absolute() && path.is_file()).then_some(pair)
}

#[cfg(not(windows))]
pub(crate) fn extra_shell(id: u8) -> Option<(&'static str, CommandSpec)> {
    use std::os::unix::fs::PermissionsExt;
    fn executable(path: &Path) -> bool {
        path.is_absolute()
            && path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    match id {
        1 => {
            let pair = shell(false);
            executable(Path::new(&pair.1.program)).then_some(pair)
        }
        2 => {
            let path = std::env::var_os("PATH")?;
            let program = std::env::split_paths(&path)
                .map(|p| p.join("pwsh"))
                .find(|p| executable(p))?;
            Some((
                "PowerShell",
                CommandSpec {
                    program: program.to_str()?.to_owned(),
                    args: vec!["-NoLogo".into()],
                },
            ))
        }
        _ => None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_choices_reject_unknown_commands_and_require_absolute_programs() {
        assert!(extra_shell(0).is_none());
        assert!(extra_shell(5).is_none());
        assert!(extra_shell(u8::MAX).is_none());
        let choices = available_shells();
        assert_eq!(choices[0].0, 0);
        assert!(choices.windows(2).all(|pair| pair[0].0 < pair[1].0));
        for &(id, name) in &choices[1..] {
            let (label, spec) = extra_shell(id).unwrap();
            assert_eq!(label, name);
            let program = Path::new(&spec.program);
            assert!(program.is_absolute() && program.is_file());
        }
    }
}
