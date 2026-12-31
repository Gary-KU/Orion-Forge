use super::{
    RESOURCE_ENTRIES, SAFE_GREP_TEMPLATE, append_hint, describe_path, search_resources,
};
use std::collections::HashSet;

#[test]
fn recognizes_aosp_mtk_and_rk_layers() {
    let mtk = describe_path("/mnt/vd2_hdd30t_raid5/Y24T/operation/alps/vendor/mediatek/proprietary/hardware/audio/foo.cpp").unwrap();
    assert_eq!((mtk.platform, mtk.badge), ("MTK", "音频 HAL"));

    let rk_hal = describe_path("/mnt/rk/RK356x/AN17/operation/android/hardware/rockchip/hwcomposer/drm.cpp").unwrap();
    assert_eq!((rk_hal.platform, rk_hal.badge), ("RK", "显示 HWC"));

    let rk_dts = describe_path("kernel-5.10/arch/arm64/boot/dts/rockchip/rk3568-evb.dts").unwrap();
    assert_eq!((rk_dts.platform, rk_dts.badge), ("RK", "设备树 DTS"));

    let rk_uboot = describe_path("/mnt/rk/RK356x/u-boot/drivers/video").unwrap();
    assert_eq!((rk_uboot.platform, rk_uboot.badge), ("引导", "U-Boot"));

    let rk_out = describe_path("/mnt/rk/RK3588/rockdev/update.img").unwrap();
    assert_eq!((rk_out.platform, rk_out.badge), ("RK", "镜像产物"));

    let aosp = describe_path("frameworks/base/services/core/java/com/android/server/power/ShutdownThread.java").unwrap();
    assert_eq!((aosp.platform, aosp.badge), ("AOSP", "SystemServer"));

    let out_hal = describe_path("out_hal/soong/development/ide/compdb/compile_commands.json").unwrap();
    assert_eq!((out_hal.platform, out_hal.badge), ("产物", "HAL 编译输出"));
}

#[test]
fn anchored_dirs_avoid_ordinary_repo_false_positives() {
    assert!(describe_path("C:/Users/dev/ForgeTerm/crates/app/src/main.rs").is_none());
    assert!(describe_path("/home/dev/webapp/vendor/lodash.js").is_none());
    assert!(describe_path("/home/dev/project/build/output.txt").is_none());
    let aosp_vendor = describe_path("/mnt/alps/vendor").unwrap();
    assert_eq!((aosp_vendor.platform, aosp_vendor.badge), ("厂商", "私有/定制层"));
}

#[test]
fn append_hint_is_noop_when_disabled() {
    let path = "frameworks/base/services/foo.java";
    assert_eq!(append_hint(path.into(), path, false), path);
    let with_hint = append_hint(path.into(), path, true);
    assert!(with_hint.contains("[AOSP] SystemServer"));
}

#[test]
fn resource_atlas_integrity_and_safe_commands() {
    assert!(RESOURCE_ENTRIES.len() >= 36);
    assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=out"));
    assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=out_sys"));
    assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=.git"));
    assert!(SAFE_GREP_TEMPLATE.contains("--exclude-dir=prebuilts"));

    let mut ids = HashSet::new();
    for entry in RESOURCE_ENTRIES {
        assert!(ids.insert(entry.id), "duplicate id: {}", entry.id);
        assert!(!entry.search_hint.is_empty());
        assert!(
            entry.search_hint.contains("--exclude-dir=out")
                || entry.search_hint.contains("'!out'"),
            "unsafe search_hint in {}: {}",
            entry.id,
            entry.search_hint
        );
        assert!(
            entry.search_hint.contains("--exclude-dir=out_sys")
                || entry.search_hint.contains("'!out_sys'"),
            "missing out_sys exclusion in {}: {}",
            entry.id,
            entry.search_hint
        );
        assert!(!entry.search_hint.contains("files.db"));
    }
}

#[test]
fn search_resources_empty_returns_curated_overview() {
    let empty = search_resources("");
    let ws = search_resources("   ");
    assert!(!empty.is_empty());
    assert_eq!(empty, ws);
    assert!(empty.iter().any(|e| e.id == "lk_logo"));
    assert!(empty.iter().any(|e| e.id == "dts"));
    assert!(empty.iter().any(|e| e.id == "audio_hal"));
}

#[test]
fn search_resources_wallpaper_finds_lk_logo_and_rro_wallpaper() {
    let hits = search_resources("壁纸");
    let top_ids: Vec<&str> = hits.iter().take(3).map(|e| e.id).collect();
    assert!(top_ids.contains(&"lk_logo"), "top hits: {top_ids:?}");
    assert!(top_ids.contains(&"rro_wallpaper"), "top hits: {top_ids:?}");
}

#[test]
fn search_resources_audio_and_dts_rank_expected_entries() {
    let en = search_resources("audio");
    let zh = search_resources("音频");
    assert!(en.iter().take(3).any(|e| e.id == "audio_hal"));
    assert_eq!(zh.first().map(|e| e.id), Some("audio_hal"));

    let dts = search_resources("dts");
    let first = dts.first().expect("dts entry should match");
    assert_eq!(first.id, "dts");
    assert!(first.mtk_paths.iter().any(|p| p.contains("mediatek")));
    assert!(first.rk_paths.iter().any(|p| p.contains("rockchip")));
}

#[test]
fn search_resources_rk_and_mtk_rank_cleanly() {
    let rk = search_resources("rk");
    assert!(!rk.is_empty());
    assert!(
        !rk.iter().any(|e| e.id == "framework_services"),
        "framework_services should not false-match 'rk'"
    );
    assert!(
        rk.iter()
            .take(10)
            .all(|e| e.rk_paths.iter().any(|p| p.contains("rockchip") || p.contains("rk")))
    );

    let mtk = search_resources("mtk");
    assert!(!mtk.is_empty());
    assert!(
        mtk.iter()
            .take(10)
            .all(|e| e.mtk_paths.iter().any(|p| p.contains("mediatek") || p.contains("mtk")))
    );

    let combo = search_resources("mtk logo");
    assert_eq!(combo.first().map(|e| e.id), Some("lk_logo"));
}
