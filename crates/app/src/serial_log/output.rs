//! No path ever comes from device text. Accept a user-selected new plain
//! text file on a local drive, with no symlink/junction components.
use super::*;
use std::{fs::OpenOptions, path::Path};

pub(crate) fn local_path(path: &Path) -> Result<&Path, String> {
    let path = Path::new(layout::ordinary(path)?);
    backdrop::local(path).map_err(|_| "请选择本地磁盘上的日志路径")?;
    Ok(path)
}

pub(crate) fn check_folder(path: &Path) -> Result<PathBuf, String> {
    let path = local_path(path)?;
    layout::check_directory(path)?;
    Ok(path.to_owned())
}

fn destination(path: &Path) -> Result<&Path, String> {
    let path = local_path(path)?;
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("log") || s.eq_ignore_ascii_case("txt"))
    {
        return Err("请使用 .log 或 .txt 文件名".into());
    }
    layout::inspect(path, true, true)?;
    Ok(path)
}

fn filename(name: &str, millis: u128) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    // The fixed prefix also keeps reserved Windows device names inert.
    let host = name.rsplit('@').next().unwrap_or_default();
    let slug: String = host
        .chars()
        .take(48)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '.' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        "session-{slug}-{millis}-{}-{number}.log",
        std::process::id()
    )
}

pub(super) fn record(
    log: &SerialLog,
    folder: Option<&Path>,
    name: &str,
    timestamps: bool,
    filter: String,
) -> Result<PathBuf, String> {
    let dir = if let Some(path) = folder {
        check_folder(path)?
    } else {
        let root = layout::config_directory()?;
        let dir = root.join("logs");
        local_path(&dir)?;
        if !dir.try_exists().map_err(|_| "无法检查本地日志目录")? {
            let _guard = layout::lock(&root, true)?;
            layout::inspect(&dir, false, true)?;
            #[cfg(unix)]
            let builder = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.mode(0o700);
                builder
            };
            #[cfg(not(unix))]
            let builder = std::fs::DirBuilder::new();
            builder.create(&dir).map_err(|_| "无法创建本地日志目录")?;
        }
        check_folder(&dir)?
    };
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "系统时钟无效")?
        .as_millis();
    let path = dir.join(filename(name, millis));
    begin(log, &path, true, timestamps, filter)?;
    Ok(path)
}

pub(super) fn begin(
    log: &SerialLog,
    path: &Path,
    follow: bool,
    timestamps: bool,
    filter: String,
) -> Result<(), String> {
    log.export(create_new(path)?, follow, timestamps, filter)
}

fn create_new(path: &Path) -> Result<std::fs::File, String> {
    let path = destination(path)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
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
    options.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "文件已存在，请为本次记录选择新名称".into()
        } else {
            "无法创建日志，请检查路径和写入权限".into()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn filenames_are_local_timestamped_and_exclude_login_names() {
        let name = filename("secret@10.0.0.1:22/../\u{202e}", 123456789);
        assert!(name.starts_with("session-10.0.0.1_22_..__-123456789-"));
        assert_eq!(Path::new(&name).components().count(), 1);
        assert!(filename("COM5", 10).starts_with("session-COM5-10-"));
        assert_ne!(filename("board", 10), filename("board", 10));
    }
    #[test]
    fn new_local_log_does_not_replace_or_append_to_other_recordings() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let folder = check_folder(&dir.path().canonicalize().unwrap()).unwrap();
        let path = folder.join(filename("COM5", 7));
        create_new(&path).unwrap().write_all(b"first\r\n").unwrap();
        assert!(create_new(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first\r\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
                0
            );
            let link = folder.join("link");
            symlink(&folder, &link).unwrap();
            assert!(create_new(&link.join("other.log")).is_err());
            assert!(!folder.join("other.log").exists());
        }
    }

    #[test]
    fn unsafe_or_executable_names_are_never_log_destinations() {
        for name in [
            r"\\server\share\out.log",
            r"\\.\COM1",
            "local.log",
            "../other.txt",
            "//server/logs/log.txt",
        ] {
            assert!(destination(Path::new(name)).is_err());
        }
        for name in ["out.log.bat", "out.exe", "out.cmd", "out.ps1"] {
            let path = std::env::temp_dir().join(name);
            assert!(destination(&path).is_err());
        }
    }
}
