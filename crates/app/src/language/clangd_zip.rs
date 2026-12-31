//! Pure-Rust importer for official `clangd-linux-*.zip` offline bundles.
//!
//! Validates ZIP structure, path safety, decompression bounds, CRC-32, ELF64
//! machine type, and writes a staging-swapped directory matching
//! `forge_remote::bundle::Manifest` without invoking external `unzip`/`tar`.

mod extract;
mod layout;
mod staging;
mod zip_format;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use extract::extract_entry_bytes;
use forge_remote::bundle::{MAX_BYTES, MAX_MANIFEST, Manifest, Member, version_ok};
use layout::{
    detect_single_prefix, validate_dir_rel_path, validate_member_rel_path, version_from_prefix,
};
use staging::{StagingGuard, open_plain_zip, prepare_staging_dir, swap_staging_into_dest};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};
use zip_format::{
    ZipEntry, ensure_no_overlaps, find_eocd, parse_central_directory, read_local_data_offset,
};

const MAX_TOTAL_BYTES: u64 = MAX_BYTES; // 512 MiB

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedClangd {
    pub version: String,
    pub arch: String,
    pub manifest_path: PathBuf,
    pub member_count: usize,
    pub total_bytes: u64,
}

/// 从官方 `clangd-linux-*.zip` 离线包导入并校验到 `dest_dir`。
///
/// 写入的目录包含 `manifest.json`（与 `forge_remote::bundle::Manifest` 完全一致）
/// 以及经白名单校验的 `bin/clangd`、`LICENSE.TXT` 和 `lib/clang/<major>/include/**`。
pub fn import_clangd_zip(
    zip_path: &Path,
    dest_dir: &Path,
    version_override: Option<&str>,
) -> Result<ImportedClangd, String> {
    let mut file = open_plain_zip(zip_path)?;
    import_clangd_reader(&mut file, dest_dir, version_override)
}

/// 从已打开的 ZIP 读取器导入并校验 clangd 离线包到 `dest_dir`。
pub fn import_clangd_reader<R: Read + Seek>(
    reader: &mut R,
    dest_dir: &Path,
    version_override: Option<&str>,
) -> Result<ImportedClangd, String> {
    let eocd = find_eocd(reader)?;
    let entries = parse_central_directory(reader, &eocd)?;
    let prefix = detect_single_prefix(&entries);
    let version = match version_override {
        Some(v) => {
            if !version_ok(v) {
                return Err(format!("指定的 clangd 版本号无效：{v}"));
            }
            v.to_owned()
        }
        None => match prefix.as_deref() {
            Some(p) => version_from_prefix(p)?,
            None => return Err("压缩包缺少顶层版本目录，请手动指定 clangd 版本号".into()),
        },
    };
    let expected_major = version
        .split('.')
        .next()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| format!("无法确定 clangd 主版本号：{version}"))?
        .to_owned();

    let strip = prefix.as_deref().map(|p| format!("{p}/"));
    let mut stripped_seen = HashSet::with_capacity(entries.len());
    let mut planned: Vec<(&ZipEntry, String)> = Vec::new();
    let mut total_declared = 0u64;

    for entry in &entries {
        let rel = match strip.as_deref() {
            Some(s) => {
                if entry.is_dir && entry.raw_name == s {
                    continue;
                }
                entry
                    .raw_name
                    .strip_prefix(s)
                    .ok_or_else(|| format!("ZIP 条目不在统一顶层目录内：{}", entry.raw_name))?
            }
            None => entry.raw_name.as_str(),
        };
        if entry.is_dir {
            let dir_rel = rel.strip_suffix('/').unwrap_or(rel);
            validate_dir_rel_path(dir_rel, &expected_major)?;
            continue;
        }
        validate_member_rel_path(rel, &expected_major)?;
        if !stripped_seen.insert(rel.to_ascii_lowercase()) {
            return Err(format!("剥离顶层目录后出现重复路径：{rel}"));
        }
        total_declared = total_declared
            .checked_add(entry.uncomp_size)
            .filter(|v| *v <= MAX_TOTAL_BYTES)
            .ok_or("解压总大小超过 512 MiB 上限，已拒绝导入")?;
        planned.push((entry, rel.to_owned()));
    }

    let mut data_ranges = Vec::with_capacity(planned.len());
    let mut located = Vec::with_capacity(planned.len());
    for (entry, rel) in planned {
        let data_start = read_local_data_offset(reader, entry, eocd.cd_offset)?;
        data_ranges.push((data_start, data_start + entry.comp_size));
        located.push((entry, rel, data_start));
    }
    ensure_no_overlaps(&mut data_ranges)?;

    let (parent, staging) = prepare_staging_dir(dest_dir)?;
    let mut guard = StagingGuard::new(staging.clone());

    let mut members = Vec::with_capacity(located.len());
    let mut total_bytes = 0u64;
    let mut entry_sha256: Option<String> = None;
    let mut detected_arch: Option<&'static str> = None;

    for (entry, rel, data_start) in located {
        let out_path = staging.join(&rel);
        if let Some(dir) = out_path.parent() {
            fs::create_dir_all(dir)
                .map_err(|_| "无法创建暂存子目录，请检查磁盘空间和目录写入权限")?;
        }
        let mut out_file =
            File::create(&out_path).map_err(|_| "无法创建暂存文件，请检查磁盘空间和目录写入权限")?;
        let is_binary = rel == "bin/clangd";
        let remaining = MAX_TOTAL_BYTES.saturating_sub(total_bytes);
        let (size, sha256, arch) =
            extract_entry_bytes(reader, entry, data_start, remaining, &mut out_file, is_binary)?;
        out_file
            .flush()
            .map_err(|_| "写入暂存文件失败，请检查磁盘空间和目录写入权限")?;
        #[cfg(unix)]
        if is_binary {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = out_file
                .metadata()
                .map_err(|_| "无法读取暂存文件权限，请检查目录权限")?
                .permissions();
            perms.set_mode(0o755);
            out_file
                .set_permissions(perms)
                .map_err(|_| "无法设置 clangd 执行权限，请检查目录权限")?;
        }
        drop(out_file);

        if is_binary {
            entry_sha256 = Some(sha256.clone());
            detected_arch = arch;
        }
        total_bytes = total_bytes
            .checked_add(size)
            .filter(|v| *v <= MAX_TOTAL_BYTES)
            .ok_or("解压总大小超过 512 MiB 上限，已拒绝导入")?;
        members.push(Member {
            path: rel,
            size,
            sha256,
        });
    }

    members.sort_by(|a, b| {
        let rank = |p: &str| match p {
            "bin/clangd" => 0u8,
            "LICENSE.TXT" => 1u8,
            _ => 2u8,
        };
        (rank(&a.path), a.path.as_str()).cmp(&(rank(&b.path), b.path.as_str()))
    });

    let sha256 = entry_sha256.ok_or("压缩包缺少 bin/clangd")?;
    let arch = detected_arch.ok_or("未能识别 bin/clangd 架构")?.to_owned();
    let manifest = Manifest {
        name: "clangd".into(),
        version: version.clone(),
        arch: arch.clone(),
        entry: "bin/clangd".into(),
        sha256,
        files: members,
    };
    manifest.validate()?;
    let member_count = manifest.files.len();

    let manifest_bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|_| "生成工具清单失败，请重试")?;
    if manifest_bytes.len() > MAX_MANIFEST {
        return Err("生成的工具清单超过 1 MiB 上限".into());
    }
    let mut manifest_file = File::create(staging.join("manifest.json"))
        .map_err(|_| "无法写入工具清单，请检查磁盘空间和目录写入权限")?;
    manifest_file
        .write_all(&manifest_bytes)
        .map_err(|_| "无法写入工具清单，请检查磁盘空间和目录写入权限")?;
    manifest_file
        .flush()
        .map_err(|_| "写入工具清单失败，请检查磁盘空间和目录写入权限")?;
    drop(manifest_file);

    swap_staging_into_dest(&parent, &staging, dest_dir)?;
    guard.commit();

    Ok(ImportedClangd {
        version,
        arch,
        manifest_path: dest_dir.join("manifest.json"),
        member_count,
        total_bytes,
    })
}
