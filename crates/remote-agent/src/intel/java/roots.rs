//! AOSP & Gradle Java/Kotlin/AIDL source root discovery.
//!
//! Uses only `std::path` and `std::fs` so it can run standalone inside
//! `forge-remote-agent` without extra dependencies.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Directory names excluded when walking or probing for source roots.
pub const SKIP_DIRS: &[&str] = &[
    "out",
    "out_krn",
    "out_sys",
    "out_vnd",
    "out_hal",
    "prebuilts",
    ".git",
    ".repo",
    "node_modules",
    "build",
    ".gradle",
    "target",
    "dist",
];

/// Well-known Java source roots inside an AOSP checkout, relative to the
/// project root.
pub const AOSP_JAVA_ROOTS: &[&str] = &[
    "frameworks/base/core/java",
    "frameworks/base/graphics/java",
    "frameworks/base/services/core/java",
    "frameworks/base/services/java",
    "frameworks/base/packages/SystemUI/src",
    "frameworks/base/telephony/java",
    "frameworks/base/media/java",
    "frameworks/base/location/java",
    "frameworks/base/wifi/java",
    "frameworks/base/nfc/java",
    "frameworks/base/opengl/java",
    "libcore/ojluni/src/main/java",
    "libcore/luni/src/main/java",
];

/// Maximum number of directories returned by [`candidate_source_roots`].
const MAX_CANDIDATE_ROOTS: usize = 24;

/// Maximum number of ancestor directories inspected for nearby module roots.
const MAX_ANCESTORS: usize = 4;

/// Multi-segment source root markers checked first so nested package names
/// such as `libcore/ojluni/src/main/java/java/lang/String.java` resolve to
/// `src/main/java` instead of the inner `java` package segment.
const MULTI_ROOT_SEGMENTS: &[&[&str]] = &[
    &["src", "main", "java"],
    &["src", "main", "kotlin"],
    &["src", "test", "java"],
];

/// Single-segment source root markers checked when no multi-segment marker
/// matches.
const SINGLE_ROOT_SEGMENTS: &[&str] = &["src", "java"];

/// Subdirectories probed under each nearby ancestor module directory.
const NEARBY_ROOT_SUBDIRS: &[&str] = &[
    "src/main/java",
    "src/main/kotlin",
    "src",
    "java",
    "aidl",
];

/// Returns `true` if `path` has a `.java`, `.kt`, `.kts`, or `.aidl` extension
/// (matched ASCII case-insensitively).
pub fn is_java_like_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("java")
                || ext.eq_ignore_ascii_case("kt")
                || ext.eq_ignore_ascii_case("kts")
                || ext.eq_ignore_ascii_case("aidl")
        })
}

/// Infers the source root for `file` by stripping the package suffix after a
/// `src/`, `java/`, `src/main/java/`, `src/main/kotlin/`, or `src/test/java/`
/// segment while guaranteeing the result stays within `project_root`.
///
/// Returns `None` if `file` escapes `project_root` (lexically, via `..`, or via
/// symlink resolution) or has no matching source-root segment in its parent
/// directories.
pub fn infer_source_root(file: &Path, project_root: &Path) -> Option<PathBuf> {
    let (base, rel_file) = resolve_within_root(file, project_root)?;
    let rel_parent = rel_file.parent()?;
    let comps: Vec<&str> = rel_parent
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    if comps.is_empty() {
        return None;
    }

    // Pass 1: innermost multi-segment marker (packages never contain `src/main/java`, etc.).
    let mut best_end: Option<usize> = None;
    for marker in MULTI_ROOT_SEGMENTS {
        if comps.len() < marker.len() {
            continue;
        }
        for start in 0..=(comps.len() - marker.len()) {
            if &comps[start..start + marker.len()] == *marker {
                let end = start + marker.len();
                if best_end.is_none_or(|prev| end > prev) {
                    best_end = Some(end);
                }
            }
        }
    }

    // Pass 2: outermost single-segment marker (handles `src/com/example/java/Parser.java`
    // and `app/java/java/lang/Foo.java`).
    let end = match best_end {
        Some(end) => end,
        None => comps
            .iter()
            .position(|seg| SINGLE_ROOT_SEGMENTS.contains(seg))
            .map(|idx| idx + 1)?,
    };

    let mut root = base;
    for seg in &comps[..end] {
        root.push(seg);
    }

    let root_canon = fs::canonicalize(project_root).ok();
    if !is_within_root_canon(&root, project_root, root_canon.as_deref()) {
        return None;
    }
    Some(root)
}

/// Returns an ordered, deduplicated list of existing candidate source root
/// directories for `file` within `project_root`, capped at
/// [`MAX_CANDIDATE_ROOTS`]:
///
/// 1. `file`'s inferred source root (via [`infer_source_root`]) if it exists.
/// 2. Nearby module `src/main/java`, `src/main/kotlin`, `src`, `java`, and
///    `aidl` directories across up to 4 ancestors (never escaping
///    `project_root` or traversing [`SKIP_DIRS`]).
/// 3. Existing [`AOSP_JAVA_ROOTS`] under `project_root`.
pub fn candidate_source_roots(file: &Path, project_root: &Path) -> Vec<PathBuf> {
    let root_canon = fs::canonicalize(project_root).ok();
    let mut results = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let mut push_if_valid = |candidate: PathBuf, allow_skip_dir: bool| -> bool {
        if results.len() >= MAX_CANDIDATE_ROOTS {
            return true;
        }
        if !candidate.is_dir() {
            return false;
        }
        if !is_within_root_canon(&candidate, project_root, root_canon.as_deref()) {
            return false;
        }
        if !allow_skip_dir
            && has_skipped_relative_component(&candidate, project_root, root_canon.as_deref())
        {
            return false;
        }
        let key = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
        if seen.insert(key) {
            results.push(candidate);
        }
        results.len() >= MAX_CANDIDATE_ROOTS
    };

    // (1) File's inferred source root.
    let inferred = infer_source_root(file, project_root);
    if let Some(ref root) = inferred {
        push_if_valid(root.clone(), true);
    }

    // (2) Nearby module source directories up to 4 ancestors, staying inside `project_root`.
    if let Some((base, rel_file)) = resolve_within_root(file, project_root) {
        let start_dir = if let Some(ref root) = inferred {
            root.clone()
        } else if let Some(rel_parent) = rel_file.parent() {
            let mut dir = base.clone();
            dir.push(rel_parent);
            dir
        } else {
            base.clone()
        };

        'ancestors: for ancestor in start_dir.ancestors().take(MAX_ANCESTORS) {
            if !ancestor.starts_with(&base) {
                break;
            }
            if !is_within_root_canon(ancestor, project_root, root_canon.as_deref()) {
                break;
            }
            for subdir in NEARBY_ROOT_SUBDIRS {
                if push_if_valid(join_rel(ancestor, subdir), false) {
                    break 'ancestors;
                }
            }
        }
    }

    // (3) Existing well-known AOSP Java roots under a nested AOSP root (when
    //     `project_root` wraps `operation/alps`, etc.) and under `project_root`.
    if let Some(aosp_root) = infer_aosp_root(file, project_root)
        && aosp_root != project_root
    {
        for rel in AOSP_JAVA_ROOTS {
            if push_if_valid(join_rel(&aosp_root, rel), false) {
                return results;
            }
        }
    }
    for rel in AOSP_JAVA_ROOTS {
        if push_if_valid(join_rel(project_root, rel), false) {
            break;
        }
    }

    results
}

/// Detects an enclosing AOSP checkout root (for example `Y24T/operation/alps`)
/// strictly within `project_root` when the user authorized a parent wrapper
/// directory above the real AOSP tree.
pub fn infer_aosp_root(file: &Path, project_root: &Path) -> Option<PathBuf> {
    let (base, rel_file) = resolve_within_root(file, project_root)?;
    let mut cur = base.clone();
    if let Some(rel_parent) = rel_file.parent() {
        cur.push(rel_parent);
    }
    let root_canon = fs::canonicalize(project_root).ok();
    for anc in cur.ancestors() {
        if !anc.starts_with(&base) {
            break;
        }
        if !is_within_root_canon(anc, project_root, root_canon.as_deref()) {
            break;
        }
        let has_frameworks = anc.join("frameworks/base").is_dir();
        let has_libcore = anc.join("libcore").is_dir();
        if has_frameworks || (has_libcore && anc.join("Android.bp").is_file()) {
            return Some(anc.to_path_buf());
        }
        if anc == base {
            break;
        }
    }
    None
}

fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for seg in rel.split('/') {
        if !seg.is_empty() {
            out.push(seg);
        }
    }
    out
}

/// Resolves `file` relative to `project_root` without allowing `..` traversal
/// or symlink escapes outside `project_root`.
fn resolve_within_root(file: &Path, project_root: &Path) -> Option<(PathBuf, PathBuf)> {
    if let Ok(rel) = file.strip_prefix(project_root) {
        if rel.components().any(|c| matches!(c, Component::ParentDir)) {
            return None;
        }
        if let (Ok(root_canon), Ok(file_canon)) =
            (fs::canonicalize(project_root), fs::canonicalize(file))
            && !file_canon.starts_with(&root_canon)
        {
            return None;
        }
        return Some((project_root.to_path_buf(), rel.to_path_buf()));
    }

    let root_canon = fs::canonicalize(project_root).ok()?;
    let file_canon = fs::canonicalize(file).ok()?;
    let rel = file_canon.strip_prefix(&root_canon).ok()?;
    Some((root_canon, rel.to_path_buf()))
}

fn is_within_root_canon(candidate: &Path, project_root: &Path, root_canon: Option<&Path>) -> bool {
    if candidate.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    if let (Some(rc), Ok(cc)) = (root_canon, fs::canonicalize(candidate)) {
        return cc.starts_with(rc);
    }
    candidate.starts_with(project_root)
}

fn has_skipped_relative_component(
    candidate: &Path,
    project_root: &Path,
    root_canon: Option<&Path>,
) -> bool {
    let rel = candidate.strip_prefix(project_root).ok().or_else(|| {
        let rc = root_canon?;
        candidate.strip_prefix(rc).ok()
    });
    let Some(rel) = rel else {
        return true;
    };
    rel.components().any(|c| match c {
        Component::Normal(seg) => seg.to_str().is_some_and(|s| SKIP_DIRS.contains(&s)),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn make_dir(root: &Path, rel: &str) -> PathBuf {
        let p = join_rel(root, rel);
        fs::create_dir_all(&p).expect("create test dir");
        p
    }

    fn make_file(root: &Path, rel: &str) -> PathBuf {
        let p = join_rel(root, rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(&p, "").expect("write test file");
        p
    }

    #[test]
    fn constants_contain_expected_entries() {
        for dir in [
            "out",
            "out_krn",
            "out_sys",
            "out_vnd",
            "out_hal",
            "prebuilts",
            ".git",
            ".repo",
            "node_modules",
            "build",
            ".gradle",
            "target",
            "dist",
        ] {
            assert!(SKIP_DIRS.contains(&dir), "missing SKIP_DIRS entry: {dir}");
        }
        for root in [
            "frameworks/base/core/java",
            "frameworks/base/services/core/java",
            "frameworks/base/services/java",
            "frameworks/base/packages/SystemUI/src",
            "frameworks/base/telephony/java",
            "frameworks/base/media/java",
            "libcore/ojluni/src/main/java",
            "libcore/luni/src/main/java",
        ] {
            assert!(
                AOSP_JAVA_ROOTS.contains(&root),
                "missing AOSP_JAVA_ROOTS entry: {root}"
            );
        }
    }

    #[test]
    fn is_java_like_file_matches_expected_extensions() {
        assert!(is_java_like_file(Path::new("Main.java")));
        assert!(is_java_like_file(Path::new("dir/Main.kt")));
        assert!(is_java_like_file(Path::new("build.gradle.kts")));
        assert!(is_java_like_file(Path::new("IFoo.aidl")));
        assert!(is_java_like_file(Path::new("UPPER.JAVA")));
        assert!(is_java_like_file(Path::new("Upper.KT")));

        assert!(!is_java_like_file(Path::new("main.rs")));
        assert!(!is_java_like_file(Path::new("foo.c")));
        assert!(!is_java_like_file(Path::new("Android.bp")));
        assert!(!is_java_like_file(Path::new("no_ext")));
        assert!(!is_java_like_file(Path::new(".java")));
    }

    #[test]
    fn infer_source_root_handles_aosp_and_gradle_layouts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        assert_eq!(
            infer_source_root(
                &join_rel(root, "frameworks/base/core/java/android/app/Activity.java"),
                root
            ),
            Some(join_rel(root, "frameworks/base/core/java"))
        );
        assert_eq!(
            infer_source_root(
                &join_rel(
                    root,
                    "frameworks/base/packages/SystemUI/src/com/android/systemui/SystemUI.java"
                ),
                root
            ),
            Some(join_rel(root, "frameworks/base/packages/SystemUI/src"))
        );
        // Nested `java` package segment must not override `src/main/java`.
        assert_eq!(
            infer_source_root(
                &join_rel(root, "libcore/ojluni/src/main/java/java/lang/String.java"),
                root
            ),
            Some(join_rel(root, "libcore/ojluni/src/main/java"))
        );
        assert_eq!(
            infer_source_root(
                &join_rel(root, "app/src/main/java/com/example/Main.java"),
                root
            ),
            Some(join_rel(root, "app/src/main/java"))
        );
        assert_eq!(
            infer_source_root(
                &join_rel(root, "app/src/main/kotlin/com/example/Main.kt"),
                root
            ),
            Some(join_rel(root, "app/src/main/kotlin"))
        );
        assert_eq!(
            infer_source_root(
                &join_rel(root, "app/src/test/java/com/example/MainTest.java"),
                root
            ),
            Some(join_rel(root, "app/src/test/java"))
        );
        // Package folder named `java` under `src/` must resolve to `src/`.
        assert_eq!(
            infer_source_root(
                &join_rel(root, "mod/src/com/example/java/Parser.java"),
                root
            ),
            Some(join_rel(root, "mod/src"))
        );
        // Double `java` segment without `src/main/java` uses outermost `java`.
        assert_eq!(
            infer_source_root(&join_rel(root, "mod/java/java/lang/Foo.java"), root),
            Some(join_rel(root, "mod/java"))
        );
    }

    #[test]
    fn infer_source_root_rejects_missing_markers_and_escapes() {
        let outer = tempfile::tempdir().unwrap();
        let proj = make_dir(outer.path(), "proj");

        // No source-root segment in parent dirs.
        assert_eq!(
            infer_source_root(&join_rel(&proj, "other/pkg/Foo.java"), &proj),
            None
        );
        // Directly under project_root.
        assert_eq!(infer_source_root(&join_rel(&proj, "Foo.java"), &proj), None);
        // File outside project_root.
        let outside = join_rel(outer.path(), "src/com/example/Outside.java");
        assert_eq!(infer_source_root(&outside, &proj), None);
        // ParentDir traversal escaping project_root.
        let escaped = proj.join("..").join("src").join("Foo.java");
        assert_eq!(infer_source_root(&escaped, &proj), None);
    }

    #[test]
    fn candidate_source_roots_orders_dedups_and_stays_in_root() {
        let outer = tempfile::tempdir().unwrap();
        // Put a decoy source root outside project_root to verify no escaping.
        make_dir(outer.path(), "src");
        make_dir(outer.path(), "java");

        let proj = make_dir(outer.path(), "proj");
        let inferred = make_dir(&proj, "app/src/main/java");
        let kt = make_dir(&proj, "app/src/main/kotlin");
        let app_src = make_dir(&proj, "app/src");
        let aidl = make_dir(&proj, "app/aidl");
        let aosp_core = make_dir(&proj, "frameworks/base/core/java");
        let aosp_sysui = make_dir(&proj, "frameworks/base/packages/SystemUI/src");
        make_dir(&proj, "out/soong/src");
        make_dir(&proj, "build/src");

        let file = make_file(&proj, "app/src/main/java/com/example/deep/pkg/Main.java");
        let roots = candidate_source_roots(&file, &proj);

        assert_eq!(roots.first(), Some(&inferred));
        assert!(roots.contains(&kt));
        assert!(roots.contains(&app_src));
        assert!(roots.contains(&aidl));
        assert!(roots.contains(&aosp_core));
        assert!(roots.contains(&aosp_sysui));

        // Verify ordering: nearby dirs precede AOSP fallback roots.
        let kt_idx = roots.iter().position(|p| p == &kt).unwrap();
        let aosp_idx = roots.iter().position(|p| p == &aosp_core).unwrap();
        assert!(kt_idx < aosp_idx);

        // No duplicates.
        let unique: HashSet<_> = roots.iter().collect();
        assert_eq!(unique.len(), roots.len());

        // No escapes outside `proj` and no skipped dirs.
        assert!(!roots.iter().any(|p| p == &join_rel(outer.path(), "src")));
        assert!(!roots.iter().any(|p| p == &join_rel(outer.path(), "java")));
        assert!(!roots.iter().any(|p| p == &join_rel(&proj, "out/soong/src")));
        assert!(!roots.iter().any(|p| p == &join_rel(&proj, "build/src")));
    }

    #[test]
    fn candidate_source_roots_skips_mtk_split_out_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path();
        let real_src = make_dir(proj, "src");

        for dir in ["out_sys", "out_vnd", "out_hal"] {
            let skipped_src = make_dir(proj, &format!("{dir}/mod/src"));
            let file = make_file(proj, &format!("{dir}/mod/Foo.java"));
            let roots = candidate_source_roots(&file, proj);
            assert!(!roots.contains(&skipped_src), "{dir} src must be skipped");
            assert_eq!(roots, vec![real_src.clone()]);
        }
    }

    #[test]
    fn candidate_source_roots_allows_project_root_inside_dir_named_build() {
        let outer = tempfile::tempdir().unwrap();
        let proj = make_dir(outer.path(), "build/repo");
        let src = make_dir(&proj, "mod/src");
        let file = make_file(&proj, "mod/src/com/example/Main.java");

        let roots = candidate_source_roots(&file, &proj);
        assert_eq!(roots, vec![src]);
    }

    #[test]
    fn candidate_source_roots_respects_ancestor_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path();
        let distant_src = make_dir(proj, "src");
        let file = make_file(proj, "a/b/c/d/e/Foo.java");

        let roots = candidate_source_roots(&file, proj);
        // 4 ancestors from `a/b/c/d/e` stop at `a/b`, so `proj/src` is out of range.
        assert!(!roots.contains(&distant_src));
    }

    #[test]
    fn candidate_source_roots_caps_total_results() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path();

        // Create 5 nearby dirs at each of 4 ancestor levels (20) + 8 AOSP roots (28 total).
        for prefix in ["a/b/c", "a/b", "a", ""] {
            for sub in NEARBY_ROOT_SUBDIRS {
                let rel = if prefix.is_empty() {
                    (*sub).to_string()
                } else {
                    format!("{prefix}/{sub}")
                };
                make_dir(proj, &rel);
            }
        }
        for aosp in AOSP_JAVA_ROOTS {
            make_dir(proj, aosp);
        }

        let file = make_file(proj, "a/b/c/Foo.java");
        let roots = candidate_source_roots(&file, proj);
        assert_eq!(roots.len(), MAX_CANDIDATE_ROOTS);
    }

    #[test]
    fn candidate_source_roots_handles_file_outside_project_root() {
        let outer = tempfile::tempdir().unwrap();
        let proj = make_dir(outer.path(), "proj");
        let aosp_core = make_dir(&proj, "frameworks/base/core/java");
        let outside = make_file(outer.path(), "other/src/com/example/Main.java");

        let roots = candidate_source_roots(&outside, &proj);
        assert_eq!(roots, vec![aosp_core]);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escaping_project_root() {
        use std::os::unix::fs::symlink;

        let outer = tempfile::tempdir().unwrap();
        let proj = make_dir(outer.path(), "proj");
        let escaped_dir = make_dir(outer.path(), "escaped/src/com/example");
        let escaped_file = make_file(&escaped_dir, "Evil.java");

        let link = proj.join("link");
        symlink(outer.path().join("escaped"), &link).unwrap();

        assert_eq!(
            infer_source_root(&link.join("src/com/example/Evil.java"), &proj),
            None
        );
        assert_eq!(infer_source_root(&escaped_file, &proj), None);
        assert!(candidate_source_roots(&link.join("src/com/example/Evil.java"), &proj).is_empty());
    }
}
