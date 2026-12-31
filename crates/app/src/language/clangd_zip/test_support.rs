//! Synthetic ZIP / ELF builders and temporary directory helpers for `clangd_zip` tests.

use super::{
    extract::Crc32,
    staging::STAGING_SEQ,
    zip_format::{CD_SIG, EOCD_SIG, LFH_SIG, METHOD_DEFLATE, METHOD_STORE, UNIX_DIR, UNIX_FILE},
};
use flate2::{Compression, write::DeflateEncoder};
use std::{fs, io::Write, path::PathBuf, sync::atomic::Ordering};

pub(super) struct SyntheticEntry {
    name: String,
    data: Vec<u8>,
    method: u16,
    pub(super) flags: u16,
    pub(super) external_attr: u32,
    pub(super) override_crc: Option<u32>,
    pub(super) override_uncomp: Option<u32>,
    pub(super) extra: Vec<u8>,
}

impl SyntheticEntry {
    pub(super) fn store(name: &str, data: Vec<u8>) -> Self {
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

    pub(super) fn deflate(name: &str, data: Vec<u8>) -> Self {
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

    pub(super) fn dir(name: &str) -> Self {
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

pub(super) fn make_elf(machine: u16, extra_len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; 64 + extra_len];
    buf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    buf[7] = 3; // ELFOSABI_LINUX
    buf[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
    buf[18..20].copy_from_slice(&machine.to_le_bytes());
    buf
}

pub(super) fn build_zip(entries: &[SyntheticEntry]) -> Vec<u8> {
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

pub(super) fn temp_root(tag: &str) -> PathBuf {
    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ft-clangd-zip-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}
