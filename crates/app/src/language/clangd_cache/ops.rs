//! Core cache operations: store, verify, list, remove, and LRU pruning.

use super::{
    ALLOWED_ARCHES, ALLOWED_TOOLS, CacheError, CacheManifest, CachedEntry, MANIFEST_FILE,
    PAYLOAD_FILE, PruneReport, SourceKind,
    fs_ops::{
        atomic_write_bytes, cleanup_empty_parents, cleanup_empty_tool_dirs, create_temp_dir,
        entry_size_bytes, hash_file, load_validated_manifest, now_epoch_secs, remove_entry_dir,
        remove_stale_temps, stage_copy_and_hash, unique_temp_path, write_temp_file,
    },
    validation::{
        compare_versions_asc, compare_versions_desc, entry_dir, validate_arch, validate_tool,
        validate_version,
    },
};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

/// Atomically stores `src_path` into `<cache_root>/<tool>/<arch>/<version>/payload.bin`
/// along with a freshly computed `manifest.json` by staging both files in a sibling
/// temporary directory before swapping it into place.
pub fn store_file(
    cache_root: &Path,
    tool: &str,
    arch: &str,
    version: &str,
    source_kind: SourceKind,
    src_path: &Path,
) -> Result<CachedEntry, CacheError> {
    let dir = entry_dir(cache_root, tool, arch, version)?;
    if !fs::metadata(src_path)?.is_file() {
        return Err(CacheError::InvalidSourceFile(src_path.to_path_buf()));
    }
    let mut src_file = File::open(src_path)?;
    if !src_file.metadata()?.is_file() {
        return Err(CacheError::InvalidSourceFile(src_path.to_path_buf()));
    }

    let Some(parent) = dir.parent() else {
        return Err(CacheError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cache entry directory has no parent directory",
        )));
    };
    fs::create_dir_all(parent)?;

    let stage_dir = create_temp_dir(parent, ".stage")?;
    let staged_payload = stage_dir.join(PAYLOAD_FILE);
    let staged_manifest = stage_dir.join(MANIFEST_FILE);

    let stage_result = stage_copy_and_hash(&mut src_file, &stage_dir).and_then(
        |(payload_tmp, sha256, total_bytes)| {
            let now = now_epoch_secs();
            let manifest = CacheManifest {
                tool: tool.to_owned(),
                version: version.to_owned(),
                arch: arch.to_owned(),
                sha256,
                total_bytes,
                cached_at_epoch_secs: now,
                last_used: now,
                source_kind,
            };
            let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
            let manifest_tmp = write_temp_file(&stage_dir, &manifest_bytes)?;
            fs::rename(&payload_tmp, &staged_payload)?;
            fs::rename(&manifest_tmp, &staged_manifest)?;
            Ok(manifest)
        },
    );
    drop(src_file);

    let manifest = match stage_result {
        Ok(manifest) => manifest,
        Err(err) => {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(err);
        }
    };

    let had_old = match fs::symlink_metadata(&dir) {
        Ok(_) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(CacheError::Io(err));
        }
    };

    let backup_dir = if had_old {
        let backup = unique_temp_path(parent, ".backup")?;
        if let Err(err) = fs::rename(&dir, &backup) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(CacheError::Io(err));
        }
        Some(backup)
    } else {
        None
    };

    if let Err(err) = fs::rename(&stage_dir, &dir) {
        if let Some(backup) = &backup_dir {
            let _ = fs::rename(backup, &dir);
        }
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(CacheError::Io(err));
    }

    if let Some(backup) = backup_dir {
        let _ = fs::remove_dir_all(&backup);
    }

    let payload_path = dir.join(PAYLOAD_FILE);
    Ok(CachedEntry {
        manifest,
        dir,
        payload_path,
    })
}

/// Verifies a cached entry by re-hashing `payload.bin` with SHA-256 and checking
/// its manifest metadata.
///
/// - Returns `Ok(None)` if the entry does not exist.
/// - If the entry is corrupt (missing/invalid manifest, missing payload, size mismatch,
///   or SHA-256 mismatch), deletes the corrupt entry directory and returns `Ok(None)`.
/// - On success, refreshes `last_used` in `manifest.json` (best-effort) and returns the entry.
pub fn verify_cached(
    cache_root: &Path,
    tool: &str,
    arch: &str,
    version: &str,
) -> Result<Option<CachedEntry>, CacheError> {
    let dir = entry_dir(cache_root, tool, arch, version)?;
    let dir_meta = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(CacheError::Io(err)),
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        remove_entry_dir(&dir)?;
        return Ok(None);
    }

    let manifest_path = dir.join(MANIFEST_FILE);
    let payload_path = dir.join(PAYLOAD_FILE);

    let Some(mut manifest) = load_validated_manifest(&manifest_path, tool, arch, version) else {
        remove_entry_dir(&dir)?;
        return Ok(None);
    };

    let Ok(payload_meta) = fs::symlink_metadata(&payload_path) else {
        remove_entry_dir(&dir)?;
        return Ok(None);
    };
    if payload_meta.file_type().is_symlink() || !payload_meta.is_file() {
        remove_entry_dir(&dir)?;
        return Ok(None);
    }

    let Ok((actual_hash, actual_bytes)) = hash_file(&payload_path) else {
        remove_entry_dir(&dir)?;
        return Ok(None);
    };

    if actual_bytes != manifest.total_bytes || actual_hash != manifest.sha256 {
        remove_entry_dir(&dir)?;
        return Ok(None);
    }

    let now = now_epoch_secs();
    if now > manifest.last_used {
        let mut updated = manifest.clone();
        updated.last_used = now;
        if let Ok(bytes) = serde_json::to_vec_pretty(&updated)
            && atomic_write_bytes(&manifest_path, &bytes).is_ok()
        {
            manifest = updated;
        }
    }

    Ok(Some(CachedEntry {
        manifest,
        dir,
        payload_path,
    }))
}

/// Lists valid cached entries for `(tool, arch)`, sorted newest version first.
///
/// This checks manifest structure and payload file size without re-hashing every bundle;
/// call [`verify_cached`] before deploying a bundle.
pub fn list_cached(
    cache_root: &Path,
    tool: &str,
    arch: &str,
) -> Result<Vec<CachedEntry>, CacheError> {
    validate_tool(tool)?;
    validate_arch(arch)?;

    let arch_dir = cache_root.join(tool).join(arch);
    let read_dir = match fs::read_dir(&arch_dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(CacheError::Io(err)),
    };

    let mut entries = Vec::new();
    for item in read_dir {
        let Ok(item) = item else {
            continue;
        };
        let Ok(ft) = item.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Some(version) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if validate_version(&version).is_err() {
            continue;
        }
        let dir = item.path();
        let manifest_path = dir.join(MANIFEST_FILE);
        let payload_path = dir.join(PAYLOAD_FILE);
        let Some(manifest) = load_validated_manifest(&manifest_path, tool, arch, &version) else {
            continue;
        };
        let Ok(payload_meta) = fs::symlink_metadata(&payload_path) else {
            continue;
        };
        if payload_meta.file_type().is_symlink()
            || !payload_meta.is_file()
            || payload_meta.len() != manifest.total_bytes
        {
            continue;
        }
        entries.push(CachedEntry {
            manifest,
            dir,
            payload_path,
        });
    }

    entries.sort_by(|a, b| compare_versions_desc(&a.manifest.version, &b.manifest.version));
    Ok(entries)
}

/// Removes a specific cached entry if present. Returns `true` if something was deleted.
pub fn remove_entry(
    cache_root: &Path,
    tool: &str,
    arch: &str,
    version: &str,
) -> Result<bool, CacheError> {
    let dir = entry_dir(cache_root, tool, arch, version)?;
    let removed = remove_entry_dir(&dir)?;
    if removed {
        cleanup_empty_parents(&dir, cache_root);
    }
    Ok(removed)
}

/// Evicts corrupt entries and then least-recently-used entries until total cached
/// size is at most `max_bytes`.
pub fn prune_cache(cache_root: &Path, max_bytes: u64) -> Result<PruneReport, CacheError> {
    let mut report = PruneReport::default();
    if !cache_root.exists() {
        return Ok(report);
    }

    struct Candidate {
        dir: PathBuf,
        bytes: u64,
        last_used: u64,
        cached_at: u64,
        version: String,
    }

    let mut candidates = Vec::new();
    let mut total_bytes: u64 = 0;

    for &tool in ALLOWED_TOOLS {
        let tool_dir = cache_root.join(tool);
        if !tool_dir.is_dir() {
            continue;
        }
        for &arch in ALLOWED_ARCHES {
            let arch_dir = tool_dir.join(arch);
            let read_dir = match fs::read_dir(&arch_dir) {
                Ok(rd) => rd,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(CacheError::Io(err)),
            };
            for item in read_dir {
                let item = item?;
                let ft = item.file_type()?;
                let dir = item.path();
                if ft.is_symlink() || !ft.is_dir() {
                    continue;
                }
                let Some(version) = item.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if validate_version(&version).is_err() {
                    continue;
                }

                remove_stale_temps(&dir);

                let manifest_path = dir.join(MANIFEST_FILE);
                let payload_path = dir.join(PAYLOAD_FILE);
                let valid = load_validated_manifest(&manifest_path, tool, arch, &version).and_then(
                    |manifest| {
                        let meta = fs::symlink_metadata(&payload_path).ok()?;
                        if meta.file_type().is_symlink()
                            || !meta.is_file()
                            || meta.len() != manifest.total_bytes
                        {
                            return None;
                        }
                        Some(manifest)
                    },
                );

                let Some(manifest) = valid else {
                    let bytes = entry_size_bytes(&dir);
                    if remove_entry_dir(&dir)? {
                        report.evicted_entries += 1;
                        report.evicted_bytes = report.evicted_bytes.saturating_add(bytes);
                    }
                    continue;
                };

                let bytes = manifest.total_bytes;
                total_bytes = total_bytes.saturating_add(bytes);
                candidates.push(Candidate {
                    dir,
                    bytes,
                    last_used: manifest.last_used,
                    cached_at: manifest.cached_at_epoch_secs,
                    version,
                });
            }
        }
    }

    if total_bytes > max_bytes {
        candidates.sort_by(|a, b| {
            a.last_used
                .cmp(&b.last_used)
                .then_with(|| a.cached_at.cmp(&b.cached_at))
                .then_with(|| compare_versions_asc(&a.version, &b.version))
        });

        for candidate in candidates {
            if total_bytes <= max_bytes {
                break;
            }
            if remove_entry_dir(&candidate.dir)? {
                total_bytes = total_bytes.saturating_sub(candidate.bytes);
                report.evicted_entries += 1;
                report.evicted_bytes = report.evicted_bytes.saturating_add(candidate.bytes);
                cleanup_empty_parents(&candidate.dir, cache_root);
            }
        }
    }

    cleanup_empty_tool_dirs(cache_root);
    report.remaining_bytes = total_bytes;
    Ok(report)
}
