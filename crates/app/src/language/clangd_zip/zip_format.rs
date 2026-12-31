//! Pure-Rust ZIP container parsing and structural validation for clangd bundles.

use super::layout::validate_raw_zip_path;
use std::{
    collections::HashSet,
    io::{Read, Seek, SeekFrom},
};

pub(super) const EOCD_SIG: [u8; 4] = *b"PK\x05\x06";
const ZIP64_EOCD_LOC_SIG: [u8; 4] = *b"PK\x06\x07";
pub(super) const CD_SIG: [u8; 4] = *b"PK\x01\x02";
pub(super) const LFH_SIG: [u8; 4] = *b"PK\x03\x04";

const EOCD_MIN_LEN: usize = 22;
const EOCD_LOC_LEN: usize = 20;
const CD_HEADER_LEN: usize = 46;
const LFH_HEADER_LEN: usize = 30;
const MAX_COMMENT_LEN: usize = 65_535;
const MAX_CD_BYTES: u64 = 16 * 1024 * 1024;

pub(super) const MAX_ENTRIES: usize = 4096;
pub(super) const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

pub(super) const METHOD_STORE: u16 = 0;
pub(super) const METHOD_DEFLATE: u16 = 8;

pub(super) const FLAG_ENCRYPTED: u16 = 0x0001;
pub(super) const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
const FLAG_STRONG_ENCRYPTED: u16 = 0x0040;
const FLAG_MASKED_LOCAL_HEADER: u16 = 0x2000;

const UNIX_MODE_MASK: u32 = 0o170000;
pub(super) const UNIX_DIR: u32 = 0o040000;
pub(super) const UNIX_FILE: u32 = 0o100000;
pub(super) const UNIX_SYMLINK: u32 = 0o120000;

const EXTRA_ZIP64: u16 = 0x0001;

#[derive(Debug)]
pub(super) struct ZipEntry {
    pub(super) raw_name: String,
    pub(super) is_dir: bool,
    flags: u16,
    pub(super) method: u16,
    pub(super) crc32: u32,
    pub(super) comp_size: u64,
    pub(super) uncomp_size: u64,
    local_header_offset: u64,
}

#[derive(Debug)]
pub(super) struct Eocd {
    total_entries: usize,
    cd_size: u64,
    pub(super) cd_offset: u64,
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

pub(super) fn find_eocd<R: Read + Seek>(reader: &mut R) -> Result<Eocd, String> {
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

pub(super) fn parse_central_directory<R: Read + Seek>(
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

pub(super) fn read_local_data_offset<R: Read + Seek>(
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

pub(super) fn ensure_no_overlaps(ranges: &mut [(u64, u64)]) -> Result<(), String> {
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
