//! Follow the file name, not an inode. Editors and Git commonly replace the
//! entire file. Re-reading a small bounded document also handles equal mtimes.
use super::{FILE, Layer};
use crate::{backdrop, layout};
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    time::Duration,
};

const LIMIT: usize = 16 * 1024;
const UNSAFE: &str = "仅支持本机普通文件，不能使用链接";
const UNREADABLE: &str = "读取失败，请检查权限";
const TOO_LARGE: &str = "配置超过 16 KiB";
const INTERVAL: Duration = Duration::from_millis(800);
const SETTLE: Duration = Duration::from_millis(160);

pub(super) fn path() -> Result<PathBuf, String> {
    let path = match std::env::var_os("FORGETERM_CONFIG_FILE") {
        Some(file) => PathBuf::from(file),
        None => layout::config_directory()?.join(FILE),
    };
    let path = PathBuf::from(layout::ordinary(&path)?);
    if path.file_name() != Some(FILE.as_ref()) {
        return Err("FORGETERM_CONFIG_FILE 须指向 forgeterm.toml".into());
    }
    layout::check_config_path(path.parent().ok_or(UNSAFE)?)?;
    backdrop::local(&path).map_err(|_| UNSAFE)?;
    Ok(path)
}

pub(super) type Sample = Result<Option<Vec<u8>>, &'static str>;

pub(super) fn read(path: &Path) -> Sample {
    layout::inspect(path, true, true).map_err(|_| UNSAFE)?;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNREADABLE),
    };
    if !meta.is_file() {
        return Err(UNSAFE);
    }
    if meta.len() > LIMIT as u64 {
        return Err(TOO_LARGE);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    // Close the leaf replacement race after the ancestor checks. Nonblocking
    // open also prevents a substituted FIFO from hanging the worker.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNREADABLE),
    };
    let actual = file.metadata().map_err(|_| UNREADABLE)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if actual.file_attributes() & 0x400 != 0 {
            return Err(UNSAFE);
        }
    }
    if !actual.is_file() {
        return Err(UNSAFE);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNREADABLE)?;
    if bytes.len() > LIMIT {
        return Err(TOO_LARGE);
    }
    Ok(Some(bytes))
}

pub(super) fn decode(sample: &Sample) -> Result<Layer, String> {
    match sample {
        Ok(Some(bytes)) => Layer::parse(bytes),
        Ok(None) => Ok(Layer::default()),
        Err(reason) => Err((*reason).into()),
    }
}

pub(super) async fn run(
    path: PathBuf,
    mut last: Sample,
    tx: async_channel::Sender<Result<Layer, String>>,
) {
    loop {
        gpui::Timer::after(INTERVAL).await;
        let current = read(&path);
        if last == current {
            continue;
        }
        gpui::Timer::after(SETTLE).await;
        if current != read(&path) {
            continue;
        }
        last = current;
        if tx.force_send(decode(&last)).is_err() {
            break;
        }
    }
}
