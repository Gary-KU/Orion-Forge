//! Create argv for direct PTY execution. No shell quoting or shell evaluation.

use std::{collections::BTreeMap, fs, net::Ipv6Addr};

pub mod bootstrap;
pub mod bundle;
pub mod diagnostics;
pub mod index_error;
pub mod landlock_probe;
pub mod toolchain;
pub mod toolchain_glibc;
pub mod toolchain_jdk;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Clone, Copy)]
enum Protocol {
    Ssh,
    Sftp,
    BatchSftp,
}

fn openssh(name: &str) -> String {
    // Prefer the Windows OpenSSH installation over a binary in the working directory.
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        let exe = std::path::PathBuf::from(root)
            .join("System32")
            .join("OpenSSH")
            .join(format!("{name}.exe"));
        if exe.is_file() {
            return exe.to_string_lossy().into_owned();
        }
    }
    name.to_owned()
}

fn safe_name(name: &str) -> bool {
    name.len() <= 253
        && name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn port(value: &str) -> Result<u16, String> {
    if value.bytes().all(|b| b.is_ascii_digit())
        && let Ok(port @ 1..) = value.parse::<u16>()
    {
        return Ok(port);
    }
    Err("端口必须是 1 到 65535 的整数".into())
}

/// A bare IPv6 address is never split into host and port. Use [::1]:2222 for a port.
fn host_port(input: &str) -> Result<(&str, Option<u16>), String> {
    if let Some(bracketed) = input.strip_prefix('[') {
        let (host, rest) = bracketed.split_once(']').ok_or("IPv6 地址缺少右方括号")?;
        host.parse::<Ipv6Addr>().map_err(|_| "无效的 IPv6 地址")?;
        let number = match rest {
            "" => None,
            _ => Some(port(rest.strip_prefix(':').ok_or("方括号后应填写 :端口")?)?),
        };
        return Ok((host, number));
    }
    if input.parse::<Ipv6Addr>().is_ok() {
        return Ok((input, None));
    }
    let (host, number) = match input.split_once(':') {
        Some((host, value)) => (host, Some(port(value)?)),
        None => (input, None),
    };
    if !safe_name(host) {
        return Err("请输入主机名、IP 地址或 SSH 配置别名".into());
    }
    Ok((host, number))
}

fn connection(protocol: Protocol, destination: &str) -> Result<CommandSpec, String> {
    let (user, address) = match destination.split_once('@') {
        Some((user, address)) if safe_name(user) => (format!("{user}@"), address),
        Some(_) => return Err("无效的 SSH 用户名".into()),
        None => (String::new(), destination),
    };
    let (host, number) = host_port(address)?;
    let (program, flag) = match protocol {
        Protocol::Ssh => ("ssh", "-p"),
        Protocol::Sftp | Protocol::BatchSftp => ("sftp", "-P"),
    };
    // OpenSSH uses the first value for each option. Build each policy once.
    let policy: &[&str] = match protocol {
        Protocol::Ssh => &[
            "StrictHostKeyChecking=ask",
            "ConnectTimeout=10",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
            "IPQoS=lowdelay",
        ],
        Protocol::Sftp => &[
            "StrictHostKeyChecking=ask",
            "ConnectTimeout=10",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
            "IPQoS=throughput",
        ],
        Protocol::BatchSftp => &[
            "StrictHostKeyChecking=yes",
            "ConnectTimeout=8",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=2",
            "IPQoS=throughput",
            "BatchMode=yes",
            "PreferredAuthentications=publickey",
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
            "UpdateHostKeys=no",
            "ControlMaster=no",
            "ControlPath=none",
            "ClearAllForwardings=yes",
            "ForwardAgent=no",
            "PermitLocalCommand=no",
            "LogLevel=ERROR",
        ],
    };
    let mut args = Vec::<String>::new();
    for &option in policy
        .iter()
        .chain(&["VerifyHostKeyDNS=no", "ConnectionAttempts=1"])
    {
        args.extend(["-o".into(), option.into()]);
    }
    if let Some(number) = number {
        args.push(flag.into());
        args.push(number.to_string());
    }
    args.push("--".into());
    // SFTP treats the first unbracketed colon as a remote path separator.
    args.push(
        if !matches!(protocol, Protocol::Ssh) && host.contains(':') {
            format!("{user}[{host}]")
        } else {
            format!("{user}{host}")
        },
    );
    Ok(CommandSpec {
        program: openssh(program),
        args,
    })
}

pub fn ssh(destination: &str) -> Result<CommandSpec, String> {
    connection(Protocol::Ssh, destination)
}

pub fn sftp(destination: &str) -> Result<CommandSpec, String> {
    connection(Protocol::Sftp, destination)
}

/// The remote login shell sees a single fixed command. Paths and query text
/// are sent as framed data on stdin, never interpolated into the command.
pub fn search_agent(destination: &str) -> Result<CommandSpec, String> {
    agent_command(destination, AgentOperation::Search)
}

#[derive(Clone, Copy)]
pub enum AgentOperation {
    Search,
    Save,
    Language,
    Install,
    Index,
}

fn batch_ssh(destination: &str) -> Result<CommandSpec, String> {
    let mut spec = connection(Protocol::BatchSftp, destination)?;
    let ssh = ssh(destination)?;
    #[cfg(windows)]
    if !std::path::Path::new(&ssh.program).is_absolute() {
        return Err("需要 Windows OpenSSH 客户端".into());
    }
    spec.program = ssh.program;
    spec.args.pop();
    if let Some(flag) = spec.args.iter_mut().find(|arg| *arg == "-P") {
        *flag = "-p".into();
    }
    spec.args.splice(
        0..0,
        ["-T", "-x", "-o", "RemoteCommand=none"].map(str::to_owned),
    );
    spec.args.push(ssh.args.last().ok_or("无效主机")?.clone());
    Ok(spec)
}

/// A single read-only invocation of system Git, independent of the index
/// service. No repository, revision, query or path is part of the SSH command.
pub fn git_read(destination: &str) -> Result<CommandSpec, String> {
    const SCRIPT: &str = include_str!("git_read.sh");
    let mut spec = batch_ssh(destination)?;
    let script = SCRIPT.replace("\r\n", "\n").replace('\'', "'\\''");
    spec.args.push(format!(
        "/usr/bin/env -i HOME=\"$HOME\" LC_ALL=C PATH=/usr/bin:/bin /bin/bash --noprofile --norc -c '{script}' ft-git"
    ));
    Ok(spec)
}

pub fn agent_command(destination: &str, operation: AgentOperation) -> Result<CommandSpec, String> {
    let mut spec = batch_ssh(destination)?;
    spec.args
        .push(bootstrap::launch(operation).unwrap_or_else(|| {
            match operation {
                AgentOperation::Search => "./.local/bin/forge-remote-agent --stdio",
                AgentOperation::Save => "./.local/bin/forge-remote-agent --save-stdio",
                AgentOperation::Language => "./.local/bin/forge-remote-agent --intel-stdio",
                AgentOperation::Install => "./.local/bin/forge-remote-agent --install-stdio",
                AgentOperation::Index => "./.local/bin/forge-remote-agent --index-stdio",
            }
            .into()
        }));
    Ok(spec)
}

/// Only list concrete Host entries. Leave Include, Match, keys and options to OpenSSH.
fn parse_aliases(config: &str) -> Vec<String> {
    let mut names = BTreeMap::new();
    for line in config.trim_start_matches('\u{feff}').lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((key, rest)) = line.split_once([' ', '\t', '=']) else {
            continue;
        };
        if !key.eq_ignore_ascii_case("Host") {
            continue;
        }
        let rest = rest.trim_start();
        for token in rest
            .strip_prefix('=')
            .unwrap_or(rest)
            .split_ascii_whitespace()
        {
            let name = token
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(token);
            if safe_name(name) {
                names
                    .entry(name.to_ascii_lowercase())
                    .or_insert_with(|| name.to_owned());
            }
        }
    }
    names.into_values().collect()
}

pub fn aliases() -> Vec<String> {
    std::env::home_dir()
        .and_then(|path| fs::read_to_string(path.join(".ssh").join("config")).ok())
        .map(|text| parse_aliases(&text))
        .unwrap_or_default()
}

pub fn git_status() -> CommandSpec {
    CommandSpec {
        program: "git".into(),
        args: vec![
            "--no-optional-locks".into(),
            "status".into(),
            "--short".into(),
            "--branch".into(),
        ],
    }
}

pub fn adb_shell() -> CommandSpec {
    CommandSpec {
        program: "adb".into(),
        args: vec!["shell".into()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_flags_and_host_verification() {
        for (command, flag, qos) in [
            (ssh("dev@build:2222"), "-p", "IPQoS=lowdelay"),
            (sftp("dev@build:2222"), "-P", "IPQoS=throughput"),
        ] {
            let args = command.unwrap().args;
            for option in [
                "StrictHostKeyChecking=ask",
                "VerifyHostKeyDNS=no",
                "ConnectionAttempts=1",
                "ConnectTimeout=10",
                "ServerAliveInterval=15",
                "ServerAliveCountMax=3",
                qos,
            ] {
                assert!(args.windows(2).any(|pair| pair == ["-o", option]));
            }
            assert_eq!(&args[args.len() - 4..], [flag, "2222", "--", "dev@build"]);
        }
    }

    fn address(spec: &CommandSpec) -> &[String] {
        let options = spec
            .args
            .as_chunks::<2>()
            .0
            .iter()
            .take_while(|pair| pair[0] == "-o")
            .count();
        &spec.args[2 * options..]
    }

    #[test]
    fn accepts_addresses_with_and_without_user_and_port() {
        for name in [
            "local-dev",
            "alice@192.168.1.3",
            "admin@server.local",
            "DEV_FARM",
        ] {
            let spec = ssh(name).unwrap();
            assert_eq!(address(&spec), ["--", name]);
        }
        assert_eq!(
            address(&ssh("root@[2001:db8::1]:22").unwrap()),
            ["-p", "22", "--", "root@2001:db8::1"]
        );
        assert_eq!(
            address(&sftp("root@2001:db8::1").unwrap()),
            ["--", "root@[2001:db8::1]"]
        );
        assert_eq!(
            address(&sftp("[::1]:65535").unwrap()),
            ["-P", "65535", "--", "[::1]"]
        );
    }

    #[test]
    fn rejects_options_shell_syntax_and_bad_ports() {
        for value in [
            "",
            "@host",
            "a@",
            "a@b@c",
            "-V",
            "-oProxyCommand=test",
            "dev@-v",
            "-i@host",
            "host -p 22",
            "user\n@host",
            "bad\0name",
            "x;cmd",
            "$(cmd)@host",
            "x&y",
            "x|y",
            "x%USER%",
            "a/dir",
            "a:b",
            "a:",
            "a:0",
            "a:+2",
            "a:65536",
            "[a]:2",
            "[::1",
            "[::1]xyz",
            "[::1]:22/path",
        ] {
            assert!(ssh(value).is_err(), "{value:?}");
            assert!(sftp(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn reads_only_explicit_host_aliases() {
        let config = "\u{feff}Host foo BAR !skip wild* # comment\r\n  HostName secret\n\
            hOsT = foo bar \"Z-test\"\nhost=qa_dev\nHost * ? -oBad\nMatch host do-not-list\n";
        assert_eq!(parse_aliases(config), ["BAR", "foo", "qa_dev", "Z-test"]);
    }

    #[test]
    fn git_read_is_a_fixed_command_not_an_agent_launch() {
        let a = git_read("alice@build:2222").unwrap();
        let b = git_read("second").unwrap();
        assert_eq!(a.args.last(), b.args.last());
        let command = a.args.last().unwrap();
        assert!(command.contains("tool git"));
        // Hosts with an old split /bin layout must not require /usr/bin/grep.
        assert!(command.contains("tool grep") && !command.contains("/usr/bin/grep"));
        assert!(command.contains("tool readlink") && command.contains("tool uname"));
        assert!(!command.contains("forge-remote-agent") && !command.contains("alice"));
        assert!(!command.contains(['\r', '\0']) && command.len() < 24 * 1024);
        assert!(a.args.iter().any(|v| v == "StrictHostKeyChecking=yes"));
        assert!(git_read("-V").is_err());
    }

    #[test]
    fn local_tools_have_fixed_argv() {
        assert_eq!(
            git_status().args,
            ["--no-optional-locks", "status", "--short", "--branch"]
        );
        assert_eq!(adb_shell().args, ["shell"]);
    }
}
pub mod browser;
pub mod native_ssh;
pub mod profiles;
