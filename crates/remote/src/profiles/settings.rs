//! Only these presets cross the boundary between editable metadata and the
//! SSH connection. No free-form argument fields are supported.
use crate::{CommandSpec, ssh};

const DEFAULT_TERMINAL: &str = "xterm-256color";
const DEFAULT_TIMEOUT: u8 = 10;
const DEFAULT_KEEPALIVE: u8 = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshSettings {
    pub description: String,
    pub terminal: String,
    pub timeout: u8,
    pub keepalive: u8,
}

impl Default for SshSettings {
    fn default() -> Self {
        Self {
            description: String::new(),
            terminal: DEFAULT_TERMINAL.into(),
            timeout: DEFAULT_TIMEOUT,
            keepalive: DEFAULT_KEEPALIVE,
        }
    }
}

impl SshSettings {
    pub(super) fn default_connection(&self) -> bool {
        self.terminal == DEFAULT_TERMINAL
            && self.timeout == DEFAULT_TIMEOUT
            && self.keepalive == DEFAULT_KEEPALIVE
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_description(&self.description)?;
        if !matches!(self.terminal.as_str(), "xterm-256color" | "xterm" | "vt100") {
            return Err("不支持的终端类型".into());
        }
        if !matches!(self.timeout, 5 | 10 | 30 | 60) {
            return Err("连接超时仅支持 5、10、30 或 60 秒".into());
        }
        if !matches!(self.keepalive, 0 | 15 | 30 | 60) {
            return Err("保活间隔仅支持关闭、15、30 或 60 秒".into());
        }
        Ok(())
    }

    /// TERM belongs to the PTY. Neither the description nor the terminal
    /// name is transmitted as an SSH argument or remote shell command.
    pub fn command(&self, destination: &str) -> Result<CommandSpec, String> {
        self.validate()?;
        let mut spec = ssh(destination)?;
        // OpenSSH takes the first value. Replace exactly the two existing
        // policy slots, never append overrides or modify the destination.
        for (default, replacement) in [
            (
                "ConnectTimeout=10",
                format!("ConnectTimeout={}", self.timeout),
            ),
            (
                "ServerAliveInterval=15",
                format!("ServerAliveInterval={}", self.keepalive),
            ),
        ] {
            let pair = spec
                .args
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .take_while(|pair| pair[0] == "-o")
                .find(|pair| pair[1] == default)
                .ok_or("SSH 默认连接参数已变化，请检查客户端配置")?;
            pair[1] = replacement;
        }
        Ok(spec)
    }
}

/// A short plain-text label, never an SSH option. Reject common accidental
/// credential pastes here, before either storage or display as a favorite.
pub fn validate_description(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    if text.chars().count() > 128
        || text.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' |
            '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
    {
        return Err("描述最多 128 个字符，请使用单行可见文本".into());
    }
    let lower = text.to_ascii_lowercase();
    let has_option = lower
        .split(|c: char| c.is_whitespace() || ",，:：;；()（）[]{}\"'".contains(c))
        .any(|word| word.starts_with('-') && word.len() > 1);
    let compact: String = lower.chars().filter(|c| c.is_alphanumeric()).collect();
    if has_option
        || lower.contains(['=', '@', '\\'])
        || [
            ".ssh/",
            ".pem",
            ".ppk",
            ".p12",
            ".pfx",
            ".key",
            "ghp_",
            "github_pat_",
            "glpat-",
        ]
        .iter()
        .any(|s| lower.contains(s))
        || [
            "密码",
            "口令",
            "私钥",
            "密钥",
            "令牌",
            "凭据",
            "password",
            "passwd",
            "passphrase",
            "passcode",
            "sshpass",
            "token",
            "secret",
            "credential",
            "authorization",
            "bearer",
            "apikey",
            "accesskey",
            "privatekey",
            "idrsa",
            "iddsa",
            "ided25519",
            "idecdsa",
            "identityfile",
            "identityagent",
            "proxycommand",
            "proxyjump",
            "localcommand",
            "remotecommand",
            "forwardagent",
            "stricthostkeychecking",
            "userknownhostsfile",
            "connecttimeout",
            "serveraliveinterval",
            "serveralivecountmax",
        ]
        .iter()
        .any(|s| compact.contains(s))
    {
        return Err("描述不可包含凭据、密钥路径或 SSH 参数".into());
    }
    Ok(())
}
