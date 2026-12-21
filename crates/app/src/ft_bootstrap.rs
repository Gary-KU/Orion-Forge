//! Bash integration for a new SSH login or a confirmed one-session command.
//! Both keep the integration in memory and leave remote configuration alone.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use std::io::Write;
use std::sync::LazyLock;

const SCRIPT: &[u8] = include_bytes!("../../../integrations/forgeterm.bash");
const LIMIT: usize = 4_000;
const FAILURE: &str =
    "ForgeTerm: ft setup failed; check interactive Bash, base64, gzip and PROMPT_COMMAND";

fn payload(source: &[u8]) -> std::io::Result<String> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::best());
    let script = std::str::from_utf8(source)
        .map_err(std::io::Error::other)?
        .replace("\r\n", "\n");
    gzip.write_all(script.as_bytes())?;
    Ok(STANDARD.encode(gzip.finish()?))
}

// The confirmation path must fit one canonical PTY line. Drop only
// standalone comments from this static script (no heredocs).
fn compact(source: &str) -> String {
    source
        .lines()
        .filter(|s| !s.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

fn prepare(source: &[u8]) -> std::io::Result<String> {
    let payload =
        payload(compact(std::str::from_utf8(source).map_err(std::io::Error::other)?).as_bytes())?;
    // Explicit arguments prevent 'source' from inheriting a caller's $1.
    let mode = if cfg!(windows) {
        "--conpty-cwd"
    } else {
        "--osc7"
    };
    // Buffer the decoded file inside the process substitution only. Do not
    // source a partial stream on decoder failure, or accept an old ft as proof
    // of success. Neither pipefail nor the temporary variable leaks out.
    let command = format!(
        r#"[[ -n $BASH_VERSION && $- == *i* ]] && builtin source <(builtin set -o pipefail; if __ft_src=$(builtin printf %s '{payload}' | builtin command -p base64 -d | builtin command -p gzip -dc); then builtin printf '%s\n' "$__ft_src"; else builtin printf 'return 1\n'; fi) {mode} --timing && [[ $(builtin type -t ft) == function ]] || builtin printf '%s\n' '{FAILURE}' >&2"#
    );
    // SSH may have a canonical-mode PTY. Reject rather than truncate a future
    // oversized integration before an unterminated command reaches the shell.
    if command.len() >= LIMIT {
        return Err(std::io::Error::other("ft command too long"));
    }
    Ok(command)
}

/// A single printable line. The confirmation flow owns the final carriage return.
pub(crate) fn session_command() -> &'static str {
    static COMMAND: LazyLock<String> = LazyLock::new(|| {
        prepare(SCRIPT).unwrap_or_else(|_| {
            r#"builtin printf '%s\n' 'ForgeTerm: unable to package ft for this session' >&2"#.into()
        })
    });
    COMMAND.as_str()
}

// A fixed remote argv element after the destination, never input to the PTY.
// The login shell sees only exec and two single-quoted arguments. Keep the
// Bash-only syntax opaque to /bin/sh. Empty IFS and disabled globbing make
// $SHELL and $1 single arguments without Windows double-quote escaping.
const SSH_LAUNCH: &str = concat!(
    "exec /bin/sh -c 'IFS=; set -f; case $SHELL in ",
    "/*/bash|/bash) test -x /bin/bash || exec $SHELL -i ;; ",
    "/*) exec $SHELL -i ;; ",
    "*) test -x /bin/bash || exec /bin/sh -i ;; esac; ",
    "exec /bin/bash --noprofile --norc -c $1' ft 'builtin set +vx; ",
    "if [[ -r /dev/fd/0 ]] && __ft_src=$(builtin set -o pipefail; ",
    "{ builtin printf %s @payload@ | builtin command -p base64 -d | builtin command -p gzip -dc; } 2>/dev/null) ",
    "&& [[ -n $__ft_src ]]; then ",
    // Only the process substitution disables splitting and glob expansion.
    // It carries the complete rc file over a pipe. SSH keeps stdin on its PTY.
    "exec /bin/bash --noprofile --rcfile <(IFS=; builtin set -f; builtin printf %s $__ft_src; builtin echo) -i; ",
    "else builtin echo ForgeTerm: ft startup failed, using plain Bash >&2; ",
    "exec /bin/bash --noprofile -i; fi'"
);

/// Pair with SSH -tt. The integration is a fixed embedded asset
/// and never includes a destination, credentials, path or other user text.
pub(crate) fn ssh_startup() -> Result<String, String> {
    let script = std::str::from_utf8(SCRIPT).map_err(|_| "内置 ft 脚本编码无效")?;
    let mode = if cfg!(windows) {
        "--conpty-cwd"
    } else {
        "--osc7"
    };
    // Define the wrapper before loading aliases. Source .bashrc at top level
    // so declarations (including an array PROMPT_COMMAND) retain their scope.
    let rc = format!(
        r#"function __forgeterm_start {{
{script}
}}
if [[ -n $HOME && -r $HOME/.bashrc ]]; then
    builtin source "$HOME/.bashrc"
fi
if ! __forgeterm_start {mode} --timing || [[ $(builtin type -t ft) != function ]]; then
    builtin printf '%s\n' '{FAILURE}' >&2
fi
builtin unset -f __forgeterm_start
"#
    );
    let data = payload(rc.as_bytes()).map_err(|_| "无法打包内置 ft 脚本")?;
    let command = SSH_LAUNCH.replace("@payload@", &data);
    if command.len() >= 8192 {
        return Err("ft 启动参数过长，请改用普通 SSH".to_owned());
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::io::Read;

    fn encoded(command: &str) -> &str {
        command
            .split_once("printf %s '")
            .unwrap()
            .1
            .split_once('\'')
            .unwrap()
            .0
    }

    fn ssh_payload(command: &str) -> &str {
        let (prefix, suffix) = SSH_LAUNCH.split_once("@payload@").unwrap();
        command
            .strip_prefix(prefix)
            .unwrap()
            .strip_suffix(suffix)
            .unwrap()
    }

    #[test]
    fn ssh_command_is_a_printable_single_windows_argument_with_an_in_memory_rc() {
        let command = ssh_startup().unwrap();
        assert!(command.len() < 8192);
        assert!(command.bytes().all(|b| (b' '..=b'~').contains(&b)));
        assert!(!command.contains(['"', '\\', '!']));
        assert_eq!(command.matches('\'').count(), 4);
        assert!(command.starts_with("exec /bin/sh -c 'IFS=; set -f; case $SHELL in "));
        assert!(command.contains("/*) exec $SHELL -i ;;"));
        assert!(!command.contains("eval ") && !command.contains("stty "));
        let data = STANDARD.decode(ssh_payload(&command)).unwrap();
        let mut rc = String::new();
        GzDecoder::new(data.as_slice())
            .read_to_string(&mut rc)
            .unwrap();
        let script = std::str::from_utf8(SCRIPT).unwrap().replace("\r\n", "\n");
        assert!(rc.contains(&script));
        assert!(rc.contains("builtin source \"$HOME/.bashrc\""));
        let transport = if cfg!(windows) {
            "--conpty-cwd"
        } else {
            "--osc7"
        };
        assert!(rc.contains(&format!("if ! __forgeterm_start {transport} ")));
        eprintln!(
            "ft SSH: command={} bytes, interactive rc={} bytes",
            command.len(),
            rc.len()
        );
    }

    #[test]
    #[ignore = "requires FORGETERM_TEST_BASH pointing to a trusted local Bash"]
    fn interactive_ssh_startup_loads_bashrc_without_echo() {
        use std::{
            env, fs,
            path::PathBuf,
            process::{Command, Stdio},
        };
        let bash = PathBuf::from(env::var_os("FORGETERM_TEST_BASH").expect("local Bash path"));
        assert!(bash.is_absolute() && bash.is_file());
        let home = tempfile::Builder::new()
            .prefix("ft login ")
            .tempdir()
            .unwrap();
        let rc = home.path().join(".bashrc");
        let config = r#"unset HISTFILE
PS1='\[\e]0;\u@\h: \w\a\]visible> '
PROMPT_COMMAND='builtin printf "original_hook\n"'
builtin printf 'loaded_bashrc\n'
"#;
        fs::write(&rc, config).unwrap();
        fs::write(home.path().join("file.c"), b"// fixture\n").unwrap();
        let command = ssh_startup().unwrap();
        let payload = ssh_payload(&command);
        // An incomplete gzip stream must never execute a partial startup file.
        let broken = command.replace(payload, &payload[..payload.len() - 12]);
        for (remote, valid, shell) in [
            (&command, true, "/bin/bash"),
            (&broken, false, "/bin/bash"),
            (&command, false, "/bin/sh"),
        ] {
            let mut outer = Command::new(&bash);
            outer
                .current_dir(home.path())
                .env_clear()
                .env("HOME", home.path())
                .env("SHELL", shell)
                .env("HISTFILE", "/dev/null")
                .env("INPUTRC", "/dev/null")
                .env("TERM", "dumb")
                .env("TMPDIR", home.path())
                .args(["--noprofile", "--norc", "-c", remote])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
                if let Some(value) = env::var_os(key) {
                    outer.env(key, value);
                }
            }
            let mut child = outer.spawn().unwrap();
            // Only ordinary post-login user actions are sent through stdin.
            let input: &[u8] = if shell == "/bin/sh" {
                b"case $- in *i*) echo plain_shell ;; esac\nexit 0\n"
            } else {
                br#"[[ $- == *i* ]] && builtin echo ready
builtin type -t ft
if [[ $(builtin type -t ft) == function ]]; then ft file.c:12:3; fi
exit 0
"#
            };
            child.stdin.take().unwrap().write_all(input).unwrap();
            let output = child.wait_with_output().unwrap();
            let out = String::from_utf8_lossy(&output.stdout).replace('\r', "");
            let err = String::from_utf8_lossy(&output.stderr).replace('\r', "");
            assert!(!out.contains(&payload[..64]) && !err.contains(&payload[..64]));
            assert!(
                output.status.success(),
                "valid={valid} shell={shell} status={} stdout={out} stderr={err}",
                output.status
            );
            assert_eq!(fs::read_to_string(&rc).unwrap(), config);
            assert_eq!(fs::read_dir(home.path()).unwrap().count(), 2);
            if shell == "/bin/sh" {
                assert!(out.contains("plain_shell\n"), "{out} {err}");
                assert!(!out.contains("loaded_bashrc") && !err.contains("ft startup failed"));
                continue;
            }
            assert_eq!(
                out.lines().filter(|s| *s == "loaded_bashrc").count(),
                1,
                "{out} {err}"
            );
            assert!(
                out.contains("original_hook\n") && out.contains("ready\n"),
                "{out} {err}"
            );
            assert_eq!(out.lines().any(|s| s == "function"), valid, "{out} {err}");
            if cfg!(windows) && valid {
                assert!(
                    err.contains("visible> ") && !err.contains("\x1b]0;"),
                    "{err}"
                );
            }
            let osc = if cfg!(windows) {
                "\x1b]2;ForgeTerm-Open;v2;F;12;3;"
            } else {
                "\x1b]777;ForgeTerm-Open;v1;F;12;3;"
            };
            assert_eq!(
                err.contains(osc) && err.contains("/file.c\x07"),
                valid,
                "{err}"
            );
            assert_eq!(
                err.contains("ft startup failed, using plain Bash"),
                !valid,
                "{err}"
            );
        }
        eprintln!(
            "ft SSH: interactive=true bashrc=once prompt=preserved ft=file:12:3 no_payload_echo=true broken_fallback=true non_bash=plain no_install=true"
        );
    }

    #[test]
    fn single_line_payload_preserves_the_bundled_bash_integration() {
        let command = session_command();
        assert!(command.len() < LIMIT);
        assert!(command.bytes().all(|b| (b' '..=b'~').contains(&b)));
        assert!(!command.contains('!') && !command.contains("eval "));
        assert_eq!(command.contains("--conpty"), cfg!(windows));
        let compressed = STANDARD.decode(encoded(command)).unwrap();
        let mut decoded = String::new();
        GzDecoder::new(compressed.as_slice())
            .read_to_string(&mut decoded)
            .unwrap();
        assert_eq!(decoded, compact(std::str::from_utf8(SCRIPT).unwrap()));
        assert_eq!(
            prepare(decoded.replace('\n', "\r\n").as_bytes()).unwrap(),
            command
        );
        eprintln!(
            "ft: script={} command={} bytes",
            decoded.len(),
            command.len()
        );
    }

    #[test]
    #[ignore = "requires FORGETERM_TEST_BASH pointing to a trusted local Bash"]
    fn interactive_bash_installs_ft_without_remote_files() {
        use std::{
            env, fs,
            path::PathBuf,
            process::{Command, Stdio},
        };
        let bash = PathBuf::from(env::var_os("FORGETERM_TEST_BASH").expect("local Bash path"));
        assert!(bash.is_absolute() && bash.is_file());
        let home = tempfile::tempdir().unwrap();
        let drivers = home.path().join("kernel/src files");
        fs::create_dir_all(&drivers).unwrap();
        fs::write(drivers.join("gpio.c"), "int main(void) {}\n").unwrap();
        let mut shell = Command::new(&bash);
        shell
            .current_dir(home.path())
            .env_clear()
            .env("HOME", home.path())
            .env("HISTFILE", "/dev/null")
            .env("INPUTRC", "/dev/null")
            .env("PS1", "")
            .env("TMPDIR", home.path())
            .args(["--noprofile", "--norc", "--noediting", "-i"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(value) = env::var_os(key) {
                shell.env(key, value);
            }
        }
        let mut child = shell.spawn().unwrap();
        let cmd = session_command();
        let broken = cmd.replace(encoded(cmd), "invalid");
        // Two valid activations must install only one prompt hook. An invalid
        // third activation must report failure even though ft already exists.
        let input = format!(
            r#"unset HISTFILE
PROMPT_COMMAND='builtin printf "kept\n"'
{cmd}
{cmd}
builtin type -t ft
builtin printf 'hooks=%s\n' "$PROMPT_COMMAND"
builtin cd kernel
ft 'src files'
ft 'src files/gpio.c:12:3'
builtin printf 'cwd=%s\n' "$PWD"
{broken}
exit 0
"#
        );
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).replace('\r', "");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(
            stdout.lines().any(|line| line == "function"),
            "{stdout} {stderr}"
        );
        assert!(
            stdout.contains("hooks=__forgeterm_prompt\nbuiltin printf \"kept\\n\"\nkept\n"),
            "{stdout}"
        );
        assert!(
            stdout
                .lines()
                .any(|line| line.starts_with("cwd=") && line.ends_with("/kernel"))
        );
        let (cwd, open) = if cfg!(windows) {
            ("\x1b]2;ForgeTerm-Cwd;v2;", "\x1b]2;ForgeTerm-Open;v2;")
        } else {
            ("\x1b]7;file://localhost/", "\x1b]777;ForgeTerm-Open;v1;")
        };
        let osc = |tag: &str, suffix: &str| {
            assert!(
                stderr
                    .split('\x07')
                    .any(|msg| msg.contains(tag) && msg.ends_with(suffix)),
                "{tag:?} {suffix:?} {stderr:?}"
            );
        };
        osc(cwd, "/kernel");
        osc(&format!("{open}D;0;0;"), "/kernel/src%20files");
        osc(&format!("{open}F;12;3;"), "/kernel/src%20files/gpio.c");
        assert_eq!(stderr.matches(FAILURE).count(), 1, "{stderr}");
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
        eprintln!(
            "ft: function=true cwd=true directory=true file=12:3 original_prompt=true repeated=true invalid_rejected=true no_install=true"
        );
    }
}
