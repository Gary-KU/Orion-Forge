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
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut report = Report {
        hits: Vec::new(),
        partial: false,
    };
    let project = Path::new(&request.root[2..]);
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
            if tree::check_file(base, &full).is_err() {
                continue;
            }
            buffer.clear();
            let cap = FILE_LIMIT.min(bytes as u64);
            let read = File::open(&full).and_then(|f| f.take(cap + 1).read_to_end(&mut buffer));
            bytes = bytes.saturating_sub(buffer.len());
            if read.is_err() || buffer.len() as u64 > cap || metadata.len() != buffer.len() as u64 {
                report.partial = true;
                continue;
            }
            let Ok(text) = std::str::from_utf8(&buffer) else {
                continue;
            };
            if text.contains('\0')
                || text.contains("PRIVATE KEY-----")
                || text.contains("BEGIN PGP PRIVATE KEY")
            {
                continue;
            }
            for (index, line) in text.lines().enumerate() {
                let Some(column) = line.find(&request.query) else {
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
