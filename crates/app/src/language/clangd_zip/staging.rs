//! Plain-file ZIP opening and atomic staging directory management.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) struct StagingGuard {
    dir: PathBuf,
    committed: bool,
}

impl StagingGuard {
    pub(super) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            committed: false,
        }
    }

    pub(super) fn commit(&mut self) {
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

pub(super) fn open_plain_zip(path: &Path) -> Result<File, String> {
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

pub(super) fn prepare_staging_dir(dest_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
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

pub(super) fn swap_staging_into_dest(
    parent: &Path,
    staging: &Path,
    dest_dir: &Path,
) -> Result<(), String> {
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
