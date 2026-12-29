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

#[test]
fn dispatch_resolves_receiver_member_calls_for_java_and_kotlin() {
    use super::dispatch::{extract_receiver_at, infer_receiver_types, try_fast_navigate};

    assert_eq!(extract_receiver_at("    view.setSelected(true);", 12), Some("view"));
    assert_eq!(extract_receiver_at("    view?.setSelected(true);", 13), Some("view"));
    assert_eq!(extract_receiver_at("    this.helper();", 10), Some("this"));
    assert_eq!(extract_receiver_at("    super.onCreate(null);", 12), Some("super"));
    assert_eq!(extract_receiver_at("    getView().setSelected(true);", 18), None);
    assert_eq!(extract_receiver_at("    setSelected(true);", 6), None);

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let view_dir = root.join("frameworks/base/core/java/android/view");
    let widget_dir = root.join("frameworks/base/core/java/android/widget");
    let app_dir = root.join("packages/EasterEgg/src/com/android/egg/paint");
    std::fs::create_dir_all(&view_dir).unwrap();
    std::fs::create_dir_all(&widget_dir).unwrap();
    std::fs::create_dir_all(&app_dir).unwrap();

    // Make View.java > 1 MiB to verify large AOSP framework files stay readable.
    let view_path = "frameworks/base/core/java/android/view/View.java";
    let mut view_src = String::from(concat!(
        "package android.view;\n",
        "public class View {\n",
        "    public void setSelected(boolean selected) {}\n",
        "    public static int generateViewId() { return 1; }\n",
    ));
    for _ in 0..24_000 {
        view_src.push_str("    // padding line to simulate full AOSP View.java size\n");
    }
    view_src.push_str("}\n");
    assert!(view_src.len() > 1024 * 1024);
    std::fs::write(root.join(view_path), &view_src).unwrap();

    std::fs::write(
        root.join("frameworks/base/core/java/android/view/ViewGroup.java"),
        concat!(
            "package android.view;\n",
            "public abstract class ViewGroup extends View {}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("frameworks/base/core/java/android/widget/LinearLayout.java"),
        concat!(
            "package android.widget;\n",
            "import android.view.ViewGroup;\n",
            "public class LinearLayout extends ViewGroup {}\n",
        ),
    )
    .unwrap();
    let painting_path = "packages/EasterEgg/src/com/android/egg/paint/Painting.kt";
    std::fs::write(
        root.join(painting_path),
        concat!(
            "package com.android.egg.paint\n",
            "class Painting {\n",
            "    fun clear() {}\n",
            "}\n",
        ),
    )
    .unwrap();

    let act_path = "packages/EasterEgg/src/com/android/egg/paint/PaintActivity.java";
    let act_src = concat!(
        "package com.android.egg.paint;\n",
        "import android.view.View;\n",
        "import android.widget.LinearLayout;\n",
        "public class PaintActivity {\n",
        "    private Painting painting = null;\n",
        "    private LinearLayout brushes = null;\n",
        "    public void onClick(View view) {\n",
        "        view.setSelected(true);\n",
        "        painting.clear();\n",
        "        brushes.setSelected(true);\n",
        "        View.generateViewId();\n",
        "    }\n",
        "    private void helper() {}\n",
        "    public void callHelper() { this.helper(); }\n",
        "}\n",
    );
    std::fs::write(root.join(act_path), act_src).unwrap();

    assert_eq!(infer_receiver_types(act_src, "view", 7, false), vec!["View"]);
    assert_eq!(infer_receiver_types(act_src, "painting", 8, false), vec!["Painting"]);

    // 1. Parameter receiver `view.setSelected(true)` -> >1 MiB View.java
    let hit = try_fast_navigate(root, act_path, act_src, 7, 16, "setSelected", &|| false).unwrap();
    assert_eq!(hit.items[0].path, view_path);
    assert_eq!(hit.items[0].line, 3);
    assert!(hit.note.contains("View.setSelected"));

    // 2. Field receiver `painting.clear()` -> same-package Kotlin class
    let hit_field = try_fast_navigate(root, act_path, act_src, 8, 19, "clear", &|| false).unwrap();
    assert_eq!(hit_field.items[0].path, painting_path);
    assert_eq!(hit_field.items[0].line, 3);

    // 3. Inherited receiver `brushes.setSelected(true)` -> LinearLayout -> ViewGroup -> View
    let hit_inh = try_fast_navigate(root, act_path, act_src, 9, 18, "setSelected", &|| false).unwrap();
    assert_eq!(hit_inh.items[0].path, view_path);
    assert_eq!(hit_inh.items[0].line, 3);
    assert!(hit_inh.note.contains("LinearLayout"));

    // 4. Static type call `View.generateViewId()`
    let hit_static = try_fast_navigate(root, act_path, act_src, 10, 16, "generateViewId", &|| false).unwrap();
    assert_eq!(hit_static.items[0].path, view_path);
    assert_eq!(hit_static.items[0].line, 4);

    // 5. `this.helper()` stays same-file
    let hit_this = try_fast_navigate(root, act_path, act_src, 13, 36, "helper", &|| false).unwrap();
    assert_eq!(hit_this.items[0].path, act_path);
    assert_eq!(hit_this.items[0].line, 13);

    // 6. Kotlin safe-call parameter + constructor initializer inference
    let kt_path = "packages/EasterEgg/src/com/android/egg/paint/Helper.kt";
    let kt_src = concat!(
        "package com.android.egg.paint\n",
        "import android.view.View\n",
        "class Helper {\n",
        "    fun setup(view: View?) {\n",
        "        view?.setSelected(true)\n",
        "        val p = Painting()\n",
        "        p.clear()\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(kt_path), kt_src).unwrap();
    assert_eq!(infer_receiver_types(kt_src, "view", 4, true), vec!["View"]);
    assert_eq!(infer_receiver_types(kt_src, "p", 6, true), vec!["Painting"]);

    let kt_hit = try_fast_navigate(root, kt_path, kt_src, 4, 16, "setSelected", &|| false).unwrap();
    assert_eq!(kt_hit.items[0].path, view_path);
    assert_eq!(kt_hit.items[0].line, 3);

    let kt_p = try_fast_navigate(root, kt_path, kt_src, 6, 12, "clear", &|| false).unwrap();
    assert_eq!(kt_p.items[0].path, painting_path);
    assert_eq!(kt_p.items[0].line, 3);
}

#[test]
fn dispatch_resolves_multiline_fluent_chained_calls() {
    use super::dispatch::{
        ReceiverChain, extract_method_return_type, extract_receiver_chain, try_fast_navigate,
    };

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let view_dir = root.join("frameworks/base/core/java/android/view");
    let app_dir = root.join("packages/apps/Demo/src/com/example/demo");
    std::fs::create_dir_all(&view_dir).unwrap();
    std::fs::create_dir_all(&app_dir).unwrap();

    let view_path = "frameworks/base/core/java/android/view/View.java";
    let view_src = concat!(
        "package android.view;\n",
        "public class View {\n",
        "    public ViewPropertyAnimator animate() {\n",
        "        return new ViewPropertyAnimator(this);\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(view_path), view_src).unwrap();

    let anim_path = "frameworks/base/core/java/android/view/ViewPropertyAnimator.java";
    let anim_src = concat!(
        "package android.view;\n",
        "public class ViewPropertyAnimator {\n",
        "    public ViewPropertyAnimator translationY(float value) { return this; }\n",
        "    public ViewPropertyAnimator alpha(float value) { return this; }\n",
        "    public ViewPropertyAnimator setDuration(long duration) { return this; }\n",
        "    public ViewPropertyAnimator withEndAction(Runnable runnable) { return this; }\n",
        "}\n",
    );
    std::fs::write(root.join(anim_path), anim_src).unwrap();

    let activity_path = "packages/apps/Demo/src/com/example/demo/DemoActivity.java";
    let activity_src = concat!(
        "package com.example.demo;\n",
        "import android.view.View;\n",
        "public class DemoActivity {\n",
        "    private View toolbar = null;\n",
        "    void hideBar(View bar) {\n",
        "        bar.animate()\n",
        "            .translationY(toolbar.getHeight()/2)\n",
        "            .alpha(0f) // fade out\n",
        "            .setDuration(150)\n",
        "            .withEndAction(() -> {});\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(activity_path), activity_src).unwrap();

    assert_eq!(
        extract_method_return_type(view_src, "animate", false).as_deref(),
        Some("ViewPropertyAnimator")
    );
    assert_eq!(
        extract_method_return_type(anim_src, "translationY", false).as_deref(),
        Some("ViewPropertyAnimator")
    );
    assert_eq!(
        extract_receiver_chain(activity_src, 9, 15),
        Some(ReceiverChain {
            base: "bar".into(),
            calls: vec![
                "animate".into(),
                "translationY".into(),
                "alpha".into(),
                "setDuration".into(),
            ],
        })
    );

    let hit = try_fast_navigate(
        root,
        activity_path,
        activity_src,
        9,
        15,
        "withEndAction",
        &|| false,
    )
    .unwrap();
    assert_eq!(hit.items[0].path, anim_path);
    assert_eq!(hit.items[0].line, 6);
    assert!(hit.note.contains("ViewPropertyAnimator.withEndAction"));
}

#[test]
fn dispatch_resolves_nested_interface_and_aosp_manager_service() {
    use super::dispatch::try_fast_navigate;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let app_dir = root.join("frameworks/base/core/java/android/app");
    let am_svc_dir = root.join("frameworks/base/services/core/java/com/android/server/am");
    let pac_dir = root.join("packages/apps/PacProcessor/src/com/android/pacprocessor");
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::create_dir_all(&am_svc_dir).unwrap();
    std::fs::create_dir_all(&pac_dir).unwrap();

    let am_path = "frameworks/base/core/java/android/app/ActivityManager.java";
    let am_src = concat!(
        "package android.app;\n",
        "public class ActivityManager {\n",
        "    public interface OnUidImportanceListener {\n",
        "        void onUidImportance(int uid, int importance);\n",
        "    }\n",
        "    public static IActivityManager getService() { return null; }\n",
        "    static final class UidObserver {\n",
        "        final OnUidImportanceListener mListener;\n",
        "        public void onUidStateChanged(int uid) {\n",
        "            mListener.onUidImportance(uid, 100);\n",
        "        }\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(am_path), am_src).unwrap();

    let am_svc_path =
        "frameworks/base/services/core/java/com/android/server/am/ActivityManagerService.java";
    std::fs::write(
        root.join(am_svc_path),
        concat!(
            "package com.android.server.am;\n",
            "public class ActivityManagerService {\n",
            "    public boolean stopServiceToken(int token) { return true; }\n",
            "}\n",
        ),
    )
    .unwrap();

    let pac_path = "packages/apps/PacProcessor/src/com/android/pacprocessor/PacService.java";
    let pac_src = concat!(
        "package com.android.pacprocessor;\n",
        "import android.app.ActivityManager;\n",
        "import android.app.IActivityManager;\n",
        "public class PacService {\n",
        "    private IActivityManager mService;\n",
        "    void done() {\n",
        "        ActivityManager.getService().stopServiceToken(1);\n",
        "        mService.stopServiceToken(2);\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(pac_path), pac_src).unwrap();

    // 1. Same-file nested interface member (`mListener.onUidImportance`).
    let hit_nested =
        try_fast_navigate(root, am_path, am_src, 9, 25, "onUidImportance", &|| false).unwrap();
    assert_eq!(hit_nested.items[0].path, am_path);
    assert_eq!(hit_nested.items[0].line, 4);
    assert!(hit_nested.note.contains("OnUidImportanceListener"));

    // 2. Chained `ActivityManager.getService().stopServiceToken(...)` -> ActivityManagerService.java
    let hit_chain =
        try_fast_navigate(root, pac_path, pac_src, 6, 40, "stopServiceToken", &|| false).unwrap();
    assert_eq!(hit_chain.items[0].path, am_svc_path);
    assert_eq!(hit_chain.items[0].line, 3);
    assert!(hit_chain.note.contains("ActivityManagerService"));

    // 3. Field `IActivityManager mService; mService.stopServiceToken(...)` -> ActivityManagerService.java
    let hit_field =
        try_fast_navigate(root, pac_path, pac_src, 7, 20, "stopServiceToken", &|| false).unwrap();
    assert_eq!(hit_field.items[0].path, am_svc_path);
    assert_eq!(hit_field.items[0].line, 3);

    // 4. AIDL fallback when Service file does not implement the symbol.
    let aidl_path = "frameworks/base/core/java/android/app/IActivityManager.aidl";
    std::fs::write(
        root.join(aidl_path),
        concat!(
            "package android.app;\n",
            "interface IActivityManager {\n",
            "    void aidlOnlyMethod();\n",
            "}\n",
        ),
    )
    .unwrap();
    let pac_src2 = concat!(
        "package com.android.pacprocessor;\n",
        "import android.app.IActivityManager;\n",
        "public class PacService {\n",
        "    private IActivityManager mService;\n",
        "    void call() { mService.aidlOnlyMethod(); }\n",
        "}\n",
    );
    let hit_aidl =
        try_fast_navigate(root, pac_path, pac_src2, 4, 28, "aidlOnlyMethod", &|| false).unwrap();
    assert_eq!(hit_aidl.items[0].path, aidl_path);
    assert_eq!(hit_aidl.items[0].line, 3);
    assert!(hit_aidl.note.contains("AIDL"));
}

#[test]
fn dispatch_resolves_enclosing_anonymous_class_and_kotlin_object_supertypes() {
    use super::dispatch::{extract_enclosing_supertypes, try_fast_navigate};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let os_dir = root.join("frameworks/base/core/java/android/os");
    let app_dir = root.join("frameworks/base/core/java/android/app");
    let fake_dir =
        root.join("frameworks/base/packages/FakeOemFeatures/src/com/android/fakeoemfeatures");
    std::fs::create_dir_all(&os_dir).unwrap();
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::create_dir_all(&fake_dir).unwrap();

    let handler_path = "frameworks/base/core/java/android/os/Handler.java";
    std::fs::write(
        root.join(handler_path),
        concat!(
            "package android.os;\n",
            "public class Handler {\n",
            "    public void handleMessage(Object msg) {}\n",
            "    public final boolean sendEmptyMessageDelayed(int what, long delay) { return true; }\n",
            "}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("frameworks/base/core/java/android/app/Application.java"),
        concat!(
            "package android.app;\n",
            "public class Application {\n",
            "    public void onCreate() {}\n",
            "}\n",
        ),
    )
    .unwrap();

    let fake_path =
        "frameworks/base/packages/FakeOemFeatures/src/com/android/fakeoemfeatures/FakeApp.java";
    let fake_src = concat!(
        "package com.android.fakeoemfeatures;\n",
        "import android.app.Application;\n",
        "import android.os.Handler;\n",
        "public class FakeApp extends Application {\n",
        "    final Handler mHandler = new Handler() {\n",
        "        @Override public void handleMessage(Object msg) {\n",
        "            sendEmptyMessageDelayed(1, 1000);\n",
        "            super.handleMessage(msg);\n",
        "        }\n",
        "    };\n",
        "}\n",
    );
    std::fs::write(root.join(fake_path), fake_src).unwrap();

    assert_eq!(
        extract_enclosing_supertypes(fake_src, 6, false),
        vec!["Handler", "Application"]
    );

    // Bare call inside `new Handler() { ... }` -> Handler.sendEmptyMessageDelayed
    let hit = try_fast_navigate(
        root,
        fake_path,
        fake_src,
        6,
        16,
        "sendEmptyMessageDelayed",
        &|| false,
    )
    .unwrap();
    assert_eq!(hit.items[0].path, handler_path);
    assert_eq!(hit.items[0].line, 4);
    assert!(hit.note.contains("Handler"));

    // `super.handleMessage(msg)` inside `new Handler() { ... }` -> Handler.handleMessage
    let hit_super =
        try_fast_navigate(root, fake_path, fake_src, 7, 20, "handleMessage", &|| false).unwrap();
    assert_eq!(hit_super.items[0].path, handler_path);
    assert_eq!(hit_super.items[0].line, 3);

    // Kotlin `object : Handler() { ... }` expression
    let kt_path =
        "frameworks/base/packages/FakeOemFeatures/src/com/android/fakeoemfeatures/FakeKt.kt";
    let kt_src = concat!(
        "package com.android.fakeoemfeatures\n",
        "import android.os.Handler\n",
        "class FakeKt {\n",
        "    val h = object : Handler() {\n",
        "        fun tick() {\n",
        "            sendEmptyMessageDelayed(1, 1000)\n",
        "        }\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(kt_path), kt_src).unwrap();
    assert_eq!(extract_enclosing_supertypes(kt_src, 5, true), vec!["Handler"]);
    let hit_kt = try_fast_navigate(
        root,
        kt_path,
        kt_src,
        5,
        16,
        "sendEmptyMessageDelayed",
        &|| false,
    )
    .unwrap();
    assert_eq!(hit_kt.items[0].path, handler_path);
    assert_eq!(hit_kt.items[0].line, 4);
}

#[test]
fn dispatch_resolves_nested_aosp_root_like_operation_alps() {
    use super::dispatch::try_fast_navigate;

    // Authorized project root wraps `operation/alps/` two levels above AOSP top-level dirs.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let io_dir = root.join("operation/alps/libcore/luni/src/main/java/libcore/io");
    let os_dir = root.join("operation/alps/frameworks/base/core/java/android/os");
    let am_svc_dir =
        root.join("operation/alps/frameworks/base/services/core/java/com/android/server/am");
    let app_dir = root.join(
        "operation/alps/frameworks/base/packages/PrintSpooler/src/com/android/printspooler/renderer",
    );
    std::fs::create_dir_all(&io_dir).unwrap();
    std::fs::create_dir_all(&os_dir).unwrap();
    std::fs::create_dir_all(&am_svc_dir).unwrap();
    std::fs::create_dir_all(&app_dir).unwrap();

    let io_path = "operation/alps/libcore/luni/src/main/java/libcore/io/IoUtils.java";
    std::fs::write(
        root.join(io_path),
        concat!(
            "package libcore.io;\n",
            "public final class IoUtils {\n",
            "    public static void closeQuietly(Object closeable) {}\n",
            "}\n",
        ),
    )
    .unwrap();
    let svc_path = "operation/alps/frameworks/base/services/core/java/com/android/server/am/ActivityManagerService.java";
    std::fs::write(
        root.join(svc_path),
        concat!(
            "package com.android.server.am;\n",
            "public class ActivityManagerService {\n",
            "    public boolean stopServiceToken(int token) { return true; }\n",
            "}\n",
        ),
    )
    .unwrap();

    let pdf_path = "operation/alps/frameworks/base/packages/PrintSpooler/src/com/android/printspooler/renderer/PdfManipulationService.java";
    let pdf_src = concat!(
        "package com.android.printspooler.renderer;\n",
        "import android.app.IActivityManager;\n",
        "import libcore.io.IoUtils;\n",
        "public class PdfManipulationService {\n",
        "    private IActivityManager mAm;\n",
        "    void close(Object src) {\n",
        "        IoUtils.closeQuietly(src);\n",
        "        mAm.stopServiceToken(1);\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(pdf_path), pdf_src).unwrap();

    let hit_io = try_fast_navigate(root, pdf_path, pdf_src, 6, 20, "closeQuietly", &|| false).unwrap();
    assert_eq!(hit_io.items[0].path, io_path);
    assert_eq!(hit_io.items[0].line, 3);

    let hit_svc =
        try_fast_navigate(root, pdf_path, pdf_src, 7, 16, "stopServiceToken", &|| false).unwrap();
    assert_eq!(hit_svc.items[0].path, svc_path);
    assert_eq!(hit_svc.items[0].line, 3);
}

#[test]
fn dispatch_does_not_match_top_level_call_site_as_nested_member() {
    use super::dispatch::try_fast_navigate;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let io_dir = root.join("libcore/ojluni/src/main/java/java/io");
    std::fs::create_dir_all(&io_dir).unwrap();

    let fs_path = "libcore/ojluni/src/main/java/java/io/FileSystem.java";
    std::fs::write(
        root.join(fs_path),
        concat!(
            "package java.io;\n",
            "abstract class FileSystem {\n",
            "    public abstract boolean createDirectory(File f);\n",
            "}\n",
        ),
    )
    .unwrap();

    let file_path = "libcore/ojluni/src/main/java/java/io/File.java";
    let file_src = concat!(
        "package java.io;\n",
        "public class File {\n",
        "    private static final FileSystem fs = null;\n",
        "    public boolean mkdir() {\n",
        "        return fs.createDirectory(this);\n",
        "    }\n",
        "}\n",
    );
    std::fs::write(root.join(file_path), file_src).unwrap();

    let hit =
        try_fast_navigate(root, file_path, file_src, 4, 22, "createDirectory", &|| false).unwrap();
    assert_eq!(hit.items[0].path, fs_path);
    assert_eq!(hit.items[0].line, 3);
}
