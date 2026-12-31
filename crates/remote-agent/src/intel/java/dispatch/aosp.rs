//! Cross-layer AOSP system manager -> Service implementation and AIDL resolution.

use super::io::{push_symbol, read_safe_text};
use crate::index::{Matches, Provider};
use crate::intel::java::{aidl, fallback, imports, roots};
use std::path::{Path, PathBuf};

/// Well-known AOSP system manager/interface -> server implementation mappings
/// relative to `root`, checked when resolving `I<X>Manager` / `getService()` /
/// `mService` calls across `frameworks/base/core/java` -> `services/core/java`.
const AOSP_MANAGER_SERVICES: &[(&str, &str)] = &[
    (
        "ActivityManager",
        "frameworks/base/services/core/java/com/android/server/am/ActivityManagerService.java",
    ),
    (
        "ActivityTaskManager",
        "frameworks/base/services/core/java/com/android/server/wm/ActivityTaskManagerService.java",
    ),
    (
        "WindowManager",
        "frameworks/base/services/core/java/com/android/server/wm/WindowManagerService.java",
    ),
    (
        "PackageManager",
        "frameworks/base/services/core/java/com/android/server/pm/PackageManagerService.java",
    ),
    (
        "PowerManager",
        "frameworks/base/services/core/java/com/android/server/power/PowerManagerService.java",
    ),
    (
        "NotificationManager",
        "frameworks/base/services/core/java/com/android/server/notification/NotificationManagerService.java",
    ),
    (
        "AlarmManager",
        "frameworks/base/services/core/java/com/android/server/alarm/AlarmManagerService.java",
    ),
    (
        "AudioService",
        "frameworks/base/services/core/java/com/android/server/audio/AudioService.java",
    ),
    (
        "AudioManager",
        "frameworks/base/services/core/java/com/android/server/audio/AudioService.java",
    ),
    (
        "InputManager",
        "frameworks/base/services/core/java/com/android/server/input/InputManagerService.java",
    ),
    (
        "DisplayManager",
        "frameworks/base/services/core/java/com/android/server/display/DisplayManagerService.java",
    ),
    (
        "ConnectivityManager",
        "frameworks/base/services/core/java/com/android/server/ConnectivityService.java",
    ),
    (
        "WifiManager",
        "frameworks/base/services/core/java/com/android/server/wifi/WifiServiceImpl.java",
    ),
    (
        "LocationManager",
        "frameworks/base/services/core/java/com/android/server/location/LocationManagerService.java",
    ),
    (
        "BluetoothManager",
        "frameworks/base/services/core/java/com/android/server/bluetooth/BluetoothManagerService.java",
    ),
    (
        "StorageManager",
        "frameworks/base/services/core/java/com/android/server/StorageManagerService.java",
    ),
    (
        "StatusBarManager",
        "frameworks/base/services/core/java/com/android/server/statusbar/StatusBarManagerService.java",
    ),
    (
        "StatusBar",
        "frameworks/base/services/core/java/com/android/server/statusbar/StatusBarManagerService.java",
    ),
    (
        "MediaSessionManager",
        "frameworks/base/services/core/java/com/android/server/media/MediaSessionService.java",
    ),
    (
        "UsbManager",
        "frameworks/base/services/core/java/com/android/server/usb/UsbService.java",
    ),
    (
        "VibratorManager",
        "frameworks/base/services/core/java/com/android/server/vibrator/VibratorManagerService.java",
    ),
    (
        "BiometricService",
        "frameworks/base/services/core/java/com/android/server/biometrics/BiometricService.java",
    ),
    (
        "MountService",
        "frameworks/base/services/core/java/com/android/server/StorageManagerService.java",
    ),
    (
        "UserManager",
        "frameworks/base/services/core/java/com/android/server/pm/UserManagerService.java",
    ),
    (
        "DevicePolicyManager",
        "frameworks/base/services/core/java/com/android/server/devicepolicy/DevicePolicyManagerService.java",
    ),
    (
        "JobScheduler",
        "frameworks/base/services/core/java/com/android/server/job/JobSchedulerService.java",
    ),
    (
        "UsageStatsManager",
        "frameworks/base/services/core/java/com/android/server/usage/UsageStatsService.java",
    ),
    (
        "AppOpsManager",
        "frameworks/base/services/core/java/com/android/server/appop/AppOpsService.java",
    ),
];

fn normalize_manager_key(type_name: &str) -> &str {
    let simple = type_name.rsplit('.').next().unwrap_or(type_name);
    if let Some(rest) = simple.strip_prefix('I')
        && rest.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
    {
        rest
    } else {
        simple
    }
}

pub(super) fn try_aosp_service_or_aidl(
    root: &Path,
    file_path: &Path,
    source_roots: &[PathBuf],
    parsed: &imports::JavaImports,
    type_name: &str,
    symbol: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<Matches> {
    if cancel() {
        return None;
    }
    let key = normalize_manager_key(type_name);
    let simple = type_name.rsplit('.').next().unwrap_or(type_name);
    let aosp_root = roots::infer_aosp_root(file_path, root).unwrap_or_else(|| root.to_path_buf());

    // 1. Check matching AOSP System Server implementation (`services/core/java/.../*Service.java`).
    for &(mgr_key, svc_rel) in AOSP_MANAGER_SERVICES {
        if cancel() {
            return None;
        }
        if mgr_key != key {
            continue;
        }
        let svc_path = aosp_root.join(svc_rel);
        let Some(src) = read_safe_text(root, &svc_path) else {
            continue;
        };
        if let Some(hit) = fallback::find_same_file_match(&src, symbol, &svc_path) {
            let mut items = Vec::new();
            push_symbol(&mut items, root, &svc_path, hit.line, symbol, &src);
            if !items.is_empty() {
                let svc_name = svc_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(svc_rel);
                return Some(Matches {
                    source: Provider::Jdtls,
                    fallback: None,
                    note: format!("AOSP Manager → Service 跨层定位（{svc_name}.{symbol}）"),
                    items,
                });
            }
        }
    }

    // 2. Check corresponding `.aidl` interface file (e.g. `IActivityManager.aidl`).
    let is_iface = simple.starts_with('I')
        && simple
            .as_bytes()
            .get(1)
            .is_some_and(u8::is_ascii_uppercase);
    if is_iface {
        let mut aidl_rels = Vec::new();
        for java_rel in imports::candidate_relative_paths(type_name, parsed) {
            if let Some(stem) = java_rel.strip_suffix(".java") {
                let r = format!("{stem}.aidl");
                if !aidl_rels.contains(&r) {
                    aidl_rels.push(r);
                }
            }
        }
        // Fallback standard AOSP AIDL packages when not explicitly imported.
        for pkg in [
            "android/app",
            "android/os",
            "android/view",
            "android/content/pm",
            "android/media",
            "android/net",
            "android/hardware",
        ] {
            let r = format!("{pkg}/{simple}.aidl");
            if !aidl_rels.contains(&r) {
                aidl_rels.push(r);
            }
        }
        for base in source_roots {
            for rel in &aidl_rels {
                if cancel() {
                    return None;
                }
                let cand = base.join(rel);
                if aidl::is_generated_stub_path(&cand) {
                    continue;
                }
                let Some(src) = read_safe_text(root, &cand) else {
                    continue;
                };
                if let Some((line, _col)) =
                    aidl::find_declaration_in_interface(&src, simple, Some(symbol))
                {
                    let mut items = Vec::new();
                    push_symbol(&mut items, root, &cand, line, symbol, &src);
                    if !items.is_empty() {
                        return Some(Matches {
                            source: Provider::Jdtls,
                            fallback: None,
                            note: format!("AOSP Manager → AIDL 接口定位（{simple}.aidl）"),
                            items,
                        });
                    }
                }
            }
        }
    }
    None
}
