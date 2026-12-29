//! Verified project-scoped atomic save for Linux build servers.
//! - Confinement: single-call `openat2(..., RESOLVE_BENEATH)` against the verified
//!   project root `.` (so in-tree relative `../` symlinks work), with a canonicalize
//!   + `starts_with(root_canon)` fallback for kernels < 5.6, container seccomp, or
//!   in-tree absolute symlinks.
//! - Shared-server friendly: allows 0664/0775 group-writable files & dirs, setgid
//!   dirs, xattrs/ACLs, sub-mounts, hardlinks, execute-only intermediate dirs, and
//!   NFS/FUSE/CIFS fallback from `RENAME_EXCHANGE` to atomic `renameat` + backup.
//! - Safety preserved: refuses setuid files, non-regular targets (target symlinks,
//!   devices, FIFOs, sockets), path escapes outside cwd, and concurrent edits
//!   (full base-text comparison + automatic `.ft-backup-<nonce>`).
use super::{Failure, Save};
use rustix::{
    fs::{self, AtFlags, FileType, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags},
    io::Errno,
};
use std::{
    fs::{File, Metadata},
    io::Write,
    os::unix::fs::{FileExt, MetadataExt},
};

pub(super) struct SaveError {
    pub kind: Failure,
    pub detail: String,
}

impl SaveError {
    fn new(kind: Failure, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    fn errno(kind: Failure, step: &str, err: Errno) -> Self {
        Self::new(
            kind,
            format!("{step}: {err} (errno {})", err.raw_os_error()),
        )
    }
}

type Result<T> = std::result::Result<T, SaveError>;

fn map_open_errno(step: &str, err: Errno, is_old: bool) -> SaveError {
    let kind = match err {
        Errno::NOSPC | Errno::DQUOT | Errno::ROFS | Errno::IO => Failure::Unavailable,
        Errno::NOENT if is_old => Failure::Changed,
        Errno::EXIST => Failure::Busy,
        _ => Failure::Restricted,
    };
    SaveError::errno(kind, step, err)
}

fn open_leaf(
    dir: &File,
    name: &str,
    flags: OFlags,
    mode: Mode,
    step: &str,
    is_old: bool,
) -> Result<File> {
    let open_flags = flags | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    match fs::openat2(dir, name, open_flags, mode, ResolveFlags::BENEATH) {
        Ok(fd) => Ok(File::from(fd)),
        Err(Errno::NOSYS | Errno::PERM) => fs::openat(dir, name, open_flags, mode)
            .map(File::from)
            .map_err(|e| map_open_errno(step, e, is_old)),
        Err(e) => Err(map_open_errno(step, e, is_old)),
    }
}

fn lock(file: &File, step: &str) -> Result<()> {
    match fs::flock(file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(()),
        Err(Errno::AGAIN) => Err(SaveError::errno(Failure::Busy, step, Errno::AGAIN)),
        Err(Errno::NOSYS | Errno::OPNOTSUPP | Errno::NOLCK) => Ok(()),
        Err(e) => Err(SaveError::errno(Failure::Busy, step, e)),
    }
}

fn directory(parent: &str) -> Result<File> {
    let root_fd = fs::openat(
        fs::CWD,
        ".",
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(|e| SaveError::errno(Failure::Restricted, "open(cwd)", e))?;
    let dir_flags =
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    match fs::openat2(
        &root_fd,
        parent,
        dir_flags,
        Mode::empty(),
        ResolveFlags::BENEATH,
    ) {
        Ok(fd) => return Ok(File::from(fd)),
        Err(Errno::NOSYS | Errno::PERM | Errno::XDEV) => {}
        Err(e) => return Err(map_open_errno("openat2(dir)", e, false)),
    }
    // Fallback for kernels < 5.6, seccomp-blocked openat2, or in-tree absolute symlinks.
    let root_canon = std::fs::canonicalize(".")
        .map_err(|e| SaveError::new(Failure::Restricted, format!("canonicalize(cwd): {e}")))?;
    let target_canon = std::fs::canonicalize(parent)
        .map_err(|e| SaveError::new(Failure::Restricted, format!("canonicalize(dir): {e}")))?;
    if !target_canon.starts_with(&root_canon) {
        return Err(SaveError::new(
            Failure::Restricted,
            "dir symlink escapes project root",
        ));
    }
    let dir = fs::openat(fs::CWD, &target_canon, dir_flags, Mode::empty())
        .map(File::from)
        .map_err(|e| map_open_errno("openat(dir)", e, false))?;
    let fd_meta = dir
        .metadata()
        .map_err(|e| SaveError::new(Failure::Unavailable, format!("fstat(dir): {e}")))?;
    let path_meta = std::fs::metadata(&target_canon)
        .map_err(|e| SaveError::new(Failure::Changed, format!("stat(dir): {e}")))?;
    if !same_file(&fd_meta, &path_meta) {
        return Err(SaveError::new(Failure::Changed, "dir changed during open"));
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

fn regular(file: &File, step: &str) -> Result<Metadata> {
    let info = file
        .metadata()
        .map_err(|e| SaveError::new(Failure::Unavailable, format!("fstat({step}): {e}")))?;
    if !info.is_file() {
        return Err(SaveError::new(
            Failure::Restricted,
            format!("{step}: not a regular file"),
        ));
    }
    if info.mode() & 0o4000 != 0 {
        return Err(SaveError::new(
            Failure::Restricted,
            format!(
                "{step}: setuid file refused (mode {:o})",
                info.mode() & 0o7777
            ),
        ));
    }
    Ok(info)
}

fn compare(file: &File, text: &str, step: &str) -> Result<()> {
    let info = regular(file, step)?;
    if info.len() != text.len() as u64 {
        return Err(SaveError::new(
            Failure::Changed,
            format!("{step}: size mismatch ({} != {})", info.len(), text.len()),
        ));
    }
    let mut block = [0; 16384];
    for (index, part) in text.as_bytes().chunks(block.len()).enumerate() {
        let offset = (index * block.len()) as u64;
        let bytes = &mut block[..part.len()];
        file.read_exact_at(bytes, offset)
            .map_err(|e| SaveError::new(Failure::Changed, format!("read({step}): {e}")))?;
        if bytes != part {
            return Err(SaveError::new(
                Failure::Changed,
                format!("{step}: content mismatch"),
            ));
        }
    }
    Ok(())
}

fn sync_file(file: &File, step: &str) -> Result<()> {
    file.sync_all()
        .map_err(|e| SaveError::new(Failure::Unavailable, format!("fsync({step}): {e}")))
}

fn sync_dir(dir: &File) -> Result<()> {
    match dir.sync_all() {
        Ok(()) => Ok(()),
        Err(e) if matches!(e.raw_os_error(), Some(22 | 95)) => Ok(()), // EINVAL / EOPNOTSUPP on some FUSE/network dirs
        Err(e) => Err(SaveError::new(
            Failure::Unavailable,
            format!("fsync(dir): {e}"),
        )),
    }
}

fn apply_mode(new: &File, mode_bits: u32) -> Result<()> {
    match fs::fchmod(new, Mode::from_raw_mode(mode_bits & 0o777)) {
        Ok(()) => Ok(()),
        Err(Errno::OPNOTSUPP | Errno::NOSYS) => Ok(()),
        Err(e) => Err(SaveError::errno(Failure::Restricted, "fchmod(new)", e)),
    }
}

pub(super) fn replace(request: &Save<'_>) -> Result<()> {
    let (parent, original) = request.path[2..]
        .rsplit_once('/')
        .ok_or_else(|| SaveError::new(Failure::Invalid, "missing parent"))?;
    let backup = request.backup();
    let (_, stage) = backup
        .rsplit_once('/')
        .ok_or_else(|| SaveError::new(Failure::Invalid, "missing backup parent"))?;
    let dir = directory(parent)?;
    lock(&dir, "flock(dir)")?;
    let dir_id = dir
        .metadata()
        .map_err(|e| SaveError::new(Failure::Unavailable, format!("fstat(dir): {e}")))?;
    // Do not open a device, socket, FIFO or symlink as an ordinary document.
    let initial = fs::statat(&dir, original, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| SaveError::errno(Failure::Changed, "statat(target)", e))?;
    let ftype = FileType::from_raw_mode(initial.st_mode);
    if ftype != FileType::RegularFile {
        return Err(SaveError::new(
            Failure::Restricted,
            format!("target is {ftype:?}, not a regular file"),
        ));
    }
    let old = open_leaf(
        &dir,
        original,
        OFlags::RDONLY,
        Mode::empty(),
        "open(target)",
        true,
    )?;
    lock(&old, "flock(target)")?;
    let attrs = regular(&old, "target")?;
    if initial.st_dev != attrs.dev() || initial.st_ino != attrs.ino() {
        return Err(SaveError::new(Failure::Changed, "target inode changed"));
    }
    compare(&old, request.base, "target")?;

    let new = open_leaf(
        &dir,
        stage,
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
        Mode::RUSR | Mode::WUSR,
        "create(stage)",
        false,
    )?;
    let new_id = new
        .metadata()
        .map_err(|e| SaveError::new(Failure::Unavailable, format!("fstat(stage): {e}")))?;
    let check_pre = || {
        let cur_dir = directory(parent)?;
        let cur_dir_meta = cur_dir
            .metadata()
            .map_err(|e| SaveError::new(Failure::Unavailable, format!("fstat(dir): {e}")))?;
        if !same_file(&dir_id, &cur_dir_meta)
            || !named(&dir, original, &attrs)
            || !named(&dir, stage, &new_id)
        {
            return Err(SaveError::new(
                Failure::Changed,
                "directory or target changed",
            ));
        }
        compare(&new, request.text, "stage")?;
        compare(&old, request.base, "target")
    };

    let mut fallback_used = false;
    let prepared = (|| {
        lock(&new, "flock(stage)")?;
        regular(&new, "stage")?;
        (&new)
            .write_all(request.text.as_bytes())
            .map_err(|e| SaveError::new(Failure::Unavailable, format!("write(stage): {e}")))?;
        sync_file(&new, "stage")?;
        apply_mode(&new, attrs.mode())?;
        sync_dir(&dir)?;
        check_pre()?;
        match fs::renameat_with(&dir, stage, &dir, original, RenameFlags::EXCHANGE) {
            Ok(()) => Ok(()),
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
                // Fallback for NFS / CIFS / FUSE / ZFS < 2.1 lacking RENAME_EXCHANGE.
                fallback_used = true;
                replace_via_rename(&dir, stage, original, request, &attrs, &old)
            }
            Err(e) => Err(SaveError::errno(Failure::Unavailable, "rename_exchange", e)),
        }
    })();

    if let Err(error) = prepared {
        // Only discard our uncommitted new inode. A successful commit, even
        // with a lost reply, leaves the original safely backed up.
        if !fallback_used
            && (!named(&dir, stage, &new_id)
                || fs::unlinkat(&dir, stage, AtFlags::empty()).is_err())
        {
            return Err(SaveError::new(
                Failure::Uncertain,
                format!("cleanup failed after: {}", error.detail),
            ));
        }
        return Err(error);
    }

    sync_dir(&dir).map_err(|e| SaveError::new(Failure::Uncertain, e.detail))?;
    if !named(&dir, original, &new_id) {
        return Err(SaveError::new(
            Failure::Uncertain,
            "post-commit target mismatch",
        ));
    }
    Ok(())
}

fn replace_via_rename(
    dir: &File,
    backup_name: &str,
    original: &str,
    request: &Save<'_>,
    attrs: &Metadata,
    old: &File,
) -> Result<()> {
    let tmp_name = format!(".ft-tmp-{:032x}", u128::from_be_bytes(request.nonce));
    fs::renameat(dir, backup_name, dir, &tmp_name)
        .map_err(|e| SaveError::errno(Failure::Unavailable, "rename(stage->tmp)", e))?;
    let mut created_backup = false;
    let res = (|| {
        // Preserve backup at `backup_name` (`.ft-backup-<nonce>`): try hardlink first, else copy base.
        match fs::linkat(dir, original, dir, backup_name, AtFlags::empty()) {
            Ok(()) => created_backup = true,
            Err(_) => {
                let bfile = open_leaf(
                    dir,
                    backup_name,
                    OFlags::RDWR | OFlags::CREATE | OFlags::EXCL,
                    Mode::RUSR | Mode::WUSR,
                    "create(backup)",
                    false,
                )?;
                created_backup = true;
                (&bfile).write_all(request.base.as_bytes()).map_err(|e| {
                    SaveError::new(Failure::Unavailable, format!("write(backup): {e}"))
                })?;
                sync_file(&bfile, "backup")?;
            }
        }
        if !named(dir, original, attrs) {
            return Err(SaveError::new(
                Failure::Changed,
                "target changed before rename",
            ));
        }
        compare(old, request.base, "target")?;
        fs::renameat(dir, &tmp_name, dir, original)
            .map_err(|e| SaveError::errno(Failure::Unavailable, "rename(tmp->target)", e))
    })();
    if res.is_err() {
        let _ = fs::unlinkat(dir, &tmp_name, AtFlags::empty());
        if created_backup {
            let _ = fs::unlinkat(dir, backup_name, AtFlags::empty());
        }
    }
    res
}
