//! Bounded, deterministic project traversal. Only a snippet crosses the wire.
use super::{Failure, Hit, LIMIT, Report, Request, forbidden, visible_path};
use forge_project::tree;
use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const FILE_LIMIT: u64 = 1024 * 1024;
const TOTAL: usize = 32 * 1024 * 1024;
const ENTRIES: usize = 8192;

// Use the same tree validation as the desktop. Explicitly restrict the
// initial directory too, rather than treating input as a trusted root.
pub(super) fn run(
    base: &Path,
    request: &Request,
    interrupted: impl Fn() -> bool,
) -> Result<Report, Failure> {
    walk(
        base,
        &request.root[2..],
        &request.query,
        interrupted,
        |relative| {
            let full = base.join(relative);
            tree::check_file(base, &full).ok()?;
            File::open(full).ok()
        },
    )
}

/// Called only after index::authorize verified the login and physical root.
/// Reuse the directory's filtered entries instead of re-parsing every parent
/// .gitignore and reading the file header a second time for every match.
/// Pin the root and have the kernel check every component at open time.
#[cfg(target_os = "linux")]
pub(super) fn project(
    base: &Path,
    dir: &str,
    query: &str,
    interrupted: impl Fn() -> bool,
) -> Result<Report, Failure> {
    use rustix::fs::{self, CWD, Mode, OFlags, ResolveFlags};
    let root = fs::openat2(
        CWD,
        base,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .map_err(|_| Failure::Unavailable)?;
    walk(base, dir, query, interrupted, |relative| {
        let fd = fs::openat2(
            &root,
            relative,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )
        .ok()?;
        Some(File::from(fd))
    })
}

#[cfg(not(target_os = "linux"))]
pub(super) fn project(_: &Path, _: &str, _: &str, _: impl Fn() -> bool) -> Result<Report, Failure> {
    Err(Failure::Unavailable)
}

fn walk(
    base: &Path,
    dir: &str,
    query: &str,
    interrupted: impl Fn() -> bool,
    open: impl Fn(&Path) -> Option<File>,
) -> Result<Report, Failure> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut report = Report {
        hits: Vec::new(),
        partial: false,
    };
    let project = Path::new(dir);
    let mut pending = vec![project.to_owned()];
    let mut queued = 1;
    let mut bytes = TOTAL;
    let mut buffer = Vec::new();
    let stop = AtomicBool::new(false);
    while let Some(dir) = pending.pop() {
        if interrupted() {
            return Err(Failure::Cancelled);
        }
        if Instant::now() >= deadline {
            report.partial = true;
            break;
        }
        let items = match tree::list(base, &dir, &stop) {
            Ok(items) => items,
            Err(_) if dir == project => return Err(Failure::Unavailable),
            Err(_) => {
                report.partial = true;
                continue;
            }
        };
        if items.len() > ENTRIES - queued {
            report.partial = true;
            break;
        }
        queued += items.len();
        // Directory order is stable even on filesystems with arbitrary enumeration.
        pending.extend(
            items
                .iter()
                .rev()
                .filter(|e| e.is_dir)
                .map(|e| e.relative.clone()),
        );
        for file in items.into_iter().filter(|e| !e.is_dir) {
            if interrupted() {
                return Err(Failure::Cancelled);
            }
            if Instant::now() >= deadline || bytes == 0 {
                report.partial = true;
                return Ok(report);
            }
            let Some(relative) = file.relative.to_str().map(|s| s.replace('\\', "/")) else {
                continue;
            };
            if !visible_path(&relative) {
                continue;
            }
            let Some(path) = file
                .relative
                .strip_prefix(project)
                .ok()
                .and_then(Path::to_str)
            else {
                continue;
            };
            let full = base.join(&file.relative);
            let Ok(metadata) = full.symlink_metadata() else {
                report.partial = true;
                continue;
            };
            if !metadata.is_file() || metadata.len() > FILE_LIMIT || metadata.len() > bytes as u64 {
                report.partial = true;
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if metadata.nlink() != 1 {
                    report.partial = true;
                    continue;
                }
            }
            let Some(input) = open(&file.relative) else {
                report.partial = true;
                continue;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if !input.metadata().is_ok_and(|m| {
                    m.is_file()
                        && m.nlink() == 1
                        && m.dev() == metadata.dev()
                        && m.ino() == metadata.ino()
                        && m.len() == metadata.len()
                }) {
                    report.partial = true;
                    continue;
                }
            }
            buffer.clear();
            let cap = FILE_LIMIT.min(bytes as u64);
            let read = input.take(cap + 1).read_to_end(&mut buffer);
            bytes = bytes.saturating_sub(buffer.len());
            if read.is_err() || buffer.len() as u64 > cap || metadata.len() != buffer.len() as u64 {
                report.partial = true;
                continue;
            }
            let Ok(text) = std::str::from_utf8(&buffer) else {
                continue;
            };
            if forge_project::binary_or_private(text.as_bytes()) {
                continue;
            }
            for (index, line) in text.lines().enumerate() {
                let Some(column) = line.find(query) else {
                    continue;
                };
                let from = line[..column]
                    .char_indices()
                    .rev()
                    .nth(32)
                    .map_or(0, |(i, _)| i);
                let preview = line[from..]
                    .chars()
                    .take(160)
                    .map(|ch| if forbidden(ch) { ' ' } else { ch })
                    .collect();
                report.hits.push(Hit {
                    path: path.replace('\\', "/"),
                    line: index as u32 + 1,
                    preview,
                });
                if report.hits.len() == LIMIT {
                    report.partial = true;
                    return Ok(report);
                }
            }
        }
    }
    Ok(report)
}
