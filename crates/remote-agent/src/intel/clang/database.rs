//! Read a bounded window of compile_commands.json at a time. Never hand
//! clangd the original database. Rebuild one argument vector from data.
use super::{Failure, absolute, canonical};
use std::{fs::File, path::Path, time::Duration};

const MAX_DB: u64 = 2 * 1024 * 1024 * 1024;
const SCOPED_DB_THRESHOLD: u64 = 64 * 1024 * 1024;
const MAX_ENTRY: usize = 256 * 1024;
const MAX_INDEX_ENTRIES: usize = 60_000;
const MAX_SCOPED_ENTRIES: usize = 2_500;
const INDEX_BUILD_BUDGET: Duration = Duration::from_secs(8);
const SCOPED_BUILD_BUDGET: Duration = Duration::from_secs(12);
const DATABASE: &str = "compile_commands.json";
const SOONG_DATABASES: &[&str] = &[
    "out/soong/development/ide/compdb/compile_commands.json",
    "out_sys/soong/development/ide/compdb/compile_commands.json",
    "out_vnd/soong/development/ide/compdb/compile_commands.json",
    "out_hal/soong/development/ide/compdb/compile_commands.json",
    "out_krn/soong/development/ide/compdb/compile_commands.json",
];
const MAX_BUILD_FILE_BYTES: u64 = 128 * 1024;
const SYNTH_MAX_FILES: usize = 256;
const SYNTH_MAX_DIRS: usize = 128;
const SYNTH_MAX_DEPTH: usize = 5;
const SYNTH_BUDGET: Duration = Duration::from_millis(400);
const AOSP_COMMON_INCLUDES: &[&str] = &[
    "system/core/include",
    "system/core/libutils/include",
    "system/core/libcutils/include",
    "system/core/libsystem/include",
    "system/logging/liblog/include",
    "system/logging/liblog/include_vndk",
    "system/libbase/include",
    "system/libhidl/base/include",
    "system/libhidl/transport/include",
    "system/libhwbinder/include",
    "system/libfmq/include",
    "system/libfmq/base",
    "system/media/audio/include",
    "frameworks/native/include",
    "frameworks/native/libs/binder/include",
    "frameworks/native/libs/binder/ndk/include_cpp",
    "frameworks/native/libs/binder/ndk/include_ndk",
    "frameworks/native/libs/binder/ndk/include_platform",
    "frameworks/native/libs/utils/include",
    "frameworks/base/include",
    "hardware/libhardware/include",
    "hardware/libhardware/modules/include",
    "hardware/libhardware_legacy/include",
    "hardware/interfaces",
    "bionic/libc/include",
    "bionic/libc/kernel/uapi",
    "bionic/libc/kernel/android/uapi",
    "external/libcxx/include",
];
const INCLUDE_SCAN_MAX_BYTES: u64 = 64 * 1024;
const INCLUDE_SCAN_MAX_HEADERS: usize = 64;
const INCLUDE_SCAN_BUDGET: Duration = Duration::from_millis(80);
const INCLUDE_SCAN_MAX_DIRS: usize = 160;
const INCLUDE_SCAN_MAX_ENTRIES_PER_DIR: usize = 128;
const MAX_DIAG_BYTES: usize = 600;
const SCAN_MAX_DIRS: usize = 400;
const SCAN_MAX_DEPTH: usize = 8;
const SCAN_BUDGET: Duration = Duration::from_millis(200);


mod discover;
mod flags;
mod prune;
mod synthesize;
#[cfg(test)]
mod tests;

pub(in crate::intel) use discover::{arguments, detect_aosp_base, diagnose, path};
pub(in crate::intel) use prune::{auto_scope, module_scope, write_sanitized_db_scoped};
#[cfg(test)]
pub(in crate::intel) use prune::write_sanitized_db;
pub(in crate::intel) use synthesize::{synthesize_arguments, write_synthetic_db};

use flags::*;

pub(super) fn prepare(root: &Path, file: &Path, lang: &str) -> Result<tempfile::TempDir, Failure> {
    let args = arguments(root, file, lang, &|| false)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("forge-clangd-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir().map_err(|_| Failure::Unavailable)?;
    let record = serde_json::json!([{"directory":root, "file":file, "arguments":args}]);
    let output = File::create_new(dir.path().join(DATABASE)).map_err(|_| Failure::Unavailable)?;
    serde_json::to_writer(output, &record).map_err(|_| Failure::Unavailable)?;
    Ok(dir)
}
