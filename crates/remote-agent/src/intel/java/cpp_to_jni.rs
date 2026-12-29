//! Reverse mapping from C/C++ JNI exports and registration tables back to
//! Java/Kotlin `native` / `external` method declarations.

/// Parsed Java/Kotlin destination derived from a mangled JNI export symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JniTarget {
    pub package: String,
    pub class_name: String,
    pub method: String,
    pub relative_paths: Vec<String>,
}

/// Reverse JNI name mangling.
///
/// Decodes `_1` → `_`, `_2` → `;`, `_3` → `[`, and `_0xxxx` → UTF-16 code unit
/// (case-insensitive hex, combining valid surrogate pairs into Unicode scalar
/// values). Unrecognized `_` sequences are preserved verbatim.
pub fn jni_unescape(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'_' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'1' => {
                    out.push('_');
                    i += 2;
                    continue;
                }
                b'2' => {
                    out.push(';');
                    i += 2;
                    continue;
                }
                b'3' => {
                    out.push('[');
                    i += 2;
                    continue;
                }
                b'0' => {
                    if let Some(unit) = parse_utf16_escape(&bytes[i..]) {
                        i += 6;
                        if (0xD800..=0xDBFF).contains(&unit) {
                            if let Some(low) = parse_utf16_escape(&bytes[i..])
                                && (0xDC00..=0xDFFF).contains(&low)
                            {
                                i += 6;
                                let code_point = 0x10000
                                    + (((unit - 0xD800) as u32) << 10)
                                    + ((low - 0xDC00) as u32);
                                out.push(
                                    char::from_u32(code_point)
                                        .unwrap_or(char::REPLACEMENT_CHARACTER),
                                );
                            } else {
                                out.push(char::REPLACEMENT_CHARACTER);
                            }
                        } else if (0xDC00..=0xDFFF).contains(&unit) {
                            out.push(char::REPLACEMENT_CHARACTER);
                        } else {
                            out.push(
                                char::from_u32(unit as u32).unwrap_or(char::REPLACEMENT_CHARACTER),
                            );
                        }
                        continue;
                    }
                }
                _ => {}
            }
        }

        let ch = raw[i..].chars().next().expect("valid UTF-8 char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Parse a `Java_...` JNI exported symbol into its target package, class name,
/// method name, and candidate Java/Kotlin relative source paths.
///
/// Overloaded signatures after `__` (e.g., `Java_com_foo_Bar_baz__II`) are
/// stripped before splitting on unescaped `_` separators. Nested class names
/// containing `$` (`_00024`) map back to the outer class's `.java` / `.kt`
/// source file.
pub fn parse_jni_export(symbol: &str) -> Option<JniTarget> {
    let rest = symbol.trim().strip_prefix("Java_")?;
    let head = rest.split_once("__").map(|(h, _)| h).unwrap_or(rest);
    if head.is_empty() {
        return None;
    }

    let raw_segments = split_jni_segments(head);
    if raw_segments.len() < 2 || raw_segments.iter().any(|s| s.is_empty()) {
        return None;
    }

    let method = jni_unescape(raw_segments[raw_segments.len() - 1]);
    let class_name = jni_unescape(raw_segments[raw_segments.len() - 2]);
    if class_name.is_empty() || method.is_empty() {
        return None;
    }

    let package_segments: Vec<String> = raw_segments[..raw_segments.len() - 2]
        .iter()
        .map(|s| jni_unescape(s))
        .collect();
    let package = package_segments.join(".");

    let outer = class_name
        .split('$')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&class_name);

    let prefix = if package.is_empty() {
        String::new()
    } else {
        format!("{}/", package.replace('.', "/"))
    };
    let relative_paths = vec![format!("{prefix}{outer}.java"), format!("{prefix}{outer}.kt")];

    Some(JniTarget {
        package,
        class_name,
        method,
        relative_paths,
    })
}

/// Extract the Java/Kotlin method name from a `JNINativeMethod` table entry or
/// `NATIVE_METHOD` macro invocation on a single C/C++ line.
///
/// Supported forms:
/// - `{"methodName", "(...)...", ...}`
/// - `NATIVE_METHOD(ClassName, methodName, "(...)...")`
pub fn parse_native_method_entry(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Skip line and block comments.
        if bytes[i] == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                break;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                let mut closed = false;
                while i + 1 < bytes.len() {
                    if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        i += 2;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    break;
                }
                continue;
            }
        }

        // Skip string literals outside entry patterns.
        if bytes[i] == b'"' {
            i = skip_c_string(bytes, i + 1);
            continue;
        }

        // Form 1: {"methodName", "(...)...", ...}
        if bytes[i] == b'{' {
            if let Some(name) = try_parse_brace_entry(line, i + 1) {
                return Some(name);
            }
            i += 1;
            continue;
        }

        // Form 2: NATIVE_METHOD(Foo, methodName, "(...)...")
        if bytes[i..].starts_with(b"NATIVE_METHOD")
            && (i == 0 || !is_c_ident_continue(bytes[i - 1]))
        {
            let after_macro = i + "NATIVE_METHOD".len();
            if (after_macro >= bytes.len() || !is_c_ident_continue(bytes[after_macro]))
                && let Some(name) = try_parse_native_method_macro(line, after_macro)
            {
                return Some(name);
            }
        }

        i += 1;
    }

    None
}

/// Find the 0-based `(line, col)` of a Java `native ... method(` or Kotlin
/// `external fun method(` declaration in `source`, skipping comments, char
/// literals, normal strings, and triple-quoted strings / text blocks.
pub fn find_java_native_method(source: &str, method: &str) -> Option<(u32, u32)> {
    if method.is_empty() {
        return None;
    }

    let tokens = tokenize_jvm(source);
    let mut saw_native = false;
    let mut saw_external = false;
    let mut saw_external_fun = false;
    let mut paren_depth: u32 = 0;
    let mut angle_depth: u32 = 0;
    let mut after_at = false;
    let mut after_dot = false;
    let mut annotation_paren_depth: Option<u32> = None;

    for idx in 0..tokens.len() {
        let tok = &tokens[idx];
        match &tok.kind {
            TokenKind::Punct(ch) => {
                let ch = *ch;
                match ch {
                    '@' => {
                        after_at = true;
                        after_dot = false;
                    }
                    '.' => {
                        after_dot = true;
                    }
                    '(' => {
                        if after_at {
                            // Annotation arguments follow @Name without resetting modifier state.
                            after_at = false;
                        }
                        paren_depth = paren_depth.saturating_add(1);
                        after_dot = false;
                    }
                    ')' => {
                        paren_depth = paren_depth.saturating_sub(1);
                        if annotation_paren_depth == Some(paren_depth) {
                            annotation_paren_depth = None;
                        }
                        after_at = false;
                        after_dot = false;
                    }
                    '<' => {
                        if paren_depth == 0 {
                            angle_depth = angle_depth.saturating_add(1);
                        }
                        after_at = false;
                        after_dot = false;
                    }
                    '>' => {
                        if paren_depth == 0 {
                            angle_depth = angle_depth.saturating_sub(1);
                        }
                        after_at = false;
                        after_dot = false;
                    }
                    ';' | '{' | '}' | '=' | ':' if paren_depth == 0 && angle_depth == 0 => {
                        saw_native = false;
                        saw_external = false;
                        saw_external_fun = false;
                        after_at = false;
                        after_dot = false;
                        annotation_paren_depth = None;
                    }
                    _ => {
                        after_at = false;
                        after_dot = false;
                    }
                }
            }
            TokenKind::Ident(word) => {
                let word = word.as_str();
                let in_annotation_args = annotation_paren_depth.is_some();

                if after_at {
                    // Track (possibly qualified) annotation name; if followed by `(`,
                    // keep modifier flags active through its argument list.
                    match tokens.get(idx + 1).map(|t| &t.kind) {
                        Some(TokenKind::Punct('.')) => {
                            after_dot = false;
                            continue;
                        }
                        Some(TokenKind::Punct('(')) => {
                            annotation_paren_depth = Some(paren_depth);
                        }
                        _ => {}
                    }
                    after_at = false;
                    after_dot = false;
                    continue;
                }

                if in_annotation_args {
                    after_dot = false;
                    continue;
                }

                if !after_dot && paren_depth == 0 && angle_depth == 0 {
                    if word == "native" {
                        saw_native = true;
                        saw_external = false;
                        saw_external_fun = false;
                        continue;
                    }
                    if word == "external" {
                        saw_external = true;
                        saw_external_fun = false;
                        saw_native = false;
                        continue;
                    }
                    if word == "fun" && saw_external {
                        saw_external_fun = true;
                        continue;
                    }
                    if matches!(
                        word,
                        "val" | "var" | "class" | "object" | "interface" | "typealias" | "fun"
                    ) {
                        saw_native = false;
                        saw_external = false;
                        saw_external_fun = false;
                        continue;
                    }
                }

                let next_is_lparen =
                    matches!(tokens.get(idx + 1).map(|t| &t.kind), Some(TokenKind::Punct('(')));

                if next_is_lparen && paren_depth == 0 && angle_depth == 0 {
                    if (saw_native || saw_external_fun) && word == method {
                        return Some((tok.line, tok.col));
                    }
                    saw_native = false;
                    saw_external = false;
                    saw_external_fun = false;
                }

                after_dot = false;
            }
        }
    }

    None
}

fn parse_utf16_escape(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 6 || bytes[0] != b'_' || bytes[1] != b'0' {
        return None;
    }
    let mut val: u16 = 0;
    for &b in &bytes[2..6] {
        let digit = match b {
            b'0'..=b'9' => (b - b'0') as u16,
            b'a'..=b'f' => (b - b'a' + 10) as u16,
            b'A'..=b'F' => (b - b'A' + 10) as u16,
            _ => return None,
        };
        val = (val << 4) | digit;
    }
    Some(val)
}

fn jni_escape_len(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 2 || bytes[0] != b'_' {
        return None;
    }
    match bytes[1] {
        b'1' | b'2' | b'3' => Some(2),
        b'0' if bytes.len() >= 6 && bytes[2..6].iter().all(|b| b.is_ascii_hexdigit()) => Some(6),
        _ => None,
    }
}

fn split_jni_segments(head: &str) -> Vec<&str> {
    let bytes = head.as_bytes();
    let mut segments = Vec::new();
    let mut start = 0;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'_' {
            if let Some(esc_len) = jni_escape_len(&bytes[i..]) {
                i += esc_len;
                continue;
            }
            segments.push(&head[start..i]);
            i += 1;
            start = i;
            continue;
        }
        i += 1;
    }

    segments.push(&head[start..]);
    segments
}

fn is_c_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn skip_c_string(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn parse_quoted_string(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let content_start = i;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return Some((s[content_start..i].to_string(), i + 1));
        }
        i += 1;
    }
    None
}

fn is_jni_signature(sig: &str) -> bool {
    sig.starts_with('(') && sig.contains(')')
}

fn try_parse_brace_entry(line: &str, after_brace: usize) -> Option<String> {
    let bytes = line.as_bytes();
    let i = skip_ws(bytes, after_brace);
    let (method, i) = parse_quoted_string(line, i)?;
    if method.is_empty() {
        return None;
    }
    let i = skip_ws(bytes, i);
    if bytes.get(i) != Some(&b',') {
        return None;
    }
    let i = skip_ws(bytes, i + 1);
    let (sig, _) = parse_quoted_string(line, i)?;
    is_jni_signature(&sig).then_some(method)
}

fn try_parse_native_method_macro(line: &str, after_macro: usize) -> Option<String> {
    let bytes = line.as_bytes();
    let mut i = skip_ws(bytes, after_macro);
    if bytes.get(i) != Some(&b'(') {
        return None;
    }
    i = skip_ws(bytes, i + 1);

    // First arg: class name token.
    let class_start = i;
    while i < bytes.len() && is_c_ident_continue(bytes[i]) {
        i += 1;
    }
    if i == class_start {
        return None;
    }
    i = skip_ws(bytes, i);
    if bytes.get(i) != Some(&b',') {
        return None;
    }
    i = skip_ws(bytes, i + 1);

    // Second arg: unquoted method name identifier.
    let method_start = i;
    while i < bytes.len() && is_c_ident_continue(bytes[i]) {
        i += 1;
    }
    if i == method_start {
        return None;
    }
    let method = line[method_start..i].to_string();

    i = skip_ws(bytes, i);
    if bytes.get(i) != Some(&b',') {
        return None;
    }
    i = skip_ws(bytes, i + 1);

    // Third arg: JNI signature string literal.
    let (sig, _) = parse_quoted_string(line, i)?;
    is_jni_signature(&sig).then_some(method)
}

#[derive(Debug)]
struct Token {
    kind: TokenKind,
    line: u32,
    col: u32,
}

#[derive(Debug)]
enum TokenKind {
    Ident(String),
    Punct(char),
}

fn is_jvm_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_jvm_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn tokenize_jvm(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut line: u32 = 0;
    let mut col: u32 = 0;

    let advance_char = |idx: &mut usize, ln: &mut u32, cl: &mut u32| -> char {
        let ch = source[*idx..].chars().next().expect("valid UTF-8");
        *idx += ch.len_utf8();
        if ch == '\n' {
            *ln += 1;
            *cl = 0;
        } else {
            *cl += ch.len_utf16() as u32;
        }
        ch
    };

    while i < bytes.len() {
        // Line comment: // ...
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() {
                if advance_char(&mut i, &mut line, &mut col) == '\n' {
                    break;
                }
            }
            continue;
        }

        // Block comment: /* ... */
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            col += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    col += 2;
                    break;
                }
                advance_char(&mut i, &mut line, &mut col);
            }
            continue;
        }

        // Triple-quoted string (Java text block / Kotlin raw string).
        if bytes[i..].starts_with(b"\"\"\"") {
            i += 3;
            col += 3;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    advance_char(&mut i, &mut line, &mut col);
                    if i < bytes.len() {
                        advance_char(&mut i, &mut line, &mut col);
                    }
                    continue;
                }
                if bytes[i..].starts_with(b"\"\"\"") {
                    i += 3;
                    col += 3;
                    break;
                }
                advance_char(&mut i, &mut line, &mut col);
            }
            continue;
        }

        // Double-quoted string literal.
        if bytes[i] == b'"' {
            advance_char(&mut i, &mut line, &mut col);
            while i < bytes.len() {
                let ch = advance_char(&mut i, &mut line, &mut col);
                if ch == '\\' && i < bytes.len() {
                    advance_char(&mut i, &mut line, &mut col);
                } else if ch == '"' {
                    break;
                }
            }
            continue;
        }

        // Char literal.
        if bytes[i] == b'\'' {
            advance_char(&mut i, &mut line, &mut col);
            while i < bytes.len() {
                let ch = advance_char(&mut i, &mut line, &mut col);
                if ch == '\\' && i < bytes.len() {
                    advance_char(&mut i, &mut line, &mut col);
                } else if ch == '\'' || ch == '\n' {
                    break;
                }
            }
            continue;
        }

        let start_line = line;
        let start_col = col;
        let ch = source[i..].chars().next().expect("valid UTF-8");

        if ch.is_whitespace() {
            advance_char(&mut i, &mut line, &mut col);
            continue;
        }

        if is_jvm_ident_start(ch) {
            let start = i;
            advance_char(&mut i, &mut line, &mut col);
            while i < bytes.len() {
                let next = source[i..].chars().next().expect("valid UTF-8");
                if is_jvm_ident_continue(next) {
                    advance_char(&mut i, &mut line, &mut col);
                } else {
                    break;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Ident(source[start..i].to_string()),
                line: start_line,
                col: start_col,
            });
            continue;
        }

        advance_char(&mut i, &mut line, &mut col);
        tokens.push(Token {
            kind: TokenKind::Punct(ch),
            line: start_line,
            col: start_col,
        });
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jni_unescape_basic_sequences() {
        assert_eq!(jni_unescape("plainName"), "plainName");
        assert_eq!(jni_unescape("foo_1bar"), "foo_bar");
        assert_eq!(jni_unescape("a_1_1b"), "a__b");
        assert_eq!(jni_unescape("Ljava_lang_String_2"), "Ljava_lang_String;");
        assert_eq!(jni_unescape("_3I"), "[I");
        assert_eq!(jni_unescape("_3_3Ljava_lang_Object_2"), "[[Ljava_lang_Object;");
    }

    #[test]
    fn jni_unescape_unicode_bmp_and_surrogates() {
        assert_eq!(jni_unescape("Outer_00024Inner"), "Outer$Inner");
        assert_eq!(jni_unescape("_0005f_0005F"), "__");
        assert_eq!(jni_unescape("fn_04e2d_06587"), "fn中文");
        // U+1F600 😀 = UTF-16 surrogate pair D83D DE00
        assert_eq!(jni_unescape("say_0d83d_0de00"), "say😀");
        assert_eq!(jni_unescape("say_0D83D_0DE00"), "say😀");
        // Unpaired high surrogate followed by BMP escape should not swallow the BMP char.
        assert_eq!(jni_unescape("_0d800_00041"), "\u{FFFD}A");
        // Lone low surrogate.
        assert_eq!(jni_unescape("_0dc00"), "\u{FFFD}");
        // Incomplete or non-hex _0 escapes stay verbatim.
        assert_eq!(jni_unescape("_012"), "_012");
        assert_eq!(jni_unescape("_0zzzz"), "_0zzzz");
        assert_eq!(jni_unescape("_0_1"), "_0_");
    }

    #[test]
    fn parse_jni_export_standard_and_overloaded() {
        let target = parse_jni_export("Java_com_android_foo_Bar_baz").unwrap();
        assert_eq!(target.package, "com.android.foo");
        assert_eq!(target.class_name, "Bar");
        assert_eq!(target.method, "baz");
        assert_eq!(
            target.relative_paths,
            vec!["com/android/foo/Bar.java", "com/android/foo/Bar.kt"]
        );

        let overloaded = parse_jni_export("Java_com_android_foo_Bar_baz__II").unwrap();
        assert_eq!(overloaded, target);

        let overloaded_obj =
            parse_jni_export("Java_com_android_foo_Bar_baz__Ljava_lang_String_2_3I").unwrap();
        assert_eq!(overloaded_obj, target);

        let empty_overload = parse_jni_export("Java_com_android_foo_Bar_baz__").unwrap();
        assert_eq!(empty_overload, target);
    }

    #[test]
    fn parse_jni_export_underscores_and_inner_classes() {
        let underscored =
            parse_jni_export("Java_com_my_1pkg_My_1Class_my_1native_1fn__I").unwrap();
        assert_eq!(underscored.package, "com.my_pkg");
        assert_eq!(underscored.class_name, "My_Class");
        assert_eq!(underscored.method, "my_native_fn");
        assert_eq!(
            underscored.relative_paths,
            vec!["com/my_pkg/My_Class.java", "com/my_pkg/My_Class.kt"]
        );

        let trailing_underscore = parse_jni_export("Java_com_foo_1_Bar_1_baz_1").unwrap();
        assert_eq!(trailing_underscore.package, "com.foo_");
        assert_eq!(trailing_underscore.class_name, "Bar_");
        assert_eq!(trailing_underscore.method, "baz_");

        let trailing_underscore_overload =
            parse_jni_export("Java_com_foo_Bar_baz_1__I").unwrap();
        assert_eq!(trailing_underscore_overload.method, "baz_");

        let inner =
            parse_jni_export("Java_com_android_foo_Outer_00024Inner_00024Deep_runNative__J")
                .unwrap();
        assert_eq!(inner.package, "com.android.foo");
        assert_eq!(inner.class_name, "Outer$Inner$Deep");
        assert_eq!(inner.method, "runNative");
        assert_eq!(
            inner.relative_paths,
            vec!["com/android/foo/Outer.java", "com/android/foo/Outer.kt"]
        );

        let default_pkg = parse_jni_export("Java_TopLevel_compute").unwrap();
        assert_eq!(default_pkg.package, "");
        assert_eq!(default_pkg.class_name, "TopLevel");
        assert_eq!(default_pkg.method, "compute");
        assert_eq!(
            default_pkg.relative_paths,
            vec!["TopLevel.java", "TopLevel.kt"]
        );
    }

    #[test]
    fn parse_jni_export_rejects_invalid_symbols() {
        assert_eq!(parse_jni_export("not_jni"), None);
        assert_eq!(parse_jni_export("Java_"), None);
        assert_eq!(parse_jni_export("Java_OnlyClass"), None);
        assert_eq!(parse_jni_export("Java_com_foo_Bar_"), None);
        assert_eq!(parse_jni_export("Java___II"), None);
    }

    #[test]
    fn parse_native_method_entry_variants() {
        assert_eq!(
            parse_native_method_entry(r#"    {"nativeInit", "(JLjava/lang/String;)I", (void *)Init},"#),
            Some("nativeInit".to_string())
        );
        assert_eq!(
            parse_native_method_entry(
                r#"static const JNINativeMethod gMethods[] = { { "doWork" , "()V" , reinterpret_cast<void*>(work) } };"#
            ),
            Some("doWork".to_string())
        );
        assert_eq!(
            parse_native_method_entry(r#"    NATIVE_METHOD(Binder, getCallingPid, "()I"),"#),
            Some("getCallingPid".to_string())
        );
        assert_eq!(
            parse_native_method_entry(r#"NATIVE_METHOD(Foo_Bar, native_op, "(I)V")"#),
            Some("native_op".to_string())
        );

        // Comments and non-matching patterns should return None.
        assert_eq!(
            parse_native_method_entry(r#"    // {"commented", "()V", fn},"#),
            None
        );
        assert_eq!(
            parse_native_method_entry(r#"    /* {"blockCommented", "()V", fn}, */"#),
            None
        );
        assert_eq!(
            parse_native_method_entry(r#"    {"key", "not a signature", ptr},"#),
            None
        );
        assert_eq!(
            parse_native_method_entry(r#"    MY_NATIVE_METHOD(Foo, bar, "()V"),"#),
            None
        );
    }

    #[test]
    fn find_java_native_method_java() {
        let src = r#"
package com.example;

class Demo {
    // private native void target();
    /* public static native int target(int x); */
    String s = "public native void target()";
    char slash = '/';
    String text = """
        native void target();
        """;

    public native void other(int a);
    public void target(String ignored) {}

    @SuppressWarnings("unused")
    private static native @java.lang.Deprecated("old")
        Map<String, List<Integer>> target(int a, String b);
}
"#;
        // Line 16: "        Map<String, List<Integer>> target(int a, String b);"
        let expected_line = src
            .lines()
            .position(|l| l.contains("Map<String, List<Integer>> target("))
            .unwrap() as u32;
        let expected_col = src.lines().nth(expected_line as usize).unwrap().find("target").unwrap() as u32;
        assert_eq!(find_java_native_method(src, "target"), Some((expected_line, expected_col)));
        assert_eq!(find_java_native_method(src, "missing"), None);
    }

    #[test]
    fn find_java_native_method_kotlin() {
        let src = r#"
package com.example

class Bridge {
    // external fun target()
    val doc = "external fun target()"
    external val flag: Int
    fun target(fake: Boolean) {}

    external suspend fun other()
    fun target(otherFake: Int) {}

    external fun <T : Comparable<T>> Foo<T>.target(x: T): Int
}
"#;
        let expected_line = src
            .lines()
            .position(|l| l.contains("Foo<T>.target("))
            .unwrap() as u32;
        let expected_col = src.lines().nth(expected_line as usize).unwrap().find("target").unwrap() as u32;
        assert_eq!(find_java_native_method(src, "target"), Some((expected_line, expected_col)));
    }
}
