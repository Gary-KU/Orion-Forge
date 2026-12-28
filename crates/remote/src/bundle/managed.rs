use std::path::{Path, PathBuf};

#[cfg(not(target_os = "linux"))]
pub fn managed(_home: &Path, _name: &str) -> Vec<(String, PathBuf)> {
    Vec::new()
}

#[cfg(target_os = "linux")]
pub fn managed(home: &Path, name: &str) -> Vec<(String, PathBuf)> {
    use super::{MANAGED, MARKER, ordinary_dir, read_manifest, supported, version_ok};
    use std::os::unix::fs::MetadataExt;
    let uid = rustix::process::geteuid().as_raw();
    if uid == 0 || !supported(name) || ordinary_dir(home).is_err() {
        return Vec::new();
    }
    let user_prefix = |p: &Path| {
        p.symlink_metadata().is_ok_and(|m| {
            m.uid() == uid && m.mode() & 0o4002 == 0 && m.is_dir()
        })
    };
    let clean = |p: &Path, dir: bool| {
        p.symlink_metadata().is_ok_and(|m| {
            m.uid() == uid
                && m.mode() & 0o7022 == 0
                && if dir {
                    m.is_dir()
                } else {
                    m.is_file() && m.nlink() == 1
                }
        })
    };
    let mut folder = home.to_path_buf();
    if !user_prefix(&folder) {
        return Vec::new();
    }
    for segment in MANAGED.split('/').chain([name]) {
        folder.push(segment);
        let ok = if matches!(segment, ".local" | "share") {
            user_prefix(&folder)
        } else {
            clean(&folder, true)
        };
        if !ok {
            return Vec::new();
        }
    }
    let Ok(entries) = folder.read_dir() else {
        return Vec::new();
    };
    let mut versions = Vec::new();
    for entry in entries.take(256).flatten() {
        let Ok(version) = entry.file_name().into_string() else {
            continue;
        };
        if !version_ok(&version) {
            continue;
        }
        let root = entry.path();
        let marker = root.join(MARKER);
        if !clean(&root, true) || !clean(&marker, false) {
            continue;
        }
        let Ok(m) = read_manifest(&marker) else {
            continue;
        };
        if m.version != version || m.require(name, std::env::consts::ARCH).is_err() {
            continue;
        }
        let bin = root.join(&m.entry);
        if bin
            .ancestors()
            .skip(1)
            .take_while(|p| *p != root)
            .all(|p| clean(p, true))
            && clean(&bin, false)
            && bin.metadata().is_ok_and(|attr| attr.mode() & 0o100 != 0)
        {
            versions.push((version, bin));
        }
    }
    let order = |s: &str| {
        s.split('.')
            .take(4)
            .map(|v| {
                v.split(|c: char| !c.is_ascii_digit())
                    .next()
                    .unwrap_or("")
                    .parse::<u64>()
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
    };
    versions.sort_by_cached_key(|(v, _)| std::cmp::Reverse((order(v), v.clone())));
    versions
}
