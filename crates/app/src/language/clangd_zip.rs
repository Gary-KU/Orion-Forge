//! Pure-Rust importer for official `clangd-linux-*.zip` offline bundles.
//!
//! Validates ZIP structure, path safety, decompression bounds, CRC-32, ELF64
//! machine type, and writes a staging-swapped directory matching
//! `forge_remote::bundle::Manifest` without invoking external `unzip`/`tar`.

use flate2::read::DeflateDecoder;
use forge_remote::bundle::{MAX_BYTES, MAX_MANIFEST, Manifest, Member, version_ok};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const EOCD_SIG: [u8; 4] = *b"PK\x05\x06";
const ZIP64_EOCD_LOC_SIG: [u8; 4] = *b"PK\x06\x07";
const CD_SIG: [u8; 4] = *b"PK\x01\x02";
const LFH_SIG: [u8; 4] = *b"PK\x03\x04";

const EOCD_MIN_LEN: usize = 22;
const EOCD_LOC_LEN: usize = 20;
const CD_HEADER_LEN: usize = 46;
const LFH_HEADER_LEN: usize = 30;
const MAX_COMMENT_LEN: usize = 65_535;
const MAX_CD_BYTES: u64 = 16 * 1024 * 1024;

const MAX_ENTRIES: usize = 4096;
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = MAX_BYTES; // 512 MiB
const MAX_PATH_LEN: usize = 300;
const MAX_PATH_DEPTH: usize = 12;

const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

const FLAG_ENCRYPTED: u16 = 0x0001;
const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
const FLAG_STRONG_ENCRYPTED: u16 = 0x0040;
const FLAG_MASKED_LOCAL_HEADER: u16 = 0x2000;

const UNIX_MODE_MASK: u32 = 0o170000;
const UNIX_DIR: u32 = 0o040000;
const UNIX_FILE: u32 = 0o100000;
const UNIX_SYMLINK: u32 = 0o120000;

const EXTRA_ZIP64: u16 = 0x0001;

const COPY_BUF_LEN: usize = 32 * 1024;

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

struct Crc32(u32);

impl Crc32 {
    fn new() -> Self {
        Self(!0)
    }

    fn update(&mut self, bytes: &[u8]) {
        let mut crc = self.0;
        for &b in bytes {
            crc = CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
        }
        self.0 = crc;
    }

    fn finalize(self) -> u32 {
        !self.0
    }
}

static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedClangd {
    pub version: String,
    pub arch: String,
    pub manifest_path: PathBuf,
    pub member_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug)]
struct ZipEntry {
    raw_name: String,
    is_dir: bool,
    flags: u16,
    method: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    local_header_offset: u64,
}

#[derive(Debug)]
struct Eocd {
    total_entries: usize,
    cd_size: u64,
    cd_offset: u64,
}

struct StagingGuard {
    dir: PathBuf,
    committed: bool,
}

impl StagingGuard {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            committed: false,
        }
    }

    fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn read_u16(buf: &[u8], offset: usize) -> Result<u16, String> {
    let end = offset.checked_add(2).ok_or("ZIP 头部偏移溢出")?;
    let bytes: [u8; 2] = buf
        .get(offset..end)
        .ok_or("ZIP 头部长度不足")?
        .try_into()
        .map_err(|_| "ZIP 头部读取失败")?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_u32(buf: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset.checked_add(4).ok_or("ZIP 头部偏移溢出")?;
    let bytes: [u8; 4] = buf
        .get(offset..end)
        .ok_or("ZIP 头部长度不足")?
        .try_into()
        .map_err(|_| "ZIP 头部读取失败")?;
    Ok(u32::from_le_bytes(bytes))
}

fn is_plain_meta(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn open_plain_zip(path: &Path) -> Result<File, String> {
    let meta = path
        .symlink_metadata()
        .map_err(|_| "无法访问离线压缩包，请检查文件路径和读取权限")?;
    if !is_plain_meta(&meta) || !meta.is_file() {
        return Err("离线压缩包必须是普通文件，不可为符号链接或目录".into());
    }
    let mut opts = File::options();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000).share_mode(1); // FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
        );
    }
    let file = opts
        .open(path)
        .map_err(|_| "无法打开离线压缩包，请检查文件是否被占用及读取权限")?;
    let current = file
        .metadata()
        .map_err(|_| "无法读取离线压缩包信息，请检查文件权限")?;
    if !is_plain_meta(&current) || !current.is_file() {
        return Err("离线压缩包必须是普通文件，不可为符号链接".into());
    }
    Ok(file)
}

fn reject_zip64_extra(extra: &[u8]) -> Result<(), String> {
    let mut pos = 0usize;
    while pos < extra.len() {
        let id = read_u16(extra, pos).map_err(|_| "ZIP 扩展字段已损坏")?;
        let len = usize::from(read_u16(extra, pos + 2).map_err(|_| "ZIP 扩展字段已损坏")?);
        let data_start = pos.checked_add(4).ok_or("ZIP 扩展字段溢出")?;
        let data_end = data_start.checked_add(len).ok_or("ZIP 扩展字段溢出")?;
        if data_end > extra.len() {
            return Err("ZIP 扩展字段越界".into());
        }
        if id == EXTRA_ZIP64 {
            return Err("不支持 ZIP64 格式的离线压缩包".into());
        }
        pos = data_end;
    }
    Ok(())
}

fn find_eocd<R: Read + Seek>(reader: &mut R) -> Result<Eocd, String> {
    let file_len = reader
        .seek(SeekFrom::End(0))
        .map_err(|_| "读取离线压缩包失败，请确认文件完整并重新下载")?;
    if file_len < EOCD_MIN_LEN as u64 {
        return Err("文件过小，不是有效的 ZIP 压缩包".into());
    }
    let tail_len = file_len.min((EOCD_MIN_LEN + MAX_COMMENT_LEN) as u64) as usize;
    let tail_start = file_len - tail_len as u64;
    reader
        .seek(SeekFrom::Start(tail_start))
        .map_err(|_| "读取离线压缩包失败，请确认文件完整并重新下载")?;
    let mut tail = vec![0u8; tail_len];
    reader
        .read_exact(&mut tail)
        .map_err(|_| "读取离线压缩包失败，请确认文件完整并重新下载")?;

    let mut found = None;
    let mut pos = tail.len() - EOCD_MIN_LEN;
    loop {
        if tail.get(pos..pos + 4) == Some(&EOCD_SIG) {
            let comment_len = usize::from(read_u16(&tail, pos + 20)?);
            if pos + EOCD_MIN_LEN + comment_len == tail.len() {
                found = Some(pos);
                break;
            }
        }
        if pos == 0 {
            break;
        }
        pos -= 1;
    }
    let pos = found.ok_or("压缩包结构不完整或已损坏，请重新下载离线压缩包后重试")?;
    let eocd_offset = tail_start + pos as u64;

    if eocd_offset >= EOCD_LOC_LEN as u64 {
        let loc_offset = eocd_offset - EOCD_LOC_LEN as u64;
        reader
            .seek(SeekFrom::Start(loc_offset))
            .map_err(|_| "读取离线压缩包失败，请确认文件完整并重新下载")?;
        let mut sig = [0u8; 4];
        reader
            .read_exact(&mut sig)
            .map_err(|_| "读取离线压缩包失败，请确认文件完整并重新下载")?;
        if sig == ZIP64_EOCD_LOC_SIG {
            return Err("不支持 ZIP64 格式的离线压缩包".into());
        }
    }

    let disk_num = read_u16(&tail, pos + 4)?;
    let cd_disk = read_u16(&tail, pos + 6)?;
    let entries_on_disk = read_u16(&tail, pos + 8)?;
    let total_entries = read_u16(&tail, pos + 10)?;
    let cd_size = read_u32(&tail, pos + 12)?;
    let cd_offset = read_u32(&tail, pos + 16)?;

    if disk_num != 0 || cd_disk != 0 || entries_on_disk != total_entries {
        return Err("不支持分卷 ZIP 压缩包".into());
    }
    if total_entries == u16::MAX || cd_size == u32::MAX || cd_offset == u32::MAX {
        return Err("不支持 ZIP64 格式的离线压缩包".into());
    }
    let total_entries = usize::from(total_entries);
    if total_entries == 0 {
        return Err("ZIP 压缩包为空".into());
    }
    if total_entries > MAX_ENTRIES {
        return Err(format!(
            "压缩包条目数超过上限 ({MAX_ENTRIES})，请确认使用官方 clangd 离线压缩包"
        ));
    }
    let cd_size = u64::from(cd_size);
    let cd_offset = u64::from(cd_offset);
    if cd_size > MAX_CD_BYTES {
        return Err("ZIP 中央目录过大，已拒绝导入".into());
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or("ZIP 中央目录偏移溢出")?;
    if cd_end != eocd_offset {
        return Err("ZIP 中央目录边界无效，或包含不支持的 ZIP64 记录".into());
    }
    Ok(Eocd {
        total_entries,
        cd_size,
        cd_offset,
    })
}

fn safe_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 120
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
        && !matches!(
            s.split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "NUL"
                | "PRN"
                | "AUX"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

fn validate_raw_zip_path(raw: &str) -> Result<bool, String> {
    if raw.is_empty() {
        return Err("ZIP 包含空文件名条目".into());
    }
    if raw.starts_with('/') {
        return Err(format!("拒绝绝对路径条目：{raw}"));
    }
    if raw
        .bytes()
        .any(|b| b == b'\\' || b < 0x20 || b == 0x7F || b == b':')
    {
        return Err(format!("ZIP 条目路径包含非法字符：{raw}"));
    }
    let is_dir = raw.ends_with('/');
    let trimmed = if is_dir {
        raw.strip_suffix('/').unwrap_or(raw)
    } else {
        raw
    };
    if trimmed.is_empty() || trimmed.len() > MAX_PATH_LEN {
        return Err(format!("ZIP 条目路径长度无效：{raw}"));
    }
    let mut depth = 0usize;
    for seg in trimmed.split('/') {
        depth += 1;
        if depth > MAX_PATH_DEPTH + 1 {
            return Err(format!("ZIP 条目目录层级过深：{raw}"));
        }
        if seg.is_empty() || seg == "." || seg == ".." || !safe_segment(seg) {
            return Err(format!("ZIP 条目包含不安全的路径段：{raw}"));
        }
    }
    Ok(is_dir)
}

fn parse_central_directory<R: Read + Seek>(
    reader: &mut R,
    eocd: &Eocd,
) -> Result<Vec<ZipEntry>, String> {
    reader
        .seek(SeekFrom::Start(eocd.cd_offset))
        .map_err(|_| "压缩包目录信息已损坏，请重新下载离线压缩包后重试")?;
    let cd_len = usize::try_from(eocd.cd_size).map_err(|_| "ZIP 中央目录过大")?;
    let mut cd = vec![0u8; cd_len];
    reader
        .read_exact(&mut cd)
        .map_err(|_| "读取压缩包目录失败，请重新下载离线压缩包后重试")?;

    let mut entries = Vec::with_capacity(eocd.total_entries);
    let mut raw_seen = HashSet::with_capacity(eocd.total_entries);
    let mut pos = 0usize;
    for _ in 0..eocd.total_entries {
        let header_end = pos
            .checked_add(CD_HEADER_LEN)
            .ok_or("ZIP 中央目录条目溢出")?;
        if header_end > cd.len() || cd.get(pos..pos + 4) != Some(&CD_SIG) {
            return Err("ZIP 中央目录条目已损坏".into());
        }
        let flags = read_u16(&cd, pos + 8)?;
        if flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTED) != 0 {
            return Err("不支持加密的 ZIP 压缩包".into());
        }
        if flags & FLAG_MASKED_LOCAL_HEADER != 0 {
            return Err("不支持隐藏本地头部的 ZIP 压缩包".into());
        }
        let method = read_u16(&cd, pos + 10)?;
        if method != METHOD_STORE && method != METHOD_DEFLATE {
            return Err("压缩包使用了不支持的压缩格式，请重新下载官方 clangd 离线压缩包".into());
        }
        let crc32 = read_u32(&cd, pos + 16)?;
        let comp_size = read_u32(&cd, pos + 20)?;
        let uncomp_size = read_u32(&cd, pos + 24)?;
        if comp_size == u32::MAX || uncomp_size == u32::MAX {
            return Err("不支持 ZIP64 格式的离线压缩包".into());
        }
        let name_len = usize::from(read_u16(&cd, pos + 28)?);
        let extra_len = usize::from(read_u16(&cd, pos + 30)?);
        let comment_len = usize::from(read_u16(&cd, pos + 32)?);
        let disk_start = read_u16(&cd, pos + 34)?;
        if disk_start != 0 {
            return Err("不支持分卷 ZIP 压缩包".into());
        }
        let external_attr = read_u32(&cd, pos + 38)?;
        let local_header_offset = read_u32(&cd, pos + 42)?;
        if local_header_offset == u32::MAX {
            return Err("不支持 ZIP64 格式的离线压缩包".into());
        }

        let name_end = header_end
            .checked_add(name_len)
            .ok_or("ZIP 文件名长度溢出")?;
        let extra_end = name_end
            .checked_add(extra_len)
            .ok_or("ZIP 扩展字段长度溢出")?;
        let next_pos = extra_end
            .checked_add(comment_len)
            .ok_or("ZIP 注释长度溢出")?;
        if next_pos > cd.len() {
            return Err("ZIP 中央目录条目越界".into());
        }
        let raw_name = std::str::from_utf8(&cd[header_end..name_end])
            .map_err(|_| "ZIP 条目文件名不是有效的 UTF-8")?
            .to_owned();
        reject_zip64_extra(&cd[name_end..extra_end])?;

        let unix_mode = (external_attr >> 16) & UNIX_MODE_MASK;
        if unix_mode == UNIX_SYMLINK {
            return Err(format!("压缩包包含符号链接，已拒绝导入：{raw_name}"));
        }
        if unix_mode != 0 && unix_mode != UNIX_FILE && unix_mode != UNIX_DIR {
            return Err(format!("压缩包包含不支持的特殊文件：{raw_name}"));
        }

        let is_dir = validate_raw_zip_path(&raw_name)?;
        if unix_mode == UNIX_DIR && !is_dir {
            return Err(format!("ZIP 目录条目格式不一致：{raw_name}"));
        }
        if unix_mode == UNIX_FILE && is_dir {
            return Err(format!("ZIP 普通文件条目不能以斜杠结尾：{raw_name}"));
        }
        let comp_size = u64::from(comp_size);
        let uncomp_size = u64::from(uncomp_size);
        if is_dir && (comp_size != 0 || uncomp_size != 0) {
            return Err(format!("ZIP 目录条目不应包含数据：{raw_name}"));
        }
        if uncomp_size > MAX_FILE_BYTES {
            return Err(format!("单个解压文件超过 256 MiB 上限，已拒绝：{raw_name}"));
        }
        if method == METHOD_STORE && comp_size != uncomp_size {
            return Err(format!("STORE 条目压缩与原始大小不一致：{raw_name}"));
        }
        let dedup_key = raw_name.trim_end_matches('/').to_ascii_lowercase();
        if !raw_seen.insert(dedup_key) {
            return Err(format!("ZIP 包含大小写重复路径：{raw_name}"));
        }
        let local_header_offset = u64::from(local_header_offset);
        if local_header_offset
            .checked_add(LFH_HEADER_LEN as u64)
            .is_none_or(|end| end > eocd.cd_offset)
        {
            return Err(format!("ZIP 本地文件头偏移越界：{raw_name}"));
        }

        entries.push(ZipEntry {
            raw_name,
            is_dir,
            flags,
            method,
            crc32,
            comp_size,
            uncomp_size,
            local_header_offset,
        });
        pos = next_pos;
    }
    if pos != cd.len() {
        return Err("ZIP 中央目录存在未解析的尾部数据".into());
    }
    Ok(entries)
}

fn detect_single_prefix(entries: &[ZipEntry]) -> Option<String> {
    let mut prefix: Option<&str> = None;
    let mut has_child = false;
    for entry in entries {
        let trimmed = entry.raw_name.trim_end_matches('/');
        let (first, rest) = match trimmed.split_once('/') {
            Some((first, rest)) => (first, Some(rest)),
            None => (trimmed, None),
        };
        if rest.is_some() {
            has_child = true;
        } else if !entry.is_dir {
            return None;
        }
        match prefix {
            None => prefix = Some(first),
            Some(prev) if prev == first => {}
            Some(_) => return None,
        }
    }
    let p = prefix?;
    if !has_child || matches!(p, "bin" | "lib" | "LICENSE.TXT") {
        return None;
    }
    Some(p.to_owned())
}

fn version_from_prefix(prefix: &str) -> Result<String, String> {
    let candidate = prefix
        .strip_prefix("clangd-linux-")
        .or_else(|| prefix.strip_prefix("clangd_"))
        .or_else(|| prefix.strip_prefix("clangd-"))
        .ok_or_else(|| format!("无法从顶层目录 {prefix} 识别 clangd 版本，请手动指定版本号"))?;
    if !version_ok(candidate) {
        return Err(format!("识别到的 clangd 版本号无效：{candidate}"));
    }
    Ok(candidate.to_owned())
}

fn validate_member_rel_path(rel: &str, expected_major: &str) -> Result<(), String> {
    if rel.len() > MAX_PATH_LEN {
        return Err(format!("解压路径过长：{rel}"));
    }
    let segments: Vec<&str> = rel.split('/').collect();
    if segments.len() > MAX_PATH_DEPTH || !segments.iter().all(|s| safe_segment(s)) {
        return Err(format!("解压路径不符合规范：{rel}"));
    }
    if rel == "bin/clangd" || rel == "LICENSE.TXT" {
        return Ok(());
    }
    if let Some((major, leaf)) = rel
        .strip_prefix("lib/clang/")
        .and_then(|s| s.split_once("/include/"))
    {
        if !major.is_empty()
            && major.len() <= 3
            && major.bytes().all(|b| b.is_ascii_digit())
            && major == expected_major
            && !leaf.is_empty()
        {
            return Ok(());
        }
        return Err(format!(
            "头文件目录版本 ({major}) 与 clangd 版本主号 ({expected_major}) 不一致：{rel}"
        ));
    }
    Err(format!("压缩包包含白名单之外的文件：{rel}"))
}

fn validate_dir_rel_path(rel: &str, expected_major: &str) -> Result<(), String> {
    let segments: Vec<&str> = rel.split('/').collect();
    if rel.len() > MAX_PATH_LEN
        || segments.len() > MAX_PATH_DEPTH
        || !segments.iter().all(|s| safe_segment(s))
    {
        return Err(format!("目录路径不符合规范：{rel}"));
    }
    if matches!(rel, "bin" | "lib" | "lib/clang") {
        return Ok(());
    }
    let major_root = format!("lib/clang/{expected_major}");
    if rel == major_root {
        return Ok(());
    }
    let include_root = format!("{major_root}/include");
    if rel == include_root || rel.starts_with(&format!("{include_root}/")) {
        return Ok(());
    }
    Err(format!("压缩包包含白名单之外的目录：{rel}"))
}

fn detect_elf_arch(header: &[u8]) -> Result<&'static str, String> {
    if header.len() < 64
        || !header.starts_with(b"\x7fELF\x02\x01\x01")
        || !matches!(header[7], 0 | 3)
        || !matches!(u16::from_le_bytes([header[16], header[17]]), 2 | 3)
    {
        return Err("bin/clangd 不是有效的 Linux 64 位可执行文件，请检查并下载 Linux x86_64 或 aarch64 离线包".into());
    }
    let machine = u16::from_le_bytes([header[18], header[19]]);
    match machine {
        62 => Ok("x86_64"),
        183 => Ok("aarch64"),
        _ => Err("bin/clangd 架构不受支持，仅支持 Linux x86_64 或 aarch64，请检查并下载对应架构的离线包".into()),
    }
}

fn read_local_data_offset<R: Read + Seek>(
    reader: &mut R,
    entry: &ZipEntry,
    cd_offset: u64,
) -> Result<u64, String> {
    reader
        .seek(SeekFrom::Start(entry.local_header_offset))
        .map_err(|_| "压缩包内容已损坏，请重新下载离线压缩包后重试")?;
    let mut lfh = [0u8; LFH_HEADER_LEN];
    reader
        .read_exact(&mut lfh)
        .map_err(|_| "压缩包内容已损坏，请重新下载离线压缩包后重试")?;
    if lfh[0..4] != LFH_SIG {
        return Err(format!("ZIP 本地文件头签名无效：{}", entry.raw_name));
    }
    let lfh_flags = read_u16(&lfh, 6)?;
    if lfh_flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTED) != 0 {
        return Err("不支持加密的 ZIP 压缩包".into());
    }
    let lfh_method = read_u16(&lfh, 8)?;
    if lfh_method != entry.method {
        return Err(format!("ZIP 压缩方式与中央目录不一致：{}", entry.raw_name));
    }
    let lfh_crc = read_u32(&lfh, 14)?;
    let lfh_comp = u64::from(read_u32(&lfh, 18)?);
    let lfh_uncomp = u64::from(read_u32(&lfh, 22)?);
    if lfh_comp == u64::from(u32::MAX) || lfh_uncomp == u64::from(u32::MAX) {
        return Err("不支持 ZIP64 格式的离线压缩包".into());
    }
    if (entry.flags & FLAG_DATA_DESCRIPTOR == 0)
        && (lfh_flags & FLAG_DATA_DESCRIPTOR == 0)
        && (lfh_crc != entry.crc32
            || lfh_comp != entry.comp_size
            || lfh_uncomp != entry.uncomp_size)
    {
        return Err(format!(
            "ZIP 本地头与中央目录校验信息不一致：{}",
            entry.raw_name
        ));
    }
    let name_len = usize::from(read_u16(&lfh, 26)?);
    let extra_len = usize::from(read_u16(&lfh, 28)?);
    let name_bytes_expected = entry.raw_name.as_bytes();
    if name_len != name_bytes_expected.len() {
        return Err(format!("ZIP 本地文件名与中央目录不一致：{}", entry.raw_name));
    }
    let mut name_buf = vec![0u8; name_len];
    reader
        .read_exact(&mut name_buf)
        .map_err(|_| "压缩包内容已损坏，请重新下载离线压缩包后重试")?;
    if name_buf.as_slice() != name_bytes_expected {
        return Err(format!("ZIP 本地文件名与中央目录不一致：{}", entry.raw_name));
    }
    let mut extra_buf = vec![0u8; extra_len];
    reader
        .read_exact(&mut extra_buf)
        .map_err(|_| "压缩包内容已损坏，请重新下载离线压缩包后重试")?;
    reject_zip64_extra(&extra_buf)?;

    let data_start = entry
        .local_header_offset
        .checked_add(LFH_HEADER_LEN as u64)
        .and_then(|v| v.checked_add(name_len as u64))
        .and_then(|v| v.checked_add(extra_len as u64))
        .ok_or("ZIP 数据偏移溢出")?;
    let data_end = data_start
        .checked_add(entry.comp_size)
        .ok_or("ZIP 数据长度溢出")?;
    if data_end > cd_offset {
        return Err(format!("ZIP 条目数据越过中央目录边界：{}", entry.raw_name));
    }
    Ok(data_start)
}

fn ensure_no_overlaps(ranges: &mut [(u64, u64)]) -> Result<(), String> {
    ranges.sort_unstable();
    let mut prev_end = 0u64;
    for &(start, end) in ranges.iter() {
        if start < prev_end {
            return Err("ZIP 条目数据区域存在重叠，已拒绝导入".into());
        }
        prev_end = end;
    }
    Ok(())
}

fn extract_entry_bytes<R: Read + Seek>(
    reader: &mut R,
    entry: &ZipEntry,
    data_start: u64,
    remaining_total: u64,
    writer: &mut impl Write,
    is_binary: bool,
) -> Result<(u64, String, Option<&'static str>), String> {
    reader
        .seek(SeekFrom::Start(data_start))
        .map_err(|_| "压缩包内容已损坏，请重新下载离线压缩包后重试")?;
    let max_for_entry = MAX_FILE_BYTES.min(remaining_total);
    let limited_in = reader.take(entry.comp_size);
    let mut decoder: Box<dyn Read> = match entry.method {
        METHOD_STORE => Box::new(limited_in),
        METHOD_DEFLATE => Box::new(DeflateDecoder::new(limited_in)),
        _ => return Err("压缩包使用了不支持的压缩格式，请重新下载官方 clangd 离线压缩包".into()),
    };
    let read_cap = max_for_entry.saturating_add(1);
    let mut capped = decoder.by_ref().take(read_cap);

    let mut buf = [0u8; COPY_BUF_LEN];
    let mut written = 0u64;
    let mut crc = Crc32::new();
    let mut sha = Sha256::new();
    let mut head = Vec::with_capacity(if is_binary { 64 } else { 0 });

    loop {
        let n = capped
            .read(&mut buf)
            .map_err(|_| format!("解压 {} 失败，压缩包可能已损坏，请重新下载后重试", entry.raw_name))?;
        if n == 0 {
            break;
        }
        written = written
            .checked_add(n as u64)
            .ok_or("解压文件大小溢出")?;
        if written > MAX_FILE_BYTES {
            return Err(format!("单个解压文件超过 256 MiB 上限，已拒绝：{}", entry.raw_name));
        }
        if written > remaining_total {
            return Err("解压总大小超过 512 MiB 上限，已拒绝导入".into());
        }
        let chunk = &buf[..n];
        if is_binary && head.len() < 64 {
            let need = (64 - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..need]);
        }
        crc.update(chunk);
        sha.update(chunk);
        writer
            .write_all(chunk)
            .map_err(|_| "写入暂存文件失败，请检查磁盘空间和目录写入权限后重试")?;
    }

    if written != entry.uncomp_size {
        return Err(format!(
            "文件 {} 解压内容不完整，请重新下载离线压缩包后重试",
            entry.raw_name
        ));
    }
    let actual_crc = crc.finalize();
    if actual_crc != entry.crc32 {
        return Err(format!(
            "文件 {} 校验失败，压缩包可能已损坏，请重新下载后重试",
            entry.raw_name
        ));
    }
    let arch = if is_binary {
        Some(detect_elf_arch(&head)?)
    } else {
        None
    };
    let sha256 = format!("{:x}", sha.finalize());
    Ok((written, sha256, arch))
}

fn cleanup_stale_import_dirs(parent: &Path) {
    let Ok(read_dir) = fs::read_dir(parent) else {
        return;
    };
    for entry in read_dir.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with(".clangd-import-staging-")
            && !name_str.starts_with(".clangd-import-backup-")
        {
            continue;
        }
        let path = entry.path();
        if let Ok(meta) = path.symlink_metadata()
            && is_plain_meta(&meta)
            && meta.is_dir()
        {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

fn prepare_staging_dir(dest_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    if dest_dir.as_os_str().is_empty() {
        return Err("目标目录不能为空".into());
    }
    match dest_dir.symlink_metadata() {
        Ok(meta) if !is_plain_meta(&meta) || !meta.is_dir() => {
            return Err("目标路径必须是普通目录，不可为符号链接或文件".into());
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err("无法访问目标目录，请检查目录权限".into()),
    }
    let parent = match dest_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent).map_err(|_| "无法创建目标目录，请检查磁盘空间和目录写入权限")?;
    let parent_meta = parent
        .symlink_metadata()
        .map_err(|_| "无法访问目标父目录，请检查目录权限")?;
    if !is_plain_meta(&parent_meta) || !parent_meta.is_dir() {
        return Err("父路径必须是普通目录，不可为符号链接".into());
    }
    cleanup_stale_import_dirs(&parent);
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let staging = parent.join(format!(".clangd-import-staging-{pid}-{seq}"));
        match fs::create_dir(&staging) {
            Ok(()) => return Ok((parent, staging)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("无法创建暂存目录，请检查磁盘空间和目录写入权限".into()),
        }
    }
    Err("无法创建唯一的暂存目录".into())
}

fn swap_staging_into_dest(parent: &Path, staging: &Path, dest_dir: &Path) -> Result<(), String> {
    let existed = match dest_dir.symlink_metadata() {
        Ok(meta) if !is_plain_meta(&meta) || !meta.is_dir() => {
            return Err("目标路径已变为非普通目录，已取消替换".into());
        }
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(_) => return Err("无法访问目标目录，请检查目录权限".into()),
    };
    if !existed {
        fs::rename(staging, dest_dir).map_err(|_| "提交导入目录失败，请检查磁盘空间和目录写入权限")?;
        return Ok(());
    }
    let pid = std::process::id();
    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let backup = parent.join(format!(".clangd-import-backup-{pid}-{seq}"));
    fs::rename(dest_dir, &backup)
        .map_err(|_| "无法备份旧工具目录，请确认相关文件未被占用并检查目录权限")?;
    if fs::rename(staging, dest_dir).is_err() {
        let _ = fs::rename(&backup, dest_dir);
        return Err("提交导入目录失败，请检查磁盘空间和目录写入权限".into());
    }
    let _ = fs::remove_dir_all(&backup);
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use forge_remote::bundle::Bundle;
    use std::io::Cursor;

    struct SyntheticEntry {
        name: String,
        data: Vec<u8>,
        method: u16,
        flags: u16,
        external_attr: u32,
        override_crc: Option<u32>,
        override_uncomp: Option<u32>,
        extra: Vec<u8>,
    }

    impl SyntheticEntry {
        fn store(name: &str, data: Vec<u8>) -> Self {
            Self {
                name: name.into(),
                data,
                method: METHOD_STORE,
                flags: 0,
                external_attr: (UNIX_FILE | 0o644) << 16,
                override_crc: None,
                override_uncomp: None,
                extra: Vec::new(),
            }
        }

        fn deflate(name: &str, data: Vec<u8>) -> Self {
            Self {
                name: name.into(),
                data,
                method: METHOD_DEFLATE,
                flags: 0,
                external_attr: (UNIX_FILE | 0o644) << 16,
                override_crc: None,
                override_uncomp: None,
                extra: Vec::new(),
            }
        }

        fn dir(name: &str) -> Self {
            Self {
                name: name.into(),
                data: Vec::new(),
                method: METHOD_STORE,
                flags: 0,
                external_attr: (UNIX_DIR | 0o755) << 16,
                override_crc: None,
                override_uncomp: None,
                extra: Vec::new(),
            }
        }
    }

    fn make_elf(machine: u16, extra_len: usize) -> Vec<u8> {
        let mut buf = vec![0u8; 64 + extra_len];
        buf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        buf[7] = 3; // ELFOSABI_LINUX
        buf[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
        buf[18..20].copy_from_slice(&machine.to_le_bytes());
        buf
    }

    fn build_zip(entries: &[SyntheticEntry]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();

        for e in entries {
            let offset = out.len() as u32;
            let compressed = match e.method {
                METHOD_STORE => e.data.clone(),
                METHOD_DEFLATE => {
                    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
                    enc.write_all(&e.data).unwrap();
                    enc.finish().unwrap()
                }
                _ => panic!("unsupported method in test"),
            };
            let mut crc_hasher = Crc32::new();
            crc_hasher.update(&e.data);
            let true_crc = crc_hasher.finalize();
            let crc = e.override_crc.unwrap_or(true_crc);
            let uncomp = e.override_uncomp.unwrap_or(e.data.len() as u32);
            let comp = compressed.len() as u32;
            let name_bytes = e.name.as_bytes();

            // Local file header
            out.extend_from_slice(&LFH_SIG);
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&e.flags.to_le_bytes());
            out.extend_from_slice(&e.method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp.to_le_bytes());
            out.extend_from_slice(&uncomp.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&(e.extra.len() as u16).to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&e.extra);
            out.extend_from_slice(&compressed);

            // Central directory header
            cd.extend_from_slice(&CD_SIG);
            cd.extend_from_slice(&0x031Eu16.to_le_bytes()); // Unix, v3.0
            cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
            cd.extend_from_slice(&e.flags.to_le_bytes());
            cd.extend_from_slice(&e.method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&comp.to_le_bytes());
            cd.extend_from_slice(&uncomp.to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&(e.extra.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
            cd.extend_from_slice(&0u16.to_le_bytes()); // disk start
            cd.extend_from_slice(&0u16.to_le_bytes()); // internal attr
            cd.extend_from_slice(&e.external_attr.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
            cd.extend_from_slice(&e.extra);
        }

        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);

        // EOCD
        out.extend_from_slice(&EOCD_SIG);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out
    }

    fn temp_root(tag: &str) -> PathBuf {
        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ft-clangd-zip-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn imports_official_layout_store_and_deflate_and_matches_bundle_contract() {
        let root = temp_root("ok");
        let dest = root.join("tools").join("clangd-linux-x86_64");
        let elf = make_elf(62, 128);
        let zip = build_zip(&[
            SyntheticEntry::dir("clangd_20.1.8/"),
            SyntheticEntry::dir("clangd_20.1.8/bin/"),
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", elf.clone()),
            SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"Apache-2.0 WITH LLVM-exception".to_vec()),
            SyntheticEntry::dir("clangd_20.1.8/lib/"),
            SyntheticEntry::dir("clangd_20.1.8/lib/clang/"),
            SyntheticEntry::dir("clangd_20.1.8/lib/clang/20/"),
            SyntheticEntry::dir("clangd_20.1.8/lib/clang/20/include/"),
            SyntheticEntry::dir("clangd_20.1.8/lib/clang/20/include/cuda_wrappers/"),
            SyntheticEntry::deflate(
                "clangd_20.1.8/lib/clang/20/include/stdint.h",
                b"#pragma once\n".to_vec(),
            ),
            SyntheticEntry::deflate(
                "clangd_20.1.8/lib/clang/20/include/cuda_wrappers/new",
                b"// wrapper\n".to_vec(),
            ),
        ]);

        let info = import_clangd_reader(&mut Cursor::new(&zip), &dest, None).unwrap();
        assert_eq!(info.version, "20.1.8");
        assert_eq!(info.arch, "x86_64");
        assert_eq!(info.member_count, 4);
        assert_eq!(info.manifest_path, dest.join("manifest.json"));

        let manifest_bytes = fs::read(&info.manifest_path).unwrap();
        let manifest = Manifest::parse(&manifest_bytes).unwrap();
        assert_eq!(manifest.name, "clangd");
        assert_eq!(manifest.version, "20.1.8");
        assert_eq!(manifest.entry, "bin/clangd");
        assert_eq!(manifest.sha256, format!("{:x}", Sha256::digest(&elf)));

        let exe_dir = root.join("empty-exe");
        let bundle = Bundle::find(&root, &exe_dir, "clangd", "x86_64")
            .unwrap()
            .unwrap();
        assert_eq!(bundle.version, "20.1.8");
        let mut payload = Vec::new();
        bundle.snapshot(&mut payload).unwrap();
        assert_eq!(payload.len() as u64, info.total_bytes);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn imports_aarch64_and_allows_atomic_reimport_override() {
        let root = temp_root("reimport");
        let dest = root.join("tools").join("clangd-linux-aarch64");
        let make = |ver: &str| {
            let maj = ver.split('.').next().unwrap();
            build_zip(&[
                SyntheticEntry::deflate(&format!("clangd_{ver}/bin/clangd"), make_elf(183, 0)),
                SyntheticEntry::store(&format!("clangd_{ver}/LICENSE.TXT"), b"LLVM".to_vec()),
                SyntheticEntry::store(
                    &format!("clangd_{ver}/lib/clang/{maj}/include/stddef.h"),
                    b"typedef long ptrdiff_t;\n".to_vec(),
                ),
            ])
        };
        let first = import_clangd_reader(&mut Cursor::new(make("19.1.7")), &dest, None).unwrap();
        assert_eq!(first.arch, "aarch64");
        assert_eq!(first.version, "19.1.7");

        let second = import_clangd_reader(&mut Cursor::new(make("20.1.8")), &dest, None).unwrap();
        assert_eq!(second.arch, "aarch64");
        assert_eq!(second.version, "20.1.8");
        assert!(!dest.join("lib/clang/19/include/stddef.h").exists());
        assert!(dest.join("lib/clang/20/include/stddef.h").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_path_traversal_and_unexpected_files() {
        let root = temp_root("traversal");
        let dest = root.join("out");
        for bad_path in [
            "clangd_20.1.8/../evil.txt",
            "clangd_20.1.8/lib/clang/20/include/../../evil.h",
            "/etc/passwd",
            "clangd_20.1.8\\bin\\clangd",
            "clangd_20.1.8/bin/other",
            "clangd_20.1.8/lib/clang/20/include/CON.h",
            "clangd_20.1.8/lib/clang/19/include/wrong_major.h",
        ] {
            let zip = build_zip(&[
                SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
                SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
                SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/stdint.h", b"h".to_vec()),
                SyntheticEntry::store(bad_path, b"x".to_vec()),
            ]);
            assert!(
                import_clangd_reader(&mut Cursor::new(&zip), &dest, None).is_err(),
                "should reject {bad_path}"
            );
        }
        assert!(!dest.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_symlink_entries() {
        let root = temp_root("symlink");
        let dest = root.join("out");
        let mut sym = SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/link.h", b"/etc/passwd".to_vec());
        sym.external_attr = (UNIX_SYMLINK | 0o777) << 16;
        let zip = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
            SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
            SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/stdint.h", b"h".to_vec()),
            sym,
        ]);
        let err = import_clangd_reader(&mut Cursor::new(&zip), &dest, None).unwrap_err();
        assert!(err.contains("符号链接"), "unexpected error: {err}");
        assert!(!dest.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_zip_bomb_exceeding_single_file_limit() {
        let root = temp_root("bomb");
        let dest = root.join("out");

        let mut header_bomb = SyntheticEntry::deflate(
            "clangd_20.1.8/lib/clang/20/include/huge.h",
            b"small".to_vec(),
        );
        header_bomb.override_uncomp = Some((MAX_FILE_BYTES + 1) as u32);
        let zip_hdr = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
            SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
            header_bomb,
        ]);
        let err = import_clangd_reader(&mut Cursor::new(&zip_hdr), &dest, None).unwrap_err();
        assert!(err.contains("256 MiB"), "unexpected error: {err}");

        // Stream-level zip bomb: header lies (small uncomp_size) while DEFLATE emits > 256 MiB.
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
        let zeros = vec![0u8; 1024 * 1024];
        for _ in 0..257 {
            enc.write_all(&zeros).unwrap();
        }
        let bomb_deflated = enc.finish().unwrap();
        let entry_name = b"clangd_20.1.8/lib/clang/20/include/bomb.h";
        let mut bomb_zip = Vec::new();
        let mut cd = Vec::new();
        let mut append_raw = |name: &[u8], method: u16, comp: &[u8], crc: u32, uncomp: u32| {
            let offset = bomb_zip.len() as u32;
            bomb_zip.extend_from_slice(&LFH_SIG);
            bomb_zip.extend_from_slice(&20u16.to_le_bytes());
            bomb_zip.extend_from_slice(&FLAG_DATA_DESCRIPTOR.to_le_bytes());
            bomb_zip.extend_from_slice(&method.to_le_bytes());
            bomb_zip.extend_from_slice(&0u32.to_le_bytes());
            bomb_zip.extend_from_slice(&crc.to_le_bytes());
            bomb_zip.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            bomb_zip.extend_from_slice(&uncomp.to_le_bytes());
            bomb_zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
            bomb_zip.extend_from_slice(&0u16.to_le_bytes());
            bomb_zip.extend_from_slice(name);
            bomb_zip.extend_from_slice(comp);

            cd.extend_from_slice(&CD_SIG);
            cd.extend_from_slice(&0x031Eu16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&FLAG_DATA_DESCRIPTOR.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&uncomp.to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&((UNIX_FILE | 0o644) << 16).to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name);
        };
        let elf = make_elf(62, 0);
        let mut c = Crc32::new();
        c.update(&elf);
        append_raw(b"clangd_20.1.8/bin/clangd", METHOD_STORE, &elf, c.finalize(), elf.len() as u32);
        let mut c = Crc32::new();
        c.update(b"LLVM");
        append_raw(b"clangd_20.1.8/LICENSE.TXT", METHOD_STORE, b"LLVM", c.finalize(), 4);
        append_raw(entry_name, METHOD_DEFLATE, &bomb_deflated, 0, 16);
        let cd_offset = bomb_zip.len() as u32;
        let cd_size = cd.len() as u32;
        bomb_zip.extend_from_slice(&cd);
        bomb_zip.extend_from_slice(&EOCD_SIG);
        bomb_zip.extend_from_slice(&0u32.to_le_bytes());
        bomb_zip.extend_from_slice(&3u16.to_le_bytes());
        bomb_zip.extend_from_slice(&3u16.to_le_bytes());
        bomb_zip.extend_from_slice(&cd_size.to_le_bytes());
        bomb_zip.extend_from_slice(&cd_offset.to_le_bytes());
        bomb_zip.extend_from_slice(&0u16.to_le_bytes());

        let err = import_clangd_reader(&mut Cursor::new(&bomb_zip), &dest, None).unwrap_err();
        assert!(err.contains("256 MiB"), "unexpected error: {err}");
        assert!(!dest.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_bad_crc32() {
        let root = temp_root("crc");
        let dest = root.join("out");
        let mut bad = SyntheticEntry::deflate(
            "clangd_20.1.8/lib/clang/20/include/stdint.h",
            b"#pragma once\n".to_vec(),
        );
        bad.override_crc = Some(0xDEAD_BEEF);
        let zip = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
            SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
            bad,
        ]);
        let err = import_clangd_reader(&mut Cursor::new(&zip), &dest, None).unwrap_err();
        assert!(
            err.contains("校验失败") && err.contains("重新下载"),
            "unexpected error: {err}"
        );
        assert!(!err.contains("0x"), "should not expose raw hex CRC: {err}");
        assert!(!dest.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_wrong_elf_arch_and_non_elf() {
        let root = temp_root("elf");
        let dest = root.join("out");
        for bin in [make_elf(40, 0), make_elf(3, 0), b"#!/bin/sh\necho hi\n".to_vec()] {
            let zip = build_zip(&[
                SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", bin),
                SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
                SyntheticEntry::store(
                    "clangd_20.1.8/lib/clang/20/include/stdint.h",
                    b"int x;\n".to_vec(),
                ),
            ]);
            assert!(import_clangd_reader(&mut Cursor::new(&zip), &dest, None).is_err());
        }
        assert!(!dest.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_zip64_extra_and_encrypted_entries() {
        let root = temp_root("zip64enc");
        let dest = root.join("out");
        let mut z64 = SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec());
        z64.extra = vec![0x01, 0x00, 0x00, 0x00]; // ZIP64 extra field tag
        let zip_z64 = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
            z64,
            SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/a.h", b"a".to_vec()),
        ]);
        let err = import_clangd_reader(&mut Cursor::new(&zip_z64), &dest, None).unwrap_err();
        assert!(err.contains("ZIP64"), "unexpected error: {err}");

        let mut enc = SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec());
        enc.flags = FLAG_ENCRYPTED;
        let zip_enc = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
            enc,
            SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/a.h", b"a".to_vec()),
        ]);
        let err = import_clangd_reader(&mut Cursor::new(&zip_enc), &dest, None).unwrap_err();
        assert!(err.contains("加密"), "unexpected error: {err}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_case_insensitive_duplicates_and_supports_file_api_with_override() {
        let root = temp_root("dupfile");
        let dest = root.join("tools").join("clangd-linux-x86_64");
        let dup_zip = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
            SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
            SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/Foo.h", b"a".to_vec()),
            SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/foo.h", b"b".to_vec()),
        ]);
        let err = import_clangd_reader(&mut Cursor::new(&dup_zip), &dest, None).unwrap_err();
        assert!(err.contains("重复路径"), "unexpected error: {err}");

        let flat_zip = build_zip(&[
            SyntheticEntry::deflate("bin/clangd", make_elf(62, 0)),
            SyntheticEntry::store("LICENSE.TXT", b"LLVM".to_vec()),
            SyntheticEntry::store("lib/clang/20/include/stdint.h", b"h".to_vec()),
        ]);
        let zip_path = root.join("clangd-flat.zip");
        fs::write(&zip_path, &flat_zip).unwrap();
        assert!(import_clangd_zip(&zip_path, &dest, None).is_err());
        let info = import_clangd_zip(&zip_path, &dest, Some("20.1.8")).unwrap();
        assert_eq!(info.version, "20.1.8");
        assert_eq!(info.arch, "x86_64");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_too_many_entries_in_eocd() {
        let mut eocd = Vec::new();
        eocd.extend_from_slice(&EOCD_SIG);
        eocd.extend_from_slice(&0u16.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());
        eocd.extend_from_slice(&((MAX_ENTRIES + 1) as u16).to_le_bytes());
        eocd.extend_from_slice(&((MAX_ENTRIES + 1) as u16).to_le_bytes());
        eocd.extend_from_slice(&0u32.to_le_bytes());
        eocd.extend_from_slice(&0u32.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());

        let err = find_eocd(&mut Cursor::new(&eocd)).unwrap_err();
        assert!(err.contains("上限"), "unexpected error: {err}");
    }

    #[test]
    fn cleans_stale_import_staging_and_backup_dirs() {
        let root = temp_root("stale-clean");
        let tools_dir = root.join("tools");
        let dest = tools_dir.join("clangd-linux-x86_64");
        let stale_staging = tools_dir.join(".clangd-import-staging-99999-1");
        let stale_backup = tools_dir.join(".clangd-import-backup-99999-2");
        let unrelated = tools_dir.join(".other-dir");
        fs::create_dir_all(&stale_staging).unwrap();
        fs::create_dir_all(&stale_backup).unwrap();
        fs::create_dir_all(&unrelated).unwrap();
        fs::write(stale_staging.join("leftover"), b"x").unwrap();

        let (parent, staging) = prepare_staging_dir(&dest).unwrap();
        assert_eq!(parent, tools_dir);
        assert!(staging.exists());
        assert!(!stale_staging.exists());
        assert!(!stale_backup.exists());
        assert!(unrelated.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn error_messages_omit_raw_internal_details() {
        let err = find_eocd(&mut Cursor::new(&[0u8; 32])).unwrap_err();
        assert!(!err.contains("EOCD"), "should not leak EOCD: {err}");
        assert!(err.contains("重新下载"), "expected guidance: {err}");

        let err = detect_elf_arch(&make_elf(40, 0)).unwrap_err();
        assert!(
            !err.contains("e_machine"),
            "should not leak e_machine: {err}"
        );
        assert!(err.contains("x86_64") && err.contains("aarch64"), "{err}");
    }
}
