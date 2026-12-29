//! Calm, concise Chinese diagnostic models and hint cards for Java/Android
//! indexing outcomes (jdtls, JDK 21, Landlock, classpath, JNI/AIDL, and fast
//! fallback).
//!
//! Pure classification and formatting helpers only — no I/O or UI dependencies.

/// Diagnostic classification for Java/Android indexing states and failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaHintKind {
    MissingJdk21,
    OnlyJre,
    MissingJdtls,
    LandlockUnsupported,
    NoClasspath,
    FastFallbackUsed,
    JniMatched,
    AidlMatched,
    OutOfMemory,
    Ready,
}

/// Visual severity level for a [`JavaHint`] card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintSeverity {
    Info,
    Warning,
    Error,
}

/// Compact, scannable Chinese hint card suitable for inline status surfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaHint {
    pub kind: JavaHintKind,
    pub status_line: String,
    pub detail: String,
    pub action_label: Option<&'static str>,
    pub severity: HintSeverity,
}

fn contains_word_ascii(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = haystack[start..].find(needle) {
        let idx = start + offset;
        let end = idx + needle.len();
        let prev_ok = idx == 0 || !haystack.as_bytes()[idx - 1].is_ascii_alphanumeric();
        let next_ok = end == haystack.len() || !haystack.as_bytes()[end].is_ascii_alphanumeric();
        if prev_ok && next_ok {
            return true;
        }
        start = end;
    }
    false
}

/// Classifies raw diagnostic or error text from `toolchain.rs`, `pool.rs`, and
/// `pool/launch.rs` into a [`JavaHintKind`].
pub fn classify_java_error(raw: &str) -> JavaHintKind {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return JavaHintKind::Ready;
    }

    let lower = trimmed.to_ascii_lowercase();

    // 1. Out-of-memory conditions from the JVM or OS.
    if lower.contains("outofmemory")
        || lower.contains("out of memory")
        || lower.contains("java heap space")
        || lower.contains("gc overhead limit")
        || lower.contains("cannot allocate memory")
        || lower.contains("enomem")
        || contains_word_ascii(&lower, "oom")
        || trimmed.contains("内存不足")
    {
        return JavaHintKind::OutOfMemory;
    }

    // 2. Kernel Landlock sandbox requirement (before generic ctags mention).
    if lower.contains("landlock") {
        return JavaHintKind::LandlockUnsupported;
    }

    // 3. JRE-only installation lacking `javac` (must precede MissingJdk21 & not-found).
    let missing_word = lower.contains("not found")
        || lower.contains("missing")
        || lower.contains("no ")
        || trimmed.contains("缺少")
        || trimmed.contains("未找到")
        || trimmed.contains("找不到")
        || trimmed.contains("无");
    if trimmed.contains("缺少 JDK")
        || lower.contains("only jre")
        || lower.contains("jre only")
        || lower.contains("missing jdk")
        || lower.contains("no javac")
        || (lower.contains("javac") && missing_word)
    {
        return JavaHintKind::OnlyJre;
    }

    // 4. Missing, incompatible, or mismatched JDK 21 / JAVA_HOME.
    let java_home_issue = lower.contains("java_home")
        && (trimmed.contains("兼容")
            || trimmed.contains("更高版本")
            || trimmed.contains("未找到")
            || trimmed.contains("缺少")
            || trimmed.contains("版本")
            || trimmed.contains("清空自定义")
            || missing_word
            || lower.contains("unsupported")
            || lower.contains("incompatible")
            || lower.contains("invalid"));
    if lower.contains("jdk 21")
        || lower.contains("jdk21")
        || lower.contains("java 21")
        || lower.contains("unsupported class file")
        || java_home_issue
    {
        return JavaHintKind::MissingJdk21;
    }

    // 5. Missing build/classpath metadata (before generic ctags mention).
    if !lower.contains("compile_commands")
        && (lower.contains("classpath")
            || lower.contains("pom.xml")
            || lower.contains("build.gradle")
            || lower.contains("android.bp")
            || lower.contains("compile classpath")
            || trimmed.contains("类路径"))
    {
        return JavaHintKind::NoClasspath;
    }

    // 6. Explicit binary/toolchain absence or incompatibility.
    if lower.contains("not found")
        || lower.contains("no such file")
        || lower.contains("exec format error")
        || lower.contains("glibc_")
        || trimmed.contains("未找到可信的可执行文件")
        || trimmed.contains("工具包校验失败")
        || trimmed.contains("外置启动器")
        || trimmed.contains("GLIBC 不兼容")
    {
        return JavaHintKind::MissingJdtls;
    }

    // 7. Non-error outcome tags.
    if contains_word_ascii(&lower, "jni") {
        return JavaHintKind::JniMatched;
    }
    if contains_word_ascii(&lower, "aidl") {
        return JavaHintKind::AidlMatched;
    }
    if lower.contains("fallback")
        || trimmed.contains("快速跳转")
        || trimmed.contains("已降级")
        || trimmed.contains("回退")
    {
        return JavaHintKind::FastFallbackUsed;
    }
    if lower == "ready" || lower == "ok" || trimmed == "已就绪" || trimmed == "就绪" {
        return JavaHintKind::Ready;
    }

    // Default unrecognized non-empty error strings to MissingJdtls rather than Ready.
    JavaHintKind::MissingJdtls
}

/// Builds a concise, non-noisy Chinese [`JavaHint`] for the given kind.
///
/// `detail_extra` is appended on a new line when provided and non-blank, leaving
/// `status_line` untouched and strictly <= 36 characters.
pub fn hint_for(kind: JavaHintKind, detail_extra: Option<&str>) -> JavaHint {
    let (status_line, base_detail, action_label, severity) = match kind {
        JavaHintKind::MissingJdk21 => (
            "需要 JDK 21 或更高版本",
            "未检测到兼容的 JDK 21（JAVA_HOME），无法启动 Java 精确索引。请在「远端开发工具」中指定 JDK 21+ 路径（或改用 Ctags）。",
            Some("远端开发工具"),
            HintSeverity::Error,
        ),
        JavaHintKind::OnlyJre => (
            "仅检测到 JRE，缺少 JDK (javac)",
            "当前 Java 环境不含 javac 编译器，无法运行 jdtls。请在「远端开发工具」中指定完整 JDK 21+ 路径（或改用 Ctags）。",
            Some("远端开发工具"),
            HintSeverity::Error,
        ),
        JavaHintKind::MissingJdtls => (
            "未找到可用的 jdtls 服务",
            "远端未配置或无法校验 jdtls 可执行文件，暂无法提供 Java 语义跳转。可导入托管包或改用 Ctags。",
            Some("导入 jdtls 包…"),
            HintSeverity::Error,
        ),
        JavaHintKind::LandlockUnsupported => (
            "系统不支持 Landlock 沙箱",
            "jdtls 需要 Linux Landlock ABI ≥3 以保护工程文件；当前内核不满足要求，建议改用只读 Ctags。",
            Some("改用 Ctags"),
            HintSeverity::Warning,
        ),
        JavaHintKind::NoClasspath => (
            "缺少 Java 编译或类路径配置",
            "未发现 pom.xml、build.gradle 或 .classpath；仅含 Android.bp 的 AOSP 模块可先生成 .classpath 或改用 Ctags。",
            Some("改用 Ctags"),
            HintSeverity::Warning,
        ),
        JavaHintKind::FastFallbackUsed => (
            "已自动切换至快速跳转",
            "Java 精确语义服务暂不可用，已使用轻量索引提供符号定位，不阻塞当前浏览。",
            None,
            HintSeverity::Info,
        ),
        JavaHintKind::JniMatched => (
            "已匹配 JNI 原生实现",
            "已关联 Java native 声明与对应的 C/C++ 实现，可直接跨语言跳转。",
            None,
            HintSeverity::Info,
        ),
        JavaHintKind::AidlMatched => (
            "已匹配 AIDL 接口定义",
            "已关联 AIDL 接口与对应 Java/C++ Stub 实现，可直接跳转查看。",
            None,
            HintSeverity::Info,
        ),
        JavaHintKind::OutOfMemory => (
            "jdtls 内存不足已中止",
            "索引工程超出 JVM 堆内存上限（1 GB），建议缩小子模块范围或改用轻量快速跳转。",
            Some("使用快速跳转"),
            HintSeverity::Error,
        ),
        JavaHintKind::Ready => (
            "Java 语义索引已就绪",
            "jdtls 与 JDK 21 运行正常，支持定义跳转、引用查找与悬停提示。",
            None,
            HintSeverity::Info,
        ),
    };

    let detail = match detail_extra.map(str::trim).filter(|s| !s.is_empty()) {
        Some(extra) => format!("{base_detail}\n{extra}"),
        None => base_detail.to_string(),
    };

    JavaHint {
        kind,
        status_line: status_line.to_string(),
        detail,
        action_label,
        severity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_KINDS: [JavaHintKind; 10] = [
        JavaHintKind::MissingJdk21,
        JavaHintKind::OnlyJre,
        JavaHintKind::MissingJdtls,
        JavaHintKind::LandlockUnsupported,
        JavaHintKind::NoClasspath,
        JavaHintKind::FastFallbackUsed,
        JavaHintKind::JniMatched,
        JavaHintKind::AidlMatched,
        JavaHintKind::OutOfMemory,
        JavaHintKind::Ready,
    ];

    #[test]
    fn classifies_toolchain_errors_accurately() {
        assert_eq!(
            classify_java_error("找到 Java，缺少 JDK（javac）"),
            JavaHintKind::OnlyJre
        );
        assert_eq!(
            classify_java_error("缺少 JDK (javac)"),
            JavaHintKind::OnlyJre
        );
        assert_eq!(
            classify_java_error("only jre installed; javac not found"),
            JavaHintKind::OnlyJre
        );
        assert_eq!(
            classify_java_error("JDT LS 需要 JDK 21 或更高版本，请选择兼容的 JAVA_HOME"),
            JavaHintKind::MissingJdk21
        );
        assert_eq!(
            classify_java_error("托管 JDT LS 请使用配套 JDK，请清空自定义 JAVA_HOME 后重试"),
            JavaHintKind::MissingJdk21
        );
        assert_eq!(
            classify_java_error("jdtls 未找到可用的 JAVA_HOME/bin/java"),
            JavaHintKind::MissingJdk21
        );
        assert_eq!(
            classify_java_error("未找到可信的可执行文件"),
            JavaHintKind::MissingJdtls
        );
        assert_eq!(
            classify_java_error("Java 工具包校验失败，请核对文件完整性及权限"),
            JavaHintKind::MissingJdtls
        );
        assert_eq!(
            classify_java_error("Exec format error · Linux 架构不匹配"),
            JavaHintKind::MissingJdtls
        );
        assert_eq!(
            classify_java_error("GLIBC 不兼容，请选择静态或较低 glibc 的工具包"),
            JavaHintKind::MissingJdtls
        );
        assert_eq!(
            classify_java_error("jdtls: command not found"),
            JavaHintKind::MissingJdtls
        );
    }

    #[test]
    fn classifies_launch_and_pool_errors_accurately() {
        assert_eq!(
            classify_java_error("jdtls 需要 Linux Landlock ABI ≥3 以保护工程文件，请使用 ctags"),
            JavaHintKind::LandlockUnsupported
        );
        assert_eq!(
            classify_java_error(
                "jdtls 需要 pom.xml、build.gradle 或 .classpath，只有 Android.bp 的 AOSP 模块请生成 .classpath 或使用 ctags"
            ),
            JavaHintKind::NoClasspath
        );
        assert_eq!(
            classify_java_error("failed to compile project without classpath"),
            JavaHintKind::NoClasspath
        );
        assert_ne!(
            classify_java_error("missing compile_commands.json"),
            JavaHintKind::NoClasspath
        );
        assert_eq!(
            classify_java_error("java.lang.OutOfMemoryError: Java heap space"),
            JavaHintKind::OutOfMemory
        );
        assert_eq!(
            classify_java_error("GC overhead limit exceeded"),
            JavaHintKind::OutOfMemory
        );
        assert_eq!(
            classify_java_error("process killed by OOM killer"),
            JavaHintKind::OutOfMemory
        );
    }

    #[test]
    fn classifies_outcome_and_boundary_strings() {
        assert_eq!(classify_java_error(""), JavaHintKind::Ready);
        assert_eq!(classify_java_error("   "), JavaHintKind::Ready);
        assert_eq!(classify_java_error("ready"), JavaHintKind::Ready);
        assert_eq!(classify_java_error("已就绪"), JavaHintKind::Ready);
        assert_eq!(classify_java_error("matched JNI symbol"), JavaHintKind::JniMatched);
        assert_eq!(classify_java_error("AIDL stub matched"), JavaHintKind::AidlMatched);
        assert_eq!(
            classify_java_error("used fast fallback"),
            JavaHintKind::FastFallbackUsed
        );
        assert_eq!(
            classify_java_error("已降级到轻量索引"),
            JavaHintKind::FastFallbackUsed
        );
        // Ensure substring "oom" inside unrelated words does not misfire as OOM.
        assert_ne!(
            classify_java_error("room zoom failure"),
            JavaHintKind::OutOfMemory
        );
        // Unknown errors never masquerade as Ready.
        assert_eq!(
            classify_java_error("unexpected transport reset"),
            JavaHintKind::MissingJdtls
        );
    }

    #[test]
    fn hint_copy_is_concise_single_line_and_consistent() {
        for kind in ALL_KINDS {
            let hint = hint_for(kind, None);
            assert_eq!(hint.kind, kind);
            assert!(!hint.status_line.is_empty());
            assert!(!hint.status_line.contains('\n'), "status_line must be 1 line");
            assert!(
                hint.status_line.chars().count() <= 36,
                "status_line too long for {kind:?}: {}",
                hint.status_line
            );
            assert!(!hint.detail.is_empty());
            assert!(!hint.detail.contains('!'));
            assert!(!hint.detail.contains('！'));
        }
    }

    #[test]
    fn hint_severity_and_actions_match_expectations() {
        assert_eq!(hint_for(JavaHintKind::MissingJdk21, None).severity, HintSeverity::Error);
        assert_eq!(hint_for(JavaHintKind::OnlyJre, None).severity, HintSeverity::Error);
        assert_eq!(hint_for(JavaHintKind::MissingJdtls, None).severity, HintSeverity::Error);
        assert_eq!(hint_for(JavaHintKind::OutOfMemory, None).severity, HintSeverity::Error);
        assert_eq!(
            hint_for(JavaHintKind::LandlockUnsupported, None).severity,
            HintSeverity::Warning
        );
        assert_eq!(
            hint_for(JavaHintKind::NoClasspath, None).severity,
            HintSeverity::Warning
        );
        assert_eq!(
            hint_for(JavaHintKind::FastFallbackUsed, None).severity,
            HintSeverity::Info
        );
        assert_eq!(hint_for(JavaHintKind::JniMatched, None).severity, HintSeverity::Info);
        assert_eq!(hint_for(JavaHintKind::AidlMatched, None).severity, HintSeverity::Info);
        assert_eq!(hint_for(JavaHintKind::Ready, None).severity, HintSeverity::Info);

        assert_eq!(
            hint_for(JavaHintKind::MissingJdk21, None).action_label,
            Some("远端开发工具")
        );
        assert_eq!(
            hint_for(JavaHintKind::OnlyJre, None).action_label,
            Some("远端开发工具")
        );
        assert_eq!(
            hint_for(JavaHintKind::MissingJdtls, None).action_label,
            Some("导入 jdtls 包…")
        );
        assert_eq!(
            hint_for(JavaHintKind::LandlockUnsupported, None).action_label,
            Some("改用 Ctags")
        );
        assert_eq!(
            hint_for(JavaHintKind::NoClasspath, None).action_label,
            Some("改用 Ctags")
        );
        assert_eq!(
            hint_for(JavaHintKind::FastFallbackUsed, None).action_label,
            None
        );
        assert_eq!(
            hint_for(JavaHintKind::OutOfMemory, None).action_label,
            Some("使用快速跳转")
        );
        assert_eq!(hint_for(JavaHintKind::Ready, None).action_label, None);
        assert_eq!(hint_for(JavaHintKind::JniMatched, None).action_label, None);
        assert_eq!(hint_for(JavaHintKind::AidlMatched, None).action_label, None);
    }

    #[test]
    fn detail_extra_is_trimmed_and_appended_only_when_non_blank() {
        let base = hint_for(JavaHintKind::MissingJdk21, None);
        let blank = hint_for(JavaHintKind::MissingJdk21, Some("   \n\t "));
        assert_eq!(base.detail, blank.detail);

        let with_extra = hint_for(JavaHintKind::MissingJdk21, Some("  detected Java 17  "));
        assert_eq!(with_extra.status_line, base.status_line);
        assert_eq!(
            with_extra.detail,
            format!("{}\ndetected Java 17", base.detail)
        );
    }
}
