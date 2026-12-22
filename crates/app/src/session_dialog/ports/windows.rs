//! SetupAPI and DOS namespace discovery. No device is opened for I/O.
use super::{Device, decode, device};
use std::{
    io,
    mem::{size_of, size_of_val},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::{
        DICS_FLAG_GLOBAL, DIGCF_PRESENT, DIREG_DEV, GUID_DEVCLASS_PORTS, HDEVINFO, SP_DEVINFO_DATA,
        SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
        SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW, SetupDiOpenDevRegKey,
    },
    Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, INVALID_HANDLE_VALUE,
    },
    Storage::FileSystem::QueryDosDeviceW,
    System::Registry::{KEY_QUERY_VALUE, REG_SZ, RegCloseKey, RegQueryValueExW},
};

/// A single namespace listing also picks up virtual COM mappings absent
/// from SERIALCOMM. Do not probe COM0 through COM4096 individually.
pub(super) fn dos_names() -> io::Result<Vec<String>> {
    let mut buffer = vec![0_u16; 4096];
    loop {
        // SAFETY: null requests a multi-string, capacity is in UTF-16 units.
        let len = unsafe { QueryDosDeviceW(null(), buffer.as_mut_ptr(), buffer.len() as u32) };
        if len != 0 {
            return Ok(buffer[..len as usize]
                .split(|&c| c == 0)
                .filter(|name| (4..=7).contains(&name.len()))
                .filter_map(|name| String::from_utf16(name).ok())
                .collect());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || buffer.len() >= 1 << 20 {
            return Err(err);
        }
        buffer.resize(buffer.len() * 2, 0);
    }
}

struct Set(HDEVINFO);
impl Drop for Set {
    fn drop(&mut self) {
        // SAFETY: Set owns a valid device information set, never a COM handle.
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

impl Set {
    fn property(&self, info: &SP_DEVINFO_DATA, property: u32) -> Option<String> {
        let mut units = [0u16; 512];
        let mut kind = 0;
        let mut bytes = 0;
        // SAFETY: info belongs to this set. The aligned UTF-16 buffer is
        // writable for exactly the byte count provided.
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                self.0,
                info,
                property,
                &mut kind,
                units.as_mut_ptr().cast(),
                size_of_val(&units) as u32,
                &mut bytes,
            )
        };
        if ok == 0 || kind != REG_SZ {
            return None;
        }
        decode(&units, bytes)
    }

    fn port_name(&self, info: &SP_DEVINFO_DATA) -> Option<String> {
        // SAFETY: info belongs to this set and we request only query permission.
        let key = unsafe {
            SetupDiOpenDevRegKey(
                self.0,
                info,
                DICS_FLAG_GLOBAL,
                0,
                DIREG_DEV,
                KEY_QUERY_VALUE,
            )
        };
        if key == INVALID_HANDLE_VALUE || key.is_null() {
            return None;
        }
        let mut units = [0u16; 64];
        let mut bytes = size_of_val(&units) as u32;
        let mut kind = 0;
        // SAFETY: valid query handle, NUL-terminated value name, bounded output.
        // Close the registry key exactly once, including on query errors.
        let result = unsafe {
            let result = RegQueryValueExW(
                key,
                windows_sys::w!("PortName"),
                null(),
                &mut kind,
                units.as_mut_ptr().cast(),
                &mut bytes,
            );
            RegCloseKey(key);
            result
        };
        if result != ERROR_SUCCESS || kind != REG_SZ {
            return None;
        }
        decode(&units, bytes)
    }
}

pub(super) fn devices(present_only: bool) -> io::Result<Vec<Device>> {
    let flags = if present_only { DIGCF_PRESENT } else { 0 };
    // SAFETY: class GUID is valid, no enumerator, parent or callbacks.
    let raw = unsafe { SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, null(), null_mut(), flags) };
    if raw == -1 {
        return Err(io::Error::last_os_error());
    }
    let set = Set(raw);
    let mut records = Vec::new();
    for index in 0.. {
        let mut info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: output is initialized with the exact size required by SetupAPI.
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut info) } == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_NO_MORE_ITEMS as i32) && records.is_empty() {
                return Err(err);
            }
            break;
        }
        let port = set.port_name(&info);
        let label = set
            .property(&info, SPDRP_FRIENDLYNAME)
            .or_else(|| set.property(&info, SPDRP_DEVICEDESC));
        if let Some(entry) = device(port.as_deref(), label.as_deref()) {
            records.push(entry);
        }
    }
    Ok(records)
}
