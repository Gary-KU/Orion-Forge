//! Cached, display-only identifiers for the strip and open-session list.
use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Marks {
    pub rows: Vec<Mark>,
    hosts: HashMap<String, Vec<usize>>,
}

pub(super) struct Mark {
    pub glyph: &'static str,
    pub serial: Option<Box<Port>>,
}

pub(super) struct Port {
    pub name: SharedString,
    pub side: SharedString,
    full: SharedString,
    compact: Option<SharedString>,
    pub protocol: SharedString,
    pub baud: SharedString,
    baud_num: u32,
    data_bits: u8,
    parity: forge_terminal::Parity,
    stop_bits: forge_terminal::StopBits,
}

impl Port {
    // Do not let supplemental parameters crowd out the device name.
    pub fn detail(&self, remaining: f32) -> Option<&SharedString> {
        if remaining >= 80. {
            Some(&self.full)
        } else if remaining >= 48. {
            Some(self.compact.as_ref().unwrap_or(&self.protocol))
        } else if remaining >= 25. {
            Some(&self.protocol)
        } else {
            None
        }
    }

    pub fn matches_config(&self, config: &forge_terminal::SerialConfig) -> bool {
        self.baud_num == config.baud
            && self.data_bits == config.data_bits
            && self.parity == config.parity
            && self.stop_bits == config.stop_bits
            && self.name.as_ref() == config.port
    }

    /// Replace a stale creation-time baud suffix in a cached tab caption while
    /// preserving custom aliases and keeping the title free of tooltip hints.
    pub fn live_title(&self, cached: &SharedString) -> SharedString {
        let text = cached.as_ref();
        if let Some(rest) = text.strip_prefix(self.name.as_ref())
            && let Some(sep) = rest.chars().next()
            && (sep == ':' || sep == ' ')
        {
            let tail = &rest[sep.len_utf8()..];
            if !tail.is_empty()
                && tail.bytes().all(|b| b.is_ascii_digit())
                && tail != self.baud.as_ref()
            {
                return format!("{}{sep}{}", self.name, self.baud).into();
            }
        }
        cached.clone()
    }

    pub fn tooltip(&self) -> String {
        format_serial_tooltip(&self.name, self.baud_num, &self.protocol)
    }
}

fn baud_platform_hint(baud: u32) -> Option<&'static str> {
    match baud {
        921_600 => Some("MTK"),
        1_500_000 => Some("RK"),
        _ => None,
    }
}

pub(super) fn format_serial_tooltip(port: &str, baud: u32, protocol: &str) -> String {
    match baud_platform_hint(baud) {
        Some(hint) => format!("串口 {port}  ·  {baud} ({hint})  ·  {protocol}"),
        None => format!("串口 {port}  ·  {baud}  ·  {protocol}"),
    }
}

pub(super) fn serial_tooltip_from_config(config: &forge_terminal::SerialConfig) -> String {
    format_serial_tooltip(&config.port, config.baud, &config.protocol())
}

impl Marks {
    pub fn refresh(&mut self, tabs: &[Tab]) {
        self.rows.clear();
        self.hosts.clear();
        for (index, tab) in tabs.iter().enumerate() {
            // Match the OpenSSH destination, never the visible alias or a PTY title.
            if let Some(desk) = tab.desk() {
                self.hosts.entry(desk.host.clone()).or_default().push(index);
            }
            let glyph = match &tab.content {
                Content::Code(_) => {
                    let path = labels::identity(tab).2;
                    file_glyph(if path.is_empty() { &tab.name } else { path })
                }
                Content::Graph(_) => "git",
                Content::Shell(shell) => {
                    if let Some(config) = shell.term.serial_config() {
                        self.rows.push(Mark::serial(config));
                        continue;
                    } else {
                        "terminal"
                    }
                }
            };
            self.rows.push(Mark {
                glyph,
                serial: None,
            });
        }
    }

    /// Refresh cached serial metadata whenever the live port configuration
    /// diverges from creation time (e.g. mid-session baud rate changes).
    pub fn sync_serial(&mut self, tabs: &[Tab]) {
        for (tab, row) in tabs.iter().zip(&mut self.rows) {
            let Content::Shell(shell) = &tab.content else {
                continue;
            };
            let Some(config) = shell.term.serial_config() else {
                continue;
            };
            if row
                .serial
                .as_ref()
                .is_some_and(|port| port.matches_config(&config))
            {
                continue;
            }
            *row = Mark::serial(config);
        }
    }
}

impl Workspace {
    /// A running SSH tab may still be waiting for authentication. The dot
    /// makes no statement about network reachability or authentication.
    pub(crate) fn ssh_tab_open(&self, destination: &str) -> bool {
        self.paint
            .tab_names
            .marks
            .hosts
            .get(destination)
            .is_some_and(|ids| {
                ids.iter().any(|&i| {
                    matches!(self.tabs.get(i).map(|t| &t.content),
                    Some(Content::Shell(sh)) if !sh.term.exited()
                        && sh.desk.as_ref().is_some_and(|d| d.host == destination))
                })
            })
    }
}

impl Mark {
    fn serial(config: forge_terminal::SerialConfig) -> Self {
        let protocol = config.protocol();
        let baud_num = config.baud;
        let data_bits = config.data_bits;
        let parity = config.parity;
        let stop_bits = config.stop_bits;
        Self {
            glyph: "plug",
            serial: Some(Box::new(Port {
                full: format!("{baud_num}  {protocol}").into(),
                compact: (baud_num == 1_500_000).then(|| format!("1.5M  {protocol}").into()),
                side: format!("串口  {}", config.port).into(),
                protocol: protocol.into(),
                baud: baud_num.to_string().into(),
                name: config.port.into(),
                baud_num,
                data_bits,
                parity,
                stop_bits,
            })),
        }
    }

    pub fn color(&self, p: Palette) -> u32 {
        match self.glyph {
            "lang-c" | "lang-h" | "lang-css" => p.info,
            _ => p.secondary,
        }
    }
}

fn file_glyph(path: &str) -> &'static str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if [
        "Makefile",
        "GNUmakefile",
        "Kconfig",
        "Kbuild",
        "CMakeLists.txt",
    ]
    .iter()
    .any(|n| name.eq_ignore_ascii_case(n))
    {
        return "gear";
    }
    let Some((_, ext)) = name.rsplit_once('.') else {
        return "file";
    };
    match ext.to_ascii_lowercase().as_str() {
        "c" | "cc" | "cpp" | "cxx" => "lang-c",
        "h" | "hh" | "hpp" | "hxx" => "lang-h",
        "css" | "scss" | "less" => "lang-css",
        "rs" => "lang-rs",
        "dts" | "dtsi" | "xml" | "html" => "brackets",
        "mk" | "cmake" | "toml" | "config" => "gear",
        "sh" | "bash" | "cmd" | "bat" | "ps1" => "terminal",
        "js" | "ts" | "tsx" | "json" | "py" | "java" => "code",
        _ => "file",
    }
}

#[cfg(test)]
mod tests {
    use super::{Mark, file_glyph};
    use gpui::AssetSource;

    #[test]
    fn serial_caption_reads_real_parameters_without_device_access() {
        let mark = Mark::serial(forge_terminal::SerialConfig {
            port: "COM5".into(),
            baud: 1_500_000,
            ..Default::default()
        });
        assert_eq!(mark.glyph, "plug");
        let serial = mark.serial.unwrap();
        assert_eq!(serial.name.as_ref(), "COM5");
        assert_eq!(serial.protocol.as_ref(), "8N1");
        assert_eq!(serial.baud.as_ref(), "1500000");
        assert_eq!(serial.detail(84.).unwrap().as_ref(), "1500000  8N1");
        assert_eq!(serial.detail(50.).unwrap().as_ref(), "1.5M  8N1");
        assert_eq!(serial.detail(30.).unwrap().as_ref(), "8N1");
        assert!(serial.detail(20.).is_none());
    }

    #[test]
    fn serial_tooltip_and_live_title_track_platform_hints_and_baud_changes() {
        let mark = Mark::serial(forge_terminal::SerialConfig {
            port: "COM7".into(),
            baud: 921_600,
            ..Default::default()
        });
        let port = mark.serial.unwrap();
        assert_eq!(port.tooltip(), "串口 COM7  ·  921600 (MTK)  ·  8N1");
        assert_eq!(port.live_title(&"COM7".into()).as_ref(), "COM7");
        assert_eq!(
            port.live_title(&"COM7:1000000".into()).as_ref(),
            "COM7:921600"
        );
        assert_eq!(
            port.live_title(&"COM7 1000000".into()).as_ref(),
            "COM7 921600"
        );
        assert_eq!(port.live_title(&"调试主板".into()).as_ref(), "调试主板");
        assert!(port.matches_config(&forge_terminal::SerialConfig {
            port: "COM7".into(),
            baud: 921_600,
            ..Default::default()
        }));
        assert!(!port.matches_config(&forge_terminal::SerialConfig {
            port: "COM7".into(),
            baud: 1_000_000,
            ..Default::default()
        }));

        let rk = Mark::serial(forge_terminal::SerialConfig {
            port: "COM7".into(),
            baud: 1_500_000,
            ..Default::default()
        });
        assert_eq!(
            rk.serial.unwrap().tooltip(),
            "串口 COM7  ·  1500000 (RK)  ·  8N1"
        );

        let plain = Mark::serial(forge_terminal::SerialConfig {
            port: "COM7".into(),
            baud: 1_000_000,
            ..Default::default()
        });
        assert_eq!(
            plain.serial.unwrap().tooltip(),
            "串口 COM7  ·  1000000  ·  8N1"
        );
    }

    #[test]
    fn file_marks_use_the_basename_and_registered_svg_assets() {
        for (path, glyph) in [
            ("./kernel/drivers/pwm.c", "lang-c"),
            (r"C:\src\pwm.H", "lang-h"),
            ("test.cc", "lang-c"),
            ("kernel/Makefile", "gear"),
            ("Kconfig", "gear"),
            ("soc/rk3566.dtsi", "brackets"),
            ("telemetry.rs", "lang-rs"),
            ("dashboard.css", "lang-css"),
            ("x.c/笔记", "file"),
            ("main.C.old", "file"),
            ("build.sh", "terminal"),
        ] {
            assert_eq!(file_glyph(path), glyph);
            assert!(crate::icons::Assets.load(glyph).unwrap().is_some());
        }
    }
}
