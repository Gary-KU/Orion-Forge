//! Bounded SFTP v3 wire format. No allocation uses an unverified wire length.
use super::{BAD, Failure, Result};

pub(super) const INIT: u8 = 1;
pub(super) const VERSION: u8 = 2;
pub(super) const OPEN: u8 = 3;
pub(super) const CLOSE: u8 = 4;
pub(super) const READ: u8 = 5;
pub(super) const WRITE: u8 = 6;
pub(super) const LSTAT: u8 = 7;
pub(super) const FSTAT: u8 = 8;
pub(super) const OPENDIR: u8 = 11;
pub(super) const READDIR: u8 = 12;
pub(super) const REMOVE: u8 = 13;
pub(super) const MKDIR: u8 = 14;
pub(super) const RMDIR: u8 = 15;
pub(super) const REALPATH: u8 = 16;
pub(super) const STATUS: u8 = 101;
pub(super) const HANDLE: u8 = 102;
pub(super) const DATA: u8 = 103;
pub(super) const NAME: u8 = 104;
pub(super) const ATTRS: u8 = 105;
pub(super) const EXTENDED: u8 = 200;
pub(super) const HARDLINK: &[u8] = b"hardlink@openssh.com";

pub(super) fn put(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
}

pub(super) struct Attrs {
    pub size: Option<u64>,
    pub modified: Option<u32>,
    mode: u32,
}
impl Attrs {
    pub fn directory(&self) -> bool {
        self.mode & 0o170000 == 0o040000
    }
    pub fn regular(&self) -> bool {
        self.mode & 0o170000 == 0o100000
    }
}

pub(super) struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(n).ok_or(BAD)?;
        self.0 = rest;
        Ok(bytes)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn string(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    pub fn end(self) -> Result<()> {
        if !self.0.is_empty() {
            return Err(BAD.into());
        }
        Ok(())
    }
    pub fn attrs(&mut self) -> Result<Attrs> {
        let flags = self.u32()?;
        if flags & !0x8000000f != 0 {
            return Err(BAD.into());
        }
        let size = if flags & 1 != 0 {
            Some(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
        } else {
            None
        };
        if flags & 2 != 0 {
            self.take(8)?;
        }
        let mode = if flags & 4 != 0 { self.u32()? } else { 0 };
        let modified = if flags & 8 != 0 {
            self.take(4)?; // atime may change as a result of reading.
            Some(self.u32()?)
        } else {
            None
        };
        if flags & 0x80000000 != 0 {
            let count = self.u32()?;
            if count > 128 {
                return Err(BAD.into());
            }
            for _ in 0..count {
                self.string()?;
                self.string()?;
            }
        }
        Ok(Attrs {
            size,
            modified,
            mode,
        })
    }
}

pub(super) fn negotiate(data: &[u8]) -> Result<bool> {
    let mut r = Reader(data);
    if r.take(1)? != [VERSION] || r.u32()? != 3 {
        return Err("服务器不支持 SFTP v3".into());
    }
    let mut hardlink = false;
    while r.len() > 0 {
        let name = r.string()?;
        let version = r.string()?;
        hardlink |= name == HARDLINK && version == b"1";
    }
    Ok(hardlink)
}

pub(super) fn decode(data: &[u8], id: u32, expect: u8) -> Result<Option<Reader<'_>>> {
    let mut r = Reader(data);
    let kind = r.take(1)?[0];
    if r.u32()? != id {
        return Err(BAD.into());
    }
    if kind == STATUS {
        let status = r.u32()?;
        r.string()?; // Untrusted error message.
        r.string()?; // Language tag.
        r.end()?;
        return match status {
            0 if expect == STATUS => Ok(Some(Reader(&[]))),
            1 if matches!(expect, DATA | NAME) => Ok(None),
            0 | 1 => Err(BAD.into()),
            2 => Err(Failure::NotFound),
            3 => Err("远端访问被拒绝".into()),
            6 | 7 => Err(Failure::Disconnected),
            8 => Err("服务器不支持此 SFTP 操作".into()),
            _ => Err("SFTP 操作失败，请检查目标名称和权限".into()),
        };
    }
    if kind != expect {
        return Err(BAD.into());
    }
    Ok(Some(r))
}
