use super::super::{
    Failure, SYNTH_BUDGET, SYNTH_MAX_DEPTH, SYNTH_MAX_DIRS, SYNTH_MAX_FILES, absolute, canonical,
    flags::std_matches_lang,
};
use std::{
    collections::{HashSet, VecDeque},
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::Path,
    time::Instant,
};

fn is_binary_or_private_file(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return true;
    };
    let mut probe = Vec::with_capacity(8192);
    if file.take(8192).read_to_end(&mut probe).is_err() {
        return true;
    }
    forge_project::binary_or_private(&probe)
}

fn adapt_args_for_sibling(
    active_args: &[String],
    active_file_str: &str,
    sibling_file_str: &str,
    sibling_is_c: bool,
) -> Vec<String> {
    let sibling_lang = if sibling_is_c { "c" } else { "cpp" };
    let default_std = if sibling_is_c {
        "-std=gnu11"
    } else {
        "-std=gnu++17"
    };
    let mut args = active_args.to_vec();
    if let Some(driver) = args.first_mut() {
        *driver = if sibling_is_c { "clang" } else { "clang++" }.to_owned();
    }
    for arg in &mut args {
        if arg.starts_with("-std=") && !std_matches_lang(arg, sibling_lang) {
            *arg = default_std.to_owned();
        }
    }
    let mut updated_x = false;
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == "-x" {
            args[i + 1] = if sibling_is_c { "c" } else { "c++" }.to_owned();
            updated_x = true;
        }
    }
    if let Some(last) = args.last_mut()
        && (updated_x || last == active_file_str)
    {
        *last = sibling_file_str.to_owned();
    } else {
        if !updated_x {
            args.push("-x".to_owned());
            args.push(if sibling_is_c { "c" } else { "c++" }.to_owned());
        }
        args.push(sibling_file_str.to_owned());
    }
    args
}

/// Write a bounded synthetic `compile_commands.json` covering the active file
/// and nearby module siblings when no real compilation database is present.
pub(in crate::intel) fn write_synthetic_db(
    root: &Path,
    active_file: &Path,
    active_args: &[String],
    scope: Option<&Path>,
    output_path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize, Failure> {
    if cancelled() {
        return Err(Failure::Unavailable);
    }
    let root = canonical(root)
        .filter(|r| absolute(r))
        .ok_or(Failure::Root)?;
    let active_file = canonical(active_file)
        .filter(|f| absolute(f) && f.starts_with(&root))
        .ok_or(Failure::Root)?;
    let root_str = root.to_str().ok_or(Failure::Root)?;
    let active_str = active_file.to_str().ok_or(Failure::Root)?;

    let mut output =
        BufWriter::new(File::create_new(output_path).map_err(|_| Failure::Unavailable)?);
    output.write_all(b"[").map_err(|_| Failure::Unavailable)?;
    let mut write_record =
        |first: &mut bool, file_str: &str, args: &[String]| -> Result<(), Failure> {
            if !*first {
                output.write_all(b",").map_err(|_| Failure::Unavailable)?;
            }
            *first = false;
            let record = serde_json::json!({
                "directory": root_str,
                "file": file_str,
                "arguments": args
            });
            serde_json::to_writer(&mut output, &record).map_err(|_| Failure::Unavailable)
        };

    let mut first = true;
    write_record(&mut first, active_str, active_args)?;
    let mut count = 1usize;

    let mut seen = HashSet::new();
    seen.insert(active_file.clone());

    let start_raw = scope.unwrap_or_else(|| active_file.parent().unwrap_or(&root));
    let mut queue = VecDeque::new();
    if let Some(start) = canonical(start_raw).filter(|d| d.starts_with(&root) && d.is_dir()) {
        queue.push_back((start, 0usize));
    }

    let started = Instant::now();
    let mut visited_dirs = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if count >= SYNTH_MAX_FILES
            || visited_dirs >= SYNTH_MAX_DIRS
            || started.elapsed() >= SYNTH_BUDGET
        {
            break;
        }
        if cancelled() {
            return Err(Failure::Unavailable);
        }
        visited_dirs += 1;
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if count >= SYNTH_MAX_FILES || started.elapsed() >= SYNTH_BUDGET {
                break;
            }
            if cancelled() {
                return Err(Failure::Unavailable);
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.')
                || name_str.chars().any(crate::forbidden)
                || !forge_project::public_name(name_str)
            {
                continue;
            }
            let entry_path = entry.path();
            let Ok(meta) = entry_path.symlink_metadata() else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth >= SYNTH_MAX_DEPTH
                    || matches!(
                        name_str,
                        "out"
                            | "out_sys"
                            | "out_vnd"
                            | "out_hal"
                            | "out_krn"
                            | "build"
                            | "prebuilts"
                            | "node_modules"
                    )
                {
                    continue;
                }
                if canonical(&entry_path).as_deref() == Some(entry_path.as_path())
                    && entry_path.starts_with(&root)
                {
                    queue.push_back((entry_path, depth + 1));
                }
            } else if ft.is_file() {
                let Some(ext) = entry_path.extension().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !matches!(ext, "c" | "cc" | "cpp" | "cxx") {
                    continue;
                }
                let Some(canon) = canonical(&entry_path) else {
                    continue;
                };
                if canon != entry_path
                    || !canon.starts_with(&root)
                    || seen.contains(&canon)
                    || is_binary_or_private_file(&canon)
                {
                    continue;
                }
                let Some(canon_str) = canon.to_str() else {
                    continue;
                };
                seen.insert(canon.clone());
                let sibling_args =
                    adapt_args_for_sibling(active_args, active_str, canon_str, ext == "c");
                write_record(&mut first, canon_str, &sibling_args)?;
                count += 1;
            }
        }
    }

    output.write_all(b"]").map_err(|_| Failure::Unavailable)?;
    output.flush().map_err(|_| Failure::Unavailable)?;
    Ok(count)
}
