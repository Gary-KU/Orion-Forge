//! Linux 5.6+, a verified project directory, and atomic RENAME_EXCHANGE.
//! All names below the cwd fd are validated single components and resolved
//! with RESOLVE_BENEATH so edits cannot escape the confirmed directory.
//! Shared-server realities (group-writable 0664/0775, setgid dirs, xattrs/ACLs,
//! sub-mounts, in-tree symlinks, and hardlinks) are allowed; setuid files and
//! non-regular targets (devices, sockets, FIFOs, target symlinks) are refused.
//! flock is advisory: a non-cooperating writer may still race the last check.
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

fn open(dir: &File, name: &str, flags: OFlags, mode: Mode, nofollow: bool) -> Result<File> {
    let mut open_flags = flags | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    if nofollow {
        open_flags |= OFlags::NOFOLLOW;
    }
    fs::openat2(dir, name, open_flags, mode, ResolveFlags::BENEATH)
        .map(File::from)
        .map_err(|_| Failure::Restricted)
}

fn lock(file: &File) -> Result<()> {
    fs::flock(file, FlockOperation::NonBlockingLockExclusive).map_err(|_| Failure::Busy)
}

fn metadata(file: &File) -> Result<Metadata> {
    let info = file.metadata().map_err(|_| Failure::Unavailable)?;
    if info.mode() & 0o4000 != 0 {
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
            false,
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
    if !info.is_file() {
        return Err(Failure::Restricted);
    }
    Ok(info)
}

fn compare(file: &File, text: &str) -> Result<()> {
    let info = regular(file)?;
    if info.len() != text.len() as u64 {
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
    // Do not open a device, socket, FIFO or symlink as an ordinary document.
    let initial =
        fs::statat(&dir, original, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| Failure::Changed)?;
    if FileType::from_raw_mode(initial.st_mode) != FileType::RegularFile {
        return Err(Failure::Restricted);
    }
    let old = open(&dir, original, OFlags::RDONLY, Mode::empty(), true)?;
    lock(&old)?;
    let attrs = regular(&old)?;
    if initial.st_dev != attrs.dev() || initial.st_ino != attrs.ino() {
        return Err(Failure::Changed);
    }
    compare(&old, request.base)?;
    sync(&old)?;

    let new = open(
        &dir,
        stage,
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
        Mode::RUSR | Mode::WUSR,
        true,
    )?;
    let new_id = new.metadata().map_err(|_| Failure::Unavailable)?;
    let check = |old_name: &str, new_name: &str| {
        if !same_file(&dir_id, &metadata(&directory(parent)?)?)
            || !named(&dir, old_name, &attrs)
            || !named(&dir, new_name, &new_id)
        {
            return Err(Failure::Changed);
        }
        compare(&new, request.text)?;
        compare(&old, request.base)
    };
    let prepared = (|| {
        lock(&new)?;
        regular(&new)?;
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
