use super::*;
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
    time::Instant,
};

pub(super) fn is_aosp_root(dir: &Path) -> bool {
    if dir.join("system/core/include").is_dir()
        || dir.join("system/libhidl/transport/include").is_dir()
        || dir.join("frameworks/native/include").is_dir()
    {
        return true;
    }
    let envsetup = dir.join("build/envsetup.sh");
    let has_envsetup = envsetup.is_file()
        || envsetup
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink());
    has_envsetup
        && (dir.join("vendor").is_dir()
            || dir.join("frameworks").is_dir()
            || dir.join("system").is_dir())
}

/// Detect the outermost AOSP source root between `root` and `file.parent()`
/// (inclusive of `root`). All checked paths stay strictly within the authorized
/// `root`; falls back to `root.to_path_buf()` when no AOSP markers are found.
pub(in crate::intel) fn detect_aosp_base(root: &Path, file: &Path) -> PathBuf {
    if !file.starts_with(root) {
        return root.to_path_buf();
    }
    let root_canon = canonical(root);
    let within_root = |dir: &Path| match (&root_canon, canonical(dir)) {
        (Some(rc), Some(cc)) => cc.starts_with(rc),
        _ => dir.starts_with(root),
    };
    let mut candidate = root.to_path_buf();
    if within_root(&candidate) && is_aosp_root(&candidate) {
        return candidate;
    }
    let Some(parent) = file.parent().filter(|p| p.starts_with(root)) else {
        return root.to_path_buf();
    };
    let Ok(rel) = parent.strip_prefix(root) else {
        return root.to_path_buf();
    };
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                candidate.push(seg);
                if within_root(&candidate) && is_aosp_root(&candidate) {
                    return candidate;
                }
            }
            Component::CurDir => {}
            _ => break,
        }
    }
    root.to_path_buf()
}

/// Locate a project-owned database at the file's own directory or nearest
/// ancestor inside the verified project. Large umbrella projects commonly
/// authorize `.../operation` while the AOSP tree lives in `.../operation/alps`
/// or the kernel database lives in `kernel-5.10/compile_commands.json`.
pub(in crate::intel) fn path(root: &Path, file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    if !file.starts_with(root) || !dir.starts_with(root) {
        return None;
    }
    let valid = |candidate: &Path| {
        candidate
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_DB)
            && canonical(candidate).as_deref() == Some(candidate)
    };
    let aosp_base = detect_aosp_base(root, file);
    loop {
        if valid(&dir.join(DATABASE)) {
            return Some(dir.join(DATABASE));
        }
        for rel in SOONG_DATABASES {
            let candidate = dir.join(rel);
            if valid(&candidate) {
                return Some(candidate);
            }
        }
        if dir == root {
            break;
        }
        dir = dir.parent()?;
    }
    if aosp_base != root && aosp_base.starts_with(root) {
        for rel in SOONG_DATABASES {
            let candidate = aosp_base.join(rel);
            if valid(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

pub(super) fn clamp_diagnostic(raw: String) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.len() <= MAX_DIAG_BYTES {
        return clean;
    }
    let mut end = MAX_DIAG_BYTES.saturating_sub(3);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &clean[..end])
}

pub(super) fn rel_label(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let text = rel.to_string_lossy().replace('\\', "/");
    if text.is_empty() {
        ".".to_owned()
    } else {
        text
    }
}

pub(super) fn is_empty_json_array(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut buf = Vec::with_capacity(32);
    if Read::by_ref(&mut file)
        .take(32)
        .read_to_end(&mut buf)
        .is_err()
    {
        return false;
    }
    let trimmed = buf.trim_ascii();
    trimmed.is_empty() || trimmed == b"[]"
}

pub(super) fn kernel_obj_root(root: &Path, dir: &Path) -> PathBuf {
    let mut cur = dir;
    while cur.starts_with(root) {
        let name = cur.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name == "KERNEL_OBJ"
            || cur.join(".config").is_file()
            || cur.join("modules.order").is_file()
            || cur.join("include").join("generated").is_dir()
        {
            return cur.to_path_buf();
        }
        if cur == root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    dir.to_path_buf()
}

pub(super) enum OutHint {
    Db(PathBuf),
    ObjDir(PathBuf),
}

pub(super) fn find_out_of_tree_hint(root: &Path, file: &Path) -> Option<OutHint> {
    let stem_cmd = file
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{s}.o.cmd"));
    let started = Instant::now();
    let mut queue = VecDeque::new();
    let mut cur = file.parent()?;
    while cur.starts_with(root) {
        for sub in ["out", "out_krn", "out_vnd", "out_hal", "out_sys", "build"] {
            let candidate = cur.join(sub);
            if candidate
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
                && canonical(&candidate).as_deref() == Some(candidate.as_path())
            {
                queue.push_back((candidate, 0usize));
            }
        }
        if cur == root {
            break;
        }
        cur = cur.parent()?;
    }

    let mut visited = 0usize;
    let mut fallback_obj = None;
    let mut found_db = None;
    while let Some((dir, depth)) = queue.pop_front() {
        if visited >= SCAN_MAX_DIRS || started.elapsed() >= SCAN_BUDGET {
            break;
        }
        visited += 1;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            let entry_path = entry.path();
            let Ok(meta) = entry_path.symlink_metadata() else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_file() {
                if name_str == DATABASE && meta.len() > 16 && meta.len() <= MAX_DB {
                    if found_db.is_none() {
                        found_db = Some(entry_path);
                    }
                    continue;
                }
                if stem_cmd.as_deref() == Some(name_str) {
                    return Some(OutHint::ObjDir(kernel_obj_root(root, &dir)));
                }
                if fallback_obj.is_none()
                    && name_str.ends_with(".o.cmd")
                    && dir.components().any(|c| c.as_os_str() == "KERNEL_OBJ")
                {
                    fallback_obj = Some(kernel_obj_root(root, &dir));
                }
            } else if ft.is_dir() && depth < SCAN_MAX_DEPTH {
                if matches!(name_str, ".git" | "host" | "soong" | "dexpreopt" | "dist") {
                    continue;
                }
                if name_str == "KERNEL_OBJ" {
                    queue.push_front((entry_path, depth + 1));
                } else {
                    queue.push_back((entry_path, depth + 1));
                }
            }
        }
    }
    fallback_obj
        .map(OutHint::ObjDir)
        .or_else(|| found_db.map(OutHint::Db))
}

/// Produce a single-line, bounded, actionable Chinese diagnostic explaining
/// why `compile_commands.json` could not be used for `file`.
pub(in crate::intel) fn diagnose(root: &Path, file: &Path) -> String {
    let message = (|| {
        let mut dir = match file.parent() {
            Some(d) if file.starts_with(root) && d.starts_with(root) => d,
            _ => {
                return "缺少 compile_commands.json：当前文件不在已授权项目根内".to_owned();
            }
        };
        let mut empty_note = None;
        loop {
            let candidate = dir.join(DATABASE);
            if let Ok(meta) = candidate.symlink_metadata() {
                let rel = rel_label(root, &candidate);
                if meta.file_type().is_symlink() {
                    return format!(
                        "{rel} 是符号链接，安全策略不允许跟随；请改为复制真实文件（cp -L 源路径 {rel}）"
                    );
                }
                if !meta.is_file() {
                    return format!("{rel} 不是普通文件，请重新生成 compile_commands.json");
                }
                if meta.len() > MAX_DB {
                    let mb = meta.len() / (1024 * 1024);
                    return format!(
                        "{rel} 体积 {mb} MiB 超过 2 GiB 上限，请在子工程目录单独生成或裁剪 compile_commands.json"
                    );
                }
                if canonical(&candidate).as_ref() != Some(&candidate) {
                    return format!("{rel} 的上级路径包含符号链接，安全策略要求使用物理真实路径");
                }
                if meta.len() <= 16 && is_empty_json_array(&candidate) {
                    empty_note = Some((rel, meta.len()));
                    break;
                }
                return format!(
                    "{rel} 无法解析或不包含当前文件编译条目，请重新生成 compile_commands.json"
                );
            }
            if dir == root {
                break;
            }
            let Some(parent) = dir.parent() else {
                break;
            };
            dir = parent;
        }

        let hint = find_out_of_tree_hint(root, file).map(|found| match found {
            OutHint::ObjDir(obj) => {
                let rel = rel_label(root, &obj);
                format!(
                    "检测到编译产物 {rel}，请运行：python3 scripts/clang-tools/gen_compile_commands.py -d {rel} -o compile_commands.json"
                )
            }
            OutHint::Db(db) => {
                let rel = rel_label(root, &db);
                format!("检测到已有编译库 {rel}，请复制到对应内核或项目根目录（cp -L）")
            }
        });

        match (empty_note, hint) {
            (Some((rel, len)), Some(h)) => format!("{rel} 为空（[]，{len} 字节）：{h}"),
            (Some((rel, len)), None) => format!(
                "{rel} 为空（[]，{len} 字节）：常见于 out-of-tree 编译，请带 -d <KERNEL_OBJ目录> 重新运行 scripts/clang-tools/gen_compile_commands.py"
            ),
            (None, Some(h)) => format!("缺少 compile_commands.json：{h}"),
            (None, None) => "缺少 compile_commands.json：请放在项目根或子工程根目录（如 kernel-5.10）；内核若为 out-of-tree 编译请加 -d <KERNEL_OBJ目录>，AOSP 设置 SOONG_GEN_COMPDB=1".to_owned(),
        }
    })();
    clamp_diagnostic(message)
}

pub(in crate::intel) fn arguments(
    root: &Path,
    file: &Path,
    lang: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<String>, Failure> {
    let path = path(root, file).ok_or(Failure::Database)?;
    let input = File::open(&path).map_err(|_| Failure::Database)?;
    let entry = select_while(input.take(MAX_DB), root, file, lang, cancelled)?;
    flags(entry, root, file, lang)
}
