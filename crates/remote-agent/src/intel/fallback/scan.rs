use super::*;

pub(super) fn locate_aosp_base(root: &Path, start_dir: &Path) -> (PathBuf, bool) {
    let mut cur = start_dir;
    while cur.starts_with(root) {
        let matched = AOSP_MARKERS.iter().any(|(marker, is_dir)| {
            let candidate = cur.join(marker);
            if *is_dir {
                safe_dir(root, &candidate).is_some()
            } else {
                safe_file(root, &candidate).is_some()
            }
        });
        if matched {
            return (cur.to_path_buf(), true);
        }
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    (root.to_path_buf(), false)
}

pub(super) fn collect_include_roots(
    root: &Path,
    file_dir: &Path,
    aosp_base: &Path,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |candidate: PathBuf| {
        if let Some(valid) = safe_dir(root, &candidate)
            && seen.insert(valid.clone())
        {
            roots.push(valid);
        }
    };

    push(file_dir.to_path_buf());

    let mut cur = file_dir;
    for _ in 0..=4 {
        if !cur.starts_with(root) {
            break;
        }
        push(cur.join("include"));
        push(cur.join("inc"));
        push(cur.join("common"));
        if let Some(parent) = cur.parent()
            && parent.starts_with(root)
        {
            push(parent.join("include"));
        }
        if safe_file(root, &cur.join("Android.bp")).is_some()
            || safe_file(root, &cur.join("Android.mk")).is_some()
        {
            push(cur.to_path_buf());
        }
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }

    for rel in AOSP_INCLUDE_ROOTS {
        push(aosp_base.join(rel));
    }

    roots
}

pub(super) fn extract_includes(text: &str) -> Vec<(String, bool)> {
    let mut includes = Vec::new();
    let mut in_block_comment = false;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        let mut active = String::new();

        while i < chars.len() {
            if in_block_comment {
                if chars.get(i) == Some(&'*') && chars.get(i + 1) == Some(&'/') {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if chars.get(i) == Some(&'/') && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if chars.get(i) == Some(&'/') && chars.get(i + 1) == Some(&'*') {
                in_block_comment = true;
                i += 2;
                continue;
            }
            if let Some(&ch) = chars.get(i) {
                active.push(ch);
            }
            i += 1;
        }

        let trimmed = active.trim_start();
        let Some(rest) = trimmed.strip_prefix('#') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix("include") else {
            continue;
        };
        if rest.as_bytes().first().is_some_and(|b| is_ident_byte(*b)) {
            continue;
        }
        let rest = rest.trim_start();
        let parsed = if let Some(inner) = rest.strip_prefix('<') {
            inner.split_once('>').map(|(p, _)| (p, true))
        } else if let Some(inner) = rest.strip_prefix('"') {
            inner.split_once('"').map(|(p, _)| (p, false))
        } else {
            None
        };
        if let Some((path, angled)) = parsed {
            let path = path.trim();
            if !path.is_empty()
                && path.len() <= 256
                && !path.contains(['\\', ':', '\0'])
                && printable(path)
            {
                includes.push((path.to_owned(), angled));
            }
        }
    }
    includes
}

pub(super) fn resolve_include(
    root: &Path,
    from_dir: &Path,
    inc: &str,
    angled: bool,
    include_roots: &[PathBuf],
) -> Option<PathBuf> {
    if !angled && let Some(found) = safe_file(root, &from_dir.join(inc)) {
        return Some(found);
    }
    for inc_root in include_roots {
        if let Some(found) = safe_file(root, &inc_root.join(inc)) {
            return Some(found);
        }
    }
    if angled && let Some(found) = safe_file(root, &from_dir.join(inc)) {
        return Some(found);
    }
    None
}

const AOSP_ALT_IMPLS: &[(&str, &[&str])] = &[
    ("binder_manager", &["service_manager"]),
    ("binder_ibinder", &["ibinder"]),
    ("binder_parcel", &["parcel"]),
    ("binder_status", &["status"]),
    ("binder_stability", &["stability"]),
    ("binder_interface_utils", &["ibinder"]),
    ("binder_auto_utils", &["ibinder"]),
    ("logger", &["logger_write", "logger_name"]),
];

pub(super) fn sibling_sources(root: &Path, header: &Path) -> Vec<PathBuf> {
    let Some(stem) = header.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let Some(hdr_dir) = header.parent() else {
        return Vec::new();
    };

    let mut dirs = Vec::new();
    if let Ok(rel) = header.strip_prefix(root) {
        let comps: Vec<_> = rel.components().collect();
        if let Some(inc_pos) = comps.iter().rposition(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some(
                    "include" | "include_platform" | "include_ndk" | "include_cpp" | "include_vndk"
                )
            )
        }) {
            let mut lib_root = root.to_path_buf();
            for c in comps.iter().take(inc_pos) {
                lib_root.push(c.as_os_str());
            }
            let mut sub_rel = PathBuf::new();
            if comps.len() > inc_pos + 2 {
                for c in &comps[inc_pos + 1..comps.len() - 1] {
                    sub_rel.push(c.as_os_str());
                }
            }
            dirs.push(lib_root.clone());
            dirs.push(lib_root.join("src"));
            if !sub_rel.as_os_str().is_empty() {
                dirs.push(lib_root.join(&sub_rel));
                dirs.push(lib_root.join("src").join(&sub_rel));
            }
        }
    }

    dirs.push(hdr_dir.to_path_buf());
    if let Some(parent) = hdr_dir.parent()
        && parent.starts_with(root)
    {
        dirs.push(parent.to_path_buf());
        dirs.push(parent.join("src"));
    }

    let mut stems = vec![stem];
    if let Some((_, alts)) = AOSP_ALT_IMPLS.iter().find(|(h, _)| *h == stem) {
        stems.extend_from_slice(alts);
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        for cand_stem in &stems {
            for ext in ["cpp", "cc", "c", "cxx"] {
                let cand = dir.join(format!("{cand_stem}.{ext}"));
                if let Some(valid) = safe_file(root, &cand)
                    && seen.insert(valid.clone())
                {
                    out.push(valid);
                }
            }
        }
    }
    out
}

pub(super) fn scan_text_for_definitions(
    rel_path: &str,
    text: &str,
    symbol: &str,
    is_header: bool,
) -> Vec<Candidate> {
    if !text.contains(symbol) {
        return Vec::new();
    }
    let raw_lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let code_lines = strip_comments_and_strings(text);
    let mut hits = Vec::new();

    for (idx, code_line) in code_lines.iter().enumerate() {
        if !code_line.contains(symbol) {
            continue;
        }
        let mut best: Option<u8> = None;
        if is_macro_def(code_line, symbol) || is_type_def(&code_lines, idx, symbol) {
            best = Some(2);
        }
        if let Some(fp) = classify_func(&code_lines, idx, symbol, is_header) {
            best = Some(best.map_or(fp, |cur| cur.min(fp)));
        }
        if let Some(priority) = best
            && let Ok(line_no) = u32::try_from(idx + 1)
            && (1..=1_048_576).contains(&line_no)
        {
            hits.push(Candidate {
                priority,
                path: rel_path.to_owned(),
                line: line_no,
                signature: sanitize_signature(raw_lines.get(idx).copied().unwrap_or_default()),
            });
        }
    }
    hits
}

#[allow(clippy::too_many_arguments)]
pub(super) fn scan_module_dirs(
    root: &Path,
    file_dir: &Path,
    aosp_base: &Path,
    found_aosp: bool,
    symbol: &str,
    visited: &mut HashSet<PathBuf>,
    candidates: &mut Vec<Candidate>,
    budget: &Budget<'_>,
) {
    let mut scan_roots = Vec::new();
    let mut cur = file_dir;
    for level in 0..=2 {
        if !cur.starts_with(root) {
            break;
        }
        if level > 0 && found_aosp && cur == aosp_base {
            break;
        }
        scan_roots.push(cur.to_path_buf());
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }

    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    let mut scanned_files = 0usize;

    for scan_root in scan_roots {
        if budget.expired() || scanned_files >= MAX_MODULE_FILES {
            break;
        }
        let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
        if visited_dirs.insert(scan_root.clone()) {
            queue.push_back((scan_root, 0));
        }

        while let Some((dir, depth)) = queue.pop_front() {
            if budget.expired() || scanned_files >= MAX_MODULE_FILES {
                return;
            }
            let Ok(read_dir) = fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<(String, PathBuf)> = read_dir
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().into_string().ok()?;
                    Some((name, e.path()))
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));

            for (name, entry_path) in entries {
                if budget.expired() || scanned_files >= MAX_MODULE_FILES {
                    return;
                }
                let Ok(meta) = fs::symlink_metadata(&entry_path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    if depth < 3
                        && !skip_dir_name(&name)
                        && let Some(canon_dir) = safe_dir(root, &entry_path)
                        && visited_dirs.insert(canon_dir.clone())
                    {
                        queue.push_back((canon_dir, depth + 1));
                    }
                } else if meta.is_file()
                    && !name.starts_with('.')
                    && public_name(&name)
                    && is_c_cpp_path(&entry_path)
                    && let Some(canon_file) = safe_file(root, &entry_path)
                    && visited.insert(canon_file.clone())
                {
                    scanned_files += 1;
                    if let Some((canon, content)) = read_source_file(root, &canon_file, budget)
                        && let Some(rel) = relative_posix(root, &canon)
                    {
                        let hits = scan_text_for_definitions(
                            &rel,
                            &content,
                            symbol,
                            is_header_path(&canon),
                        );
                        candidates.extend(hits);
                    }
                }
            }
        }
    }
}
