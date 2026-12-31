//! Path safety, clangd bundle layout whitelist, version detection, and ELF64 arch checks.

use super::zip_format::ZipEntry;
use forge_remote::bundle::version_ok;

const MAX_PATH_LEN: usize = 300;
const MAX_PATH_DEPTH: usize = 12;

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

pub(super) fn validate_raw_zip_path(raw: &str) -> Result<bool, String> {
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

pub(super) fn detect_single_prefix(entries: &[ZipEntry]) -> Option<String> {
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

pub(super) fn version_from_prefix(prefix: &str) -> Result<String, String> {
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

pub(super) fn validate_member_rel_path(rel: &str, expected_major: &str) -> Result<(), String> {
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

pub(super) fn validate_dir_rel_path(rel: &str, expected_major: &str) -> Result<(), String> {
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

pub(super) fn detect_elf_arch(header: &[u8]) -> Result<&'static str, String> {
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
