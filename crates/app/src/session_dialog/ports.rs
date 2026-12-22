//! Read-only discovery. Live Windows COM names win over disconnected records.
//! The caller explicitly selects a name and connects in a separate operation.
use forge_terminal::Terminal;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Port {
    pub name: String,
    pub description: Option<String>,
    /// Detected now. Enumeration never opens the port or probes exclusive access.
    pub present: bool,
}

pub(super) fn discover() -> Result<Vec<Port>, String> {
    let names = Terminal::serial_ports();
    #[cfg(windows)]
    return merge(
        names,
        windows::dos_names(),
        windows::devices(true),
        windows::devices(false),
    );
    #[cfg(not(windows))]
    Ok(names
        .map_err(|e| format!("无法枚举串口，请手动输入 · {e}"))?
        .into_iter()
        .map(|name| Port {
            name,
            description: None,
            present: true,
        })
        .collect())
}

#[cfg(windows)]
mod windows;

#[cfg(any(windows, test))]
use forge_terminal::SerialConfig;

#[cfg(any(windows, test))]
fn decode(buffer: &[u16], bytes: u32) -> Option<String> {
    if !bytes.is_multiple_of(2) {
        return None;
    }
    let units = buffer.get(..bytes as usize / 2)?.strip_suffix(&[0])?;
    if units.is_empty() || units.contains(&0) {
        return None;
    }
    String::from_utf16(units).ok()
}

#[cfg(any(windows, test))]
fn friendly(label: &str) -> Option<(u16, &str)> {
    let trimmed = label.trim();
    let (description, port) = trimmed
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once('('))
        .or_else(|| trimmed.strip_suffix('）')?.rsplit_once('（'))?;
    let description = description.trim();
    if description.is_empty() || description.chars().count() > 128 {
        return None;
    }
    Some((SerialConfig::com_number(port.trim())?, description))
}

#[cfg(any(windows, test))]
type Device = (u16, Option<String>);

#[cfg(any(windows, test))]
fn device(port_name: Option<&str>, label: Option<&str>) -> Option<Device> {
    let label = label.filter(|s| s.len() <= 1024 && forge_remote::toolchain::printable(s));
    let suffix = label.and_then(friendly);
    // Some drivers omit PortName. Never let a conflicting title redirect an
    // explicit registry value (in particular LPT ports or malformed COM names).
    let number = match port_name {
        Some(raw) => SerialConfig::com_number(raw)?,
        None => suffix?.0,
    };
    let description = match suffix {
        Some((id, text)) => (id == number).then_some(text),
        None => label
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= 128),
    };
    Some((number, description.map(str::to_owned)))
}

#[cfg(any(windows, test))]
fn merge(
    serial: std::io::Result<Vec<String>>,
    dos: std::io::Result<Vec<String>>,
    present: std::io::Result<Vec<Device>>,
    installed: std::io::Result<Vec<Device>>,
) -> Result<Vec<Port>, String> {
    use std::collections::BTreeMap;
    if serial.is_err() && dos.is_err() && present.is_err() {
        return Err("Windows 无法枚举当前串口，请刷新或手动输入".into());
    }
    let by_number = |devices: Vec<Device>| {
        let mut map = BTreeMap::new();
        for (id, description) in devices {
            // During re-enumeration two drivers can claim a number. Hide
            // conflicting labels instead of presenting the wrong hardware.
            map.entry(id)
                .and_modify(|old| {
                    if *old != description {
                        *old = None;
                    }
                })
                .or_insert(description);
        }
        map
    };
    let mut live = by_number(present.unwrap_or_default());
    for name in serial
        .unwrap_or_default()
        .into_iter()
        .chain(dos.unwrap_or_default())
    {
        if let Some(id) = SerialConfig::com_number(&name) {
            live.entry(id).or_default();
        }
    }
    let mut remembered = by_number(installed.unwrap_or_default());
    remembered.retain(|id, _| !live.contains_key(id));
    let mut ports = Vec::with_capacity(live.len() + remembered.len());
    for (present, devices) in [(true, live), (false, remembered)] {
        ports.extend(devices.into_iter().map(|(id, description)| Port {
            name: format!("COM{id}"),
            description,
            present,
        }));
    }
    Ok(ports)
}

#[cfg(test)]
mod tests {
    use super::{decode, device, merge};

    #[test]
    fn live_sources_merge_and_never_inherit_stale_names() {
        let names = ["COM10", "com2", "COM2", "COM01", "LPT1"].map(String::from);
        let dos = ["COM0", "COM2", "COM4096", "COM4097", "COM1:"].map(String::from);
        let present = vec![
            device(None, Some("USB-SERIAL CH340 (COM7)")).unwrap(),
            device(Some("COM2"), Some("开发板串口（com2）")).unwrap(),
            device(Some("COM9"), Some("UART")).unwrap(),
            device(Some("COM9"), Some("Other")).unwrap(),
        ];
        let installed = vec![
            device(Some("COM2"), Some("previous board")).unwrap(),
            device(None, Some("USB (COM3)")).unwrap(),
            device(Some("COM10"), Some("disconnected")).unwrap(),
            device(Some("COM1"), None).unwrap(),
        ];
        let shown = merge(Ok(names.into()), Ok(dos.into()), Ok(present), Ok(installed)).unwrap();
        assert_eq!(
            shown
                .iter()
                .map(|p| (p.name.as_str(), p.present))
                .collect::<Vec<_>>(),
            [
                ("COM0", true),
                ("COM2", true),
                ("COM7", true),
                ("COM9", true),
                ("COM10", true),
                ("COM4096", true),
                ("COM1", false),
                ("COM3", false)
            ]
        );
        assert_eq!(shown[1].description.as_deref(), Some("开发板串口"));
        assert_eq!(shown[2].description.as_deref(), Some("USB-SERIAL CH340"));
        assert!(shown[3].description.is_none() && shown[4].description.is_none());
    }

    #[test]
    fn disconnected_ports_remain_selectable_and_source_failures_are_isolated() {
        let unavailable = || std::io::Error::other("unavailable");
        let ports = merge(Ok(vec![]), Ok(vec![]), Ok(vec![]), Ok(vec![(5, None)])).unwrap();
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].name, "COM5");
        assert!(!ports[0].present);
        let ports = merge(
            Err(unavailable()),
            Err(unavailable()),
            Ok(vec![(8, None)]),
            Err(unavailable()),
        )
        .unwrap();
        assert_eq!(ports[0].name, "COM8");
        assert!(ports[0].present);
        assert!(
            merge(
                Err(unavailable()),
                Err(unavailable()),
                Err(unavailable()),
                Ok(vec![])
            )
            .is_err()
        );
    }

    #[test]
    fn malformed_misleading_and_truncated_properties_are_ignored() {
        for bad in [
            "(COM3)",
            "USB (COM007)",
            "USB (COM4097)",
            "USB (LPT1)",
            "bad\nlabel (COM3)",
            "bad\u{202e}label (COM7)",
            "USB (COM7) suffix",
            "USB (COM+3)",
        ] {
            assert!(device(None, Some(bad)).is_none(), "{bad}");
        }
        assert_eq!(
            device(None, Some("UART (COM0)")),
            Some((0, Some("UART".into())))
        );
        assert!(device(Some("LPT1"), Some("printer (COM3)")).is_none());
        assert_eq!(device(Some("COM2"), Some("bad (COM3)")), Some((2, None)));
        assert_eq!(decode(&[65, 0, 33], 4).as_deref(), Some("A"));
        for bytes in [0, 1, 2, 3, 6] {
            assert!(decode(&[65, 0], bytes).is_none());
        }
        assert!(decode(&[0xd800, 0], 4).is_none());
        assert!(decode(&[65, 0, 66, 0], 8).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn enumerate_local_windows_ports() {
        let ports = super::discover().expect("read-only Windows COM enumeration failed");
        eprintln!("Windows COM ports (no device opened): {ports:?}");
        let mut ids = std::collections::HashSet::new();
        for port in &ports {
            assert!(super::SerialConfig::com_number(&port.name).is_some());
            assert!(ids.insert(port.name.as_str()));
        }
    }
}
