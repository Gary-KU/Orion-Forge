//! One writer per physical project. Commit by rename only after ctags exits
//! successfully and the combined index is within its limit.
use super::{BAD, Budget, LIMIT, MAX_INDEX, MISSING, UNSAFE, belongs, parse, scan};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{BufWriter, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const DENIED: &str = "请检查个人索引目录权限、所有者和可用空间，不能使用链接或共享可写目录";

pub(super) fn link(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.is_symlink()
    }
}

fn private(m: &Metadata) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if m.uid() != rustix::process::geteuid().as_raw()
            || m.mode() & 0o022 != 0
            || (m.is_file() && (m.nlink() != 1 || m.mode() & 0o077 != 0))
        {
            return false;
        }
    }
    !link(m)
}

fn ensure_dir(path: &Path, create: bool) -> Result<(), String> {
    match path.symlink_metadata() {
        Ok(m) if m.is_dir() && private(&m) => return Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound && create => {
            let builder = fs::DirBuilder::new();
            #[cfg(unix)]
            let builder = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = builder;
                builder.mode(0o700);
                builder
            };
            if let Err(e) = builder.create(path)
                && e.kind() != ErrorKind::AlreadyExists
            {
                return Err(DENIED.into());
            }
            if path
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() && private(&m))
            {
                return Ok(());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(MISSING.into()),
        _ => {}
    }
    Err(DENIED.into())
}

fn location(home: &Path, root: &Path, create: bool) -> Result<PathBuf, String> {
    if !home.is_absolute()
        || home.parent().is_none()
        || !root.is_absolute()
        || root.parent().is_none()
        || home.starts_with(root)
        || root.starts_with(home.join(".local"))
        || home.canonicalize().as_deref().ok() != Some(home)
        || root.canonicalize().as_deref().ok() != Some(root)
        || !root.is_dir()
    {
        return Err(UNSAFE.into());
    }
    ensure_dir(home, false)?;
    let key = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
    let mut path = home.to_owned();
    for part in [".local", "share", "forgeterm", "index", &key] {
        path.push(part);
        ensure_dir(&path, create)?;
    }
    Ok(path)
}

pub(super) fn directory(root: &Path, create: bool) -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    if rustix::process::geteuid().as_raw() == 0 {
        return Err("请使用非特权 Linux 账号管理索引".into());
    }
    let home = std::env::var_os("HOME").ok_or(DENIED)?;
    location(Path::new(&home), root, create)
}

fn options() -> OpenOptions {
    let mut op = OpenOptions::new();
    op.read(true);
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        op.mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    op
}

fn existing(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() && private(&m) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        _ => Err(DENIED.into()),
    }
}

pub(super) fn lock(dir: &Path) -> Result<File, String> {
    let path = dir.join("index.lock");
    existing(&path)?;
    let guard = options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| DENIED)?;
    if !guard.metadata().is_ok_and(|m| m.is_file() && private(&m)) {
        return Err(DENIED.into());
    }
    guard
        .try_lock()
        .map_err(|_| "此项目正在构建索引，请稍后重试")?;
    Ok(guard)
}

pub(super) fn read(dir: &Path) -> Result<Option<File>, String> {
    let path = dir.join("tags");
    if !existing(&path)? {
        return Ok(None);
    }
    let file = options().open(&path).map_err(|_| DENIED)?;
    let meta = file.metadata().map_err(|_| DENIED)?;
    if !meta.is_file() || !private(&meta) {
        return Err(DENIED.into());
    }
    if meta.len() > MAX_INDEX {
        return Err(LIMIT.into());
    }
    Ok(Some(file))
}

pub(super) fn publish(
    dir: &Path,
    module: &str,
    source: impl Read,
    budget: &Budget<'_>,
) -> Result<usize, String> {
    let tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| DENIED)?;
    let mut out = BufWriter::new(tmp.as_file());
    let mut bytes = 0;
    let mut count = 0;
    let mut append = |line: &str, new: bool| {
        let Some(hit) = parse(line) else {
            // An output stream may include generated tags with unsupported
            // names. Existing FT cache entries are always canonical.
            return if new { Ok(()) } else { Err(BAD.to_owned()) };
        };
        if belongs(module, &hit.path) != new {
            return Ok(());
        }
        let record = format!(
            "{}\t{}\t{};\"\tsignature:{}\n",
            hit.name, hit.path, hit.line, hit.signature
        );
        bytes += record.len() as u64;
        if bytes > MAX_INDEX {
            return Err(LIMIT.to_owned());
        }
        out.write_all(record.as_bytes()).map_err(|_| DENIED)?;
        count += usize::from(new);
        Ok(())
    };
    if let Some(old) = read(dir)? {
        scan(old, budget, |line| append(line, false))?;
    }
    scan(source, budget, |line| append(line, true))?;
    if count == 0 {
        return Err(
            "未找到可索引的符号，请检查模块和 Universal Ctags 的语言支持，旧索引已保留".into(),
        );
    }
    out.flush().map_err(|_| DENIED)?;
    drop(out);
    tmp.as_file().sync_all().map_err(|_| DENIED)?;
    budget.check()?;
    let path = dir.join("tags");
    existing(&path)?;
    tmp.persist(&path)
        .map_err(|_| "发布 ctags 索引失败，旧索引已保留")?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_never_lives_in_the_repository_or_uses_an_alias() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let a = home.join("a");
        let b = home.join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        assert!(location(&home, &a, false).is_err());
        assert!(!home.join(".local").exists());
        let one = location(&home, &a, true).unwrap();
        let two = location(&home, &b, true).unwrap();
        assert_ne!(one, two);
        assert_eq!(one, location(&home, &a, false).unwrap());
        assert!(one.starts_with(home.join(".local/share/forgeterm/index")));
        assert_eq!(one.file_name().unwrap().len(), 64);
        assert!(location(&home, &home, true).is_err());
        assert!(location(&home, &one, true).is_err());
        assert!(fs::read_dir(a).unwrap().next().is_none());
        let guard = lock(&one).unwrap();
        assert!(lock(&one).is_err());
        drop(guard);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&b, one.join("tags")).unwrap();
            assert!(read(&one).is_err());
        }
    }
}
