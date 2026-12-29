use super::{discover::*, flags::*, synthesize::*, *};
use std::{collections::HashSet, fs};
use serde_json::json;

#[test]
fn matches_out_of_tree_entries_and_borrows_flags_for_uncompiled_c_drivers() {
    let root = std::env::current_dir().unwrap();
    let out_obj = root.parent().unwrap().join("out/KERNEL_OBJ");
    let charger = root.join("drivers/power/supply/mtk_charger.c");
    let sibling = root.join("drivers/power/supply/mtk_battery.c");
    // Out-of-tree entry whose `directory` is outside `root` but `file` is inside `root`.
    let exact = json!([{
        "directory": out_obj,
        "file": charger,
        "arguments": ["cc", "-Iinclude", "-DCHARGER=1"]
    }]);
    let hit = select(exact.to_string().as_bytes(), &root, &charger, "c").unwrap();
    assert_eq!(hit.file, charger);
    // Uncompiled `.c` driver borrows flags from a sibling TU in the same directory.
    let peer = json!([{
        "directory": root,
        "file": "drivers/other/foo.c",
        "arguments": ["cc", "-DOTHER=1"]
    }, {
        "directory": root,
        "file": sibling,
        "arguments": ["cc", "-DSIBLING=1"]
    }]);
    let borrowed = select(peer.to_string().as_bytes(), &root, &charger, "c").unwrap();
    assert_eq!(borrowed.file, sibling);
}

#[test]
fn builds_flags_and_sanitized_db_for_out_of_tree_kernel_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let alps = canonical(tmp.path()).unwrap();
    let kernel = alps.join("kernel-5.10");
    let inc = kernel.join("include");
    let drv = kernel.join("drivers/i2c");
    let kdir = kernel.join("kernel");
    let out_obj = alps.join("out/KERNEL_OBJ");
    fs::create_dir_all(&inc).unwrap();
    fs::create_dir_all(&drv).unwrap();
    fs::create_dir_all(&kdir).unwrap();
    fs::create_dir_all(&out_obj).unwrap();
    let i2c_dev = drv.join("i2c-dev.c");
    let params = kdir.join("params.c");
    fs::write(&i2c_dev, "int i2c_dev_init(void) { return 0; }").unwrap();
    fs::write(&params, "int param_set_int(void) { return 0; }").unwrap();
    let db = kernel.join(DATABASE);
    let rows = json!([
        {
            "directory": out_obj,
            "file": "../../kernel-5.10/drivers/i2c/i2c-dev.c",
            "arguments": ["cc", "-I../../kernel-5.10/include", "-I../../external/inc", "-D__KERNEL__", "-c", "../../kernel-5.10/drivers/i2c/i2c-dev.c"]
        },
        {
            "directory": out_obj,
            "file": "../../kernel-5.10/kernel/params.c",
            "arguments": ["cc", "-I../../kernel-5.10/include", "-DKERN=1", "-c", "../../kernel-5.10/kernel/params.c"]
        },
        {
            "directory": out_obj,
            "file": "../../external/escape.c",
            "arguments": ["cc", "-c", "../../external/escape.c"]
        }
    ]);
    fs::write(&db, serde_json::to_vec(&rows).unwrap()).unwrap();

    let args = arguments(&kernel, &i2c_dev, "c", &|| false).unwrap();
    assert!(
        args.windows(2)
            .any(|pair| pair[0] == "-I" && pair[1] == inc.display().to_string()),
        "{args:?}"
    );
    assert!(args.contains(&"-D__KERNEL__".to_owned()), "{args:?}");
    assert!(
        !args.iter().any(|a| a.contains("external")),
        "external include leaked: {args:?}"
    );

    let out_dir = tempfile::tempdir().unwrap();
    let out_db = out_dir.path().join(DATABASE);
    let count = write_sanitized_db(&db, &kernel, &i2c_dev, &args, &out_db, &|| false).unwrap();
    assert_eq!(count, 2);
    let parsed = fs::read_to_string(&out_db).unwrap();
    assert!(parsed.contains("params.c"), "{parsed}");
    assert!(!parsed.contains("escape.c"), "{parsed}");
    assert!(!parsed.contains("external"), "{parsed}");
}

#[test]
fn bounded_window_selects_header_peer_and_rejects_bad_rows() {
    let root = std::env::current_dir().unwrap();
    let file = root.join("drivers/display.hpp");
    let row =
        |name: &str| json!({"file":name, "directory":root, "arguments":["tool", "-DFOO=1"]});
    let mut records = vec![row("other.cc"); 10000];
    records.push(row("drivers/display.cpp"));
    let data = serde_json::to_vec(&records).unwrap();
    assert!(data.len() > 2 * MAX_ENTRY);
    let hit = select(data.as_slice(), &root, &file, "cpp").unwrap();
    assert_eq!(hit.file, Path::new("drivers/display.cpp"));
    for bad in ["[]", "{}", "[{}]", "[1]", "[", "[] trailing"] {
        assert!(select(bad.as_bytes(), &root, &file, "cpp").is_err());
    }
    let huge = json!([{"directory":root,"file":file,"command":"x".repeat(MAX_ENTRY)}]);
    assert!(matches!(
        select(huge.to_string().as_bytes(), &root, &file, "cpp"),
        Err(Failure::Database)
    ));
}

#[test]
fn finds_a_subproject_database_below_the_authorized_project_root() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let kernel = root.join("kernel-5.10");
    let source_dir = kernel.join("drivers/misc");
    let include = kernel.join("include");
    fs::create_dir_all(&source_dir).unwrap();
    fs::create_dir_all(&include).unwrap();
    let source = source_dir.join("pch.c");
    fs::write(&source, "int x;").unwrap();
    let db = kernel.join(DATABASE);
    let row = json!([{
        "directory": kernel,
        "file": "drivers/misc/pch.c",
        "arguments": ["cc", "-Iinclude", "-DOK=1", "-c", "drivers/misc/pch.c"]
    }]);
    fs::write(&db, serde_json::to_vec(&row).unwrap()).unwrap();
    assert_eq!(path(&root, &source).as_deref(), Some(db.as_path()));
    let args = arguments(&root, &source, "c", &|| false).unwrap();
    assert!(
        args.windows(2)
            .any(|pair| { pair[0] == "-I" && pair[1] == include.display().to_string() })
    );
    assert!(args.contains(&"-DOK=1".to_owned()));
    assert!(args.contains(&source.display().to_string()));
    assert_eq!(path(&root, &root.join("other/plain.c")), None);
    assert_eq!(
        path(&root, &root.join("kernel-5.10/drivers/misc/pch.c")),
        Some(db)
    );
}

#[test]
fn rebuilds_argv_without_original_driver_plugins_response_files_or_external_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let file = root.join("board.c");
    let args = [
        "untrusted",
        "-I.",
        "-isystem",
        "../external",
        "-D",
        "__KERNEL__",
        "--target=aarch64-linux-gnu",
        "-Xclang",
        "-load",
        "plugin.so",
        "@response",
        "-fplugin=evil.so",
        "-B",
        "untrusted",
        "-c",
        "board.c",
        "-o",
        "board.o",
    ];
    let entry = Entry {
        directory: root.clone(),
        file: file.clone(),
        arguments: Some(args.map(String::from).to_vec()),
        command: None,
    };
    let rebuilt = flags(entry, &root, &file, "c").unwrap();
    assert_eq!(
        rebuilt,
        [
            "clang",
            "-fsyntax-only",
            "-I",
            root.to_str().unwrap(),
            "-D__KERNEL__",
            "--target=aarch64-linux-gnu",
            "-x",
            "c",
            file.to_str().unwrap()
        ]
    );
}

#[test]
fn diagnoses_empty_db_and_discovers_out_of_tree_kernel_obj() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let kernel = root.join("kernel-5.10");
    let src_dir = kernel.join("drivers/android");
    let obj_dir = root.join("out/target/product/demo/obj/KERNEL_OBJ/drivers/android");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&obj_dir).unwrap();
    let src = src_dir.join("binder_alloc.c");
    fs::write(&src, "int x;").unwrap();
    fs::write(obj_dir.join(".binder_alloc.o.cmd"), "cmd_binder").unwrap();

    // Missing DB still discovers KERNEL_OBJ.
    let missing = diagnose(&root, &src);
    assert!(missing.contains("compile_commands.json"), "{missing}");
    assert!(missing.contains("KERNEL_OBJ"), "{missing}");
    assert!(missing.contains("-d "), "{missing}");
    assert!(missing.len() <= MAX_DIAG_BYTES);
    assert!(!missing.chars().any(char::is_control));

    // 2-byte empty [] DB reports empty + exact -d hint.
    fs::write(kernel.join(DATABASE), "[]").unwrap();
    let empty = diagnose(&root, &src);
    assert!(empty.contains("为空"), "{empty}");
    assert!(empty.contains("2 字节"), "{empty}");
    assert!(empty.contains("KERNEL_OBJ"), "{empty}");
    assert!(empty.contains("-d "), "{empty}");
    assert!(empty.len() <= MAX_DIAG_BYTES);
}

#[test]
fn diagnoses_compile_db_inside_out_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let kernel = root.join("kernel-5.10");
    let src_dir = kernel.join("mm");
    let out_db_dir = root.join("out/kernel");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&out_db_dir).unwrap();
    let src = src_dir.join("page.c");
    fs::write(&src, "int x;").unwrap();
    fs::write(
        out_db_dir.join(DATABASE),
        r#"[{"directory":"/x","file":"page.c","arguments":["cc","-c","page.c"]}]"#,
    )
    .unwrap();
    let msg = diagnose(&root, &src);
    assert!(msg.contains("已有编译库"), "{msg}");
    assert!(msg.contains("out/kernel/compile_commands.json"), "{msg}");
}

#[cfg(unix)]
#[test]
fn diagnoses_symlink_compile_db() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let kernel = root.join("kernel-5.10");
    fs::create_dir_all(&kernel).unwrap();
    let real = root.join("real.json");
    fs::write(&real, "[]").unwrap();
    std::os::unix::fs::symlink(&real, kernel.join(DATABASE)).unwrap();
    let src = kernel.join("main.c");
    fs::write(&src, "int main(){}").unwrap();
    let msg = diagnose(&root, &src);
    assert!(msg.contains("符号链接"), "{msg}");
    assert!(msg.contains("cp -L"), "{msg}");
}

#[test]
fn writes_sanitized_full_project_database_for_background_index() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let kernel = root.join("kernel-5.10");
    let inc = kernel.join("include");
    let drv = kernel.join("drivers/base");
    let kdir = kernel.join("kernel");
    fs::create_dir_all(&inc).unwrap();
    fs::create_dir_all(&drv).unwrap();
    fs::create_dir_all(&kdir).unwrap();
    let bus = drv.join("bus.c");
    let params = kdir.join("params.c");
    fs::write(&bus, "int param_set_int(void);").unwrap();
    fs::write(&params, "int param_set_int(void) { return 0; }").unwrap();
    let db = kernel.join(DATABASE);
    let rows = json!([
        {
            "directory": kernel,
            "file": "drivers/base/bus.c",
            "arguments": ["cc", "-Iinclude", "-fplugin=evil.so", "@rsp", "-c", "drivers/base/bus.c"]
        },
        {
            "directory": kernel,
            "file": "kernel/params.c",
            "arguments": ["cc", "-Iinclude", "-isystem", "../outside", "-DFOO=1", "-Xclang", "-load", "x.so", "-c", "kernel/params.c"]
        },
        {
            "directory": root.parent().unwrap(),
            "file": "escape.c",
            "arguments": ["cc", "-c", "escape.c"]
        }
    ]);
    fs::write(&db, serde_json::to_vec(&rows).unwrap()).unwrap();
    let active_args = arguments(&root, &bus, "c", &|| false).unwrap();
    let out_dir = tempfile::tempdir().unwrap();
    let out_db = out_dir.path().join(DATABASE);
    let count = write_sanitized_db(&db, &root, &bus, &active_args, &out_db, &|| false).unwrap();
    assert_eq!(count, 2);
    let parsed: serde_json::Value =
        serde_json::from_slice(&fs::read(&out_db).unwrap()).unwrap();
    let arr = parsed.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    let text = serde_json::to_string(&parsed).unwrap();
    assert!(text.contains("params.c"), "{text}");
    assert!(!text.contains("evil.so"), "{text}");
    assert!(!text.contains("@rsp"), "{text}");
    assert!(!text.contains("outside"), "{text}");
    assert!(!text.contains("escape.c"), "{text}");
    assert!(text.contains("-DFOO=1"), "{text}");
}

#[test]
fn finds_soong_compdb_and_prunes_huge_db_to_active_hal_module() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let soong_dir = root.join("out/soong/development/ide/compdb");
    let power = root.join("hardware/interfaces/power/aidl/default");
    let vibrator = root.join("hardware/interfaces/vibrator/aidl/default");
    let fw = root.join("frameworks/base/libs");
    fs::create_dir_all(&soong_dir).unwrap();
    fs::create_dir_all(&power).unwrap();
    fs::create_dir_all(&vibrator).unwrap();
    fs::create_dir_all(&fw).unwrap();
    fs::write(power.join("Android.bp"), "cc_binary { name: \"power\" }").unwrap();
    let power_cpp = power.join("Power.cpp");
    let power_util = power.join("PowerUtil.cpp");
    let vib_cpp = vibrator.join("Vibrator.cpp");
    let fw_cpp = fw.join("Helper.cpp");
    for f in [&power_cpp, &power_util, &vib_cpp, &fw_cpp] {
        fs::write(f, "int main() { return 0; }").unwrap();
    }
    let db = soong_dir.join(DATABASE);
    let rows = json!([
        {
            "directory": root,
            "file": "hardware/interfaces/power/aidl/default/Power.cpp",
            "arguments": ["clang++", "-DPOWER=1", "-c", "Power.cpp"]
        },
        {
            "directory": root,
            "file": "hardware/interfaces/power/aidl/default/PowerUtil.cpp",
            "arguments": ["clang++", "-DPOWER_UTIL=1", "-c", "PowerUtil.cpp"]
        },
        {
            "directory": root,
            "file": "hardware/interfaces/vibrator/aidl/default/Vibrator.cpp",
            "arguments": ["clang++", "-DVIB=1", "-c", "Vibrator.cpp"]
        },
        {
            "directory": root,
            "file": "frameworks/base/libs/Helper.cpp",
            "arguments": ["clang++", "-DFW=1", "-c", "Helper.cpp"]
        }
    ]);
    fs::write(&db, serde_json::to_vec(&rows).unwrap()).unwrap();

    // Auto-discovers standard Soong compdb path without copying.
    assert_eq!(path(&root, &power_cpp).as_deref(), Some(db.as_path()));
    // Picks the tightest Android.bp module boundary for HAL/Native.
    let scope = module_scope(&root, &power_cpp).unwrap();
    assert_eq!(scope, power);

    // Keeps active module siblings while pruning unrelated HAL/framework TUs.
    let active_args = arguments(&root, &power_cpp, "cpp", &|| false).unwrap();
    let out_dir = tempfile::tempdir().unwrap();
    let out_db = out_dir.path().join(DATABASE);
    let count = write_sanitized_db_scoped(
        &db,
        &root,
        &power_cpp,
        &active_args,
        Some(&scope),
        &out_db,
        &|| false,
    )
    .unwrap();
    assert_eq!(count, 2);
    let text = fs::read_to_string(&out_db).unwrap();
    assert!(text.contains("PowerUtil.cpp"), "{text}");
    assert!(!text.contains("Vibrator.cpp"), "{text}");
    assert!(!text.contains("Helper.cpp"), "{text}");

    // Without Android.bp, falls back to a 3-level subsystem scope.
    let vib_scope = module_scope(&root, &vib_cpp).unwrap();
    assert_eq!(vib_scope, root.join("hardware/interfaces/vibrator"));

    // Also discovers MTK split-build `out_sys`, `out_vnd`, `out_hal`, `out_krn` compdb.
    for out_dir_name in ["out_sys", "out_vnd", "out_hal", "out_krn"] {
        let soong_out = root.join(out_dir_name).join("soong/development/ide/compdb");
        fs::create_dir_all(&soong_out).unwrap();
        let soong_db = soong_out.join(DATABASE);
        fs::write(&soong_db, serde_json::to_vec(&rows).unwrap()).unwrap();
        if db.exists() {
            fs::remove_file(&db).unwrap();
        }
        assert_eq!(path(&root, &power_cpp).as_deref(), Some(soong_db.as_path()));
        fs::remove_file(&soong_db).unwrap();
    }
}

#[test]
fn synthesizes_arguments_from_android_bp_mk_aosp_and_kernel_without_escapes() {
    let tmp = tempfile::tempdir().unwrap();
    let base = canonical(tmp.path()).unwrap();
    let outside = base.join("outside/secret_inc");
    let root = base.join("aosp");
    let svc_dir = root.join("vendor/hal/power/service");
    let main_dir = svc_dir.join("main");
    let sibling_inc = svc_dir.join("include");
    let local_inc = svc_dir.join("local_inc");
    let export_inc = svc_dir.join("export_inc");
    let shared_inc = root.join("vendor/shared/inc");
    let hwbinder_inc = root.join("system/libhwbinder/include");
    let core_inc = root.join("system/core/include");
    for d in [
        &outside,
        &main_dir,
        &sibling_inc,
        &local_inc,
        &export_inc,
        &shared_inc,
        &hwbinder_inc,
        &core_inc,
    ] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(
        svc_dir.join("Android.bp"),
        r#"
        // Power HAL service
        cc_binary {
            name: "power-service",
            local_include_dirs: [
                "local_inc",
                "../../../../../outside/secret_inc",
            ],
            export_include_dirs: ["export_inc"],
            include_dirs: [
                "vendor/shared/inc",
                "../outside/secret_inc",
            ],
            cflags: [
                "-DFOO=1",
                "-UBAR",
                "-DLOG_TAG=\"PowerHal\"",
                "-fplugin=evil.so",
                "@response.rsp",
                "-D;evil",
                "-Wall",
            ],
            cppflags: ["-std=gnu++20", "-DCPP_FLAG=2"],
            conlyflags: ["-std=gnu11", "-DC_ONLY=1"],
        }
        "#,
    )
    .unwrap();
    let service_cpp = main_dir.join("service.cpp");
    fs::write(&service_cpp, "int main() { return 0; }\n").unwrap();

    let args = synthesize_arguments(&root, &service_cpp, "cpp").unwrap();
    assert_eq!(args[0], "clang++");
    assert_eq!(args[1], "-fsyntax-only");
    let has_inc = |p: &Path| {
        let s = canonical(p).unwrap().display().to_string();
        args.windows(2).any(|pair| pair[0] == "-I" && pair[1] == s)
    };
    assert!(has_inc(&main_dir), "{args:?}");
    assert!(has_inc(&sibling_inc), "{args:?}");
    assert!(has_inc(&local_inc), "{args:?}");
    assert!(has_inc(&export_inc), "{args:?}");
    assert!(has_inc(&shared_inc), "{args:?}");
    assert!(has_inc(&hwbinder_inc), "{args:?}");
    assert!(has_inc(&core_inc), "{args:?}");
    assert!(
        !args
            .iter()
            .any(|a| a.contains("outside") || a.contains("secret_inc")),
        "path escaped root: {args:?}"
    );
    // Deduplicated `-I` paths.
    let inc_list: Vec<&str> = args
        .windows(2)
        .filter_map(|p| (p[0] == "-I").then_some(p[1].as_str()))
        .collect();
    let inc_set: HashSet<&str> = inc_list.iter().copied().collect();
    assert_eq!(inc_list.len(), inc_set.len(), "duplicate -I: {inc_list:?}");

    assert!(args.contains(&"-DFOO=1".to_owned()), "{args:?}");
    assert!(args.contains(&"-UBAR".to_owned()), "{args:?}");
    assert!(
        args.contains(&"-DLOG_TAG=\"PowerHal\"".to_owned()),
        "{args:?}"
    );
    assert!(args.contains(&"-DCPP_FLAG=2".to_owned()), "{args:?}");
    assert!(args.contains(&"-std=gnu++20".to_owned()), "{args:?}");
    assert!(args.contains(&"-D__ANDROID__".to_owned()), "{args:?}");
    for rejected in [
        "-DC_ONLY=1",
        "-std=gnu11",
        "-std=gnu++17",
        "-fplugin=evil.so",
        "@response.rsp",
        "-D;evil",
        "-Wall",
    ] {
        assert!(
            !args.iter().any(|a| a == rejected),
            "unexpected {rejected}: {args:?}"
        );
    }
    let service_cpp_canon = canonical(&service_cpp).unwrap();
    assert_eq!(
        &args[args.len() - 3..],
        ["-x", "c++", service_cpp_canon.to_str().unwrap()].as_slice()
    );

    // Android.mk + C file fallback (default `-std=gnu11`).
    let mk_mod = root.join("vendor/hal/legacy");
    let mk_inc = mk_mod.join("mk_inc");
    fs::create_dir_all(&mk_inc).unwrap();
    fs::write(
        mk_mod.join("Android.mk"),
        "LOCAL_PATH := $(call my-dir)\n\
         LOCAL_C_INCLUDES += \\\n\
             $(LOCAL_PATH)/mk_inc \\\n\
             $(TOP)/vendor/shared/inc \\\n\
             $(LOCAL_PATH)/../../../../outside/secret_inc\n\
         LOCAL_CFLAGS += -DMK_OK=1 -fplugin=bad.so\n",
    )
    .unwrap();
    let legacy_c = mk_mod.join("legacy.c");
    fs::write(&legacy_c, "int f(void) { return 0; }\n").unwrap();
    let c_args = synthesize_arguments(&root, &legacy_c, "c").unwrap();
    let mk_inc_canon = canonical(&mk_inc).unwrap();
    let legacy_c_canon = canonical(&legacy_c).unwrap();
    assert_eq!(c_args[0], "clang");
    assert!(
        c_args
            .windows(2)
            .any(|p| p[0] == "-I" && p[1] == mk_inc_canon.display().to_string()),
        "{c_args:?}"
    );
    assert!(c_args.contains(&"-DMK_OK=1".to_owned()), "{c_args:?}");
    assert!(c_args.contains(&"-std=gnu11".to_owned()), "{c_args:?}");
    assert!(c_args.contains(&"-D__ANDROID__".to_owned()), "{c_args:?}");
    assert!(
        !c_args
            .iter()
            .any(|a| a.contains("outside") || a.contains("bad.so"))
    );
    assert_eq!(
        &c_args[c_args.len() - 3..],
        ["-x", "c", legacy_c_canon.to_str().unwrap()].as_slice()
    );

    // Kernel include heuristic.
    let kroot = base.join("kernel-6.1");
    let k_inc = kroot.join("include");
    let k_linux = k_inc.join("linux");
    let k_uapi = k_inc.join("uapi");
    let k_arch = kroot.join("arch/arm64/include");
    let k_arch_uapi = k_arch.join("uapi");
    let k_drv = kroot.join("drivers/misc");
    for d in [&k_linux, &k_uapi, &k_arch_uapi, &k_drv] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(kroot.join("Kconfig"), "mainmenu \"Linux\"\n").unwrap();
    fs::write(kroot.join("Makefile"), "VERSION = 6\n").unwrap();
    let drv_c = k_drv.join("demo.c");
    fs::write(&drv_c, "int init(void) { return 0; }\n").unwrap();
    let k_args = synthesize_arguments(&kroot, &drv_c, "c").unwrap();
    for expected in [&k_inc, &k_uapi, &k_arch, &k_arch_uapi] {
        let expected = canonical(expected).unwrap();
        assert!(
            k_args
                .windows(2)
                .any(|p| p[0] == "-I" && p[1] == expected.display().to_string()),
            "missing kernel include {}: {k_args:?}",
            expected.display()
        );
    }
    assert!(!k_args.contains(&"-D__ANDROID__".to_owned()), "{k_args:?}");
}

#[test]
fn writes_synthetic_db_with_siblings_and_skips_excluded_or_private_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let module = root.join("hardware/interfaces/power/default");
    let sub = module.join("sub");
    let inc = module.join("include");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&inc).unwrap();

    let active = module.join("Power.cpp");
    let helper = sub.join("Helper.cc");
    let legacy_c = sub.join("legacy.c");
    let header = inc.join("power.h");
    let private_c = module.join("key_embed.c");
    let binary_cpp = module.join("blob.cpp");
    let hidden_cpp = module.join(".hidden.cpp");
    fs::write(&active, "int main() { return 0; }\n").unwrap();
    fs::write(&helper, "int helper() { return 1; }\n").unwrap();
    fs::write(&legacy_c, "int legacy(void) { return 2; }\n").unwrap();
    fs::write(&header, "int helper();\n").unwrap();
    fs::write(
        &private_c,
        "const char *k = \"-----BEGIN PRIVATE KEY-----\";\n",
    )
    .unwrap();
    fs::write(&binary_cpp, b"int x = 0;\0binary").unwrap();
    fs::write(&hidden_cpp, "int hidden() { return 0; }\n").unwrap();

    for skip in [
        ".git",
        "out",
        "out_sys",
        "out_vnd",
        "out_hal",
        "out_krn",
        "build",
        "prebuilts",
        "node_modules",
    ] {
        let dir = module.join(skip);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ignored.cpp"), "int x = 0;\n").unwrap();
    }
    // Depth > 5 must be skipped.
    let deep = module.join("d1/d2/d3/d4/d5/d6");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("too_deep.cpp"), "int deep = 0;\n").unwrap();

    let active_args = synthesize_arguments(&root, &active, "cpp").unwrap();
    let out_dir = tempfile::tempdir().unwrap();
    let out_db = out_dir.path().join(DATABASE);
    let count = write_synthetic_db(
        &root,
        &active,
        &active_args,
        Some(&module),
        &out_db,
        &|| false,
    )
    .unwrap();
    assert_eq!(count, 3);

    let active_canon = canonical(&active).unwrap();
    let helper_canon = canonical(&helper).unwrap();
    let legacy_c_canon = canonical(&legacy_c).unwrap();
    let parsed: serde_json::Value =
        serde_json::from_slice(&fs::read(&out_db).unwrap()).unwrap();
    let arr = parsed.as_array().unwrap();
    assert_eq!(arr.len(), 3);
    assert_eq!(arr[0]["directory"].as_str(), root.to_str());
    assert_eq!(arr[0]["file"].as_str(), active_canon.to_str());
    assert_eq!(
        arr[0]["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect::<Vec<_>>(),
        active_args
    );

    let find_entry = |p: &Path| {
        arr.iter()
            .find(|row| row["file"].as_str() == p.to_str())
            .expect("expected entry")
    };
    let helper_row = find_entry(&helper_canon);
    let helper_args: Vec<&str> = helper_row["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(helper_args[0], "clang++");
    assert!(helper_args.contains(&"-std=gnu++17"), "{helper_args:?}");
    assert_eq!(
        &helper_args[helper_args.len() - 3..],
        ["-x", "c++", helper_canon.to_str().unwrap()].as_slice()
    );

    let c_row = find_entry(&legacy_c_canon);
    let c_args: Vec<&str> = c_row["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(c_args[0], "clang");
    assert!(c_args.contains(&"-std=gnu11"), "{c_args:?}");
    assert!(!c_args.contains(&"-std=gnu++17"), "{c_args:?}");
    assert_eq!(
        &c_args[c_args.len() - 3..],
        ["-x", "c", legacy_c_canon.to_str().unwrap()].as_slice()
    );

    let raw = serde_json::to_string(&parsed).unwrap();
    for forbidden_name in [
        "ignored.cpp",
        "key_embed.c",
        "blob.cpp",
        ".hidden.cpp",
        "too_deep.cpp",
        "power.h",
    ] {
        assert!(
            !raw.contains(forbidden_name),
            "leaked {forbidden_name}: {raw}"
        );
    }

    // Cancelled returns Err(Failure::Unavailable).
    let cancelled_db = out_dir.path().join("cancelled.json");
    assert!(matches!(
        write_synthetic_db(
            &root,
            &active,
            &active_args,
            Some(&module),
            &cancelled_db,
            &|| true
        ),
        Err(Failure::Unavailable)
    ));
}

#[test]
fn detects_nested_aosp_base_and_synthesizes_includes_and_soong_db() {
    let tmp = tempfile::tempdir().unwrap();
    let base = canonical(tmp.path()).unwrap();
    let root = base.join("operation");
    let alps = root.join("alps");
    let hidl_inc = alps.join("system/libhidl/transport/include");
    let libutils_inc = alps.join("system/core/libutils/include");
    let mtk_hw_inc = alps.join("vendor/mediatek/proprietary/hardware/libpowerhal/include");
    let custom_inc = alps.join("custom_mod/include");
    let soong_gen_inc = alps.join(
        "out/soong/.intermediates/hardware/interfaces/power/1.3/android.hardware.power@1.3_genc++_headers/gen",
    );
    let bp_shared_inc = alps.join("vendor/mediatek/shared/inc");
    let svc_dir = alps.join("vendor/mediatek/power/service");
    let main_dir = svc_dir.join("main");
    for d in [
        hidl_inc.join("hidl"),
        libutils_inc.clone(),
        mtk_hw_inc.join("powerhal"),
        custom_inc.join("custom_mod"),
        soong_gen_inc.join("android/hardware/power/1.3"),
        bp_shared_inc.clone(),
        main_dir.clone(),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(
        hidl_inc.join("hidl/HidlTransportSupport.h"),
        "namespace android::hardware { void joinRpcThreadpool(); }\n",
    )
    .unwrap();
    fs::write(
        mtk_hw_inc.join("powerhal/PowerHal.h"),
        "struct PowerHal {};\n",
    )
    .unwrap();
    fs::write(custom_inc.join("custom_mod/extra.h"), "int extra();\n").unwrap();
    fs::write(
        soong_gen_inc.join("android/hardware/power/1.3/IPower.h"),
        "struct IPower {};\n",
    )
    .unwrap();
    fs::write(
        svc_dir.join("Android.bp"),
        r#"
        cc_binary {
            name: "mtk-power-service",
            include_dirs: ["vendor/mediatek/shared/inc"],
        }
        "#,
    )
    .unwrap();

    let service_cpp = main_dir.join("service.cpp");
    fs::write(
        &service_cpp,
        "#include <hidl/HidlTransportSupport.h>\n\
         #include <powerhal/PowerHal.h>\n\
         #include <custom_mod/extra.h>\n\
         #include <android/hardware/power/1.3/IPower.h>\n\
         int main() { android::hardware::joinRpcThreadpool(); return 0; }\n",
    )
    .unwrap();

    // Outermost AOSP base below `root` is `operation/alps`.
    assert_eq!(detect_aosp_base(&root, &service_cpp), alps);

    let args = synthesize_arguments(&root, &service_cpp, "cpp").unwrap();
    let has_inc = |p: &Path| {
        let s = canonical(p).unwrap().display().to_string();
        args.windows(2).any(|pair| pair[0] == "-I" && pair[1] == s)
    };
    assert!(
        has_inc(&hidl_inc),
        "missing hidl transport include: {args:?}"
    );
    assert!(has_inc(&libutils_inc), "missing libutils include: {args:?}");
    assert!(
        has_inc(&bp_shared_inc),
        "missing Android.bp include_dirs under alps: {args:?}"
    );
    assert!(
        has_inc(&mtk_hw_inc),
        "missing mtk vendor hardware include: {args:?}"
    );
    assert!(has_inc(&custom_inc), "missing first-seg include: {args:?}");
    assert!(
        has_inc(&soong_gen_inc),
        "missing soong intermediates include: {args:?}"
    );
    assert!(args.contains(&"-D__ANDROID__".to_owned()), "{args:?}");

    // Android.mk `$(TOP)` resolves against `aosp_base` (`alps`).
    let mk_dir = alps.join("vendor/mediatek/legacy");
    fs::create_dir_all(&mk_dir).unwrap();
    fs::write(
        mk_dir.join("Android.mk"),
        "LOCAL_C_INCLUDES += $(TOP)/vendor/mediatek/shared/inc\n",
    )
    .unwrap();
    let legacy_c = mk_dir.join("legacy.c");
    fs::write(&legacy_c, "int f(void) { return 0; }\n").unwrap();
    let mk_args = synthesize_arguments(&root, &legacy_c, "c").unwrap();
    let bp_shared_str = canonical(&bp_shared_inc).unwrap().display().to_string();
    assert!(
        mk_args
            .windows(2)
            .any(|pair| pair[0] == "-I" && pair[1] == bp_shared_str),
        "missing Android.mk $(TOP) include under alps: {mk_args:?}"
    );

    // `path()` discovers Soong compdb under `alps` when `root = operation`.
    let soong_dir = alps.join("out/soong/development/ide/compdb");
    fs::create_dir_all(&soong_dir).unwrap();
    let soong_db = soong_dir.join(DATABASE);
    fs::write(&soong_db, "[]").unwrap();
    assert_eq!(
        path(&root, &service_cpp).as_deref(),
        Some(soong_db.as_path())
    );

    // `build/envsetup.sh` + `vendor/` also marks an AOSP base; absent markers fall back to `root`.
    let env_root = base.join("env_workspace");
    let env_alps = env_root.join("alps");
    let env_file = env_alps.join("vendor/demo/main.cpp");
    fs::create_dir_all(env_alps.join("build/make")).unwrap();
    fs::create_dir_all(env_file.parent().unwrap()).unwrap();
    fs::write(env_alps.join("build/make/envsetup.sh"), "# envsetup\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        env_alps.join("build/make/envsetup.sh"),
        env_alps.join("build/envsetup.sh"),
    )
    .unwrap();
    #[cfg(not(unix))]
    fs::write(env_alps.join("build/envsetup.sh"), "# envsetup\n").unwrap();
    fs::write(&env_file, "int main() { return 0; }\n").unwrap();
    assert_eq!(detect_aosp_base(&env_root, &env_file), env_alps);

    let plain_root = base.join("plain_repo");
    let plain_file = plain_root.join("src/main.cpp");
    fs::create_dir_all(plain_file.parent().unwrap()).unwrap();
    fs::write(&plain_file, "int main() { return 0; }\n").unwrap();
    assert_eq!(detect_aosp_base(&plain_root, &plain_file), plain_root);
}

#[test]
fn normalizes_two_token_target_flag_and_rejects_invalid_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canonical(tmp.path()).unwrap();
    let file = root.join("service.cpp");
    fs::write(&file, "int main() { return 0; }\n").unwrap();
    let entry = Entry {
        directory: root.clone(),
        file: file.clone(),
        arguments: Some(
            [
                "prebuilts/clang/host/linux-x86/clang-r487747c/bin/clang++",
                "-target",
                "aarch64-linux-android34",
                "-target",
                "bad;triple",
                "-std=gnu++20",
                "-c",
                "service.cpp",
            ]
            .map(String::from)
            .to_vec(),
        ),
        command: None,
    };
    let rebuilt = flags(entry, &root, &file, "cpp").unwrap();
    assert!(
        rebuilt.contains(&"--target=aarch64-linux-android34".to_owned()),
        "{rebuilt:?}"
    );
    assert!(
        !rebuilt.iter().any(|a| a.contains("bad;triple")),
        "{rebuilt:?}"
    );
}

#[test]
fn diagnoses_split_build_out_krn_and_resolves_subdir_aosp_includes() {
    let tmp = tempfile::tempdir().unwrap();
    let base = canonical(tmp.path()).unwrap();

    // Split-build `out_krn/.../KERNEL_OBJ` discovery in `diagnose()`.
    let krn_root = base.join("mtk_alps");
    let drv_dir = krn_root.join("kernel-5.15/drivers/misc");
    let obj_dir = krn_root.join("out_krn/target/product/demo/obj/KERNEL_OBJ/drivers/misc");
    fs::create_dir_all(&drv_dir).unwrap();
    fs::create_dir_all(&obj_dir).unwrap();
    let drv_c = drv_dir.join("demo.c");
    fs::write(&drv_c, "int x;").unwrap();
    fs::write(obj_dir.join(".demo.o.cmd"), "cmd_demo").unwrap();
    let msg = diagnose(&krn_root, &drv_c);
    assert!(msg.contains("KERNEL_OBJ"), "{msg}");
    assert!(
        msg.contains("out_krn/target/product/demo/obj/KERNEL_OBJ"),
        "{msg}"
    );

    // Curated AOSP common dirs include libsystem and libhardware/modules.
    let aosp = base.join("aosp_full");
    let libsys = aosp.join("system/core/libsystem/include");
    let hw_mod = aosp.join("hardware/libhardware/modules/include");
    let ndk_plat = aosp.join("frameworks/native/libs/binder/ndk/include_platform");
    let src_dir = aosp.join("vendor/demo");
    for d in [&libsys, &hw_mod, &ndk_plat, &src_dir] {
        fs::create_dir_all(d).unwrap();
    }
    let demo_cpp = src_dir.join("demo.cpp");
    fs::write(&demo_cpp, "int main() { return 0; }\n").unwrap();
    let args = synthesize_arguments(&aosp, &demo_cpp, "cpp").unwrap();
    for inc in [&libsys, &hw_mod, &ndk_plat] {
        let s = canonical(inc).unwrap().display().to_string();
        assert!(
            args.windows(2).any(|p| p[0] == "-I" && p[1] == s),
            "missing {}: {args:?}",
            inc.display()
        );
    }

    // Subdirectory root `alps/vendor/mediatek` still finds `proprietary/hardware/*/include`.
    let sub_root = base.join("alps/vendor/mediatek");
    let mtk_inc = sub_root.join("proprietary/hardware/libmtkfoo/include");
    let pkg_dir = sub_root.join("packages/app");
    fs::create_dir_all(mtk_inc.join("mtkfoo")).unwrap();
    fs::create_dir_all(&pkg_dir).unwrap();
    fs::write(mtk_inc.join("mtkfoo/foo.h"), "int foo();\n").unwrap();
    let pkg_cpp = pkg_dir.join("app.cpp");
    fs::write(&pkg_cpp, "#include <mtkfoo/foo.h>\nint main() { return foo(); }\n").unwrap();
    let sub_args = synthesize_arguments(&sub_root, &pkg_cpp, "cpp").unwrap();
    let mtk_inc_s = canonical(&mtk_inc).unwrap().display().to_string();
    assert!(
        sub_args
            .windows(2)
            .any(|p| p[0] == "-I" && p[1] == mtk_inc_s),
        "missing sibling MTK include under subdir root: {sub_args:?}"
    );

    // Subdirectory root named `hardware` scans its own child `include/` directories.
    let hw_root = base.join("alps/vendor/mediatek/proprietary/hardware");
    let sibling_inc = hw_root.join("libbar/include");
    let consumer_dir = hw_root.join("consumer/src");
    fs::create_dir_all(sibling_inc.join("bar")).unwrap();
    fs::create_dir_all(&consumer_dir).unwrap();
    fs::write(sibling_inc.join("bar/bar.h"), "int bar();\n").unwrap();
    let consumer_cpp = consumer_dir.join("c.cpp");
    fs::write(
        &consumer_cpp,
        "#include <bar/bar.h>\nint main() { return bar(); }\n",
    )
    .unwrap();
    let hw_args = synthesize_arguments(&hw_root, &consumer_cpp, "cpp").unwrap();
    let sibling_inc_s = canonical(&sibling_inc).unwrap().display().to_string();
    assert!(
        hw_args
            .windows(2)
            .any(|p| p[0] == "-I" && p[1] == sibling_inc_s),
        "missing child include when root itself is `hardware`: {hw_args:?}"
    );
}
