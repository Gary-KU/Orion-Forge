//! Local presets are deliberately separate from OpenSSH identities. This
//! schema can hold neither authentication options nor a command to execute.
use crate::{connect, layout};
use forge_remote::profiles;
use forge_terminal::{FlowControl, LineEnding, Parity, SerialConfig, StopBits};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

mod panel;
#[cfg(test)]
mod tests;

const FILE: &str = "devices-v1";
const MAGIC: &[u8] = b"ForgeTerm/Devices/1\n";
const INVALID: &str = "设备配置损坏或版本不兼容，已保留原文件";
const STALE: &str = "设备配置已被更改或删除，请刷新后重试";
const MAX_ITEMS: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Device {
    pub name: String,
    pub group: Option<String>,
    pub target: Target,
    #[serde(default, skip_serializing_if = "Extras::is_default")]
    pub extras: Extras,
}

/// Extra presentation / PTY settings. Legacy records omit this field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Extras {
    pub description: String,
    pub directory: String,
    pub terminal: String,
    pub telnet_timeout: u8,
}

impl Default for Extras {
    fn default() -> Self {
        Self {
            description: String::new(),
            directory: String::new(),
            terminal: "xterm-256color".into(),
            telnet_timeout: 10,
        }
    }
}

impl Extras {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn validate(&self, target: &Target) -> Result<(), String> {
        profiles::validate_description(&self.description)?;
        if !matches!(self.terminal.as_str(), "xterm-256color" | "xterm" | "vt100")
            || (!matches!(target, Target::Shell(_)) && !self.directory.is_empty())
            || (matches!(target, Target::Serial(_)) && self.terminal != "xterm-256color")
            || !matches!(self.telnet_timeout, 5 | 10 | 30 | 60)
            || (!matches!(target, Target::Telnet { .. }) && self.telnet_timeout != 10)
        {
            return Err("会话终端类型或启动目录与协议不匹配".into());
        }
        if !self.directory.is_empty() {
            if self.directory.len() > 1024 {
                return Err("启动目录过长".into());
            }
            layout::ordinary(Path::new(&self.directory))?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "lowercase")]
pub(crate) enum Target {
    Serial(#[serde(with = "SerialFields")] SerialConfig),
    Telnet { host: String, port: u16 },
    Shell(u8),
}

// Keep the wire schema explicit without adding serde to the terminal engine.
#[derive(Serialize, Deserialize)]
#[serde(remote = "SerialConfig", deny_unknown_fields)]
struct SerialFields {
    port: String,
    baud: u32,
    data_bits: u8,
    #[serde(with = "ParityField")]
    parity: Parity,
    #[serde(with = "StopField")]
    stop_bits: StopBits,
    #[serde(with = "FlowField")]
    flow_control: FlowControl,
    dtr: bool,
    rts: bool,
    auto_reconnect: bool,
    local_echo: bool,
    #[serde(with = "EndingField")]
    line_ending: LineEnding,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "Parity")]
enum ParityField {
    None,
    Odd,
    Even,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "StopBits")]
enum StopField {
    One,
    Two,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "FlowControl")]
enum FlowField {
    None,
    RtsCts,
    XonXoff,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "LineEnding")]
enum EndingField {
    Cr,
    Lf,
    CrLf,
}

fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

impl Device {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_stored()?;
        if let Target::Telnet { host, port } = &self.target {
            forge_terminal::Terminal::validate_telnet(host, *port)?;
        }
        Ok(())
    }

    // Legacy v1 presets used the more permissive endpoint grammar. Allow
    // repair/delete without accepting them for new saves or connections.
    fn validate_stored(&self) -> Result<(), String> {
        profiles::validate_name(&self.name)?;
        self.extras.validate(&self.target)?;
        if let Some(group) = &self.group {
            profiles::validate_group(group)?;
        }
        match &self.target {
            Target::Serial(config) => config.validate(),
            Target::Telnet { host, port } => {
                if host.len() > 253 || host.starts_with('-') || host.trim() != host || *port == 0 {
                    return Err("请填写主机与 1–65535 之间的 Telnet 端口".into());
                }
                let (parsed, number) = connect::endpoint(&endpoint(host, *port))?;
                if parsed != *host || number != *port {
                    return Err("Telnet 主机不能包含账号、端口或其他参数".into());
                }
                Ok(())
            }
            // Availability is checked on launch, so a different computer
            // can still read and edit the rest of this library.
            Target::Shell(1..=4) => Ok(()),
            Target::Shell(_) => Err("请选择内置的本地 Shell".into()),
        }
    }

    pub fn badge(&self) -> String {
        match &self.target {
            Target::Serial(s) => format!("{} · {}", s.port, baud_label(s.baud)),
            Target::Telnet { port, .. } => format!("Telnet · {port}"),
            Target::Shell(id) => match id {
                1 => {
                    if cfg!(windows) {
                        "CMD"
                    } else {
                        "Shell"
                    }
                }
                2 => "PowerShell",
                3 => "Git Bash",
                4 => "WSL",
                _ => "Shell",
            }
            .into(),
        }
    }
    pub fn detail(&self) -> String {
        match &self.target {
            Target::Serial(s) => format!("{} · {} · {}", s.port, s.baud, s.protocol()),
            Target::Telnet { host, port } => format!("Telnet · {}", endpoint(host, *port)),
            Target::Shell(_) => self.badge(),
        }
    }
}

fn baud_label(baud: u32) -> String {
    // Never round two distinct rates to the same badge.
    if baud >= 1_000_000 && baud.is_multiple_of(100_000) {
        format!("{}M", baud as f64 / 1_000_000.)
    } else if baud >= 1000 && baud.is_multiple_of(100) {
        format!("{}k", baud as f64 / 1000.)
    } else {
        baud.to_string()
    }
}

fn decode(raw: Option<&[u8]>) -> Result<Vec<Device>, String> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let body = raw
        .strip_prefix(MAGIC)
        .and_then(|b| b.strip_suffix(b"\n"))
        .ok_or(INVALID)?;
    let items: Vec<Device> = serde_json::from_slice(body).map_err(|_| INVALID)?;
    let mut names = HashSet::new();
    if items.len() > MAX_ITEMS
        || items
            .iter()
            .any(|d| d.validate_stored().is_err() || !names.insert(d.name.to_lowercase()))
    {
        return Err(INVALID.into());
    }
    Ok(items)
}

#[derive(Default, Clone)]
pub(crate) struct Library {
    items: Vec<Device>,
    error: Option<String>,
    panel: panel::Panel,
}

impl Library {
    pub(crate) fn entries(&self) -> &[Device] {
        &self.items
    }
    pub fn load() -> Self {
        Self::from_result(layout::config_directory().and_then(|dir| Self::read_at(&dir)))
    }
    fn from_result(result: Result<Vec<Device>, String>) -> Self {
        let mut library = Self::default();
        match result {
            Ok(items) => library.install(items),
            Err(e) => library.error = Some(e),
        }
        library
    }
    fn read_at(dir: &Path) -> Result<Vec<Device>, String> {
        layout::check_config_path(dir)?;
        layout::inspect(dir, false, true)?;
        let bytes = layout::read_bytes(&dir.join(FILE)).map_err(|_| INVALID)?;
        decode(bytes.as_deref())
    }
    fn install(&mut self, items: Vec<Device>) {
        self.error = None;
        self.items = items;
        self.panel.refresh(&self.items);
    }
    pub fn save(&mut self, old: Option<&str>, device: Device) -> Result<(), String> {
        self.update(&layout::config_directory()?, old, Some(device))
    }
    pub fn remove(&mut self, expected: &Device) -> Result<(), String> {
        if !self.items.contains(expected) {
            return Err(STALE.into());
        }
        self.update(&layout::config_directory()?, Some(&expected.name), None)
    }

    fn update(
        &mut self,
        dir: &Path,
        old: Option<&str>,
        device: Option<Device>,
    ) -> Result<(), String> {
        if let Some(d) = &device {
            d.validate()?;
            if !d.extras.directory.is_empty() {
                layout::check_directory(Path::new(&d.extras.directory))
                    .map_err(|e| format!("启动目录不可用 · {e}"))?;
            }
        }
        let _guard = layout::lock(dir, true)?;
        let before = layout::read_bytes(&dir.join(FILE)).map_err(|_| INVALID)?;
        let mut items = decode(before.as_deref())?;
        // Merge unrelated changes under the stable lock. A reused name
        // cannot silently redirect an edit/delete to another connection.
        let index = if let Some(name) = old {
            let expected = self.items.iter().find(|d| d.name == name).ok_or(STALE)?;
            Some(items.iter().position(|d| d == expected).ok_or(STALE)?)
        } else {
            None
        };
        if let Some(d) = device {
            let key = d.name.to_lowercase();
            if items
                .iter()
                .enumerate()
                .any(|(i, other)| Some(i) != index && other.name.to_lowercase() == key)
            {
                return Err("已存在同名设备，请换个名称".into());
            }
            if let Some(i) = index {
                items[i] = d;
            } else {
                if items.len() >= MAX_ITEMS {
                    return Err("最多保存 512 个本地与设备会话".into());
                }
                items.push(d);
            }
        } else {
            items.remove(index.ok_or(STALE)?);
        }
        let mut encoded = MAGIC.to_vec();
        serde_json::to_writer(&mut encoded, &items).map_err(|e| e.to_string())?;
        encoded.push(b'\n');
        layout::commit(dir, FILE, before.as_deref(), &encoded)?;
        self.install(items);
        Ok(())
    }
}
