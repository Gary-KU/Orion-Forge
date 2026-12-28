//! Anonymous release checks and explicit, bounded installer downloads.
//! Blocking API: the caller owns scheduling, consent and progress display.
//! A matching GitHub digest is sufficient to download, never to run code.
use crate::layout;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
#[cfg(windows)]
pub(crate) mod github;
mod network;
#[cfg(test)]
mod tests;

pub(crate) const RELEASES: &str = "https://github.com/Gary-KU/Orion-Forge/releases";
const META_LIMIT: usize = 1024 * 1024;
const INSTALL_LIMIT: u64 = 128 * 1024 * 1024;
const INVALID: &str = "GitHub 发布信息无效，无法确认更新";
const BAD_SIZE: &str = "安装包大小超限或与发布记录不符";
const BAD_HASH: &str = "SHA-256 与 GitHub 发布记录不符，已停止更新";
const BAD_FILE: &str = "安装包路径、文件类型或名称不安全";
const NO_KEY: &str = "此版本尚未内置受信任的发布公钥，无法启动安装器。请核对官方发布页";
const BAD_SIGNATURE: &str = "安装包发布签名缺失或无效，已禁止启动";
// Compile-time only. No server, config file or runtime environment can
// provision or replace the publisher identity of an installed binary.
const TRUSTED_ED25519: Option<&str> = option_env!("FORGETERM_RELEASE_PUBLIC_KEY");

fn parse_hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut bytes = [0; 32];
    for (i, v) in bytes.iter_mut().enumerate() {
        let digits = &hex[2 * i..2 * i + 2];
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        *v = u8::from_str_radix(digits, 16).ok()?;
    }
    Some(bytes)
}

fn anchor(raw: Option<&str>) -> Result<[u8; 32], String> {
    raw.and_then(parse_hex)
        .filter(|k| *k != [0; 32])
        .ok_or_else(|| NO_KEY.into())
}

#[derive(Deserialize)]
struct Metadata {
    html_url: String,
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Clone, Debug)]
struct Artifact {
    url: String,
    size: u64,
    hash: [u8; 32],
}

fn stable(version: &str) -> Result<Version, String> {
    let parsed = Version::parse(version).map_err(|_| INVALID)?;
    if !parsed.pre.is_empty() || !parsed.build.is_empty() || parsed.to_string() != version {
        return Err(INVALID.into());
    }
    Ok(parsed)
}

fn artifact(meta: &Metadata, name: &str) -> Result<Artifact, &'static str> {
    let mut assets = meta
        .assets
        .iter()
        .filter(|a| a.name.eq_ignore_ascii_case(name));
    let asset = assets.next().ok_or("该版本没有 Windows x64 安装包")?;
    let url = format!("{RELEASES}/download/{}/{name}", meta.tag_name);
    if assets.next().is_some()
        || asset.name != name
        || asset.state != "uploaded"
        || asset.browser_download_url != url
    {
        return Err("安装包名称、上传状态或发布地址不符合要求");
    }
    if !(1..=INSTALL_LIMIT).contains(&asset.size) {
        return Err(BAD_SIZE);
    }
    let hash = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .and_then(parse_hex)
        .ok_or("GitHub 未提供有效的 SHA-256，已禁用直接下载")?;
    Ok(Artifact {
        url,
        size: asset.size,
        hash,
    })
}

#[derive(Clone, Debug)]
pub(crate) struct Release {
    pub version: String,
    pub size: u64,
    tag: String,
    installer: Result<Artifact, &'static str>,
    signature: Option<Artifact>,
}

impl Release {
    pub(crate) fn tag(&self) -> &str {
        &self.tag
    }
    pub(crate) fn installer_name(&self) -> String {
        installer_name(self.tag().strip_prefix('v').unwrap_or(self.tag()))
    }
    pub(crate) fn available(&self) -> bool {
        self.reason().is_none()
    }
    pub(crate) fn reason(&self) -> Option<&'static str> {
        match &self.installer {
            Err(message) => Some(*message),
            Ok(_) if !cfg!(all(windows, target_arch = "x86_64")) => {
                Some("当前仅提供 Windows x64 安装包")
            }
            Ok(_) => None,
        }
    }
    fn package(&self) -> Result<&Artifact, String> {
        let asset = self.installer.as_ref().map_err(|e| e.to_string())?;
        if self.size != asset.size
            || self.version != self.tag().strip_prefix('v').unwrap_or(self.tag())
        {
            return Err(INVALID.into());
        }
        Ok(asset)
    }
}

fn installer_name(version: &str) -> String {
    format!("ForgeTerm-Setup-{version}-x64.exe")
}

/// Accept raw REST output only. No network access, shell expansion or use of
/// server-supplied filenames. Only a valid comparable release can yield None.
pub(crate) fn parse_release(bytes: &[u8]) -> Result<Option<Release>, String> {
    if bytes.len() > META_LIMIT {
        return Err(INVALID.into());
    }
    let meta: Metadata = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if meta.draft
        || meta.prerelease
        || meta.tag_name.len() > 64
        || meta.html_url != format!("{RELEASES}/tag/{}", meta.tag_name)
    {
        return Err(INVALID.into());
    }
    let version = stable(meta.tag_name.strip_prefix('v').unwrap_or(&meta.tag_name))?;
    if version <= stable(env!("CARGO_PKG_VERSION"))? {
        return Ok(None);
    }
    let version = version.to_string();
    let name = installer_name(&version);
    let installer = artifact(&meta, &name);
    let signature = artifact(&meta, &format!("{name}.sig"))
        .ok()
        .filter(|a| a.size == 64);
    Ok(Some(Release {
        size: installer.as_ref().map_or(0, |a| a.size),
        version,
        tag: meta.tag_name,
        installer,
        signature,
    }))
}

pub(crate) fn check() -> Result<Option<Release>, String> {
    let mut data = Vec::new();
    network::fetch(network::API, META_LIMIT as u64, |chunk| {
        data.extend_from_slice(chunk);
        Ok(())
    })?;
    parse_release(&data)
}

pub(crate) fn download(
    release: &Release,
    confirmed: bool,
    progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    if !confirmed {
        return Err("尚未确认下载".into());
    }
    if let Some(reason) = release.reason() {
        return Err(reason.into());
    }
    let asset = release.package()?;
    let config = layout::config_directory()?;
    let dir = config.join("updates");
    {
        let _guard = layout::lock(&config, true)?;
        layout::inspect(&dir, false, true)?;
        fs::create_dir_all(&dir).map_err(|_| BAD_FILE)?;
        layout::check_directory(&dir)?;
    }
    receive(release, &dir, progress, |sink| {
        network::fetch(&asset.url, asset.size, sink)
    })
}

type Sink<'a> = dyn FnMut(&[u8]) -> Result<(), String> + 'a;
fn receive(
    release: &Release,
    dir: &Path,
    mut progress: impl FnMut(u64, u64),
    fetch: impl FnOnce(&mut Sink<'_>) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let asset = release.package()?;
    layout::check_directory(dir)?;
    let target = dir.join(release.installer_name());
    if target.try_exists().map_err(|_| BAD_FILE)? {
        return Err(format!(
            "同名安装包已存在，请先检查或清理该文件（未覆盖）：{}",
            target.display()
        ));
    }
    let mut staged = tempfile::Builder::new()
        .prefix(".ft-update-")
        .suffix(".part")
        .tempfile_in(dir)
        .map_err(|_| "无法创建更新暂存文件")?;
    let mut hash = Sha256::new();
    let mut written = 0u64;
    let mut notified = 0;
    progress(0, asset.size);
    fetch(&mut |chunk| {
        written += chunk.len() as u64;
        if written > asset.size {
            return Err(BAD_SIZE.into());
        }
        staged
            .write_all(chunk)
            .map_err(|_| "安装包写入失败，请检查磁盘空间")?;
        hash.update(chunk);
        if written < asset.size && written - notified >= 256 * 1024 {
            progress(written, asset.size);
            notified = written;
        }
        Ok(())
    })?;
    if written != asset.size {
        return Err(BAD_SIZE.into());
    }
    if <[u8; 32]>::from(hash.finalize()) != asset.hash {
        return Err(BAD_HASH.into());
    }
    staged
        .as_file()
        .sync_all()
        .map_err(|_| "安装包同步到磁盘失败")?;
    layout::check_directory(dir)?;
    drop(staged.persist_noclobber(&target).map_err(|_| {
        format!(
            "无法保存安装包，未覆盖已存在的同名文件：{}",
            target.display()
        )
    })?);
    verify_download(release, &target)?;
    progress(written, asset.size);
    Ok(target)
}

/// Verify a downloaded file, including one obtained through a separately
/// authorized private-repository client. This is NOT a launch permit.
pub(crate) fn verify_download(release: &Release, path: &Path) -> Result<File, String> {
    let asset = release.package()?;
    if path.file_name().and_then(|n| n.to_str()) != Some(release.installer_name().as_str()) {
        return Err(BAD_FILE.into());
    }
    layout::check_existing(path)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|_| BAD_FILE)?;
    let meta = file.metadata().map_err(|_| BAD_FILE)?;
    if !meta.is_file() || meta.len() != asset.size {
        return Err(BAD_SIZE.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the borrowed handle and writable output live through the call.
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        if ok == 0
            || info.nNumberOfLinks != 1
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(BAD_FILE.into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(BAD_FILE.into());
        }
    }
    let mut hash = Sha256::new();
    let count =
        std::io::copy(&mut (&file).take(asset.size + 1), &mut hash).map_err(|_| BAD_FILE)?;
    if count != asset.size || <[u8; 32]>::from(hash.finalize()) != asset.hash {
        return Err(BAD_HASH.into());
    }
    Ok(file)
}

fn verify_signature(
    release: &Release,
    public_key: &[u8; 32],
    signature: &[u8],
) -> Result<(), String> {
    let asset = release.package()?;
    let mut statement = format!(
        "FTU1\nGary-KU/Orion-Forge\n{}\n{}\n{}\n",
        release.tag(),
        release.installer_name(),
        asset.size
    )
    .into_bytes();
    statement.extend_from_slice(&asset.hash);
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public_key)
        .verify(&statement, signature)
        .map_err(|_| BAD_SIGNATURE.into())
}

/// Call only after a separate install confirmation. Hold this file open until
/// the Windows child is created. This module never executes a downloaded file.
pub(crate) fn verified_for_launch(release: &Release, path: &Path) -> Result<File, String> {
    anchor(TRUSTED_ED25519)?;
    if let Some(reason) = release.reason() {
        return Err(reason.into());
    }
    let proof = release.signature.as_ref().ok_or(BAD_SIGNATURE)?;
    let mut signature = Vec::with_capacity(64);
    network::fetch(&proof.url, proof.size, |chunk| {
        signature.extend_from_slice(chunk);
        Ok(())
    })?;
    verify_bytes(release, path, &signature)
}

pub(super) fn verify_bytes(
    release: &Release,
    path: &Path,
    signature: &[u8],
) -> Result<File, String> {
    let key = anchor(TRUSTED_ED25519)?;
    if let Some(reason) = release.reason() {
        return Err(reason.into());
    }
    verify_package(release, path, signature, &key)
}

fn verify_package(
    release: &Release,
    path: &Path,
    signature: &[u8],
    key: &[u8; 32],
) -> Result<File, String> {
    let proof = release.signature.as_ref().ok_or(BAD_SIGNATURE)?;
    if signature.len() != 64 || <[u8; 32]>::from(Sha256::digest(signature)) != proof.hash {
        return Err(BAD_SIGNATURE.into());
    }
    verify_signature(release, key, signature)?;
    verify_download(release, path)
}
