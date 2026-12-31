use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "jni_to_cpp_test_{}_{}_{}",
            std::process::id(),
            label,
            id
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn jni_escape_handles_spec_sequences_and_utf16() {
    assert_eq!(jni_escape("plain123"), "plain123");
    assert_eq!(jni_escape("a_b"), "a_1b");
    assert_eq!(jni_escape("Ljava/lang/String;"), "Ljava_0002flang_0002fString_2");
    assert_eq!(jni_escape("[I"), "_3I");
    assert_eq!(jni_escape("Outer$Inner"), "Outer_00024Inner");
    // BMP non-ASCII: é (U+00E9) and 中 (U+4E2D)
    assert_eq!(jni_escape("café"), "caf_000e9");
    assert_eq!(jni_escape("中"), "_04e2d");
    // Supplementary plane char (UTF-16 surrogate pair): U+1F600 -> D83D DE00
    assert_eq!(jni_escape("😀"), "_0d83d_0de00");
    // Lowercase hex check
    assert_eq!(jni_escape("A_B;C[D$E"), "A_1B_2C_3D_00024E");
}

#[test]
fn jni_symbol_names_formats_packages_nested_classes_and_edge_cases() {
    assert_eq!(
        jni_symbol_names(Some("com.example.app"), "MainActivity", "native_init"),
        vec!["Java_com_example_app_MainActivity_native_1init"]
    );
    assert_eq!(
        jni_symbol_names(Some("com/example/app"), "Foo", "bar"),
        vec!["Java_com_example_app_Foo_bar"]
    );
    assert_eq!(
        jni_symbol_names(None, "Foo", "bar"),
        vec!["Java_Foo_bar"]
    );
    assert_eq!(
        jni_symbol_names(Some(""), "Foo", "bar"),
        vec!["Java_Foo_bar"]
    );
    assert_eq!(
        jni_symbol_names(Some("com.example"), "Outer.Inner", "compute"),
        vec![
            "Java_com_example_Outer_00024Inner_compute",
            "Java_com_example_Outer_Inner_compute",
        ]
    );
    assert_eq!(
        jni_symbol_names(Some("com.example"), "Outer.Mid.Inner", "run"),
        vec![
            "Java_com_example_Outer_00024Mid_00024Inner_run",
            "Java_com_example_Outer_Mid_Inner_run",
        ]
    );
    assert_eq!(
        jni_symbol_names(Some("com.example"), "Outer$Inner", "run"),
        vec!["Java_com_example_Outer_00024Inner_run"]
    );
    assert_eq!(
        jni_symbol_names(Some("com.my_pkg"), "Foo_Bar", "do_work"),
        vec!["Java_com_my_1pkg_Foo_1Bar_do_1work"]
    );
    assert!(jni_symbol_names(Some("com.example"), "", "bar").is_empty());
    assert!(jni_symbol_names(Some("com.example"), "Foo", "").is_empty());
}

#[test]
fn search_cpp_source_finds_mangled_exports_and_skips_comments_and_strings() {
    let src = r#"// JNIEXPORT void JNICALL Java_com_example_Foo_bar(JNIEnv*, jobject) {}
/*
 * Java_com_example_Foo_bar(JNIEnv* env, jobject thiz) {}
 */
const char* kLog = "Java_com_example_Foo_bar(env, obj)";
const char* kRaw = R"tag(Java_com_example_Foo_bar(env, obj))tag";
void my_Java_com_example_Foo_bar(JNIEnv* env) {}
void Java_com_example_Foo_barExtra(JNIEnv* env) {}
void Java_com_example_Foo_bar_1extra(JNIEnv* env) {}
void caller(JNIEnv* env, jobject obj) {
    return Java_com_example_Foo_bar(env, obj);
}
extern "C" JNIEXPORT jint JNICALL
Java_com_example_Foo_bar(JNIEnv* env, jobject thiz) {
    return 42;
}
extern "C" JNIEXPORT void JNICALL Java_com_example_Foo_bar__Ljava_lang_String_2(JNIEnv* env, jobject thiz, jstring s) {}
extern "C" JNIEXPORT void JNICALL Java_com_example_Foo_bar(JNIEnv* env, jobject thiz);
"#;
    let names = jni_symbol_names(Some("com.example"), "Foo", "bar");
    let hits = search_cpp_source(src, Path::new("foo.cpp"), &names, "bar");
    assert_eq!(
        hits,
        vec![
            JniCppHit {
                path: PathBuf::from("foo.cpp"),
                line: 14,
                col: 1,
                matched_form: JniMatchForm::MangledExport,
            },
            JniCppHit {
                path: PathBuf::from("foo.cpp"),
                line: 17,
                col: 35,
                matched_form: JniMatchForm::MangledExport,
            },
            JniCppHit {
                path: PathBuf::from("foo.cpp"),
                line: 18,
                col: 35,
                matched_form: JniMatchForm::MangledExport,
            },
        ]
    );
}

#[test]
fn search_cpp_source_finds_nested_class_exports() {
    let src = "JNIEXPORT void JNICALL Java_com_example_Outer_00024Inner_ping(JNIEnv* env, jclass cls) {}\n";
    let names = jni_symbol_names(Some("com.example"), "Outer.Inner", "ping");
    let hits = search_cpp_source(src, Path::new("inner.c"), &names, "ping");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 1);
    assert_eq!(hits[0].col, 24);
    assert_eq!(hits[0].matched_form, JniMatchForm::MangledExport);
}

#[test]
fn search_cpp_source_finds_brace_native_method_table_entries() {
    let src = r#"
// { "nativeDoWork", "(I)V", (void*)nativeDoWork },
const char* msg = "{ \"nativeDoWork\", \"(I)V\", (void*)nativeDoWork }";
static const JNINativeMethod kNonMatch[] = {
    { "nativeDoWork", "not_a_sig", (void*)bad },
    { "nativeDoWork", "()V" },
};
static const JNINativeMethod gMethods[] = {
    { "nativeDoWork", "(ILjava/lang/String;)Z", (void*)nativeDoWork },
    {
        "nativeDoWork",
        "(" "Ljava/lang/String;" ")V",
        reinterpret_cast<void*>(nativeDoWorkStr)
    },
    { .name = "nativeDoWork", .signature = "()V", .fnPtr = (void*)nativeDoWorkZero },
};
"#;
    let hits = search_cpp_source(src, Path::new("reg.cpp"), &[], "nativeDoWork");
    assert_eq!(
        hits,
        vec![
            JniCppHit {
                path: PathBuf::from("reg.cpp"),
                line: 9,
                col: 7,
                matched_form: JniMatchForm::NativeMethodTable,
            },
            JniCppHit {
                path: PathBuf::from("reg.cpp"),
                line: 11,
                col: 9,
                matched_form: JniMatchForm::NativeMethodTable,
            },
            JniCppHit {
                path: PathBuf::from("reg.cpp"),
                line: 15,
                col: 15,
                matched_form: JniMatchForm::NativeMethodTable,
            },
        ]
    );
}

#[test]
fn search_cpp_source_finds_make_jni_and_native_method_macros() {
    let src = r#"#define NATIVE_METHOD(cls, name, sig) { #name, sig, (void*)cls##_##name }
// NATIVE_METHOD(Foo, bar, "()V"),
// MAKE_JNI_NATIVE_METHOD("bar", "()V", Foo_bar),
static const JNINativeMethod gMethods[] = {
    MAKE_JNI_NATIVE_METHOD("bar", "(I)V", Foo_bar),
    NATIVE_METHOD(Foo, bar, "()V"),
    FAST_NATIVE_METHOD(Foo, bar, "(I)I"),
    OVERLOADED_NATIVE_METHOD(Foo, bar, "(J)V", Foo_bar_J),
    NATIVE_METHOD(Foo, barBaz, "()V"),
    NATIVE_METHOD(Foo, "bar", "()Z"),
};
"#;
    let hits = search_cpp_source(src, Path::new("macros.cpp"), &[], "bar");
    assert_eq!(
        hits,
        vec![
            JniCppHit {
                path: PathBuf::from("macros.cpp"),
                line: 5,
                col: 28,
                matched_form: JniMatchForm::NativeMethodTable,
            },
            JniCppHit {
                path: PathBuf::from("macros.cpp"),
                line: 6,
                col: 24,
                matched_form: JniMatchForm::NativeMethodTable,
            },
            JniCppHit {
                path: PathBuf::from("macros.cpp"),
                line: 7,
                col: 29,
                matched_form: JniMatchForm::NativeMethodTable,
            },
            JniCppHit {
                path: PathBuf::from("macros.cpp"),
                line: 8,
                col: 35,
                matched_form: JniMatchForm::NativeMethodTable,
            },
            JniCppHit {
                path: PathBuf::from("macros.cpp"),
                line: 10,
                col: 24,
                matched_form: JniMatchForm::NativeMethodTable,
            },
        ]
    );
}

#[test]
fn search_cpp_source_handles_unicode_columns_and_crlf() {
    let src = "/* 中文注释 */\r\n/* 前缀 */ extern \"C\" void Java_com_example_Foo_bar(JNIEnv* e) {}\r\n";
    let names = jni_symbol_names(Some("com.example"), "Foo", "bar");
    let hits = search_cpp_source(src, Path::new("u.cpp"), &names, "bar");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 2);
    // "/* 前缀 */ extern \"C\" void " is 25 Unicode chars -> col 26
    assert_eq!(hits[0].col, 26);
}

#[test]
fn search_cpp_source_handles_char_literals_with_quotes() {
    let src = "char q = '\"';\nJNIEXPORT void JNICALL Java_com_example_Foo_bar(JNIEnv* e) {}\n";
    let names = jni_symbol_names(Some("com.example"), "Foo", "bar");
    let hits = search_cpp_source(src, Path::new("q.c"), &names, "bar");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 2);
}

#[test]
fn scan_jni_dir_filters_extensions_and_skipped_dirs() {
    let tmp = TempDir::new("filter");
    let root = tmp.path();

    for d in ["src", "inc", "out", ".git", "prebuilts", "node_modules"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    let mangled = jni_symbol_names(Some("com.example"), "Demo", "run");
    let def = "JNIEXPORT void JNICALL Java_com_example_Demo_run(JNIEnv* env, jobject obj) {}\n";
    let table = "static JNINativeMethod m[] = { { \"run\", \"()V\", (void*)runImpl } };\n";

    // Matching extensions
    fs::write(root.join("src/a.c"), def).unwrap();
    fs::write(root.join("src/b.cc"), def).unwrap();
    fs::write(root.join("src/c.cpp"), table).unwrap();
    fs::write(root.join("src/d.cxx"), def).unwrap();
    fs::write(root.join("inc/e.h"), def).unwrap();
    fs::write(root.join("inc/f.hpp"), def).unwrap();

    // Ignored extensions
    fs::write(root.join("src/ignore.java"), def).unwrap();
    fs::write(root.join("src/ignore.txt"), def).unwrap();
    fs::write(root.join("src/ignore.rs"), def).unwrap();

    // Skipped directories
    for d in ["out", ".git", "prebuilts", "node_modules"] {
        fs::write(root.join(d).join("skip.cpp"), def).unwrap();
    }

    let hits = scan_jni_dir(root, &mangled, "run", 100, || false);
    let mut files: Vec<&str> = hits
        .iter()
        .map(|h| h.path.file_name().unwrap().to_str().unwrap())
        .collect();
    files.sort();
    assert_eq!(files, vec!["a.c", "b.cc", "c.cpp", "d.cxx", "e.h", "f.hpp"]);
    assert!(hits.iter().any(|h| h.matched_form == JniMatchForm::MangledExport));
    assert!(hits.iter().any(|h| h.matched_form == JniMatchForm::NativeMethodTable));
}

#[test]
fn scan_jni_dir_respects_max_files_and_cancellation() {
    let tmp = TempDir::new("limits");
    let root = tmp.path();
    fs::create_dir_all(root.join("sub")).unwrap();
    let mangled = jni_symbol_names(Some("com.example"), "Demo", "run");
    let def = "JNIEXPORT void JNICALL Java_com_example_Demo_run(JNIEnv* env, jobject obj) {}\n";
    for i in 0..5 {
        fs::write(root.join("sub").join(format!("f{i}.cpp")), def).unwrap();
    }

    let capped = scan_jni_dir(root, &mangled, "run", 2, || false);
    assert_eq!(capped.len(), 2);

    let zero = scan_jni_dir(root, &mangled, "run", 0, || false);
    assert!(zero.is_empty());

    let canceled = scan_jni_dir(root, &mangled, "run", 100, || true);
    assert!(canceled.is_empty());
}
