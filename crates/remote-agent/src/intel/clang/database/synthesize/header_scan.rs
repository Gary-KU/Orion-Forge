use super::super::{INCLUDE_SCAN_MAX_BYTES, INCLUDE_SCAN_MAX_HEADERS};
use std::{collections::HashSet, fs::File, io::Read, path::Path};

fn parse_angle_include(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start();
    let rest = rest.strip_prefix("include")?.trim_start();
    let rest = rest.strip_prefix('<')?;
    let end = rest.find('>')?;
    let header = rest[..end].trim();
    if header.is_empty()
        || header.len() > 256
        || header.starts_with('/')
        || header.contains('\\')
        || header.contains("..")
        || header
            .chars()
            .any(|c| c.is_control() || crate::forbidden(c))
    {
        return None;
    }
    Some(header)
}

fn is_likely_stdlib_header(header: &str) -> bool {
    if !header.contains('/') && !header.contains('.') {
        return true;
    }
    if let Some((prefix, _)) = header.split_once('/')
        && matches!(
            prefix,
            "sys" | "arpa" | "netinet" | "asm" | "linux" | "bits"
        )
    {
        return true;
    }
    matches!(
        header,
        "assert.h"
            | "ctype.h"
            | "dlfcn.h"
            | "errno.h"
            | "fcntl.h"
            | "float.h"
            | "inttypes.h"
            | "limits.h"
            | "math.h"
            | "poll.h"
            | "pthread.h"
            | "signal.h"
            | "stdarg.h"
            | "stdbool.h"
            | "stddef.h"
            | "stdint.h"
            | "stdio.h"
            | "stdlib.h"
            | "string.h"
            | "strings.h"
            | "time.h"
            | "unistd.h"
    )
}

pub(super) fn extract_angle_includes(file: &Path) -> Vec<String> {
    let Ok(meta) = file.symlink_metadata() else {
        return Vec::new();
    };
    if !meta.is_file() {
        return Vec::new();
    }
    let Ok(f) = File::open(file) else {
        return Vec::new();
    };
    let cap = meta.len().min(INCLUDE_SCAN_MAX_BYTES) as usize;
    let mut buf = Vec::with_capacity(cap);
    if f.take(INCLUDE_SCAN_MAX_BYTES)
        .read_to_end(&mut buf)
        .is_err()
    {
        return Vec::new();
    }
    if forge_project::binary_or_private(&buf) {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut headers = Vec::new();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let Some(header) = parse_angle_include(line) else {
            continue;
        };
        if is_likely_stdlib_header(header) {
            continue;
        }
        if seen.insert(header.to_owned()) {
            headers.push(header.to_owned());
            if headers.len() >= INCLUDE_SCAN_MAX_HEADERS {
                break;
            }
        }
    }
    headers
}
