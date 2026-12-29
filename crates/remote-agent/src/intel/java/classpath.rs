//! AOSP Soong Eclipse `.project` / `.classpath` synthesizer.
//!
//! All generated metadata is written strictly to a caller-supplied private
//! scratch directory so the user's source tree is never mutated.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Component, Path, PathBuf},
};

/// Maximum number of `<classpathentry .../>` elements emitted into `.classpath`.
pub const MAX_CLASSPATH_ENTRIES: usize = 512;

const MAX_SCAN_DEPTH: usize = 6;
const MAX_SCAN_DIRS: usize = 512;
const MAX_SCAN_ENTRIES: usize = 8192;

const ECLIPSE_JAVA_BUILDER: &str = "org.eclipse.jdt.core.javabuilder";
const ECLIPSE_JAVA_NATURE: &str = "org.eclipse.jdt.core.javanature";
const ECLIPSE_JRE_CONTAINER: &str = "org.eclipse.jdt.launching.JRE_CONTAINER";
const ECLIPSE_STANDARD_VM_TYPE: &str =
    "org.eclipse.jdt.internal.debug.ui.launcher.StandardVMType";

/// Inputs required to synthesize Eclipse JDT `.project` and `.classpath` files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClasspathSpec {
    pub project_name: String,
    pub src_dirs: Vec<PathBuf>,
    pub lib_jars: Vec<PathBuf>,
    pub src_jars: Vec<PathBuf>,
    pub output_dir: PathBuf,
    pub jre_name: Option<String>,
}

/// Escape XML special characters (`&`, `<`, `>`, `"`, `'`).
pub fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Strip characters forbidden by XML 1.0 before escaping (used only in the
/// infallible `.project` renderer).
fn strip_xml10_invalid_chars(raw: &str) -> String {
    raw.chars()
        .filter(|&c| !matches!(c, '\u{00}'..='\u{08}' | '\u{0B}' | '\u{0C}' | '\u{0E}'..='\u{1F}' | '\u{7F}'))
        .collect()
}

fn ensure_no_control_chars(label: &str, value: &str) -> Result<(), String> {
    if let Some(ch) = value.chars().find(|c| c.is_control()) {
        return Err(format!(
            "{label} contains forbidden control character U+{:04X}",
            ch as u32
        ));
    }
    Ok(())
}

fn path_to_clean_str(label: &str, path: &Path) -> Result<String, String> {
    let s = path
        .to_str()
        .ok_or_else(|| format!("{label} is not valid UTF-8"))?;
    ensure_no_control_chars(label, s)?;
    Ok(s.to_owned())
}

fn is_srcjar(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("srcjar"))
}

fn is_jar(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
}

/// Derive a normalized key used to pair compiled jars with source archives
/// (e.g., `foo.jar` <-> `foo.srcjar`, `foo-sources.jar`, or `foo-src.jar`).
fn source_match_key(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let stripped = stem
        .strip_suffix("-sources")
        .or_else(|| stem.strip_suffix("-src"))
        .unwrap_or(stem);
    if stripped.is_empty() {
        return None;
    }
    Some(stripped.to_owned())
}

struct SourceIndex {
    /// Exact `(parent_dir, stem)` match (highest priority).
    by_dir_and_stem: HashMap<(Option<PathBuf>, String), String>,
    /// Exact file stem match anywhere in `src_jars`.
    by_exact_stem: HashMap<String, String>,
    /// Normalized stem match (`-sources` / `-src` stripped).
    by_normalized_key: HashMap<String, String>,
}

impl SourceIndex {
    fn build(src_candidates: &[(PathBuf, String)]) -> Self {
        let mut by_dir_and_stem = HashMap::new();
        let mut by_exact_stem = HashMap::new();
        let mut by_normalized_key = HashMap::new();

        for (path, clean_str) in src_candidates {
            let parent = path.parent().map(Path::to_path_buf);
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                by_dir_and_stem
                    .entry((parent.clone(), stem.to_owned()))
                    .or_insert_with(|| clean_str.clone());
                by_exact_stem
                    .entry(stem.to_owned())
                    .or_insert_with(|| clean_str.clone());
            }
            if let Some(key) = source_match_key(path) {
                by_dir_and_stem
                    .entry((parent, key.clone()))
                    .or_insert_with(|| clean_str.clone());
                by_normalized_key
                    .entry(key)
                    .or_insert_with(|| clean_str.clone());
            }
        }

        Self {
            by_dir_and_stem,
            by_exact_stem,
            by_normalized_key,
        }
    }

    fn find_for(&self, jar: &Path) -> Option<&str> {
        let parent = jar.parent().map(Path::to_path_buf);
        if let Some(stem) = jar.file_stem().and_then(|s| s.to_str())
            && let Some(hit) = self.by_dir_and_stem.get(&(parent.clone(), stem.to_owned()))
        {
            return Some(hit.as_str());
        }
        if let Some(key) = source_match_key(jar)
            && let Some(hit) = self.by_dir_and_stem.get(&(parent, key))
        {
            return Some(hit.as_str());
        }
        if let Some(stem) = jar.file_stem().and_then(|s| s.to_str())
            && let Some(hit) = self.by_exact_stem.get(stem)
        {
            return Some(hit.as_str());
        }
        if let Some(key) = source_match_key(jar)
            && let Some(hit) = self.by_normalized_key.get(&key)
        {
            return Some(hit.as_str());
        }
        None
    }
}

/// Render a valid Eclipse `.project` XML file with Java builder/nature and
/// `<linkedResources>` pointing to read-only source directories.
pub fn render_project_xml(project_name: &str, linked_srcs: &[(String, PathBuf)]) -> String {
    let safe_name = xml_escape(&strip_xml10_invalid_chars(project_name));
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<projectDescription>\n");
    xml.push_str("  <name>");
    xml.push_str(&safe_name);
    xml.push_str("</name>\n");
    xml.push_str("  <comment></comment>\n");
    xml.push_str("  <projects>\n");
    xml.push_str("  </projects>\n");
    xml.push_str("  <buildSpec>\n");
    xml.push_str("    <buildCommand>\n");
    xml.push_str("      <name>");
    xml.push_str(ECLIPSE_JAVA_BUILDER);
    xml.push_str("</name>\n");
    xml.push_str("      <arguments>\n");
    xml.push_str("      </arguments>\n");
    xml.push_str("    </buildCommand>\n");
    xml.push_str("  </buildSpec>\n");
    xml.push_str("  <natures>\n");
    xml.push_str("    <nature>");
    xml.push_str(ECLIPSE_JAVA_NATURE);
    xml.push_str("</nature>\n");
    xml.push_str("  </natures>\n");
    xml.push_str("  <linkedResources>\n");
    for (link_name, target_dir) in linked_srcs {
        let escaped_link = xml_escape(&strip_xml10_invalid_chars(link_name));
        let escaped_loc = xml_escape(&strip_xml10_invalid_chars(&target_dir.to_string_lossy()));
        xml.push_str("    <link>\n");
        xml.push_str("      <name>");
        xml.push_str(&escaped_link);
        xml.push_str("</name>\n");
        xml.push_str("      <type>2</type>\n");
        xml.push_str("      <location>");
        xml.push_str(&escaped_loc);
        xml.push_str("</location>\n");
        xml.push_str("    </link>\n");
    }
    xml.push_str("  </linkedResources>\n");
    xml.push_str("</projectDescription>\n");
    xml
}

/// Render a valid Eclipse `.classpath` XML file capped at `MAX_CLASSPATH_ENTRIES`.
///
/// Rejects control characters in paths and names, deduplicates source and jar
/// entries while preserving order, and attaches `sourcepath` on matching
/// jar / srcjar pairs when present.
pub fn render_classpath_xml(spec: &ClasspathSpec) -> Result<String, String> {
    ensure_no_control_chars("project_name", &spec.project_name)?;
    if let Some(jre) = &spec.jre_name {
        ensure_no_control_chars("jre_name", jre)?;
    }

    let output_str = path_to_clean_str("output_dir", &spec.output_dir)?;
    if output_str.is_empty() {
        return Err("output_dir must not be empty".to_owned());
    }

    let mut clean_src_dirs = Vec::with_capacity(spec.src_dirs.len());
    for src in &spec.src_dirs {
        clean_src_dirs.push(path_to_clean_str("src_dir", src)?);
    }

    let mut src_candidates = Vec::with_capacity(spec.src_jars.len());
    for src_jar in &spec.src_jars {
        let s = path_to_clean_str("src_jar", src_jar)?;
        src_candidates.push((src_jar.clone(), s));
    }

    let mut clean_lib_jars = Vec::with_capacity(spec.lib_jars.len());
    for lib_jar in &spec.lib_jars {
        let s = path_to_clean_str("lib_jar", lib_jar)?;
        if is_srcjar(lib_jar) {
            src_candidates.push((lib_jar.clone(), s));
        } else {
            clean_lib_jars.push((lib_jar.as_path(), s));
        }
    }

    let source_index = SourceIndex::build(&src_candidates);

    // Reserve 2 slots for the JRE container and the output entry so the total
    // number of `<classpathentry .../>` elements never exceeds MAX_CLASSPATH_ENTRIES.
    let mut remaining = MAX_CLASSPATH_ENTRIES.saturating_sub(2);

    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<classpath>\n");

    let mut seen_src = HashSet::new();
    for src in clean_src_dirs {
        if remaining == 0 {
            break;
        }
        if src.is_empty() || !seen_src.insert(src.clone()) {
            continue;
        }
        xml.push_str("  <classpathentry kind=\"src\" path=\"");
        xml.push_str(&xml_escape(&src));
        xml.push_str("\"/>\n");
        remaining -= 1;
    }

    let jre_path = match spec.jre_name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => {
            format!("{ECLIPSE_JRE_CONTAINER}/{ECLIPSE_STANDARD_VM_TYPE}/{name}")
        }
        _ => ECLIPSE_JRE_CONTAINER.to_owned(),
    };
    xml.push_str("  <classpathentry kind=\"con\" path=\"");
    xml.push_str(&xml_escape(&jre_path));
    xml.push_str("\"/>\n");

    let mut seen_lib = HashSet::new();
    for (jar_path, jar_str) in clean_lib_jars {
        if remaining == 0 {
            break;
        }
        if jar_str.is_empty() || !seen_lib.insert(jar_str.clone()) {
            continue;
        }
        xml.push_str("  <classpathentry kind=\"lib\" path=\"");
        xml.push_str(&xml_escape(&jar_str));
        xml.push('"');
        if let Some(src_path) = source_index.find_for(jar_path) {
            xml.push_str(" sourcepath=\"");
            xml.push_str(&xml_escape(src_path));
            xml.push('"');
        }
        xml.push_str("/>\n");
        remaining -= 1;
    }

    xml.push_str("  <classpathentry kind=\"output\" path=\"");
    xml.push_str(&xml_escape(&output_str));
    xml.push_str("\"/>\n");
    xml.push_str("</classpath>\n");
    Ok(xml)
}

fn validate_module_rel(module_rel: &str) -> Option<Vec<&str>> {
    if module_rel.is_empty() || module_rel.chars().any(|c| c.is_control()) {
        return None;
    }
    if module_rel.contains('\\') {
        return None;
    }
    let path = Path::new(module_rel);
    if path.is_absolute() {
        return None;
    }
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => parts.push(seg.to_str()?),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!parts.is_empty()).then_some(parts)
}

fn classify_soong_artifact(path: &Path) -> Option<u8> {
    if is_srcjar(path) {
        return Some(3);
    }
    if !is_jar(path) {
        return None;
    }
    let parent_name = path.parent()?.file_name()?.to_str()?;
    match parent_name {
        "turbine-combined" => Some(0),
        "combined" => Some(1),
        "javac" => Some(2),
        _ => None,
    }
}

/// Perform a bounded scan of `out/soong/.intermediates/<module_rel>/` for
/// `turbine-combined/*.jar`, `combined/*.jar`, `javac/*.jar`, and `*.srcjar`.
///
/// Prefers `turbine-combined` and `combined` jars over raw `javac` intermediates,
/// returns deterministically sorted results capped at `max_jars`, and returns an
/// empty vector if `out/` is missing or `module_rel` is invalid.
pub fn discover_soong_jars(project_root: &Path, module_rel: &str, max_jars: usize) -> Vec<PathBuf> {
    if max_jars == 0 {
        return Vec::new();
    }
    let Some(parts) = validate_module_rel(module_rel) else {
        return Vec::new();
    };
    let intermediates_root = project_root.join("out").join("soong").join(".intermediates");
    if !intermediates_root.is_dir() {
        return Vec::new();
    }
    let mut module_dir = intermediates_root.clone();
    for seg in parts {
        module_dir.push(seg);
    }
    if !module_dir.is_dir() {
        return Vec::new();
    }

    // Refuse symlink escapes outside out/soong/.intermediates/.
    if let (Ok(root_canon), Ok(mod_canon)) = (
        fs::canonicalize(&intermediates_root),
        fs::canonicalize(&module_dir),
    ) && !mod_canon.starts_with(&root_canon)
    {
        return Vec::new();
    }

    let mut queue = VecDeque::new();
    queue.push_back((module_dir, 0usize));
    let mut visited_dirs = 0usize;
    let mut visited_entries = 0usize;
    let mut found: Vec<(u8, PathBuf)> = Vec::new();

    while let Some((dir, depth)) = queue.pop_front() {
        if visited_dirs >= MAX_SCAN_DIRS || visited_entries >= MAX_SCAN_ENTRIES {
            break;
        }
        visited_dirs += 1;

        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            if visited_entries >= MAX_SCAN_ENTRIES {
                break;
            }
            visited_entries += 1;

            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                if depth < MAX_SCAN_DEPTH {
                    queue.push_back((path, depth + 1));
                }
            } else if ft.is_file()
                && let Some(tier) = classify_soong_artifact(&path)
            {
                found.push((tier, path));
            }
        }
    }

    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    found.truncate(max_jars);
    found.into_iter().map(|(_, p)| p).collect()
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_best_effort(path: &Path) -> PathBuf {
    let normalized = normalize_lexical(path);
    if let Ok(canon) = fs::canonicalize(&normalized) {
        return canon;
    }
    let mut existing = normalized.as_path();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return normalized;
        };
        tail.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            return normalized;
        };
        existing = parent;
    }
    let mut resolved = fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    for seg in tail.into_iter().rev() {
        resolved.push(seg);
    }
    resolved
}

fn scratch_overlaps_source(scratch_dir: &Path, src_dir: &Path) -> bool {
    let s_lex = normalize_lexical(scratch_dir);
    let r_lex = normalize_lexical(src_dir);
    if s_lex == r_lex || s_lex.starts_with(&r_lex) {
        return true;
    }
    let s_res = resolve_best_effort(scratch_dir);
    let r_res = resolve_best_effort(src_dir);
    s_res == r_res || s_res.starts_with(&r_res)
}

fn make_link_name(index: usize, src_dir: &Path) -> String {
    let base = src_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .collect::<String>();
    if base.is_empty() || base == "." || base == ".." {
        format!("src_{index}")
    } else {
        format!("src_{index}_{base}")
    }
}

fn write_file_atomic(target: &Path, contents: &str) -> Result<(), String> {
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("invalid target filename: {}", target.display()))?;
    let tmp_path = target.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    if let Err(err) = fs::write(&tmp_path, contents.as_bytes()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to write {}: {err}", tmp_path.display()));
    }
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to rename into {}: {err}", target.display()));
    }
    Ok(())
}

/// Write Eclipse `.project` and `.classpath` metadata strictly inside
/// `scratch_dir`, refusing to write into or inside any directory in
/// `spec.src_dirs`.
pub fn write_eclipse_metadata(
    scratch_dir: &Path,
    spec: &ClasspathSpec,
) -> Result<(PathBuf, PathBuf), String> {
    let scratch_str = path_to_clean_str("scratch_dir", scratch_dir)?;
    if scratch_str.is_empty() {
        return Err("scratch_dir must not be empty".to_owned());
    }

    for src_dir in &spec.src_dirs {
        path_to_clean_str("src_dir", src_dir)?;
        if scratch_overlaps_source(scratch_dir, src_dir) {
            return Err(format!(
                "scratch_dir ({}) must be distinct from and outside src_dir ({})",
                scratch_dir.display(),
                src_dir.display()
            ));
        }
    }

    // Validate and render `.classpath` before creating or modifying scratch_dir.
    let classpath_xml = render_classpath_xml(spec)?;

    let linked_srcs: Vec<(String, PathBuf)> = spec
        .src_dirs
        .iter()
        .enumerate()
        .map(|(idx, dir)| (make_link_name(idx, dir), dir.clone()))
        .collect();
    let project_xml = render_project_xml(&spec.project_name, &linked_srcs);

    fs::create_dir_all(scratch_dir)
        .map_err(|err| format!("failed to create scratch_dir {}: {err}", scratch_dir.display()))?;

    let project_path = scratch_dir.join(".project");
    let classpath_path = scratch_dir.join(".classpath");
    write_file_atomic(&project_path, &project_xml)?;
    write_file_atomic(&classpath_path, &classpath_xml)?;
    Ok((project_path, classpath_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "forgeterm_java_cp_{tag}_{}_{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self { path: dir }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, b"").expect("touch file");
    }

    fn sample_spec() -> ClasspathSpec {
        ClasspathSpec {
            project_name: "aosp-framework".to_owned(),
            src_dirs: vec![PathBuf::from("/src/frameworks/base/core/java")],
            lib_jars: vec![
                PathBuf::from("/out/combined/framework.jar"),
                PathBuf::from("/out/combined/services.jar"),
            ],
            src_jars: vec![PathBuf::from("/out/framework.srcjar")],
            output_dir: PathBuf::from("/scratch/bin"),
            jre_name: Some("JavaSE-17".to_owned()),
        }
    }

    #[test]
    fn xml_escape_escapes_all_five_chars() {
        assert_eq!(
            xml_escape(r#"a&b<c>d"e'f"#),
            "a&amp;b&lt;c&gt;d&quot;e&apos;f"
        );
        assert_eq!(xml_escape("plain/path_123.jar"), "plain/path_123.jar");
    }

    #[test]
    fn render_project_xml_contains_builder_nature_and_escaped_links() {
        let links = vec![(
            "src_0".to_owned(),
            PathBuf::from("/aosp/pkg&<dir>/\"java'\u{07}"),
        )];
        let xml = render_project_xml("demo<proj>&1", &links);
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("<name>demo&lt;proj&gt;&amp;1</name>"));
        assert!(xml.contains("<name>org.eclipse.jdt.core.javabuilder</name>"));
        assert!(xml.contains("<nature>org.eclipse.jdt.core.javanature</nature>"));
        assert!(xml.contains("<type>2</type>"));
        assert!(xml.contains("<location>/aosp/pkg&amp;&lt;dir&gt;/&quot;java&apos;</location>"));
        assert!(!xml.contains('\u{07}'));
    }

    #[test]
    fn render_classpath_xml_attaches_matching_sourcepath() {
        let xml = render_classpath_xml(&sample_spec()).expect("valid spec");
        assert!(xml.contains("kind=\"src\" path=\"/src/frameworks/base/core/java\""));
        assert!(xml.contains(
            "kind=\"con\" path=\"org.eclipse.jdt.launching.JRE_CONTAINER/org.eclipse.jdt.internal.debug.ui.launcher.StandardVMType/JavaSE-17\""
        ));
        assert!(xml.contains(
            "kind=\"lib\" path=\"/out/combined/framework.jar\" sourcepath=\"/out/framework.srcjar\""
        ));
        assert!(xml.contains("kind=\"lib\" path=\"/out/combined/services.jar\"/>"));
        assert!(xml.contains("kind=\"output\" path=\"/scratch/bin\""));
    }

    #[test]
    fn render_classpath_xml_handles_sources_suffix_and_srcjar_in_lib_jars() {
        let spec = ClasspathSpec {
            project_name: "p".to_owned(),
            src_dirs: vec![],
            lib_jars: vec![
                PathBuf::from("/out/alpha.jar"),
                PathBuf::from("/out/alpha-sources.jar"),
                PathBuf::from("/out/beta.jar"),
                PathBuf::from("/out/beta.srcjar"),
            ],
            src_jars: vec![PathBuf::from("/srcjars/alpha-sources.jar")],
            output_dir: PathBuf::from("/scratch/out"),
            jre_name: None,
        };
        let xml = render_classpath_xml(&spec).expect("valid");
        assert!(xml.contains(
            "kind=\"lib\" path=\"/out/alpha.jar\" sourcepath=\"/srcjars/alpha-sources.jar\""
        ));
        assert!(xml.contains("kind=\"lib\" path=\"/out/beta.jar\" sourcepath=\"/out/beta.srcjar\""));
        assert!(!xml.contains("kind=\"lib\" path=\"/out/beta.srcjar\""));
        assert!(xml.contains("kind=\"con\" path=\"org.eclipse.jdt.launching.JRE_CONTAINER\""));
    }

    #[test]
    fn render_classpath_xml_caps_total_entries() {
        let mut spec = sample_spec();
        spec.lib_jars = (0..700)
            .map(|i| PathBuf::from(format!("/out/combined/lib_{i}.jar")))
            .collect();
        let xml = render_classpath_xml(&spec).expect("capped");
        let count = xml.matches("<classpathentry ").count();
        assert_eq!(count, MAX_CLASSPATH_ENTRIES);
        assert!(xml.contains("kind=\"con\""));
        assert!(xml.contains("kind=\"output\""));
    }

    #[test]
    fn render_classpath_xml_rejects_control_characters() {
        let mut spec = sample_spec();
        spec.lib_jars.push(PathBuf::from("/out/bad\nname.jar"));
        assert!(render_classpath_xml(&spec).is_err());

        let mut spec = sample_spec();
        spec.src_dirs.push(PathBuf::from("/src/bad\0dir"));
        assert!(render_classpath_xml(&spec).is_err());

        let mut spec = sample_spec();
        spec.output_dir = PathBuf::from("/scratch/out\r");
        assert!(render_classpath_xml(&spec).is_err());

        let mut spec = sample_spec();
        spec.project_name = "bad\tname".to_owned();
        assert!(render_classpath_xml(&spec).is_err());
    }

    #[test]
    fn render_classpath_xml_deduplicates_and_escapes() {
        let spec = ClasspathSpec {
            project_name: "p".to_owned(),
            src_dirs: vec![
                PathBuf::from("/src/a&b"),
                PathBuf::from("/src/a&b"),
            ],
            lib_jars: vec![
                PathBuf::from("/out/x\"y.jar"),
                PathBuf::from("/out/x\"y.jar"),
            ],
            src_jars: vec![],
            output_dir: PathBuf::from("/scratch/out"),
            jre_name: None,
        };
        let xml = render_classpath_xml(&spec).expect("valid");
        assert_eq!(xml.matches("kind=\"src\"").count(), 1);
        assert_eq!(xml.matches("kind=\"lib\"").count(), 1);
        assert!(xml.contains("path=\"/src/a&amp;b\""));
        assert!(xml.contains("path=\"/out/x&quot;y.jar\""));
    }

    #[test]
    fn discover_soong_jars_missing_out_and_bad_module_rel_return_empty() {
        let tmp = TestDir::new("missing");
        assert!(discover_soong_jars(&tmp.path, "frameworks/base/framework", 16).is_empty());
        assert!(discover_soong_jars(&tmp.path, "../escape", 16).is_empty());
        assert!(discover_soong_jars(&tmp.path, "", 16).is_empty());
        assert!(discover_soong_jars(&tmp.path, "/abs/path", 16).is_empty());
        assert!(discover_soong_jars(&tmp.path, "a\0b", 16).is_empty());
    }

    #[test]
    fn discover_soong_jars_prefers_turbine_and_combined_and_bounds_results() {
        let tmp = TestDir::new("discover");
        let base = tmp
            .path
            .join("out/soong/.intermediates/frameworks/base/framework/android_common");
        let turbine = base.join("turbine-combined/framework.jar");
        let combined = base.join("combined/framework.jar");
        let javac = base.join("javac/framework.jar");
        let srcjar = base.join("gen/framework.srcjar");
        let unrelated = base.join("dex/classes.jar");

        touch(&javac);
        touch(&srcjar);
        touch(&unrelated);
        touch(&combined);
        touch(&turbine);

        let all = discover_soong_jars(&tmp.path, "frameworks/base/framework", 10);
        assert_eq!(all, vec![turbine.clone(), combined.clone(), javac, srcjar]);

        let top2 = discover_soong_jars(&tmp.path, "frameworks/base/framework", 2);
        assert_eq!(top2, vec![turbine, combined]);

        assert!(discover_soong_jars(&tmp.path, "frameworks/base/framework", 0).is_empty());
    }

    #[test]
    fn write_eclipse_metadata_writes_only_to_scratch_dir() {
        let tmp = TestDir::new("write");
        let src_dir = tmp.path.join("src/module");
        let scratch_dir = tmp.path.join("private/scratch");
        fs::create_dir_all(&src_dir).expect("create src");

        let spec = ClasspathSpec {
            project_name: "mod".to_owned(),
            src_dirs: vec![src_dir.clone()],
            lib_jars: vec![tmp.path.join("out/combined/mod.jar")],
            src_jars: vec![tmp.path.join("out/mod.srcjar")],
            output_dir: scratch_dir.join("bin"),
            jre_name: Some("JavaSE-17".to_owned()),
        };

        let (proj, cp) = write_eclipse_metadata(&scratch_dir, &spec).expect("write metadata");
        assert_eq!(proj, scratch_dir.join(".project"));
        assert_eq!(cp, scratch_dir.join(".classpath"));
        assert!(proj.is_file());
        assert!(cp.is_file());
        assert!(!src_dir.join(".project").exists());
        assert!(!src_dir.join(".classpath").exists());

        let proj_xml = fs::read_to_string(&proj).expect("read .project");
        let cp_xml = fs::read_to_string(&cp).expect("read .classpath");
        assert!(proj_xml.contains("org.eclipse.jdt.core.javanature"));
        assert!(proj_xml.contains(&xml_escape(&src_dir.to_string_lossy())));
        assert!(cp_xml.contains("kind=\"output\""));
    }

    #[test]
    fn write_eclipse_metadata_refuses_src_dir_and_nested_subdir() {
        let tmp = TestDir::new("refuse");
        let src_dir = tmp.path.join("src/module");
        fs::create_dir_all(&src_dir).expect("create src");

        let spec = ClasspathSpec {
            project_name: "mod".to_owned(),
            src_dirs: vec![src_dir.clone()],
            lib_jars: vec![],
            src_jars: vec![],
            output_dir: tmp.path.join("bin"),
            jre_name: None,
        };

        assert!(write_eclipse_metadata(&src_dir, &spec).is_err());
        let nested = src_dir.join("eclipse_meta");
        assert!(write_eclipse_metadata(&nested, &spec).is_err());
        assert!(!nested.exists());
        assert!(!src_dir.join(".project").exists());
        assert!(!src_dir.join(".classpath").exists());
    }

    #[test]
    fn write_eclipse_metadata_does_not_create_scratch_on_invalid_spec() {
        let tmp = TestDir::new("invalid_spec");
        let scratch = tmp.path.join("never_created");
        let mut spec = sample_spec();
        spec.lib_jars.push(PathBuf::from("/bad\u{0001}.jar"));
        assert!(write_eclipse_metadata(&scratch, &spec).is_err());
        assert!(!scratch.exists());
    }
}
