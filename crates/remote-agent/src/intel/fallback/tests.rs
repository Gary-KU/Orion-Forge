use super::*;
use crate::index::{Action, Document, Matches, Provider, ResultSet, valid_reply};

#[test]
fn aosp_hidl_header_and_sibling_cpp_rank_impl_first_and_ignore_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("operation");
    let hdr_dir = root.join("alps/system/libhidl/transport/include/hidl");
    let src_dir = root.join("alps/system/libhidl/transport");
    let svc_dir = root.join("alps/vendor/mediatek/power/service/main");
    fs::create_dir_all(&hdr_dir).unwrap();
    fs::create_dir_all(&svc_dir).unwrap();

    let hdr_path = hdr_dir.join("HidlTransportSupport.h");
    fs::write(
        &hdr_path,
        "#pragma once\nnamespace android::hardware {\nvoid configureRpcThreadpool(size_t maxThreads, bool callerWillJoin);\nvoid joinRpcThreadpool();\n}\n",
    )
    .unwrap();

    let cpp_path = src_dir.join("HidlTransportSupport.cpp");
    fs::write(
        &cpp_path,
        "#include <hidl/HidlTransportSupport.h>\nnamespace android::hardware {\nvoid joinRpcThreadpool() {\n    // wait for threads\n}\n}\n",
    )
    .unwrap();

    let svc_text = concat!(
        "#include <hidl/HidlTransportSupport.h>\n",
        "using android::hardware::configureRpcThreadpool;\n",
        "using android::hardware::joinRpcThreadpool;\n",
        "int main() {\n",
        "    configureRpcThreadpool(1, true);\n",
        "    joinRpcThreadpool();\n",
        "    return 0;\n",
        "}\n",
    );
    let svc_path = svc_dir.join("service.cpp");
    fs::write(&svc_path, svc_text).unwrap();

    let hits = find_definition(&root, &svc_path, svc_text, "joinRpcThreadpool", &|| false);
    assert_eq!(hits.len(), 2, "unexpected hits: {hits:?}");
    assert_eq!(
        hits[0].path,
        "alps/system/libhidl/transport/HidlTransportSupport.cpp"
    );
    assert_eq!(hits[0].line, 3);
    assert_eq!(hits[0].name, "joinRpcThreadpool");
    assert!(hits[0].signature.contains("void joinRpcThreadpool()"));

    assert_eq!(
        hits[1].path,
        "alps/system/libhidl/transport/include/hidl/HidlTransportSupport.h"
    );
    assert_eq!(hits[1].line, 4);
    assert!(!hits.iter().any(|h| h.path.ends_with("service.cpp")));

    let action = Action::Definition {
        file: "alps/vendor/mediatek/power/service/main/service.cpp".into(),
        symbol: "joinRpcThreadpool".into(),
        doc: Some(Document {
            text: svc_text.into(),
            row: 5,
            col: 6,
        }),
    };
    let reply = ResultSet::Matches(Matches {
        source: Provider::Clangd,
        fallback: None,
        note: "已按头文件与模块源码定位（免 compile_commands.json）".into(),
        items: hits,
    });
    assert!(valid_reply(&action, &reply));
}

#[test]
fn indirect_include_macros_types_and_comment_or_call_exclusions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    let inc = root.join("include");
    let src = root.join("src");
    fs::create_dir_all(&inc).unwrap();
    fs::create_dir_all(&src).unwrap();

    fs::write(inc.join("top.h"), "#include \"defs.h\"\n").unwrap();
    fs::write(
        inc.join("defs.h"),
        concat!(
            "#define POWER_BOOST_MS 500\n",
            "class PowerEngine : public Base {\n};\n",
            "using PowerHandle = int;\n",
            "typedef unsigned int power_flags_t;\n",
        ),
    )
    .unwrap();

    let main_text = concat!(
        "#include \"top.h\"\n",
        "/*\n",
        "void fake_fn() {\n",
        "}\n",
        "*/\n",
        "// void fake_fn() {}\n",
        "int main() {\n",
        "    if (fake_fn()) {\n",
        "        ALOGE(\"bad %d\", fake_fn());\n",
        "        (void)fake_fn();\n",
        "        return fake_fn();\n",
        "    }\n",
        "    return POWER_BOOST_MS;\n",
        "}\n",
    );
    let main_path = src.join("main.cpp");
    fs::write(&main_path, main_text).unwrap();

    let macro_hits = find_definition(&root, &main_path, main_text, "POWER_BOOST_MS", &|| false);
    assert_eq!(macro_hits.len(), 1);
    assert_eq!(macro_hits[0].path, "include/defs.h");
    assert_eq!(macro_hits[0].line, 1);

    let class_hits = find_definition(&root, &main_path, main_text, "PowerEngine", &|| false);
    assert_eq!(class_hits.len(), 1);
    assert_eq!(class_hits[0].path, "include/defs.h");
    assert_eq!(class_hits[0].line, 2);

    let using_hits = find_definition(&root, &main_path, main_text, "PowerHandle", &|| false);
    assert_eq!(using_hits.len(), 1);
    assert_eq!(using_hits[0].line, 4);

    let typedef_hits =
        find_definition(&root, &main_path, main_text, "power_flags_t", &|| false);
    assert_eq!(typedef_hits.len(), 1);
    assert_eq!(typedef_hits[0].line, 5);

    let fake_hits = find_definition(&root, &main_path, main_text, "fake_fn", &|| false);
    assert!(
        fake_hits.is_empty(),
        "must ignore comments/calls: {fake_hits:?}"
    );
}

#[test]
fn module_scan_finds_sibling_impl_and_skips_out_dirs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let svc = root.join("vendor/power/service/main");
    let utils = root.join("vendor/power/service/utils");
    let out_dir = root.join("vendor/power/service/out_vnd");
    fs::create_dir_all(&svc).unwrap();
    fs::create_dir_all(&utils).unwrap();
    fs::create_dir_all(&out_dir).unwrap();

    fs::write(
        utils.join("power_impl.cpp"),
        "status_t\nPowerService::applyBoost(int32_t ms)\n{\n    return ms;\n}\n",
    )
    .unwrap();
    fs::write(
        out_dir.join("generated.cpp"),
        "status_t PowerService::applyBoost(int32_t ms) { return 0; }\n",
    )
    .unwrap();

    let text = "void run() {\n    svc->applyBoost(100);\n}\n";
    let file = svc.join("main.cpp");
    fs::write(&file, text).unwrap();

    let hits = find_definition(&root, &file, text, "applyBoost", &|| false);
    assert_eq!(hits.len(), 1, "unexpected hits: {hits:?}");
    assert_eq!(hits[0].path, "vendor/power/service/utils/power_impl.cpp");
    assert_eq!(hits[0].line, 2);

    // Respect cancellation immediately.
    assert!(find_definition(&root, &file, text, "applyBoost", &|| true).is_empty());
}

#[cfg(unix)]
#[test]
fn ignores_symlinks_escaping_root() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.h");
    fs::write(&outside, "void secret_fn() {}\n").unwrap();

    let root = tmp.path().join("root");
    let inc = root.join("include");
    fs::create_dir_all(&inc).unwrap();
    symlink(&outside, inc.join("escape.h")).unwrap();

    let text = "#include \"escape.h\"\nint main() { secret_fn(); }\n";
    let file = root.join("main.cpp");
    fs::write(&file, text).unwrap();

    let hits = find_definition(&root, &file, text, "secret_fn", &|| false);
    assert!(hits.is_empty());
}

#[test]
fn finds_aosp_ndk_platform_binder_api_and_alt_impl_with_macro_attributes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();

    let ndk_dir = root.join("frameworks/native/libs/binder/ndk");
    let inc_platform = ndk_dir.join("include_platform/android");
    let svc_dir = root.join("vendor/mediatek/power/service/main");
    fs::create_dir_all(&inc_platform).unwrap();
    fs::create_dir_all(&svc_dir).unwrap();

    fs::write(
        inc_platform.join("binder_manager.h"),
        "binder_status_t AServiceManager_addService(AIBinder* binder, const char* instance)\n    __INTRODUCED_IN(29)\n    __attribute__((warn_unused_result));\n",
    )
    .unwrap();
    fs::write(
        ndk_dir.join("service_manager.cpp"),
        "binder_status_t AServiceManager_addService(AIBinder* binder, const char* instance) {\n    return STATUS_OK;\n}\n",
    )
    .unwrap();
    // Ensure AOSP root detection triggers via `build/envsetup.sh`.
    fs::create_dir_all(root.join("build")).unwrap();
    fs::write(root.join("build/envsetup.sh"), "#!/bin/bash\n").unwrap();

    let text = "#include <android/binder_manager.h>\nint run() { return AServiceManager_addService(nullptr, \"x\"); }\n";
    let file = svc_dir.join("service.cpp");
    fs::write(&file, text).unwrap();

    let hits = find_definition(&root, &file, text, "AServiceManager_addService", &|| false);
    assert!(hits.len() >= 2, "expected impl + decl, got: {hits:?}");
    assert_eq!(
        hits[0].path,
        "frameworks/native/libs/binder/ndk/service_manager.cpp"
    );
    assert_eq!(hits[0].line, 1);
    assert_eq!(
        hits[1].path,
        "frameworks/native/libs/binder/ndk/include_platform/android/binder_manager.h"
    );
    assert_eq!(hits[1].line, 1);
}
