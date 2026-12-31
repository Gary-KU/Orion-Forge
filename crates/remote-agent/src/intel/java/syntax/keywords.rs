//! Keyword, modifier, and primitive type predicates for Java and Kotlin scanning.

pub(super) fn is_java_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "protected"
            | "private"
            | "static"
            | "final"
            | "abstract"
            | "native"
            | "synchronized"
            | "volatile"
            | "transient"
            | "strictfp"
            | "default"
            | "sealed"
    )
}

pub(super) fn is_kotlin_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "protected"
            | "private"
            | "internal"
            | "open"
            | "final"
            | "abstract"
            | "sealed"
            | "data"
            | "value"
            | "inline"
            | "noinline"
            | "crossinline"
            | "reified"
            | "override"
            | "lateinit"
            | "const"
            | "expect"
            | "actual"
            | "external"
            | "tailrec"
            | "operator"
            | "infix"
            | "suspend"
            | "inner"
            | "annotation"
            | "vararg"
            | "companion"
            | "enum"
    )
}

pub(super) fn is_control_or_skip_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "case"
            | "default"
            | "try"
            | "catch"
            | "finally"
            | "throw"
            | "throws"
            | "return"
            | "break"
            | "continue"
            | "new"
            | "assert"
            | "synchronized"
            | "instanceof"
            | "yield"
            | "when"
            | "super"
            | "this"
            | "extends"
            | "implements"
            | "permits"
            | "package"
            | "import"
            | "module"
            | "class"
            | "interface"
            | "enum"
            | "record"
            | "object"
            | "fun"
            | "val"
            | "var"
            | "true"
            | "false"
            | "null"
            | "goto"
            | "const"
    )
}

pub(super) fn is_java_primitive_type(word: &str) -> bool {
    matches!(
        word,
        "void" | "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double"
    )
}
