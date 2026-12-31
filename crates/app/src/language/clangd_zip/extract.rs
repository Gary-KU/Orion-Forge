//! Streaming CRC-32 / SHA-256 verification and bounded ZIP entry extraction.

use super::{
    layout::detect_elf_arch,
    zip_format::{MAX_FILE_BYTES, METHOD_DEFLATE, METHOD_STORE, ZipEntry},
};
use flate2::read::DeflateDecoder;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};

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

pub(super) struct Crc32(u32);

impl Crc32 {
    pub(super) fn new() -> Self {
        Self(!0)
    }

    pub(super) fn update(&mut self, bytes: &[u8]) {
        let mut crc = self.0;
        for &b in bytes {
            crc = CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
        }
        self.0 = crc;
    }

    pub(super) fn finalize(self) -> u32 {
        !self.0
    }
}

pub(super) fn extract_entry_bytes<R: Read + Seek>(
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
