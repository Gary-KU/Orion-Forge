//! Read-only port discovery. Only serial2 can supply selectable names.
//! SetupAPI metadata is an optional display hint, never a connection target.
use forge_terminal::Terminal;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Port {
    pub name: String,
    pub description: Option<String>,
}

pub(super) fn discover() -> Result<Vec<Port>, String> {
    let names = Terminal::serial_ports().map_err(|e| format!("无法枚举串口，请手动输入 · {e}"))?;
    #[cfg(windows)]
    {
        let labels = if names.is_empty() {
            Vec::new()
        } else {
            windows::read_labels()
        };
        Ok(decorate(names, labels))
    }
    #[cfg(not(windows))]
    Ok(names
        .into_iter()
        .map(|name| Port {
            name,
            description: None,
        })
        .collect())
}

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
fn friendly(label: &str) -> Option<(String, String)> {
    if label.len() > 1024 || !forge_remote::toolchain::printable(label) {
        return None;
    }
    let trimmed = label.trim();
    let (description, port) = trimmed
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once('('))
        .or_else(|| trimmed.strip_suffix('）')?.rsplit_once('（'))?;
    let description = description.trim();
    let port = port.trim().to_ascii_uppercase();
    let number = port.strip_prefix("COM")?;
    if description.is_empty()
        || description.chars().count() > 128
        || number.starts_with('0')
        || !number.bytes().all(|b| b.is_ascii_digit())
        || !(1..=4096).contains(&number.parse::<u16>().ok()?)
    {
        return None;
    }
    Some((port, description.to_owned()))
}

#[cfg(any(windows, test))]
fn decorate(names: Vec<String>, labels: Vec<String>) -> Vec<Port> {
    let mut descriptions = std::collections::HashMap::new();
    for (name, text) in labels.iter().filter_map(|s| friendly(s)) {
        // Re-enumeration may expose duplicate metadata for a moment. Show
        // only the port when the two devices disagree about its label.
        descriptions
            .entry(name)
            .and_modify(|v: &mut Option<String>| {
                if v.as_ref() != Some(&text) {
                    *v = None;
                }
            })
            .or_insert(Some(text));
    }
    names
        .into_iter()
        .map(|name| Port {
            description: descriptions.remove(&name).flatten(),
            name,
        })
        .collect()
}

#[cfg(windows)]
mod windows {
    use std::{
        mem::{size_of, size_of_val},
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_PRESENT, GUID_DEVCLASS_PORTS, HDEVINFO, SP_DEVINFO_DATA, SPDRP_FRIENDLYNAME,
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceRegistryPropertyW,
    };

    struct Set(HDEVINFO);
    impl Drop for Set {
        fn drop(&mut self) {
            // SAFETY: Set owns a valid device information set, never a COM handle.
            unsafe {
                SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }

    pub(super) fn read_labels() -> Vec<String> {
        let mut labels = Vec::new();
        // SAFETY: class GUID is valid, no enumerator, parent or callbacks.
        let raw = unsafe {
            SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, null(), null_mut(), DIGCF_PRESENT)
        };
        if raw == -1 {
            return labels;
        }
        let set = Set(raw);
        for index in 0..4096 {
            let mut info = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            // SAFETY: output is sized and initialized as required by SetupAPI.
            if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut info) } == 0 {
                break;
            }
            let mut units = [0u16; 512];
            let mut kind = 0;
            let mut bytes = 0;
            // SAFETY: the device belongs to this set. The aligned UTF-16
            // buffer is writable for exactly the byte count provided.
            let ok = unsafe {
                SetupDiGetDeviceRegistryPropertyW(
                    set.0,
                    &info,
                    SPDRP_FRIENDLYNAME,
                    &mut kind,
                    units.as_mut_ptr().cast(),
                    size_of_val(&units) as u32,
                    &mut bytes,
                )
            };
            const REG_SZ: u32 = 1;
            if ok != 0
                && kind == REG_SZ
                && let Some(s) = super::decode(&units, bytes)
            {
                labels.push(s);
            }
        }
        labels
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, decorate, friendly};
    #[test]
    fn labels_are_optional_and_never_change_the_selectable_port_list() {
        let names = ["COM7", "COM9", "COM11", "COM25"]
            .map(String::from)
            .to_vec();
        let labels = [
            "USB-SERIAL CH340 (COM7)",
            "开发板串口（com9）",
            "stale (COM11)",
            "new (COM11)",
            "only-in-setupapi (COM1)",
        ]
        .map(String::from)
        .to_vec();
        let shown = decorate(names.clone(), labels);
        assert_eq!(
            shown.iter().map(|p| &p.name).collect::<Vec<_>>(),
            names.iter().collect::<Vec<_>>()
        );
        assert_eq!(shown[0].description.as_deref(), Some("USB-SERIAL CH340"));
        assert_eq!(shown[1].description.as_deref(), Some("开发板串口"));
        assert!(shown[2].description.is_none() && shown[3].description.is_none());
        assert!(
            decorate(names, vec![])
                .iter()
                .all(|p| p.description.is_none())
        );
    }

    #[test]
    fn malformed_misleading_and_truncated_properties_are_ignored() {
        for bad in [
            "(COM3)",
            "USB (COM0)",
            "USB (COM007)",
            "USB (COM4097)",
            "USB (LPT1)",
            "bad\nlabel (COM3)",
            "bad\u{202e}label (COM7)",
            "USB (COM7) suffix",
            "USB (COM+3)",
        ] {
            assert!(friendly(bad).is_none(), "{bad}");
        }
        assert_eq!(decode(&[65, 0, 33], 4).as_deref(), Some("A"));
        for bytes in [0, 1, 2, 3, 6] {
            assert!(decode(&[65, 0], bytes).is_none());
        }
        assert!(decode(&[0xd800, 0], 4).is_none());
        assert!(decode(&[65, 0, 66, 0], 8).is_none());
    }
}
