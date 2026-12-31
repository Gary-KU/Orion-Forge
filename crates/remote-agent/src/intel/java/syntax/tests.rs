use super::*;

fn names_and_kinds(
    src: &str,
    is_kotlin: bool,
) -> Vec<(String, JavaSymbolKind, Option<String>, bool)> {
    scan_symbols(src, is_kotlin)
        .into_iter()
        .map(|s| (s.name, s.kind, s.container, s.is_native))
        .collect()
}

#[test]
fn java_types_methods_native_and_fields() {
    let src = r#"
package com.example;

import java.util.List;

@SuppressWarnings("unchecked")
public class NativeBridge {
    private static final String TAG = "Bridge";
    int a = 1, b = 2;

    public NativeBridge() {}

    public static native void init(String path);
    private native <T> T invoke(String name, Object... args) throws Exception;
    public native byte[] readBytes(long handle, int len);

    public void run(int count) {
        if (count > 0) {
            for (int i = 0; i < count; i++) {
                while (false) {}
            }
        }
        switch (count) {
            case 1: return;
        }
        try {
            Object x = new Object();
        } catch (Exception e) {
            return;
        }
    }

    public interface Callback {
        void onDone(int code);
    }

    public enum Status {
        OK(0),
        ERR(1) {
            public String label() { return "error"; }
        };
        private final int code;
        Status(int code) { this.code = code; }
        public int code() { return code; }
    }

    public record Point(int x, int y) {
        public int sum() { return x + y; }
    }

    public @interface Marker {
        String value() default "";
    }
}
"#;
    let syms = names_and_kinds(src, false);
    assert!(syms.contains(&("NativeBridge".into(), JavaSymbolKind::Class, None, false)));
    assert!(syms.contains(&("TAG".into(), JavaSymbolKind::Field, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("a".into(), JavaSymbolKind::Field, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("b".into(), JavaSymbolKind::Field, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("init".into(), JavaSymbolKind::NativeMethod, Some("NativeBridge".into()), true)));
    assert!(syms.contains(&("invoke".into(), JavaSymbolKind::NativeMethod, Some("NativeBridge".into()), true)));
    assert!(syms.contains(&("readBytes".into(), JavaSymbolKind::NativeMethod, Some("NativeBridge".into()), true)));
    assert!(syms.contains(&("run".into(), JavaSymbolKind::Method, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("Callback".into(), JavaSymbolKind::Interface, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("onDone".into(), JavaSymbolKind::Method, Some("Callback".into()), false)));
    assert!(syms.contains(&("Status".into(), JavaSymbolKind::Enum, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("code".into(), JavaSymbolKind::Field, Some("Status".into()), false)));
    assert!(syms.contains(&("code".into(), JavaSymbolKind::Method, Some("Status".into()), false)));
    assert!(syms.contains(&("Point".into(), JavaSymbolKind::Record, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("sum".into(), JavaSymbolKind::Method, Some("Point".into()), false)));
    assert!(syms.contains(&("Marker".into(), JavaSymbolKind::Annotation, Some("NativeBridge".into()), false)));
    assert!(syms.contains(&("value".into(), JavaSymbolKind::Method, Some("Marker".into()), false)));

    // Ensure control-flow keywords and enum constants are never emitted.
    for forbidden in ["if", "for", "while", "switch", "catch", "return", "new", "OK", "ERR"] {
        assert!(!syms.iter().any(|(n, _, _, _)| n == forbidden), "unexpected symbol {forbidden}");
    }
}

#[test]
fn java_skips_comments_strings_chars_and_text_blocks() {
    let src = r#"
class Real {
    // class FakeLine {}
    /* class FakeBlock {}
       native void fakeNative(); */
    String s = "class FakeStr {} public void fakeMethod() {}";
    char c = '{';
    char q = '\'';
    String tb = """
        he said \"\"\"hi\"\"\"
        class FakeTextBlock {}
        public native void fakeTbNative();
        """;
    public void after() {}
}
"#;
    let syms = names_and_kinds(src, false);
    assert!(syms.contains(&("Real".into(), JavaSymbolKind::Class, None, false)));
    assert!(syms.contains(&("after".into(), JavaSymbolKind::Method, Some("Real".into()), false)));
    for fake in ["FakeLine", "FakeBlock", "fakeNative", "FakeStr", "fakeMethod", "FakeTextBlock", "fakeTbNative"] {
        assert!(!syms.iter().any(|(n, _, _, _)| n == fake), "should skip {fake}");
    }
}

#[test]
fn java_line_and_utf16_col_positions() {
    let src = "class Café {\n    public native void run();\n}\n";
    let syms = scan_symbols(src, false);
    let cls = syms.iter().find(|s| s.name == "Café").expect("class Café");
    assert_eq!(cls.line, 0);
    assert_eq!(cls.col, 6);
    let run = syms.iter().find(|s| s.name == "run").expect("method run");
    assert_eq!(run.line, 1);
    assert_eq!(run.col, 23);
    assert_eq!(run.kind, JavaSymbolKind::NativeMethod);
    assert!(run.is_native);

    // Supplementary plane character (2 UTF-16 code units) before declaration token.
    let src_emoji = "/* 😀 */ class Emoji {}\n";
    let sym = find_declaration(src_emoji, "Emoji", false).expect("Emoji");
    assert_eq!(sym.line, 0);
    // "/* " (3) + "😀" (2) + " */ class " (10) = 15
    assert_eq!(sym.col, 15);
}

#[test]
fn kotlin_types_objects_companion_and_external_fun() {
    let src = r#"
package com.example

import kotlin.math.abs

/* outer /* nested */ still comment
class FakeNested {}
*/

@file:Suppress("unused")

enum class Mode(val code: Int) {
    FAST(1),
    SAFE(2);

    fun isFast(): Boolean = this == FAST
}

annotation class Tag(val name: String)

fun interface Predicate {
    fun test(x: Int): Boolean
}

object Engine {
    const val VERSION = 1
    external fun nativeStart(threads: Int): Int
}

data class User(val id: Long, val name: String)

class Worker(name: String) {
    private lateinit var label: String
    val rawPath = """C:\temp\"""
    val templated = "hello ${"world".uppercase()}!"
    val lazyData: String by lazy {
        "computed"
    }

    companion object {
        @JvmStatic
        external fun nativeCreate(name: String): Long
    }

    fun <T : Comparable<T>> List<T>.pickFirst(): T? {
        return firstOrNull()
    }

    fun `my test`() {
        if (true) {
            val local = 42
        }
    }
}

external fun topLevelNative(x: Int): Int
fun topLevelHelper(): String = "ok"
"#;
    let syms = names_and_kinds(src, true);
    assert!(syms.contains(&("Mode".into(), JavaSymbolKind::Enum, None, false)));
    assert!(syms.contains(&("isFast".into(), JavaSymbolKind::Method, Some("Mode".into()), false)));
    assert!(syms.contains(&("Tag".into(), JavaSymbolKind::Annotation, None, false)));
    assert!(syms.contains(&("Predicate".into(), JavaSymbolKind::Interface, None, false)));
    assert!(syms.contains(&("test".into(), JavaSymbolKind::Method, Some("Predicate".into()), false)));
    assert!(syms.contains(&("Engine".into(), JavaSymbolKind::Object, None, false)));
    assert!(syms.contains(&("VERSION".into(), JavaSymbolKind::Field, Some("Engine".into()), false)));
    assert!(syms.contains(&("nativeStart".into(), JavaSymbolKind::NativeMethod, Some("Engine".into()), true)));
    assert!(syms.contains(&("User".into(), JavaSymbolKind::Class, None, false)));
    assert!(syms.contains(&("Worker".into(), JavaSymbolKind::Class, None, false)));
    assert!(syms.contains(&("label".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
    assert!(syms.contains(&("rawPath".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
    assert!(syms.contains(&("templated".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
    assert!(syms.contains(&("lazyData".into(), JavaSymbolKind::Field, Some("Worker".into()), false)));
    assert!(syms.contains(&("Companion".into(), JavaSymbolKind::Object, Some("Worker".into()), false)));
    assert!(syms.contains(&("nativeCreate".into(), JavaSymbolKind::NativeMethod, Some("Companion".into()), true)));
    assert!(syms.contains(&("pickFirst".into(), JavaSymbolKind::Method, Some("Worker".into()), false)));
    assert!(syms.contains(&("my test".into(), JavaSymbolKind::Method, Some("Worker".into()), false)));
    assert!(syms.contains(&("topLevelNative".into(), JavaSymbolKind::NativeMethod, None, true)));
    assert!(syms.contains(&("topLevelHelper".into(), JavaSymbolKind::Method, None, false)));

    for forbidden in ["FakeNested", "FAST", "SAFE", "local", "if", "return"] {
        assert!(!syms.iter().any(|(n, _, _, _)| n == forbidden), "unexpected symbol {forbidden}");
    }
}

#[test]
fn find_declaration_prefers_types_then_native_then_method_then_field() {
    let java_src = r#"
class Foo {
    int Foo;
    public native void bar();
    int bar;
    int baz;
    void baz() {}
    int onlyField;
}
"#;
    assert_eq!(find_declaration(java_src, "Foo", false).unwrap().kind, JavaSymbolKind::Class);
    let bar = find_declaration(java_src, "bar", false).unwrap();
    assert_eq!(bar.kind, JavaSymbolKind::NativeMethod);
    assert!(bar.is_native);
    assert_eq!(find_declaration(java_src, "baz", false).unwrap().kind, JavaSymbolKind::Method);
    assert_eq!(find_declaration(java_src, "onlyField", false).unwrap().kind, JavaSymbolKind::Field);
    assert!(find_declaration(java_src, "missing", false).is_none());
    assert!(find_declaration(java_src, "", false).is_none());
}

#[test]
fn respects_max_symbols_cap() {
    let mut src = String::from("class Big {\n");
    for i in 0..(MAX_SYMBOLS + 200) {
        src.push_str(&format!("    int f{i};\n"));
    }
    src.push_str("}\n");
    let syms = scan_symbols(&src, false);
    assert_eq!(syms.len(), MAX_SYMBOLS);
}

#[test]
fn handles_java_crlf_and_kotlin_named_companion() {
    let java_crlf = "class Crlf {\r\n    public native void go();\r\n}\r\n";
    let go = find_declaration(java_crlf, "go", false).unwrap();
    assert_eq!(go.line, 1);
    assert_eq!(go.col, 23);
    assert!(go.is_native);

    let kt = "class Holder {\n    companion object Factory {\n        external fun make(): Holder\n    }\n}\n";
    let syms = names_and_kinds(kt, true);
    assert!(syms.contains(&("Factory".into(), JavaSymbolKind::Object, Some("Holder".into()), false)));
    assert!(syms.contains(&("make".into(), JavaSymbolKind::NativeMethod, Some("Factory".into()), true)));
}

#[test]
fn kotlin_expression_and_literal_boundaries() {
    let kt = r#"
class LitBounds {
    val first = "one"
    val second = "two"
    val ch = 'x'
    val raw = """
        line1
        class FakeInRaw {}
        """
    fun exprFun(): String = "ok"
    fun nextFun() {}
    val concat = "a" +
        "b"
    fun afterConcat() {}
}
"#;
    let syms = names_and_kinds(kt, true);
    for expected in [
        ("first", JavaSymbolKind::Field),
        ("second", JavaSymbolKind::Field),
        ("ch", JavaSymbolKind::Field),
        ("raw", JavaSymbolKind::Field),
        ("exprFun", JavaSymbolKind::Method),
        ("nextFun", JavaSymbolKind::Method),
        ("concat", JavaSymbolKind::Field),
        ("afterConcat", JavaSymbolKind::Method),
    ] {
        assert!(
            syms.contains(&(expected.0.into(), expected.1, Some("LitBounds".into()), false)),
            "missing {expected:?} in {syms:?}"
        );
    }
    assert!(!syms.iter().any(|(n, _, _, _)| n == "FakeInRaw"));
}
