//! Windows recovery files are bound to the current Windows user. There is
//! deliberately no cleartext fallback if DPAPI or the profile is unavailable.
#[cfg(windows)]
pub(super) fn transform(input: Vec<u8>, seal: bool) -> Result<Vec<u8>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let source = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().map_err(|_| "草稿过大")?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input is borrowed throughout the synchronous call. DPAPI
    // returns a LocalAlloc-owned byte buffer only on success.
    let ok = unsafe {
        if seal {
            CryptProtectData(
                &source,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return Err("Windows 用户保护服务不可用或草稿不属于当前账户".into());
    }
    // SAFETY: cbData bytes are owned by this call and copied before LocalFree.
    let result = unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        bytes
    };
    Ok(result)
}

#[cfg(unix)]
pub(super) fn transform(input: Vec<u8>, _: bool) -> Result<Vec<u8>, String> {
    // Access is restricted by the verified owner, 0700 directory and 0600 file.
    Ok(input)
}
