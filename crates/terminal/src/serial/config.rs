use super::{POLL, SerialPort, Settings, io};
use serial2::CharSize;
use std::{borrow::Cow, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parity {
    None,
    Odd,
    Even,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopBits {
    One,
    Two,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowControl {
    None,
    RtsCts,
    XonXoff,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Cr,
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::Cr => b"\r",
            Self::Lf => b"\n",
            Self::CrLf => b"\r\n",
        }
    }

    // A logical newline may be CR, LF or CRLF. Check the expanded length
    // before allocating so a packet cannot exceed the existing input budget.
    pub(crate) fn encode(self, raw: &[u8]) -> Option<Cow<'_, [u8]>> {
        use crate::MAX_INPUT;
        if raw.len() > MAX_INPUT {
            return None;
        }
        let Some(first) = raw.iter().position(|b| matches!(b, b'\r' | b'\n')) else {
            return Some(Cow::Borrowed(raw));
        };
        if raw.len() == 1 {
            return Some(Cow::Borrowed(self.bytes()));
        }
        let mut bytes = Vec::with_capacity(raw.len());
        bytes.extend_from_slice(&raw[..first]);
        let mut cr = false;
        for &b in &raw[first..] {
            if b == b'\r' || (b == b'\n' && !cr) {
                if bytes.len() + self.bytes().len() > MAX_INPUT {
                    return None;
                }
                bytes.extend_from_slice(self.bytes());
            } else if b != b'\n' {
                if bytes.len() == MAX_INPUT {
                    return None;
                }
                bytes.push(b);
            }
            cr = b == b'\r';
        }
        Some(Cow::Owned(bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BaudPreset {
    pub baud: u32,
    pub tag: Option<&'static str>,
}

pub const SERIAL_BAUD_PRESETS: &[BaudPreset] = &[
    BaudPreset { baud: 9_600, tag: None },
    BaudPreset { baud: 115_200, tag: None },
    BaudPreset { baud: 460_800, tag: None },
    BaudPreset { baud: 921_600, tag: Some("MTK") },
    BaudPreset { baud: 1_000_000, tag: None },
    BaudPreset { baud: 1_500_000, tag: Some("RK") },
    BaudPreset { baud: 2_000_000, tag: None },
    BaudPreset { baud: 3_000_000, tag: None },
];

pub fn validate_baud(baud: u32) -> Result<(), String> {
    if !(50..=12_000_000).contains(&baud) {
        return Err("波特率范围为 50 至 12000000，实际支持值取决于串口驱动".into());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialConfig {
    pub port: String,
    pub baud: u32,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: StopBits,
    pub flow_control: FlowControl,
    pub dtr: bool,
    pub rts: bool,
    pub auto_reconnect: bool,
    pub local_echo: bool,
    pub line_ending: LineEnding,
}

impl Default for SerialConfig {
    fn default() -> Self {
        Self {
            port: String::new(),
            baud: 115_200,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: StopBits::One,
            flow_control: FlowControl::None,
            dtr: false,
            rts: false,
            auto_reconnect: true,
            local_echo: false,
            line_ending: LineEnding::Cr,
        }
    }
}

impl SerialConfig {
    pub fn validate(&self) -> Result<(), String> {
        #[cfg(windows)]
        if Self::com_number(&self.port).is_none() {
            return Err("请输入 COM0 至 COM4096 格式的串口名".into());
        }
        #[cfg(not(windows))]
        if !unix_port(&self.port) {
            return Err("请输入 /dev 下的本机串口设备名".into());
        }
        validate_baud(self.baud)?;
        if !(5..=8).contains(&self.data_bits) {
            return Err("数据位须为 5、6、7 或 8".into());
        }
        if self.flow_control == FlowControl::RtsCts && self.rts {
            return Err("硬件流控已接管 RTS，请关闭手动 RTS".into());
        }
        Ok(())
    }

    pub fn protocol(&self) -> String {
        let parity = match self.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
        };
        let stop = match self.stop_bits {
            StopBits::One => 1,
            StopBits::Two => 2,
        };
        format!("{}{parity}{stop}", self.data_bits)
    }
}

impl SerialConfig {
    /// Canonical Windows device names only, never raw paths or DOS aliases.
    pub fn com_number(port: &str) -> Option<u16> {
        let prefix = port.get(..3)?;
        let number = &port[3..];
        if !prefix.eq_ignore_ascii_case("COM")
            || (number.len() > 1 && number.starts_with('0'))
            || !number.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        number.parse().ok().filter(|n| (0..=4096).contains(n))
    }
}

#[cfg(any(windows, test))]
pub(super) fn sorted_ports<'a>(ports: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut numbers: Vec<_> = ports.filter_map(SerialConfig::com_number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers.into_iter().map(|n| format!("COM{n}")).collect()
}

#[cfg(any(not(windows), test))]
fn unix_port(path: &str) -> bool {
    let Some(name) = path.strip_prefix("/dev/") else {
        return false;
    };
    if name.len() > 255
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    {
        return false;
    }
    [
        "ttyUSB", "ttyACM", "ttyS", "ttyAMA", "ttyTHS", "ttyXRUSB", "ttyAP", "ttyGS", "ttyPS",
        "ttyFIQ", "ttyHS", "ttymxc", "ttyO", "rfcomm", "tnt", "cu.", "tty.", "cuaU", "cua", "ttyU",
    ]
    .into_iter()
    .any(|p| name.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

#[cfg(any(not(windows), test))]
pub(super) fn sorted_unix_ports<'a>(ports: impl Iterator<Item = &'a str>) -> Vec<String> {
    fn key(path: &str) -> (&str, u64, &str) {
        let prefix = path.trim_end_matches(|c: char| c.is_ascii_digit());
        (prefix, path[prefix.len()..].parse().unwrap_or(0), path)
    }
    let mut names: Vec<_> = ports.filter(|p| unix_port(p)).map(str::to_owned).collect();
    names.sort_unstable_by(|a, b| key(a).cmp(&key(b)));
    names.dedup();
    names
}

// serial2 0.2.41 uses RTS_CONTROL_TOGGLE for RtsCts on Windows. Select
// receive-buffer handshaking in the same DCB before the first SetCommState.
// Win32 DCB fields: fOutxCtsFlow at bit 2, fRtsControl at bits 12..=13.
#[cfg(windows)]
pub(super) fn windows_rts_cts(dcb: &mut serial2::os::windows::DCB) {
    const CTS_FLOW: u32 = 1 << 2;
    const RTS_MASK: u32 = 0b11 << 12;
    const RTS_CONTROL_HANDSHAKE: u32 = 2;
    dcb._bitfield = (dcb._bitfield & !RTS_MASK) | (RTS_CONTROL_HANDSHAKE << 12) | CTS_FLOW;
}

pub(super) fn configure(config: &SerialConfig) -> io::Result<(SerialPort, SerialPort)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if !std::fs::symlink_metadata(&config.port)?
            .file_type()
            .is_char_device()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    let bits = CharSize::try_from(config.data_bits).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut port = SerialPort::open(&config.port, |mut settings: Settings| {
        settings.set_raw();
        settings.set_baud_rate(config.baud)?;
        settings.set_char_size(bits);
        settings.set_parity(match config.parity {
            Parity::None => serial2::Parity::None,
            Parity::Odd => serial2::Parity::Odd,
            Parity::Even => serial2::Parity::Even,
        });
        settings.set_stop_bits(match config.stop_bits {
            StopBits::One => serial2::StopBits::One,
            StopBits::Two => serial2::StopBits::Two,
        });
        settings.set_flow_control(match config.flow_control {
            FlowControl::None => serial2::FlowControl::None,
            FlowControl::RtsCts => serial2::FlowControl::RtsCts,
            FlowControl::XonXoff => serial2::FlowControl::XonXoff,
        });
        #[cfg(windows)]
        if config.flow_control == FlowControl::RtsCts {
            windows_rts_cts(settings.as_raw_dbc_mut());
        }
        Ok(settings)
    })?;
    port.set_read_timeout(POLL)?;
    port.set_write_timeout(Duration::from_millis(500))?;
    // serial2 configures the Windows DCB with both lines disabled unless
    // RTS is owned by hardware flow control. Never pulse either on startup.
    if config.dtr || cfg!(unix) {
        set_line(port.set_dtr(config.dtr), config.dtr)?;
    }
    if config.flow_control != FlowControl::RtsCts && (config.rts || cfg!(unix)) {
        set_line(port.set_rts(config.rts), config.rts)?;
    }
    let writer = port.try_clone()?;
    Ok((port, writer))
}

fn set_line(result: io::Result<()>, _enabled: bool) -> io::Result<()> {
    // Linux USB console gadgets without modem pins may return ENOTTY.
    // A user-requested assertion must always be acknowledged by the driver.
    #[cfg(unix)]
    if !_enabled && result.as_ref().is_err_and(|e| e.raw_os_error() == Some(25)) {
        return Ok(());
    }
    result
}
