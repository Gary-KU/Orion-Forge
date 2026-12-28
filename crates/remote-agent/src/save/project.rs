//! The shell launcher transports two canonical directory names only. The
//! unchanged Linux agent still owns all file checks and the atomic exchange.
use super::{CONNECTION, INVALID, ROOT_ERROR, ToolProcess, dispatch, eligible, valid_login};
use forge_remote::browser::{valid_project_binding, valid_project_directory, valid_project_target};
use std::{process::Command, time::Duration};

const ENTER_ERROR: &str =
    "未能核对 SSH 登录目录和项目物理路径，请检查路径、权限及代理，未发送文件内容";

/// Append as the single remote command to the existing strict SSH invocation.
/// Start a clean POSIX shell before moving into the project. No user data enters
/// the script, argv or environment. Keep paths in quoted variables, never eval.
/// The read loop is fed by our own bounded first frame. Only after the client's
/// two greetings have matched can there be more input on this pipe.
pub fn project_command() -> String {
    project_command_for(forge_remote::bootstrap::digest())
}

pub fn project_command_for(hash: Option<&str>) -> String {
    let valid_hash =
        hash.filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    let base_prefix = concat!(
        "exec /usr/bin/env -i LC_ALL=C PATH=/usr/bin:/bin /bin/sh -c '",
        "set -efu; ",
        "IFS= read -r header; IFS= read -r blank; IFS= read -r version; ",
        "IFS= read -r login; IFS= read -r cwd; ",
        r#"cr=$(printf "\r"); suffix=$(printf "\nx"); "#,
        r#"[ "$blank" = "$cr" ] && [ "$version" = FTP1 ] || exit 125; "#,
        r#"[ "$header" = "Content-Length: $((7+${#login}+${#cwd}))$cr" ] || exit 125; "#,
        r#"[ "${#login}" -le 1024 ] && [ "${#cwd}" -le 1024 ] && [ "$cwd" != / ] || exit 125; "#,
        r#"for p in "$login" "$cwd"; do "#,
        r#"case "$p" in /) continue ;; /*) ;; *) exit 125 ;; esac; "#,
        r#"case "$p/" in *//*|*/./*|*/../*|*[[:cntrl:]]*) exit 125 ;; esac; done; "#,
        r#"[ "$(pwd -P && printf x)" = "$login$suffix" ] || exit 125; "#,
    );
    let select_agent = if let Some(h) = valid_hash {
        format!(
            concat!(
                r#"agent="${{login%/}}/.local/bin/forge-remote-agent"; "#,
                r#"sidecar="${{login%/}}/.local/share/forgeterm/agents/{h}"; "#,
                r#"if [ -e "$sidecar" ] || [ -L "$sidecar" ]; then "#,
                r#"uid=$(/usr/bin/id -u); [ "$uid" -gt 0 ] && [ "$(/usr/bin/id -ru)" = "$uid" ] || exit 125; "#,
                r#"[ ! -L "$sidecar" ] && [ -f "$sidecar" ] && [ -x "$sidecar" ] || exit 125; "#,
                r#"[ "$(/usr/bin/stat -c %u:%a:%h -- "$sidecar")" = "$uid:700:1" ] || exit 125; "#,
                r#"sum=$(/usr/bin/sha256sum < "$sidecar") || exit 125; "#,
                r#"[ "${{sum%% *}}" = "{h}" ] || exit 125; "#,
                r#"agent="$sidecar"; fi; "#,
            ),
            h = h
        )
    } else {
        r#"agent="${login%/}/.local/bin/forge-remote-agent"; "#.to_owned()
    };
    let tail = concat!(
        r#"cd -P "$cwd"; [ "$(pwd -P && printf x)" = "$cwd$suffix" ] || exit 125; "#,
        r#"printf "Content-Length: %s\r\n\r\nFTP1%s" "$((4+${#login}))" "$login"; "#,
        r#"FORGETERM_SAVE_DETAIL=1 exec "$agent" --save-stdio'"#,
    );
    format!("{base_prefix}{select_agent}{tail}")
}

pub(super) fn enter(
    child: &ToolProcess,
    login: &str,
    cwd: &str,
    timeout: Duration,
) -> Result<(), String> {
    child
        .send(format!("FTP1\n{login}\n{cwd}\n").into_bytes())
        .map_err(|_| CONNECTION)?;
    let ack = child.recv(timeout).map_err(|_| ENTER_ERROR)?;
    if ack.strip_prefix(b"FTP1") != Some(login.as_bytes()) {
        return Err(ENTER_ERROR.into());
    }
    Ok(())
}

pub(super) fn address<'a>(root: &'a str, file: &str) -> Option<(&'a str, String)> {
    if !valid_project_directory(root)
        || !valid_project_target(file)
        || root.split('/').any(|s| s.starts_with('.'))
    {
        return None;
    }
    let tail = file.strip_prefix(root)?.strip_prefix('/')?;
    // FTS1 requires at least one checked directory below the cwd. Use the
    // parent only for a direct child. The agent checks ownership of that
    // parent too and refuses mount crossings. Never retry with a wider cwd.
    if tail.contains('/') {
        Some((root, format!("./{tail}")))
    } else {
        let (parent, name) = root.rsplit_once('/')?;
        Some((parent, format!("./{name}/{tail}")))
    }
}

pub fn eligible_project(root: &str, absolute_file: &str, base: &str, text: &str) -> bool {
    address(root, absolute_file).is_some_and(|(_, path)| eligible(&path, base, text))
}

/// Both roots must come from a live, previously confirmed SFTP ProjectRoot.
/// Return the absolute backup path so the caller never interprets it relative
/// to the SFTP login. This call has the same no-retry semantics as save().
pub fn save_project(
    command: Command,
    login: &str,
    root: &str,
    absolute_file: &str,
    expected: &str,
    replacement: &str,
) -> Result<String, String> {
    if !valid_login(login) || !valid_project_binding(root, login) {
        return Err(ROOT_ERROR.into());
    }
    let (cwd, path) = address(root, absolute_file).ok_or(INVALID)?;
    dispatch(command, cwd, &path, expected, replacement, Some(login))
}

#[cfg(test)]
mod tests;
