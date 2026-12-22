//! One private local file per download. Only a successful, complete attempt
//! may publish it. SFTP v3 has no portable immutable object ID or prefix hash.
use super::{
    super::{Staging, publish_download, validate_local},
    ATTRS, BAD, Channel, DATA, FSTAT, OPEN, READ, Result,
    channel::WINDOW_BYTES,
    packet::Attrs,
    parent, read_retry, subsystem, validate,
};
#[cfg(test)]
use std::process::Command;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    path::Path,
    time::{Duration, Instant},
};

const CHANGED: &str = "远端文件已变化，下载停止，未发布";
const DISK: &str = "本地临时文件读写失败，未发布";

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DownloadReport {
    pub bytes: u64,
    /// Bytes kept in the staging file and compared against the new handle.
    /// These bytes were read again over the wire.
    pub verified_prefix: u64,
    pub reconnected: bool,
}

pub fn download(destination: &str, remote: &str, local: &Path) -> std::result::Result<(), String> {
    download_with_report(destination, remote, local).map(|_| ())
}

pub fn download_with_report(
    destination: &str,
    remote: &str,
    local: &Path,
) -> std::result::Result<DownloadReport, String> {
    fetch_with(
        |deadline| Channel::connect_destination(destination, || subsystem(destination), deadline),
        remote,
        local,
        |_, _| {},
    )
}

#[derive(Clone, Copy, PartialEq)]
struct Version {
    bytes: u64,
    modified: Option<u32>,
}

fn version(attrs: Attrs) -> Result<Version> {
    if !attrs.regular() {
        return Err("下载仅支持普通文件，不跟随软链接".into());
    }
    Ok(Version {
        bytes: attrs.size.ok_or("服务器未提供文件大小")?,
        modified: attrs.modified,
    })
}

fn stat(wire: &mut Channel, handle: &[u8]) -> Result<Version> {
    let mut reply = wire.request(FSTAT, handle.to_vec(), ATTRS)?.ok_or(BAD)?;
    let attrs = reply.attrs()?;
    reply.end()?;
    version(attrs)
}

fn check_parent(local: &Path) -> std::result::Result<&Path, String> {
    validate_local(local)?;
    let parent = local.parent().ok_or("请选择本地文件的保存目录")?;
    if local
        .components()
        .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err("保存路径不可含上级目录".into());
    }
    for dir in parent.ancestors() {
        let m = dir.symlink_metadata().map_err(|_| "无法确认本地保存目录")?;
        if !m.is_dir() {
            return Err("保存路径不可包含软链接".into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return Err("保存路径不可包含重解析点".into());
            }
        }
    }
    match local.symlink_metadata() {
        Ok(_) => Err("本地目标已存在，未覆盖".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(parent),
        Err(_) => Err("无法检查本地保存路径".into()),
    }
}

#[cfg(test)]
pub(super) fn fetch(
    mut connect: impl FnMut() -> Result<Command>,
    path: &str,
    local: &Path,
    checkpoint: impl FnMut(&mut Channel, u64),
) -> std::result::Result<DownloadReport, String> {
    fetch_with(
        |deadline| Channel::connect(connect()?, deadline),
        path,
        local,
        checkpoint,
    )
}

fn fetch_with(
    mut open_channel: impl FnMut(Instant) -> Result<Channel>,
    path: &str,
    local: &Path,
    mut checkpoint: impl FnMut(&mut Channel, u64),
) -> std::result::Result<DownloadReport, String> {
    validate(path, false)?;
    let stage = Staging::under(check_parent(local)?)?;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true).read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(stage.0.join("payload")).map_err(|_| DISK)?;
    let mut initial = None;
    let mut attempted = false;
    let report = read_retry(|| {
        let reconnected = std::mem::replace(&mut attempted, true);
        let deadline = Instant::now() + Duration::from_secs(300);
        let mut wire = open_channel(deadline)?;
        wire.check_directories(parent(path))?;
        let expected = version(wire.lstat(path)?)?;
        if initial.get_or_insert(expected) != &expected {
            return Err(CHANGED.into());
        }
        let handle = wire.handle(OPEN, path)?;
        if stat(&mut wire, &handle)? != expected {
            return Err(CHANGED.into());
        }
        let prefix = file.metadata().map_err(|_| DISK)?.len();
        if prefix > expected.bytes {
            return Err(DISK.into());
        }
        file.rewind().map_err(|_| DISK)?;
        let mut block = vec![0; expected.bytes.min(WINDOW_BYTES as u64) as usize];
        let mut saved = vec![0; prefix.min(WINDOW_BYTES as u64) as usize];
        let mut offset = 0;
        while offset < expected.bytes {
            let verifying = offset < prefix;
            let end = if verifying { prefix } else { expected.bytes };
            let len = (end - offset).min(WINDOW_BYTES as u64) as usize;
            wire.read_window(&handle, offset, &mut block[..len])?;
            if verifying {
                verify(&mut file, &mut saved[..len], &block[..len])?;
            } else {
                file.write_all(&block[..len]).map_err(|_| DISK)?;
            }
            offset += len as u64;
            checkpoint(&mut wire, offset);
        }
        // Do not silently truncate a growing file, including an initially empty one.
        let mut probe = handle.clone();
        probe.extend_from_slice(&expected.bytes.to_be_bytes());
        probe.extend_from_slice(&1u32.to_be_bytes());
        if wire.request(READ, probe, DATA)?.is_some()
            || stat(&mut wire, &handle)? != expected
            || version(wire.lstat(path)?)? != expected
        {
            return Err(CHANGED.into());
        }
        wire.close_handle(handle)?;
        Ok(DownloadReport {
            bytes: offset,
            verified_prefix: prefix,
            reconnected,
        })
    })?;
    if file.metadata().map_err(|_| DISK)?.len() != report.bytes {
        return Err(DISK.into());
    }
    drop(file);
    check_parent(local)?;
    publish_download(&stage, local)?;
    Ok(report)
}

fn verify(file: &mut File, saved: &mut [u8], remote: &[u8]) -> Result<()> {
    file.read_exact(saved).map_err(|_| DISK)?;
    if saved != remote {
        return Err(CHANGED.into());
    }
    Ok(())
}

#[cfg(all(test, windows))]
pub(in crate::browser) fn fixture(
    server: &Path,
    root: &Path,
    output: &Path,
) -> std::result::Result<DownloadReport, String> {
    fetch(
        || {
            let mut cmd = Command::new(server);
            cmd.current_dir(root);
            Ok(cmd)
        },
        "./payload",
        output,
        |_, _| {},
    )
}
