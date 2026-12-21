//! Linux 5.6+, a trusted login directory, and an ordinary local filesystem.
//! All names below the login fd are single, validated components. Symlinks,
//! mount crossings and metadata we cannot preserve are refused. flock is
//! advisory: a non-cooperating writer may still race the last comparison.
//! RENAME_EXCHANGE retains the displaced inode even in that case.
use super::{Failure, Save};
use rustix::fs::{
    self, AtFlags, FileType, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags,
};
use std::{
    fs::{File, Metadata},
    io::Write,
    os::unix::fs::{FileExt, MetadataExt},
};

type Result<T> = std::result::Result<T, Failure>;

fn open(dir: &File, name: &str, flags: OFlags, mode: Mode) -> Result<File> {
    fs::openat2(
        dir,
        name,
        flags | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY,
        mode,
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )
    .map(File::from)
    .map_err(|_| Failure::Restricted)
}

fn lock(file: &File) -> Result<()> {
    fs::flock(file, FlockOperation::NonBlockingLockExclusive).map_err(|_| Failure::Busy)
}

fn metadata(file: &File) -> Result<Metadata> {
    let info = file.metadata().map_err(|_| Failure::Unavailable)?;
    if info.uid() != rustix::process::geteuid().as_raw()
        || info.mode() & 0o7022 != 0
        || fs::flistxattr_query(file) != Ok(0)
    {
        return Err(Failure::Restricted);
    }
    Ok(info)
}

fn directory(parent: &str) -> Result<File> {
    let mut dir = File::open(".").map_err(|_| Failure::Restricted)?;
    metadata(&dir)?;
    for name in parent.split('/') {
        dir = open(
            &dir,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY,
            Mode::empty(),
        )?;
        metadata(&dir)?;
    }
    Ok(dir)
}

fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

fn named(dir: &File, name: &str, info: &Metadata) -> bool {
    fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|s| s.st_dev == info.dev() && s.st_ino == info.ino())
}

fn regular(file: &File) -> Result<Metadata> {
    let info = metadata(file)?;
    if !info.is_file() || info.nlink() != 1 || info.mode() & 0o600 != 0o600 {
        return Err(Failure::Restricted);
    }
    Ok(info)
}

fn compare(file: &File, text: &str, attrs: &Metadata) -> Result<()> {
    let info = regular(file)?;
    if info.len() != text.len() as u64 || info.gid() != attrs.gid() || info.mode() != attrs.mode() {
        return Err(Failure::Changed);
    }
    let mut block = [0; 16384];
    for (index, part) in text.as_bytes().chunks(block.len()).enumerate() {
        let offset = (index * block.len()) as u64;
        let bytes = &mut block[..part.len()];
        file.read_exact_at(bytes, offset)
            .map_err(|_| Failure::Changed)?;
        if bytes != part {
            return Err(Failure::Changed);
        }
    }
    Ok(())
}

fn sync(file: &File) -> Result<()> {
    file.sync_all().map_err(|_| Failure::Unavailable)
}

pub(super) fn replace(request: &Save<'_>) -> Result<()> {
    let (parent, original) = request.path[2..].rsplit_once('/').ok_or(Failure::Invalid)?;
    let backup = request.backup();
    let stage = backup.rsplit_once('/').unwrap().1;
    let dir = directory(parent)?;
    lock(&dir)?;
    let dir_id = metadata(&dir)?;
    // Do not open a device, socket or FIFO as an ordinary document.
    let initial =
        fs::statat(&dir, original, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| Failure::Changed)?;
    if FileType::from_raw_mode(initial.st_mode) != FileType::RegularFile {
        return Err(Failure::Restricted);
    }
    let old = open(&dir, original, OFlags::RDONLY, Mode::empty())?;
    lock(&old)?;
    let attrs = regular(&old)?;
    if initial.st_dev != attrs.dev() || initial.st_ino != attrs.ino() {
        return Err(Failure::Changed);
    }
    compare(&old, request.base, &attrs)?;
    sync(&old)?;

    let new = open(
        &dir,
        stage,
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
        Mode::RUSR | Mode::WUSR,
    )?;
    let new_id = new.metadata().map_err(|_| Failure::Unavailable)?;
    let check = |old_name: &str, new_name: &str| {
        if !same_file(&dir_id, &metadata(&directory(parent)?)?)
            || !named(&dir, old_name, &attrs)
            || !named(&dir, new_name, &new_id)
        {
            return Err(Failure::Changed);
        }
        compare(&new, request.text, &attrs)?;
        compare(&old, request.base, &attrs)
    };
    let prepared = (|| {
        lock(&new)?;
        if regular(&new)?.gid() != attrs.gid() {
            return Err(Failure::Restricted);
        }
        (&new)
            .write_all(request.text.as_bytes())
            .map_err(|_| Failure::Unavailable)?;
        fs::fchmod(&new, Mode::from_raw_mode(attrs.mode() & 0o777))
            .map_err(|_| Failure::Restricted)?;
        sync(&new)?;
        sync(&dir)?;
        check(original, stage)?;
        fs::renameat_with(&dir, stage, &dir, original, RenameFlags::EXCHANGE)
            .map_err(|_| Failure::Unavailable)
    })();
    if let Err(error) = prepared {
        // Only discard our uncommitted new inode. A successful exchange,
        // even with a lost reply, leaves the original at this name.
        if !named(&dir, stage, &new_id) || fs::unlinkat(&dir, stage, AtFlags::empty()).is_err() {
            return Err(Failure::Uncertain);
        }
        return Err(error);
    }
    // Never retry, roll back, or unlink either name after commit. Another
    // writer may have moved forward while we were waiting for persistence.
    sync(&dir)
        .and_then(|_| check(stage, original))
        .map_err(|_| Failure::Uncertain)
}
