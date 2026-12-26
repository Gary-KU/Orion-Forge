//! Exact SSH destinations only. A fresh profile enables ft without writing
//! settings. Never turn a legacy allowlist into an implicit grant to every host.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path};

const LEGACY: &str = "ft-auto-v1";
const LEGACY_HEADER: &str = "ForgeTerm/AutoFt/1\n";
const FILE: &str = "ft-auto-v2";
const HEADER: &str = "ForgeTerm/AutoFt/2\n";
const LIMIT: usize = 64 * 1024;
const INVALID: &str = "ft 自动加载设置损坏或版本冲突，已保留原文件";

#[derive(Default, PartialEq, Eq)]
enum Policy {
    // Workspace uses Default when reading the settings failed. Never enable
    // or prompt in that case, even when the bad file looks like an empty list.
    #[default]
    Disabled,
    LegacyAllowlist,
    ExceptListed,
}

#[derive(Default)]
pub(super) struct Hosts {
    policy: Policy,
    entries: BTreeSet<String>,
}

fn key(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

// Rebuild the entire allowlisted SSH command, including the exact host.
// Never strip or ignore additional options supplied by a caller.
fn matches_interactive_ssh(host: &str, cmd: &CommandSpec) -> Result<bool, String> {
    let mut settings = remote::profiles::SshSettings::default();
    for pair in cmd
        .args
        .as_chunks::<2>()
        .0
        .iter()
        .take_while(|p| p[0] == "-o")
    {
        if let Some(seconds) = pair[1].strip_prefix("ConnectTimeout=") {
            settings.timeout = seconds.parse().unwrap_or(u8::MAX);
        }
        if let Some(seconds) = pair[1].strip_prefix("ServerAliveInterval=") {
            settings.keepalive = seconds.parse().unwrap_or(u8::MAX);
        }
    }
    Ok(settings.validate().is_ok() && settings.command(host)? == *cmd)
}

impl Hosts {
    fn read(dir: &Path) -> Result<(Self, Option<Vec<u8>>), String> {
        layout::check_config_path(dir)?;
        layout::inspect(dir, false, true)?;
        let legacy = layout::read_limited(&dir.join(LEGACY), LIMIT)?;
        let current = layout::read_limited(&dir.join(FILE), LIMIT)?;
        let (policy, header, raw) = match (legacy, current) {
            (Some(_), Some(_)) => return Err(INVALID.into()),
            (Some(raw), None) => (Policy::LegacyAllowlist, LEGACY_HEADER, raw),
            (None, Some(raw)) => (Policy::ExceptListed, HEADER, raw),
            (None, None) => {
                return Ok((
                    Self {
                        policy: Policy::ExceptListed,
                        entries: BTreeSet::new(),
                    },
                    None,
                ));
            }
        };
        let mut lines = std::str::from_utf8(&raw)
            .ok()
            .and_then(|v| v.strip_prefix(header))
            .filter(|v| v.ends_with('\n') || v.is_empty())
            .ok_or(INVALID)?;
        if policy == Policy::ExceptListed {
            // Truncation at a complete line must not silently opt a host in.
            let (checksum, body) = lines.split_once('\n').ok_or(INVALID)?;
            if checksum != key(body) {
                return Err(INVALID.into());
            }
            lines = body;
        }
        let mut entries = BTreeSet::new();
        for id in lines.lines() {
            if id.len() != 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || !entries.insert(id.to_string())
            {
                return Err(INVALID.into());
            }
        }
        Ok((Self { policy, entries }, Some(raw)))
    }

    pub(super) fn load() -> Result<Self, String> {
        Self::read(&layout::config_directory()?).map(|(hosts, _)| hosts)
    }

    pub(super) fn enabled(&self, host: &str) -> bool {
        match self.policy {
            Policy::Disabled => false,
            Policy::LegacyAllowlist => self.entries.contains(&key(host)),
            Policy::ExceptListed => !self.entries.contains(&key(host)),
        }
    }

    pub(super) fn should_suggest(&self, host: &str) -> bool {
        self.policy == Policy::LegacyAllowlist && !self.enabled(host)
    }

    pub(super) fn set(dir: &Path, host: &str, enable: bool) -> Result<Self, String> {
        remote::ssh(host)?;
        let _guard = layout::lock(dir, true)?;
        let (mut updated, previous) = Self::read(dir)?;
        if updated.enabled(host) == enable {
            return Ok(updated);
        }
        let legacy = updated.policy == Policy::LegacyAllowlist;
        if enable == legacy {
            updated.entries.insert(key(host));
        } else {
            updated.entries.remove(&key(host));
        }
        let mut body = String::new();
        for id in &updated.entries {
            body.push_str(id);
            body.push('\n');
        }
        let (file, serialized) = if legacy {
            (LEGACY, format!("{LEGACY_HEADER}{body}"))
        } else {
            (FILE, format!("{HEADER}{}\n{body}", key(&body)))
        };
        layout::commit_limited(dir, file, previous.as_deref(), serialized.as_bytes(), LIMIT)?;
        Ok(updated)
    }

    pub(super) fn prepare(&self, host: &str, mut cmd: CommandSpec) -> Result<CommandSpec, String> {
        if !self.enabled(host) {
            return Ok(cmd);
        }
        // Never augment a custom program, batch SFTP or a different SSH destination.
        if !matches_interactive_ssh(host, &cmd)? {
            return Err("SSH 目标与 ft 设置不符，未连接".into());
        }
        let pos = cmd
            .args
            .iter()
            .position(|s| s == "--")
            .ok_or("SSH 参数无效")?;
        cmd.args.insert(pos, "-tt".into());
        cmd.args.push(ft_bootstrap::ssh_startup()?);
        Ok(cmd)
    }
}

impl Workspace {
    pub(crate) fn ft_destination(&self) -> Option<&str> {
        let Content::Shell(sh) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        Some(&sh.desk.as_ref()?.host)
    }
    pub(crate) fn auto_ft_enabled(&self) -> bool {
        self.ft_destination()
            .is_some_and(|h| self.ft_hosts.enabled(h))
    }
    // The toolbar toggles next-login behavior only. The explicit "new SSH"
    // affordance opens a separate tab without ever sending bytes to a live PTY.
    pub(crate) fn toggle_auto_ft(&mut self, new_tab: bool, cx: &mut Context<Self>) {
        let Some(host) = self.ft_destination().map(str::to_owned) else {
            return;
        };
        let enable = new_tab || !self.ft_hosts.enabled(&host);
        self.set_auto_ft(host, enable, new_tab.then(String::new), cx);
    }

    pub(crate) fn set_auto_ft(
        &mut self,
        host: String,
        enable: bool,
        connect: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match layout::config_directory().and_then(|dir| Hosts::set(&dir, &host, enable)) {
            Err(err) => self.status = format!("无法保存 ft 设置 · {err}"),
            Ok(hosts) => {
                self.ft_hosts = hosts;
                if let Some(name) = connect {
                    let name = if name.is_empty() {
                        format!("SSH  {host}")
                    } else {
                        name
                    };
                    self.act(Action::Host(name, host), cx);
                } else if enable {
                    self.status = format!("{host} · 下次 SSH 连接自动加载 ft，当前会话不变");
                } else {
                    self.status = format!("{host} · 下次连接使用普通 SSH");
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ft_checks_tuned_ssh_against_the_whole_spec() {
        let opts = forge_remote::profiles::SshSettings {
            timeout: 30,
            keepalive: 60,
            ..Default::default()
        };
        let mut spec = opts.command("test@lab:2222").unwrap();
        assert!(super::matches_interactive_ssh("test@lab:2222", &spec).unwrap());
        assert!(!super::matches_interactive_ssh("other", &spec).unwrap());
        spec.args
            .splice(0..0, ["-o".into(), "ConnectTimeout=30".into()]);
        assert!(!super::matches_interactive_ssh("test@lab:2222", &spec).unwrap());
        spec.args[1] = "StrictHostKeyChecking=no".into();
        assert!(!super::matches_interactive_ssh("test@lab:2222", &spec).unwrap());
    }

    use super::{FILE, HEADER, Hosts, LEGACY, LEGACY_HEADER, ft_bootstrap, key, remote};
    use std::fs;

    #[test]
    fn fresh_profile_is_automatic_with_exact_persistent_exceptions() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap().join("new");
        let hosts = Hosts::read(&dir).unwrap().0;
        let host = "dev@build:2222";
        let other = "dev@build:22";
        for destination in [host, other, "other", "dev@BUILD:2222", "tester@build:2222"] {
            let spec = remote::ssh(destination).unwrap();
            let cmd = hosts.prepare(destination, spec).unwrap();
            assert_eq!(
                cmd.args.last().unwrap(),
                &ft_bootstrap::ssh_startup().unwrap()
            );
            assert!(!hosts.should_suggest(destination));
        }
        assert!(!dir.exists());
        assert!(hosts.prepare(host, remote::sftp(host).unwrap()).is_err());
        Hosts::set(&dir, host, false).unwrap();
        let off = Hosts::read(&dir).unwrap().0;
        assert!(!off.should_suggest(host));
        let plain = remote::ssh(host).unwrap();
        assert_eq!(off.prepare(host, plain.clone()).unwrap(), plain);
        for destination in [other, "dev@BUILD:2222", "tester@build:2222"] {
            assert!(off.enabled(destination));
        }
        let bytes = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(bytes.starts_with(HEADER) && bytes.contains(&key(host)));
        assert!(!bytes.contains("dev@") && !dir.join(LEGACY).exists());
        Hosts::set(&dir, other, false).unwrap();
        Hosts::set(&dir, host, true).unwrap();
        let restored = Hosts::read(&dir).unwrap().0;
        assert!(restored.enabled(host) && !restored.enabled(other));
        Hosts::set(&dir, other, true).unwrap();
        assert!(Hosts::read(&dir).unwrap().0.enabled(other));
    }

    #[test]
    fn legacy_allowlist_remains_exact_even_after_removing_the_last_entry() {
        let host = "dev@build:2222";
        let plain = remote::ssh(host).unwrap();
        assert_eq!(
            Hosts::default().prepare(host, plain.clone()).unwrap(),
            plain
        );
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        fs::write(dir.join(LEGACY), LEGACY_HEADER).unwrap();
        let empty = Hosts::read(&dir).unwrap().0;
        assert!(empty.should_suggest(host) && !empty.enabled(host));
        Hosts::set(&dir, host, true).unwrap();
        let bytes = fs::read_to_string(dir.join(LEGACY)).unwrap();
        assert_eq!(bytes, format!("{LEGACY_HEADER}{}\n", key(host)));
        let hosts = Hosts::read(&dir).unwrap().0;
        assert!(!hosts.should_suggest(host));
        let auto = hosts.prepare(host, plain.clone()).unwrap();
        assert_eq!(auto.program, plain.program);
        assert_eq!(
            &auto.args[..plain.args.len() - 2],
            &plain.args[..plain.args.len() - 2]
        );
        assert!(auto.args.iter().any(|s| s == "StrictHostKeyChecking=ask"));
        let tail = &auto.args[auto.args.len() - 4..];
        assert_eq!(&tail[..3], ["-tt", "--", "dev@build"]);
        assert_eq!(tail[3], ft_bootstrap::ssh_startup().unwrap());
        assert!(!tail[3].contains(host));
        for other in ["build:2222", "dev@build", "dev@build:22", "bob@build:2222"] {
            let spec = remote::ssh(other).unwrap();
            assert!(hosts.should_suggest(other));
            assert_eq!(hosts.prepare(other, spec.clone()).unwrap(), spec);
            assert!(hosts.prepare(host, spec).is_err());
        }
        assert!(hosts.prepare(host, remote::sftp(host).unwrap()).is_err());
        assert!(hosts.prepare(host, auto).is_err());
        let off = Hosts::set(&dir, host, false).unwrap();
        assert_eq!(off.prepare(host, plain.clone()).unwrap(), plain);
        assert!(off.should_suggest(host));
        assert_eq!(fs::read_to_string(dir.join(LEGACY)).unwrap(), LEGACY_HEADER);
        assert!(!dir.join(FILE).exists());
    }

    #[test]
    fn damaged_or_ambiguous_records_fail_closed_without_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let host = "build";
        let legacy = dir.join(LEGACY);
        let current = dir.join(FILE);
        let broken = format!("{LEGACY_HEADER}{}\ntruncated", key(host));
        fs::write(&legacy, &broken).unwrap();
        assert!(Hosts::read(&dir).is_err());
        assert!(Hosts::set(&dir, host, true).is_err());
        assert_eq!(fs::read_to_string(&legacy).unwrap(), broken);
        fs::remove_file(&legacy).unwrap();
        Hosts::set(&dir, host, false).unwrap();
        let valid = fs::read_to_string(&current).unwrap();
        let truncated = valid.strip_suffix(&format!("{}\n", key(host))).unwrap();
        fs::write(&current, truncated).unwrap();
        assert!(Hosts::read(&dir).is_err());
        assert!(Hosts::set(&dir, host, true).is_err());
        assert_eq!(fs::read_to_string(&current).unwrap(), truncated);
        fs::write(&current, &valid).unwrap();
        fs::write(&legacy, LEGACY_HEADER).unwrap();
        assert!(Hosts::read(&dir).is_err());
        assert!(Hosts::set(&dir, host, true).is_err());
        assert_eq!(fs::read_to_string(current).unwrap(), valid);
        assert_eq!(fs::read_to_string(legacy).unwrap(), LEGACY_HEADER);
        let fallback = Hosts::default();
        let plain = remote::ssh(host).unwrap();
        assert!(!fallback.should_suggest(host));
        assert_eq!(fallback.prepare(host, plain.clone()).unwrap(), plain);
    }
}
