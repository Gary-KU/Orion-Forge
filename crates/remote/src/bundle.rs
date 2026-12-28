//! A small, positive-list format. The wire payload is exactly the concatenated
//! file bytes in manifest order. There is no remote tar extraction or path
//! supplied by an installer script, a shell expansion or a remote file list.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub const MANAGED: &str = ".local/share/forgeterm/tools";
pub const MARKER: &str = ".ft-managed-v1";
pub const MAX_MANIFEST: usize = 1024 * 1024;
pub const MAX_BYTES: u64 = 512 * 1024 * 1024;
const BAD: &str = "工具清单、架构、许可证或文件范围无效";
const DAMAGED: &str = "工具文件大小或 SHA-256 不匹配";
const UNSAFE: &str = "工具路径不安全，请使用普通文件和目录，不可含链接";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub entry: String,
    pub sha256: String,
    pub files: Vec<Member>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

pub fn supported(tool: &str) -> bool {
    matches!(tool, "clangd" | "ctags" | "jdtls")
}

pub fn version_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.as_bytes()[0].is_ascii_digit()
        && !v.contains("..")
        && !v.ends_with('.')
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
}
fn part(s: &str) -> bool {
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
fn hash_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_MANIFEST {
            return Err(BAD.into());
        }
        let m: Self = serde_json::from_slice(bytes).map_err(|_| BAD)?;
        m.validate()?;
        Ok(m)
    }
    pub fn validate(&self) -> Result<u64, String> {
        if !version_ok(&self.version)
            || !matches!(self.arch.as_str(), "x86_64" | "aarch64")
            || !hash_ok(&self.sha256)
            || self.files.len() > 4096
        {
            return Err(BAD.into());
        }
        // Old metadata-only descriptors are still readable, never installable.
        let java = self.name == "jdtls";
        if java && self.entry == "bin/jdtls" && self.files.is_empty() {
            return Ok(0);
        }
        if self.entry
            != if java {
                java::ENTRY.into()
            } else {
                format!("bin/{}", self.name)
            }
        {
            return Err(BAD.into());
        }
        let license = match self.name.as_str() {
            "clangd" => "LICENSE.TXT",
            "ctags" => "COPYING",
            "jdtls" => "jdtls/LICENSE",
            _ => return Err(BAD.into()),
        };
        let mut paths = HashSet::new();
        let mut total = 0u64;
        let mut entry = false;
        let mut notice = false;
        let mut header = false;
        for f in &self.files {
            if !hash_ok(&f.sha256)
                || f.path.len() > 300
                || f.path.split('/').count() > 12
                || !f.path.split('/').all(part)
                || !paths.insert(f.path.to_ascii_lowercase())
            {
                return Err(BAD.into());
            }
            total = total
                .checked_add(f.size)
                .filter(|v| *v <= MAX_BYTES)
                .ok_or(BAD)?;
            if java {
                java::validate_member(f)?;
            } else if f.path == self.entry {
                entry = f.size >= 64 && f.sha256.eq_ignore_ascii_case(&self.sha256);
            } else if f.path == license {
                notice = f.size > 0;
            } else if self.name == "ctags" && f.path == "SOURCES.tar" && f.size > 0 {
                // Corresponding source and distribution patches. Never
                // unpack or execute this file on either side of FTI1.
            } else if self.name == "clangd" {
                let (major, leaf) = f
                    .path
                    .strip_prefix("lib/clang/")
                    .and_then(|s| s.split_once("/include/"))
                    .ok_or(BAD)?;
                if major.len() > 3
                    || major.is_empty()
                    || !major.bytes().all(|b| b.is_ascii_digit())
                    || major != self.version.split('.').next().unwrap_or_default()
                {
                    return Err(BAD.into());
                }
                header |= leaf.ends_with(".h") && f.size > 0;
            } else {
                return Err(BAD.into());
            }
        }
        if java {
            java::validate_kit(self)?;
        } else if !entry || !notice || (self.name == "clangd" && !header) {
            return Err(BAD.into());
        }
        Ok(total)
    }
    pub fn require(&self, tool: &str, arch: &str) -> Result<u64, String> {
        if !supported(tool) || tool != self.name || arch != self.arch || self.files.is_empty() {
            return Err("工具名或远端 Linux 架构与离线包不匹配".into());
        }
        self.validate()
    }
    pub fn executable(&self, path: &str) -> bool {
        path == self.entry
            || (self.name == "jdtls" && matches!(path, "jdk/bin/javac" | "jdk/lib/jspawnhelper"))
    }
}

fn verify_elf(header: &[u8], arch: &str) -> Result<(), String> {
    let machine = match arch {
        "x86_64" => 62u16,
        "aarch64" => 183,
        _ => return Err(BAD.into()),
    };
    if header.len() < 64
        || !header.starts_with(b"\x7fELF\x02\x01\x01")
        || !matches!(header[7], 0 | 3)
        || !matches!(u16::from_le_bytes([header[16], header[17]]), 2 | 3)
        || header[18..20] != machine.to_le_bytes()
    {
        return Err("执行格式错误，需使用与服务器架构一致的 Linux ELF64".into());
    }
    Ok(())
}

impl Member {
    /// Read exactly one declared member. The caller checks trailing data at
    /// file boundaries (desktop) or the end of the entire stream (agent).
    pub fn copy_checked(
        &self,
        r: &mut impl Read,
        w: &mut impl Write,
        m: &Manifest,
    ) -> Result<(), String> {
        let mut buffer = [0u8; 32 * 1024];
        let mut left = self.size;
        let mut hash = Sha256::new();
        while left > 0 {
            let n = left.min(buffer.len() as u64) as usize;
            r.read_exact(&mut buffer[..n]).map_err(|_| DAMAGED)?;
            if left == self.size {
                if m.executable(&self.path) || m.name == "jdtls" && self.path.ends_with(".so") {
                    verify_elf(&buffer[..n], &m.arch)?;
                }
                if m.name == "jdtls" {
                    java::check_header(&self.path, &buffer[..n], &m.arch)?;
                }
            }
            hash.update(&buffer[..n]);
            w.write_all(&buffer[..n])
                .map_err(|_| "无法写入工具暂存文件，请检查磁盘空间")?;
            left -= n as u64;
        }
        if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&self.sha256) {
            return Err(DAMAGED.into());
        }
        Ok(())
    }
}

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}
fn ordinary_dir(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(UNSAFE.into());
    }
    for path in dir.ancestors() {
        let meta = path.symlink_metadata().map_err(|_| UNSAFE)?;
        if !plain(&meta) || !meta.is_dir() {
            return Err(UNSAFE.into());
        }
    }
    Ok(())
}

fn open_regular(path: &Path) -> Result<File, String> {
    let meta = path.symlink_metadata().map_err(|_| UNSAFE)?;
    if !plain(&meta) || !meta.is_file() {
        return Err(UNSAFE.into());
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000).share_mode(1); // OPEN_REPARSE_POINT, SHARE_READ
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
        );
    }
    let file = options.open(path).map_err(|_| UNSAFE)?;
    let current = file.metadata().map_err(|_| UNSAFE)?;
    if !plain(&current) || !current.is_file() {
        return Err(UNSAFE.into());
    }
    Ok(file)
}

fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(MAX_MANIFEST as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    Manifest::parse(&bytes)
}

/// Immutable manifest snapshot captured before displaying the consent dialog.
#[derive(Clone, Debug)]
pub struct Bundle {
    pub name: String,
    pub version: String,
    pub arch: String,
    root: PathBuf,
    data: Manifest,
    bytes: u64,
}
impl Bundle {
    pub fn find(
        config: &Path,
        exe_dir: &Path,
        tool: &str,
        arch: &str,
    ) -> Result<Option<Self>, String> {
        if !supported(tool) || !matches!(arch, "x86_64" | "aarch64") {
            return Err(BAD.into());
        }
        for base in [config, exe_dir] {
            let root = base.join("tools").join(format!("{tool}-linux-{arch}"));
            match root.symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return Err(UNSAFE.into()),
                _ => {}
            }
            ordinary_dir(&root)?;
            let data = read_manifest(&root.join("manifest.json"))?;
            let bytes = data.require(tool, arch)?;
            return Ok(Some(Self {
                name: data.name.clone(),
                version: data.version.clone(),
                arch: data.arch.clone(),
                root,
                data,
                bytes,
            }));
        }
        Ok(None)
    }
    pub fn sha256(&self) -> &str {
        &self.data.sha256
    }
    /// Expected payload length from the validated manifest shown for consent.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn snapshot(&self, writer: &mut impl Write) -> Result<Manifest, String> {
        self.data.require(&self.name, &self.arch)?;
        ordinary_dir(&self.root)?;
        if self.version != self.data.version
            || self.data != read_manifest(&self.root.join("manifest.json"))?
        {
            return Err("确认后工具清单已改变，请重新检查".into());
        }
        for f in &self.data.files {
            let path = self.root.join(&f.path);
            ordinary_dir(path.parent().ok_or(UNSAFE)?)?;
            let mut src = open_regular(&path)?;
            f.copy_checked(&mut src, writer, &self.data)?;
            if src.read(&mut [0]).map_err(|_| DAMAGED)? != 0 {
                return Err(DAMAGED.into());
            }
        }
        Ok(self.data.clone())
    }
}

pub mod compress;
mod java;
pub use java::{JavaLauncher, java_launcher};
mod managed;
pub use managed::managed;
#[cfg(test)]
mod tests;
