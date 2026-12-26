use crate::CommandSpec;
use forge_terminal::Terminal;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrictHostKey {
    Yes,
    Ask,
    AcceptNew,
    No,
}

impl StrictHostKey {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" => Some(Self::Yes),
            "ask" => Some(Self::Ask),
            "accept-new" => Some(Self::AcceptNew),
            "no" | "false" | "off" => Some(Self::No),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct NativeConfig {
    pub destination: String,
    pub hostname: String,
    pub host_key_alias: String,
    pub port: u16,
    pub user: String,
    pub identity_files: Vec<PathBuf>,
    pub identities_only: bool,
    pub user_known_hosts: Vec<PathBuf>,
    pub global_known_hosts: Vec<PathBuf>,
    pub strict_host_key: StrictHostKey,
    pub batch_mode: bool,
    pub allow_pubkey: bool,
    pub allow_kbd_interactive: bool,
    pub allow_password: bool,
    pub password_prompts: usize,
    pub connect_timeout: Duration,
    pub keepalive_interval: Option<Duration>,
    pub keepalive_max: usize,
    pub compression: bool,
    pub term: String,
    pub startup_command: Option<String>,
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum LaunchPlan {
    Native(Box<NativeConfig>),
    FallbackOpenSsh,
}

#[derive(Default)]
struct SpecOverrides {
    port: Option<u16>,
    connect_timeout: Option<u64>,
    keepalive_interval: Option<u64>,
    keepalive_max: Option<usize>,
    batch_mode: Option<bool>,
    strict_host_key: Option<StrictHostKey>,
    target: String,
    startup_command: Option<String>,
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "yes" | "true" => Some(true),
        "no" | "false" | "none" => Some(false),
        _ => None,
    }
}

fn expand_home(raw: &str, home: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim().trim_matches('"');
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = home
    {
        return home.join(rest);
    }
    if trimmed == "~"
        && let Some(home) = home
    {
        return home.to_path_buf();
    }
    PathBuf::from(trimmed)
}

/// Split space-separated path lists emitted by `ssh -G` (`userknownhostsfile`,
/// `globalknownhostsfile`) while keeping Windows paths containing spaces intact
/// (e.g. `C:\Users\Jane Doe/.ssh/known_hosts C:\Users\Jane Doe/.ssh/known_hosts2`).
pub(super) fn split_ssh_path_list(raw: &str, home: Option<&Path>) -> Vec<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let tokens: Vec<&str> = if trimmed.contains('"') {
        for ch in trimmed.chars() {
            if ch == '"' {
                in_quotes = !in_quotes;
            } else if ch.is_ascii_whitespace() && !in_quotes {
                if !current.is_empty() {
                    out.push(expand_home(&current, home));
                    current.clear();
                }
            } else {
                current.push(ch);
            }
        }
        if !current.is_empty() {
            out.push(expand_home(&current, home));
        }
        return out;
    } else {
        trimmed.split_ascii_whitespace().collect()
    };

    let starts_new_path = |tok: &str| -> bool {
        let bytes = tok.as_bytes();
        tok.starts_with("~/")
            || tok.starts_with("~\\")
            || tok.starts_with('/')
            || tok.starts_with("__PROGRAMDATA__")
            || (bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'/' | b'\\'))
    };

    for tok in tokens {
        if current.is_empty() {
            current.push_str(tok);
        } else if starts_new_path(tok) {
            out.push(expand_home(&current, home));
            current.clear();
            current.push_str(tok);
        } else {
            current.push(' ');
            current.push_str(tok);
        }
    }
    if !current.is_empty() {
        out.push(expand_home(&current, home));
    }
    out
}

fn parse_spec(destination: &str, spec: &CommandSpec) -> Result<Option<SpecOverrides>, String> {
    let baseline = crate::ssh(destination)?;
    if spec.program != baseline.program {
        return Ok(None);
    }
    let Some(sep) = spec.args.iter().position(|a| a == "--") else {
        return Ok(None);
    };
    let (flags, positional) = spec.args.split_at(sep);
    let positional = &positional[1..];
    let Some(expected_target) = baseline.args.last() else {
        return Ok(None);
    };
    if positional.is_empty() || positional.len() > 2 || &positional[0] != expected_target {
        return Ok(None);
    }
    let mut out = SpecOverrides {
        target: positional[0].clone(),
        startup_command: positional.get(1).cloned(),
        ..Default::default()
    };
    let mut i = 0;
    while i < flags.len() {
        match flags[i].as_str() {
            "-tt" | "-t" => i += 1,
            "-p" => {
                let Some(val) = flags.get(i + 1) else {
                    return Ok(None);
                };
                let Ok(port) = val.parse::<u16>() else {
                    return Ok(None);
                };
                out.port = Some(port);
                i += 2;
            }
            "-o" => {
                let Some(opt) = flags.get(i + 1) else {
                    return Ok(None);
                };
                if !apply_spec_option(&mut out, opt) {
                    return Ok(None);
                }
                i += 2;
            }
            arg if arg.starts_with("-o") && arg.len() > 2 => {
                if !apply_spec_option(&mut out, &arg[2..]) {
                    return Ok(None);
                }
                i += 1;
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(out))
}

fn apply_spec_option(out: &mut SpecOverrides, raw: &str) -> bool {
    let Some((k, v)) = raw.split_once('=') else {
        return false;
    };
    match k.trim().to_ascii_lowercase().as_str() {
        "connecttimeout" => {
            if out.connect_timeout.is_none()
                && let Ok(secs) = v.trim().parse::<u64>()
            {
                out.connect_timeout = Some(secs.clamp(1, 120));
            }
            true
        }
        "serveraliveinterval" => {
            if out.keepalive_interval.is_none()
                && let Ok(secs) = v.trim().parse::<u64>()
            {
                out.keepalive_interval = Some(secs);
            }
            true
        }
        "serveralivecountmax" => {
            if out.keepalive_max.is_none()
                && let Ok(count) = v.trim().parse::<usize>()
            {
                out.keepalive_max = Some(count);
            }
            true
        }
        "batchmode" => {
            if out.batch_mode.is_none() {
                out.batch_mode = parse_bool(v);
            }
            true
        }
        "stricthostkeychecking" => {
            if out.strict_host_key.is_none() {
                // Ignore ForgeTerm's baseline `ask` here so `ssh -G` can expose a
                // stricter user `~/.ssh/config` policy unless explicitly set to yes/no.
                let parsed = StrictHostKey::parse(v);
                if !matches!(parsed, Some(StrictHostKey::Ask)) {
                    out.strict_host_key = parsed;
                }
            }
            true
        }
        "ipqos" | "verifyhostkeydns" | "connectionattempts" | "clearallforwardings" => true,
        _ => false,
    }
}

fn query_openssh_effective_config(
    program: &str,
    port: Option<u16>,
    target: &str,
) -> Option<String> {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.arg("-G");
    if let Some(p) = port {
        cmd.args(["-p", &p.to_string()]);
    }
    cmd.args(["--", target]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = forge_tools::process::ChildGuard::new(cmd.spawn().ok()?);
    let deadline = std::time::Instant::now() + Duration::from_millis(1500);
    let mut stdout = child.take_stdout()?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("ssh-config-probe".into())
        .spawn(move || {
            use std::io::Read;
            let mut buf = Vec::new();
            let _ = (&mut stdout).take(256 * 1024).read_to_end(&mut buf);
            let _ = tx.send(buf);
        })
        .ok()?;
    let bytes = rx
        .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        .ok()?;
    let status = child.wait_until(deadline).ok()?;
    if !status.success() {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn default_user() -> String {
    env::var("USER")
        .or_else(|_| env::var("USERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "root".to_owned())
}

fn default_identity_files(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = home else {
        return Vec::new();
    };
    let ssh = home.join(".ssh");
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .into_iter()
        .map(|name| ssh.join(name))
        .collect()
}

fn default_user_known_hosts(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = home else {
        return Vec::new();
    };
    let ssh = home.join(".ssh");
    vec![ssh.join("known_hosts"), ssh.join("known_hosts2")]
}

fn expand_programdata(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(s) = path.into_os_string().into_string() {
            if let Some(rest) = s.strip_prefix("__PROGRAMDATA__")
                && let Some(pd) = env::var_os("ProgramData")
            {
                let trimmed = rest.trim_start_matches(['/', '\\']);
                return PathBuf::from(pd).join(trimmed);
            }
            PathBuf::from(s)
        } else {
            PathBuf::new()
        }
    }
    #[cfg(not(windows))]
    {
        path
    }
}

#[derive(Default)]
struct ParsedG {
    values: BTreeMap<String, Vec<String>>,
}

impl ParsedG {
    fn parse(text: &str) -> Self {
        let mut values = BTreeMap::<String, Vec<String>>::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, rest)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let val = rest.trim().to_owned();
            values.entry(key).or_default().push(val);
        }
        Self { values }
    }

    fn first(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.first().map(String::as_str)
    }

    fn all(&self, key: &str) -> &[String] {
        self.values.get(key).map_or(&[], Vec::as_slice)
    }

    fn requires_openssh_fallback(&self, has_startup_cmd: bool) -> bool {
        let active_str = |key: &str| -> bool {
            self.first(key)
                .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("none"))
        };
        let active_bool =
            |key: &str| -> bool { self.first(key).and_then(parse_bool).unwrap_or(false) };

        if active_str("proxycommand")
            || active_str("proxyjump")
            || active_str("pkcs11provider")
            || !self.all("certificatefile").is_empty()
            || !self.all("localforward").is_empty()
            || !self.all("remoteforward").is_empty()
            || !self.all("dynamicforward").is_empty()
            || active_bool("gssapiauthentication")
            || active_bool("hostbasedauthentication")
            || active_bool("forwardagent")
            || active_bool("forwardx11")
            || active_bool("forwardx11trusted")
            || (active_bool("permitlocalcommand") && active_str("localcommand"))
            || (!has_startup_cmd && active_str("remotecommand"))
        {
            return true;
        }
        if let Some(cm) = self.first("controlmaster")
            && !matches!(cm.to_ascii_lowercase().as_str(), "false" | "no" | "none")
        {
            return true;
        }
        if let Some(tunnel) = self.first("tunnel")
            && !matches!(
                tunnel.to_ascii_lowercase().as_str(),
                "false" | "no" | "none"
            )
        {
            return true;
        }
        false
    }
}

/// Resolve an interactive SSH destination & `CommandSpec` into either an
/// in-process `russh` `NativeConfig` or a transparent `FallbackOpenSsh` plan.
pub fn plan_interactive(
    destination: &str,
    spec: &CommandSpec,
    term: &str,
) -> Result<LaunchPlan, String> {
    if !Terminal::TERM_NAMES.contains(&term) {
        return Err("不支持的 TERM 类型".into());
    }
    if env::var("FORGETERM_SSH_BACKEND")
        .ok()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("openssh"))
    {
        return Ok(LaunchPlan::FallbackOpenSsh);
    }
    let Some(overrides) = parse_spec(destination, spec)? else {
        return Ok(LaunchPlan::FallbackOpenSsh);
    };

    let (explicit_user, raw_host_part) = match overrides.target.split_once('@') {
        Some((u, h)) => (Some(u.to_owned()), h.to_owned()),
        None => (None, overrides.target.clone()),
    };
    let clean_host = raw_host_part
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&raw_host_part)
        .to_owned();

    let home = env::home_dir();
    let parsed_g = query_openssh_effective_config(&spec.program, overrides.port, &overrides.target)
        .map(|text| ParsedG::parse(&text));

    if let Some(ref g) = parsed_g {
        if g.requires_openssh_fallback(overrides.startup_command.is_some()) {
            return Ok(LaunchPlan::FallbackOpenSsh);
        }
    } else if let Some(ref home_dir) = home {
        // If `ssh -G` is unavailable, fall back cleanly if `~/.ssh/config` contains
        // ProxyJump/ProxyCommand/Match/Include directives we cannot evaluate offline.
        if let Ok(cfg_text) = fs::read_to_string(home_dir.join(".ssh").join("config"))
            && cfg_contains_complex_directives(&cfg_text)
        {
            return Ok(LaunchPlan::FallbackOpenSsh);
        }
    }

    let hostname = parsed_g
        .as_ref()
        .and_then(|g| g.first("hostname"))
        .filter(|s| !s.is_empty())
        .unwrap_or(&clean_host)
        .to_owned();

    let host_key_alias = parsed_g
        .as_ref()
        .and_then(|g| g.first("hostkeyalias"))
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
        .unwrap_or(&hostname)
        .to_owned();

    let port = overrides
        .port
        .or_else(|| {
            parsed_g
                .as_ref()
                .and_then(|g| g.first("port"))
                .and_then(|p| p.parse::<u16>().ok())
                .filter(|&p| p > 0)
        })
        .unwrap_or(22);

    let user = explicit_user
        .or_else(|| {
            parsed_g
                .as_ref()
                .and_then(|g| g.first("user"))
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(default_user);

    let identity_files = match parsed_g.as_ref().map(|g| g.all("identityfile")) {
        Some(list) if !list.is_empty() => list
            .iter()
            .filter(|s| !s.eq_ignore_ascii_case("none"))
            .map(|s| expand_home(s, home.as_deref()))
            .collect(),
        _ => default_identity_files(home.as_deref()),
    };

    let identities_only = parsed_g
        .as_ref()
        .and_then(|g| g.first("identitiesonly"))
        .and_then(parse_bool)
        .unwrap_or(false);

    let user_known_hosts = match parsed_g
        .as_ref()
        .and_then(|g| g.first("userknownhostsfile"))
    {
        Some(raw) => split_ssh_path_list(raw, home.as_deref())
            .into_iter()
            .map(expand_programdata)
            .filter(|p| !p.as_os_str().is_empty())
            .collect(),
        None => default_user_known_hosts(home.as_deref()),
    };

    let global_known_hosts = match parsed_g
        .as_ref()
        .and_then(|g| g.first("globalknownhostsfile"))
    {
        Some(raw) => split_ssh_path_list(raw, home.as_deref())
            .into_iter()
            .map(expand_programdata)
            .filter(|p| !p.as_os_str().is_empty())
            .collect(),
        None => Vec::new(),
    };

    let batch_mode = overrides
        .batch_mode
        .or_else(|| {
            parsed_g
                .as_ref()
                .and_then(|g| g.first("batchmode"))
                .and_then(parse_bool)
        })
        .unwrap_or(false);

    let strict_host_key = overrides
        .strict_host_key
        .or_else(|| {
            parsed_g
                .as_ref()
                .and_then(|g| g.first("stricthostkeychecking"))
                .and_then(StrictHostKey::parse)
        })
        .unwrap_or(if batch_mode {
            StrictHostKey::Yes
        } else {
            StrictHostKey::Ask
        });

    let connect_timeout_secs = overrides
        .connect_timeout
        .or_else(|| {
            parsed_g
                .as_ref()
                .and_then(|g| g.first("connecttimeout"))
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|&v| v > 0)
        })
        .unwrap_or(10)
        .clamp(1, 120);

    let keepalive_secs = overrides
        .keepalive_interval
        .or_else(|| {
            parsed_g
                .as_ref()
                .and_then(|g| g.first("serveraliveinterval"))
                .and_then(|v| v.parse::<u64>().ok())
        })
        .unwrap_or(15);

    let keepalive_max = overrides
        .keepalive_max
        .or_else(|| {
            parsed_g
                .as_ref()
                .and_then(|g| g.first("serveralivecountmax"))
                .and_then(|v| v.parse::<usize>().ok())
        })
        .unwrap_or(3);

    let allow_pubkey = parsed_g
        .as_ref()
        .and_then(|g| g.first("pubkeyauthentication"))
        .and_then(parse_bool)
        .unwrap_or(true);
    let allow_kbd_interactive = !batch_mode
        && parsed_g
            .as_ref()
            .and_then(|g| g.first("kbdinteractiveauthentication"))
            .and_then(parse_bool)
            .unwrap_or(true);
    let allow_password = !batch_mode
        && parsed_g
            .as_ref()
            .and_then(|g| g.first("passwordauthentication"))
            .and_then(parse_bool)
            .unwrap_or(true);
    let password_prompts = parsed_g
        .as_ref()
        .and_then(|g| g.first("numberofpasswordprompts"))
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(3)
        .clamp(1, 6);
    let compression = parsed_g
        .as_ref()
        .and_then(|g| g.first("compression"))
        .and_then(parse_bool)
        .unwrap_or(false);

    Ok(LaunchPlan::Native(Box::new(NativeConfig {
        destination: destination.to_owned(),
        hostname,
        host_key_alias,
        port,
        user,
        identity_files,
        identities_only,
        user_known_hosts,
        global_known_hosts,
        strict_host_key,
        batch_mode,
        allow_pubkey,
        allow_kbd_interactive,
        allow_password,
        password_prompts,
        connect_timeout: Duration::from_secs(connect_timeout_secs),
        keepalive_interval: (keepalive_secs > 0).then(|| Duration::from_secs(keepalive_secs)),
        keepalive_max,
        compression,
        term: term.to_owned(),
        startup_command: overrides.startup_command,
    })))
}

fn cfg_contains_complex_directives(text: &str) -> bool {
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((key, rest)) = line.split_once([' ', '\t', '=']) else {
            continue;
        };
        let val = rest.trim().trim_start_matches('=').trim();
        if val.is_empty() || val.eq_ignore_ascii_case("none") || val.eq_ignore_ascii_case("no") {
            continue;
        }
        if matches!(
            key.to_ascii_lowercase().as_str(),
            "proxyjump"
                | "proxycommand"
                | "include"
                | "match"
                | "pkcs11provider"
                | "gssapiauthentication"
                | "forwardagent"
                | "localforward"
                | "remoteforward"
                | "dynamicforward"
        ) {
            return true;
        }
    }
    false
}
