//! Cross-module integration tests for the Android full-stack Java/Kotlin/AIDL/JNI suite.

use super::{aidl, classpath, cpp_to_jni, fallback, imports, jni_to_cpp, jvm_tune, syntax};
use std::path::{Path, PathBuf};

#[test]
fn jni_round_trip_java_to_cpp_and_back() {
    let java_src = r#"
package com.android.server.power;

public class PowerManagerService {
    private static native void nativeSetPowerMode(int mode, boolean enabled);
}
"#;
    let sym = syntax::find_declaration(java_src, "nativeSetPowerMode", false).unwrap();
    assert!(sym.is_native);
    assert_eq!(sym.kind, syntax::JavaSymbolKind::NativeMethod);

    let parsed = imports::parse_imports(java_src);
    let mangled = jni_to_cpp::jni_symbol_names(
        parsed.package.as_deref(),
        "PowerManagerService",
        "nativeSetPowerMode",
    );
    assert!(mangled.contains(&"Java_com_android_server_power_PowerManagerService_nativeSetPowerMode".to_owned()));

    let cpp_src = r#"
extern "C" JNIEXPORT void JNICALL
Java_com_android_server_power_PowerManagerService_nativeSetPowerMode(JNIEnv*, jclass, jint, jboolean) {}
"#;
    let hits = jni_to_cpp::search_cpp_source(
        cpp_src,
        Path::new("jni/PowerManagerService.cpp"),
        &mangled,
        "nativeSetPowerMode",
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].matched_form, jni_to_cpp::JniMatchForm::MangledExport);

    let back = cpp_to_jni::parse_jni_export(&mangled[0]).unwrap();
    assert_eq!(back.package, "com.android.server.power");
    assert_eq!(back.class_name, "PowerManagerService");
    assert_eq!(back.method, "nativeSetPowerMode");
    assert!(
        back.relative_paths
            .contains(&"com/android/server/power/PowerManagerService.java".to_owned())
    );
    let pos = cpp_to_jni::find_java_native_method(java_src, &back.method).unwrap();
    assert_eq!(pos.0, sym.line);
}

#[test]
fn imports_feed_fast_fallback_locator() {
    let caller = r#"
package com.vendor.app;
import com.android.internal.util.FooHelper;
class Main { void run() { FooHelper.go(); } }
"#;
    let target = "package com.android.internal.util;\npublic class FooHelper {}\n";
    let parsed = imports::parse_imports(caller);
    let rels = imports::candidate_relative_paths("FooHelper", &parsed);
    let root = PathBuf::from("/aosp/frameworks/base/core/java");
    let expected = root.join("com/android/internal/util/FooHelper.java");
    let matches = fallback::resolve_via_candidates(
        "FooHelper",
        &rels,
        std::slice::from_ref(&root),
        |p| (p == expected).then(|| target.to_owned()),
        || false,
    );
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path, expected);
    assert_eq!(matches[0].line, 2);
}

#[test]
fn aidl_stub_resolves_to_source_and_skips_generated_paths() {
    let iref = aidl::parse_interface_ref(
        "IMtkPower.Stub",
        &["import vendor.mediatek.hardware.mtkpower.IMtkPower;".to_owned()],
    )
    .unwrap();
    assert!(iref.is_generated_stub);
    let paths = aidl::candidate_interface_paths(&iref);
    assert_eq!(paths, vec!["vendor/mediatek/hardware/mtkpower/IMtkPower.aidl"]);
    assert!(aidl::is_generated_stub_path(Path::new(
        "out/soong/.intermediates/vendor/mediatek/IMtkPower.java"
    )));
    assert!(!aidl::is_generated_stub_path(Path::new(
        "vendor/mediatek/hardware/mtkpower/IMtkPower.aidl"
    )));
    let pos = aidl::find_declaration_in_interface(
        "package vendor.mediatek.hardware.mtkpower;\noneway interface IMtkPower {\n  void mtkPowerHint(int hint, int data);\n}\n",
        "IMtkPower",
        Some("mtkPowerHint"),
    );
    assert_eq!(pos, Some((3, 8)));
}

#[test]
fn jvm_plan_and_soong_metadata_compose_cleanly() {
    let plan = jvm_tune::recommend_jvm_plan(
        Some(65_536),
        Some(16),
        jvm_tune::JavaProjectScale::AospModule,
        None,
    );
    assert_eq!(plan.xmx_mb, 2048);
    assert!(plan.use_g1gc);

    let tmp = tempfile::tempdir().unwrap();
    let scratch = tmp.path().join("scratch");
    let src = tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let spec = classpath::ClasspathSpec {
        project_name: "SystemUI".into(),
        src_dirs: vec![src],
        lib_jars: vec![],
        src_jars: vec![],
        output_dir: scratch.join("bin"),
        jre_name: None,
    };
    let (proj, cp) = classpath::write_eclipse_metadata(&scratch, &spec).unwrap();
    assert!(proj.is_file());
    assert!(cp.is_file());
}

#[test]
fn dispatch_handles_java_same_file_import_aidl_and_bidirectional_jni() {
    use super::dispatch::try_fast_navigate;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let java_dir = root.join("frameworks/base/core/java/android/net");
    let jni_dir = root.join("frameworks/base/core/jni");
    let aidl_dir = root.join("frameworks/base/core/java/vendor/power");
    std::fs::create_dir_all(&java_dir).unwrap();
    std::fs::create_dir_all(&jni_dir).unwrap();
    std::fs::create_dir_all(&aidl_dir).unwrap();

    let cfg_path = "frameworks/base/core/java/android/net/InterfaceConfiguration.java";
    let cfg_src = concat!(
        "package android.net;\n",
        "import vendor.power.IMtkPower;\n",
        "public class InterfaceConfiguration {\n",
        "    private static void validateFlag(String flag) {}\n",
        "    private native void nativeApply();\n",
        "    void test() { validateFlag(\"up\"); IMtkPower.Stub s = null; nativeApply(); }\n",
        "}\n",
    );
    std::fs::write(root.join(cfg_path), cfg_src).unwrap();

    let aidl_src = "package vendor.power;\noneway interface IMtkPower {\n    void hint(int id);\n}\n";
    std::fs::write(aidl_dir.join("IMtkPower.aidl"), aidl_src).unwrap();

    let cpp_path = "frameworks/base/core/jni/android_net_InterfaceConfiguration.cpp";
    let cpp_src = concat!(
        "extern \"C\" JNIEXPORT void JNICALL\n",
        "Java_android_net_InterfaceConfiguration_nativeApply(JNIEnv*, jobject) {}\n",
    );
    std::fs::write(root.join(cpp_path), cpp_src).unwrap();

    // 1. Same-file Java method (validateFlag)
    let hit = try_fast_navigate(root, cfg_path, cfg_src, 5, 18, "validateFlag", &|| false).unwrap();
    assert_eq!(hit.items[0].path, cfg_path);
    assert_eq!(hit.items[0].line, 4);

    // 2. AIDL stub -> real `.aidl` source
    let aidl_hit = try_fast_navigate(root, cfg_path, cfg_src, 5, 42, "IMtkPower.Stub", &|| false).unwrap();
    assert_eq!(
        aidl_hit.items[0].path,
        "frameworks/base/core/java/vendor/power/IMtkPower.aidl"
    );
    assert_eq!(aidl_hit.items[0].line, 2);

    // 3. JNI Java -> C++
    let jni_fwd = try_fast_navigate(root, cfg_path, cfg_src, 5, 62, "nativeApply", &|| false).unwrap();
    assert_eq!(jni_fwd.items[0].path, cpp_path);
    assert_eq!(jni_fwd.items[0].line, 2);

    // 4. Reverse JNI C++ -> Java
    let jni_back = try_fast_navigate(
        root,
        cpp_path,
        cpp_src,
        1,
        10,
        "Java_android_net_InterfaceConfiguration_nativeApply",
        &|| false,
    )
    .unwrap();
    assert_eq!(jni_back.items[0].path, cfg_path);
    assert_eq!(jni_back.items[0].line, 5);
}

#[test]
fn dispatch_resolves_inherited_kotlin_and_java_methods_via_supertype_chain() {
    use super::dispatch::{extract_supertypes, try_fast_navigate};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let drawable_dir = root.join("frameworks/base/graphics/java/android/graphics/drawable");
    let app_dir = root.join("packages/apps/Egg/src/egg/paint");
    std::fs::create_dir_all(&drawable_dir).unwrap();
    std::fs::create_dir_all(&app_dir).unwrap();

    let drawable_path = "frameworks/base/graphics/java/android/graphics/drawable/Drawable.java";
    std::fs::write(
        root.join(drawable_path),
        concat!(
            "package android.graphics.drawable;\n",
            "public abstract class Drawable extends BaseDraw {\n",
            "    public void invalidateSelf() {}\n",
            "}\n",
        ),
    )
    .unwrap();
    // BaseDraw cycles back to Drawable to verify cycle protection.
    let base_path = "frameworks/base/graphics/java/android/graphics/drawable/BaseDraw.java";
    std::fs::write(
        root.join(base_path),
        concat!(
            "package android.graphics.drawable;\n",
            "public abstract class BaseDraw extends Drawable {\n",
            "    public void baseOnlyHelper() {}\n",
            "}\n",
        ),
    )
    .unwrap();

    let kt_path = "packages/apps/Egg/src/egg/paint/BrushPropertyDrawable.kt";
    let kt_src = concat!(
        "package egg.paint\n",
        "import android.graphics.drawable.Drawable\n",
        "class BrushPropertyDrawable : Drawable() {\n",
        "    fun bump() {\n",
        "        invalidateSelf()\n",
        "        baseOnlyHelper()\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(kt_path), kt_src).unwrap();

    assert_eq!(extract_supertypes(kt_src, true), vec!["Drawable"]);

    // 1-hop Kotlin `: Drawable()` -> Java `Drawable.invalidateSelf()`
    let hit = try_fast_navigate(root, kt_path, kt_src, 4, 10, "invalidateSelf", &|| false).unwrap();
    assert_eq!(hit.items[0].path, drawable_path);
    assert_eq!(hit.items[0].line, 3);
    assert!(hit.note.contains("Drawable"));

    // 2-hop Kotlin -> Drawable -> BaseDraw.baseOnlyHelper()
    let hit2 = try_fast_navigate(root, kt_path, kt_src, 5, 10, "baseOnlyHelper", &|| false).unwrap();
    assert_eq!(hit2.items[0].path, base_path);
    assert_eq!(hit2.items[0].line, 3);

    // Non-existent method terminates cleanly even with Drawable <-> BaseDraw cycle.
    assert!(try_fast_navigate(root, kt_path, kt_src, 4, 0, "noSuchMethod", &|| false).is_none());
}
