//! Each dirty buffer owns its own advisory lease. A second instance ignores
//! live leases. Losing a process releases its leases without losing the drafts.
use super::{Body, Identity, LIMIT, RemoteFile, digest, layout, protect};
use std::{
    fs::{self, File},
    hash::{BuildHasher, RandomState},
    path::{Path, PathBuf},
};

const CAP: usize = LIMIT + 64 * 1024;
const INVALID: &str = "草稿损坏或版本不兼容，已保留原文件";
const ACCESS: &str = "草稿目录、权限或文件类型不安全";
const CHANGED: &str = "草稿已被其他程序更改，未覆盖或移除";

impl Body {
    fn encode(&self) -> Result<Vec<u8>, String> {
        let (host, path) = match &self.id {
            Identity::Local(path) => ("", layout::ordinary(path)?),
            Identity::Remote(file) => (file.host.as_str(), file.path.as_str()),
        };
        self.validate()?;
        let mut out = Vec::with_capacity(self.text.len() + 128);
        out.extend_from_slice(b"FTD1");
        out.extend_from_slice(&self.base);
        out.extend_from_slice(&(self.cursor.0 as u32).to_be_bytes());
        out.extend_from_slice(&(self.cursor.1 as u32).to_be_bytes());
        for part in [host, path] {
            out.extend_from_slice(part.as_bytes());
            out.push(b'\n');
        }
        out.extend_from_slice(self.text.as_bytes());
        out.extend_from_slice(&digest(&out));
        protect::transform(out, true)
    }

    fn decode(raw: Vec<u8>) -> Result<Self, String> {
        let data = protect::transform(raw, false)?;
        if data.len() < 78 || data.len() > CAP || !data.starts_with(b"FTD1") {
            return Err(INVALID.into());
        }
        let (body, hash) = data.split_at(data.len() - 32);
        if digest(body).as_slice() != hash {
            return Err(INVALID.into());
        }
        let base = body[4..36].try_into().unwrap();
        let coord =
            |start: usize| u32::from_be_bytes(body[start..start + 4].try_into().unwrap()) as usize;
        let fields = std::str::from_utf8(&body[44..]).map_err(|_| INVALID)?;
        let (host, rest) = fields.split_once('\n').ok_or(INVALID)?;
        let (path, text) = rest.split_once('\n').ok_or(INVALID)?;
        let id = if host.is_empty() {
            if layout::ordinary(Path::new(path))? != path {
                return Err(INVALID.into());
            }
            Identity::Local(path.into())
        } else {
            Identity::Remote(RemoteFile {
                host: host.into(),
                path: path.into(),
            })
        };
        let restored = Self {
            id,
            base,
            cursor: (coord(36), coord(40)),
            text: text.to_owned(),
        };
        restored.validate()?;
        Ok(restored)
    }
}

fn private(path: &Path, dir: bool) -> Result<(), String> {
    layout::inspect(path, !dir, false)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::symlink_metadata(path).map_err(|_| ACCESS)?;
        if m.uid() != rustix::process::geteuid().as_raw()
            || m.mode() & 0o7777 != if dir { 0o700 } else { 0o600 }
            || (!dir && m.nlink() != 1)
        {
            return Err(ACCESS.into());
        }
    }
    Ok(())
}

pub(super) fn directory(config: &Path) -> Result<PathBuf, String> {
    layout::check_config_path(config)?;
    let dir = config.join("drafts-v1");
    if dir.try_exists().map_err(|_| ACCESS)? {
        private(&dir, true)?;
        return Ok(dir);
    }
    let _guard = layout::lock(config, true)?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(err) = builder.create(&dir)
        && err.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(ACCESS.into());
    }
    private(&dir, true)?;
    Ok(dir)
}

pub(super) struct Slot {
    path: PathBuf,
    guard: File,
    previous: Option<[u8; 32]>,
}

impl Slot {
    pub(super) fn new(dir: &Path) -> Result<Self, String> {
        private(dir, true)?;
        let key = RandomState::new().hash_one(std::process::id());
        let path = dir.join(format!("{key:016x}.ftd"));
        if path.try_exists().map_err(|_| ACCESS)? {
            return Err(CHANGED.into());
        }
        let guard =
            layout::open_private(&path.with_extension("lease"), true).map_err(|_| ACCESS)?;
        guard.try_lock().map_err(|_| ACCESS)?;
        Ok(Self {
            path,
            guard,
            previous: None,
        })
    }

    fn recover(path: PathBuf) -> Result<Option<(Self, Body)>, String> {
        let lease = path.with_extension("lease");
        private(&lease, false)?;
        let guard = layout::open_private(&lease, false).map_err(|_| ACCESS)?;
        if guard.try_lock().is_err() {
            return Ok(None);
        }
        private(&path, false)?;
        let bytes = layout::read_limited(&path, CAP)?.ok_or(INVALID)?;
        let previous = Some(digest(&bytes));
        let body = Body::decode(bytes)?;
        Ok(Some((
            Self {
                path,
                guard,
                previous,
            },
            body,
        )))
    }

    fn checked(&self) -> Result<Option<Vec<u8>>, String> {
        private(self.path.parent().ok_or(ACCESS)?, true)?;
        let lease = self.path.with_extension("lease");
        private(&lease, false)?;
        let meta = lease.metadata().map_err(|_| ACCESS)?;
        if meta.len() != 0 {
            return Err(CHANGED.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let held = self.guard.metadata().map_err(|_| ACCESS)?;
            if (held.dev(), held.ino()) != (meta.dev(), meta.ino()) {
                return Err(CHANGED.into());
            }
        }
        if self.previous.is_some() {
            private(&self.path, false)?;
        }
        let bytes = layout::read_limited(&self.path, CAP)?;
        if bytes.as_deref().map(digest) != self.previous {
            return Err(CHANGED.into());
        }
        Ok(bytes)
    }

    pub(super) fn save(&mut self, body: &Body) -> Result<(), String> {
        let bytes = body.encode()?;
        let before = self.checked()?;
        let dir = self.path.parent().ok_or(ACCESS)?;
        let name = self
            .path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or(ACCESS)?;
        layout::commit_limited(dir, name, before.as_deref(), &bytes, CAP)?;
        self.previous = Some(digest(&bytes));
        Ok(())
    }

    pub(super) fn clear(self) -> Result<(), String> {
        if self.checked()?.is_some() {
            fs::remove_file(&self.path).map_err(|_| ACCESS)?;
        }
        drop(self.guard);
        fs::remove_file(self.path.with_extension("lease")).map_err(|_| ACCESS.into())
    }
}

pub(super) fn scan(dir: &Path) -> Result<(Vec<(Slot, Body)>, usize), String> {
    private(dir, true)?;
    let mut entries = Vec::new();
    let mut skipped = 0;
    for entry in fs::read_dir(dir).map_err(|_| ACCESS)? {
        let path = entry.map_err(|_| ACCESS)?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("ftd")
            || !path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        if entries.len() >= super::MAX_FILES {
            skipped += 1;
            continue;
        }
        match Slot::recover(path) {
            Ok(Some(item)) => entries.push(item),
            Ok(None) => {}
            Err(_) => skipped += 1,
        }
    }
    Ok((entries, skipped))
}
