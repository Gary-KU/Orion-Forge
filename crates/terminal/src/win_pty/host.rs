//! Optional, pinned Microsoft.Windows.Console.ConPTY 1.24.261001001 x64.
//! A bare EXE always has a direct import from the system console API.
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
    ptr::null_mut,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HANDLE, HMODULE},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
    System::{
        Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole},
        LibraryLoader::{
            GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
            LoadLibraryExW,
        },
    },
};

type Create = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32;
type Resize = unsafe extern "system" fn(HPCON, COORD) -> i32;
type Release = unsafe extern "system" fn(HPCON) -> i32;
type Close = unsafe extern "system" fn(HPCON);

pub(super) struct Api {
    pub create: Create,
    pub resize: Resize,
    pub release: Option<Release>,
    pub close: Close,
}

pub(super) static SYSTEM: Api = Api {
    create: CreatePseudoConsole,
    resize: ResizePseudoConsole,
    release: None,
    close: ClosePseudoConsole,
};

const DLL: &str = "5afea6c9480e2c7dfd195376dd10996b0ae25cdc6f014e6247fd8aedc8c34852";
const HOST: &str = "6f8e68dec4e8e5e15a54ecc8afa127b0e62139edc004ffbb4892125ff01d5737";

// Deny writers and renames from digest verification through the lifetime of
// the console host. Reject reparse points even when their target is genuine.
fn pinned(path: &Path, expected: &str) -> Option<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || meta.len() > 4 * 1024 * 1024
    {
        return None;
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).ok()?;
    (format!("{:x}", hash.finalize()) == expected).then_some(file)
}

struct Bundle {
    api: Api,
    _pins: [File; 2],
}

fn load(dir: &Path) -> Option<Bundle> {
    if !cfg!(target_arch = "x86_64") || !dir.is_absolute() {
        return None;
    }
    let dll = dir.join("conpty.dll");
    let pins = [
        pinned(&dll, DLL)?,
        pinned(&dir.join("OpenConsole.exe"), HOST)?,
    ];
    let path: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: verified absolute path. Neither PATH nor the working directory
    // participates in resolving this DLL or its dependencies.
    let module = unsafe {
        LoadLibraryExW(
            path.as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return None;
    }
    match exports(module) {
        // The process-wide OnceLock owns this one library reference until
        // process exit. No console can outlive its code or the two file pins.
        Some(api) => Some(Bundle { api, _pins: pins }),
        None => {
            // SAFETY: no exported pointer escaped the failed lookup.
            unsafe {
                FreeLibrary(module);
            }
            None
        }
    }
}

fn exports(module: HMODULE) -> Option<Api> {
    // SAFETY: signatures and exported names from the pinned package's
    // inc/conpty.h. Never mix OS and app-local functions for the same HPCON.
    unsafe {
        Some(Api {
            create: std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(
                GetProcAddress(module, c"ConptyCreatePseudoConsole".as_ptr().cast())?,
            ),
            resize: std::mem::transmute::<unsafe extern "system" fn() -> isize, Resize>(
                GetProcAddress(module, c"ConptyResizePseudoConsole".as_ptr().cast())?,
            ),
            release: Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Release,
            >(GetProcAddress(
                module,
                c"ConptyReleasePseudoConsole".as_ptr().cast(),
            )?)),
            close: std::mem::transmute::<unsafe extern "system" fn() -> isize, Close>(
                GetProcAddress(module, c"ConptyClosePseudoConsole".as_ptr().cast())?,
            ),
        })
    }
}

pub(super) fn modern() -> Option<&'static Api> {
    static BUNDLE: OnceLock<Option<Bundle>> = OnceLock::new();
    BUNDLE
        .get_or_init(|| load(std::env::current_exe().ok()?.parent()?))
        .as_ref()
        .map(|bundle| &bundle.api)
}

// Normal VT input. Do not request cursor inheritance or Win32 input records.
#[cfg(not(test))]
pub(super) fn flags() -> u32 {
    0
}

#[cfg(test)]
thread_local! { static FLAGS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
pub(super) fn flags() -> u32 {
    FLAGS.get()
}

#[cfg(test)]
pub(super) fn bundled() -> bool {
    modern().is_some()
}

#[cfg(test)]
pub(super) fn with_test_flags<T>(value: u32, f: impl FnOnce() -> T) -> T {
    struct Reset(u32);
    impl Drop for Reset {
        fn drop(&mut self) {
            FLAGS.set(self.0);
        }
    }
    let _guard = Reset(FLAGS.replace(value));
    f()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_mismatched_and_relative_bundles_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(Path::new(".")).is_none());
        assert!(load(dir.path()).is_none());
        let dll = dir.path().join("conpty.dll");
        std::fs::write(&dll, b"not a DLL").unwrap();
        assert!(load(dir.path()).is_none());
        std::fs::write(dir.path().join("OpenConsole.exe"), b"wrong host").unwrap();
        assert!(load(dir.path()).is_none());
        assert!(pinned(&dll, DLL).is_none());
        assert!(pinned(&dir.path().join("OpenConsole.exe"), HOST).is_none());
        assert_eq!(flags(), 0);
    }
}
