//! A mounted project's read binding is not permission to write. Preflight
//! produces a non-copyable exact-target proposal. Only the separate user
//! confirmation moves it into a job. Never retry a write or open its final name.
use super::super::{Failure, parent};
use super::{BAD, CHANGED, Channel, OUTSIDE, ProjectRoot, ReadSession, Result, packet, read_retry};
use crate::browser::{UploadSnapshot, revision::nonce};
use std::{
    io::Read,
    time::{Duration, Instant},
};

const COLLISION: &str = "目标已存在，未上传。请修改文件名或按 Esc 取消";

pub struct ProjectUpload {
    root: ProjectRoot,
    target: String,
}

impl ProjectUpload {
    pub fn root(&self) -> &ProjectRoot {
        &self.root
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    fn new(root: &ProjectRoot, target: &str) -> Result<Self> {
        if !root.path().starts_with('/')
            || !root.contains(target)
            || target == root.path()
            || target.contains(':')
            || target.split('/').any(|part| part.starts_with(".ft-stage-"))
        {
            return Err(OUTSIDE.into());
        }
        Ok(Self {
            root: root.clone(),
            target: target.to_owned(),
        })
    }

    fn verify_directory(&self, wire: &mut Channel, path: &str) -> Result<()> {
        self.root.verify(wire)?;
        wire.check_directories(path)?;
        self.root.verify_target(wire, path)
    }

    fn verify_absent(&self, wire: &mut Channel) -> Result<()> {
        if !wire.hardlink {
            return Err("挂载上传需要服务端支持 OpenSSH 硬链接，未上传".into());
        }
        self.verify_directory(wire, parent(&self.target))?;
        match wire.lstat(&self.target) {
            Err(Failure::NotFound) => Ok(()),
            Ok(_) => Err(COLLISION.into()),
            Err(err) => Err(err),
        }
    }

    /// Use one authenticated channel and only the approved physical name.
    /// SFTP v3 cannot pin a parent inode like openat. Check the directory
    /// chain and REALPATH again before transferring bytes and publishing.
    fn install(&self, wire: &mut Channel, source: &UploadSnapshot) -> Result<()> {
        let mut payload = source.open_payload()?;
        self.verify_absent(wire)?;
        let stage = format!("{}/.ft-stage-{}", parent(&self.target), nonce());
        let item = format!("{stage}/payload");
        let mut body = path_bytes(&stage);
        permissions(&mut body, 0o700);
        // A rejected mkdir must never authorize cleanup of an existing path.
        wire.upload_status(packet::MKDIR, body)?;
        let mut created = false;
        let result = (|| {
            self.verify_directory(wire, &stage)?;
            let handle = wire.create_private_file(&item)?;
            created = true;
            self.root.verify_target(wire, &item)?;
            wire.write_payload(&handle, &mut payload, source.size(), |_| {})?;
            wire.close_handle(handle)?;
            self.verify_absent(wire)?;
            self.verify_directory(wire, &stage)?;
            self.root.verify_target(wire, &item)?;
            let attrs = wire.lstat(&item)?;
            if !attrs.regular() || attrs.size != Some(source.size()) {
                return Err(Failure::from("暂存文件已变化，未发布"));
            }
            let mut link = Vec::new();
            packet::put(&mut link, packet::HARDLINK);
            packet::put(&mut link, item.as_bytes());
            packet::put(&mut link, self.target.as_bytes());
            // No rename fallback. A concurrent new target makes link fail.
            wire.upload_status(packet::EXTENDED, link).map_err(|e| {
                Failure::from(format!(
                    "{}。未确认发布成功，请先核对目标，切勿盲目重试",
                    e.message()
                ))
            })
        })();
        let cleanup = (|| {
            self.verify_directory(wire, &stage)?;
            if created {
                self.root.verify_target(wire, &item)?;
                wire.upload_status(packet::REMOVE, path_bytes(&item))?;
            }
            wire.upload_status(packet::RMDIR, path_bytes(&stage))
        })();
        if cleanup.is_err() {
            let state = result
                .err()
                .map_or_else(|| "已发布".to_owned(), Failure::message);
            return Err(format!("{state}，请检查暂存目录 {stage}").into());
        }
        result
    }
}

impl ReadSession {
    /// Transfer only the verified concatenation to the private stage opened
    /// by the live agent. The normal project upload capability is unchanged.
    pub fn upload_tool_stage(
        &mut self,
        host: &str,
        login: &str,
        token: &str,
        reader: &mut impl Read,
        size: u64,
    ) -> std::result::Result<(), String> {
        self.upload_tool_stage_with_progress(host, login, token, reader, size, |_| {})
    }

    /// Reports only bytes acknowledged by SFTP, not stage verification or publication.
    pub fn upload_tool_stage_with_progress(
        &mut self,
        host: &str,
        login: &str,
        token: &str,
        reader: &mut impl Read,
        size: u64,
        progress: impl Fn(u64),
    ) -> std::result::Result<(), String> {
        if token.len() != 24
            || !token.bytes().all(|v| v.is_ascii_alphanumeric())
            || !(1..=crate::bundle::MAX_BYTES).contains(&size)
        {
            return Err("远端工具暂存标识或大小无效".into());
        }
        let dir = format!("./{}/.staging-{token}", crate::bundle::MANAGED);
        self.run(host, |wire| {
            wire.deadline = Instant::now() + Duration::from_secs(900);
            if wire.login_directory()? != login {
                return Err("SFTP 与代理登录目录不一致".into());
            }
            let verify = |wire: &mut Channel| -> Result<()> {
                wire.check_directories(&dir)?;
                let reply = wire
                    .request(packet::REALPATH, path_bytes(&dir), packet::NAME)?
                    .ok_or(BAD)?;
                if super::super::directory::realpath_name(reply)?
                    != format!("{login}/{}", &dir[2..])
                {
                    return Err("工具暂存目录已改变".into());
                }
                Ok(())
            };
            verify(wire)?;
            let path = format!("{dir}/payload");
            let handle = wire.create_private_file(&path)?;
            verify(wire)?;
            wire.write_payload(&handle, reader, size, progress)?;
            wire.close_handle(handle)?;
            verify(wire)?;
            let attrs = wire.lstat(&path)?;
            if !attrs.regular() || attrs.size != Some(size) {
                return Err(CHANGED.into());
            }
            Ok(())
        })
        .map_err(Failure::message)
    }

    /// This step only inspects a missing leaf. It cannot grant a directory
    /// capability or retain a write permission for a later drag.
    pub fn check_project_upload(
        &mut self,
        root: &ProjectRoot,
        target: &str,
    ) -> std::result::Result<ProjectUpload, String> {
        let proposal = ProjectUpload::new(root, target).map_err(Failure::message)?;
        read_retry(|| self.run(root.host(), |wire| proposal.verify_absent(wire)))?;
        Ok(proposal)
    }

    pub fn upload_project(
        &mut self,
        proposal: ProjectUpload,
        snapshot: UploadSnapshot,
    ) -> std::result::Result<(), String> {
        self.run(proposal.root.host(), |wire| {
            wire.deadline = Instant::now() + Duration::from_secs(300);
            proposal.install(wire, &snapshot)
        })
        .map_err(Failure::message)
    }
}

fn path_bytes(path: &str) -> Vec<u8> {
    let mut body = Vec::new();
    packet::put(&mut body, path.as_bytes());
    body
}

fn permissions(body: &mut Vec<u8>, mode: u32) {
    body.extend_from_slice(&4u32.to_be_bytes()); // ATTR_PERMISSIONS
    body.extend_from_slice(&mode.to_be_bytes());
}

impl Channel {
    fn upload_status(&mut self, kind: u8, body: Vec<u8>) -> Result<()> {
        self.request(kind, body, packet::STATUS)?.ok_or(BAD)?.end()
    }

    fn create_private_file(&mut self, path: &str) -> Result<Vec<u8>> {
        let mut body = path_bytes(path);
        body.extend_from_slice(&0x2au32.to_be_bytes()); // WRITE | CREAT | EXCL
        permissions(&mut body, 0o600);
        let mut response = self
            .request(packet::OPEN, body, packet::HANDLE)?
            .ok_or(BAD)?;
        let value = response.string()?;
        if value.len() > 256 {
            return Err(BAD.into());
        }
        response.end()?;
        let mut handle = Vec::new();
        packet::put(&mut handle, value);
        Ok(handle)
    }

    fn write_payload(
        &mut self,
        handle: &[u8],
        local: &mut impl Read,
        size: u64,
        progress: impl Fn(u64),
    ) -> Result<()> {
        transfer_blocks(local, size, progress, |offset, block| {
            let mut body = Vec::with_capacity(handle.len() + 12 + block.len());
            body.extend_from_slice(handle);
            body.extend_from_slice(&offset.to_be_bytes());
            packet::put(&mut body, block);
            self.upload_status(packet::WRITE, body)
        })
    }
}

const BLOCK: usize = 64 * 1024;

fn transfer_blocks(
    local: &mut impl Read,
    size: u64,
    progress: impl Fn(u64),
    mut write: impl FnMut(u64, &[u8]) -> Result<()>,
) -> Result<()> {
    let mut offset = 0u64;
    let mut buf = vec![0; BLOCK];
    progress(0);
    while offset < size {
        let len = (size - offset).min(BLOCK as u64) as usize;
        local
            .read_exact(&mut buf[..len])
            .map_err(|_| "本地快照读取失败")?;
        write(offset, &buf[..len])?;
        offset += len as u64;
        progress(offset);
    }
    if local.read(&mut buf[..1]).ok() != Some(0) {
        return Err(CHANGED.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn progress_counts_only_acknowledged_blocks_including_the_short_tail() {
        let bytes = vec![42; BLOCK + 7];
        let size = bytes.len() as u64;
        for fail_tail in [false, true] {
            let reports = RefCell::new(Vec::new());
            let result = transfer_blocks(
                &mut bytes.as_slice(),
                size,
                |n| reports.borrow_mut().push(n),
                |offset, block| {
                    assert_eq!(reports.borrow().last(), Some(&offset));
                    assert_eq!(block.len(), BLOCK.min(bytes.len() - offset as usize));
                    if fail_tail && offset != 0 {
                        return Err(BAD.into());
                    }
                    Ok(())
                },
            );
            assert_eq!(result.is_err(), fail_tail);
            let mut expected = vec![0, BLOCK as u64];
            if !fail_tail {
                expected.push(size);
            }
            assert_eq!(reports.into_inner(), expected);
        }
    }

    #[test]
    fn transfer_rejects_short_and_trailing_snapshot_data() {
        for size in [2, 4] {
            let mut data = &b"abc"[..];
            assert!(transfer_blocks(&mut data, size, |_| {}, |_, _| Ok(())).is_err());
        }
    }

    #[test]
    fn mount_upload_is_bound_to_the_physical_project_and_one_safe_leaf() {
        let root =
            ProjectRoot::bind("host", "/home/user".into(), "./disk", "/mnt/work".into()).unwrap();
        assert!(ProjectUpload::new(&root, "/mnt/work/module/driver.ko").is_ok());
        for path in [
            "/mnt/work",
            "/mnt/work-2/a",
            "/mnt/work/../a",
            "/mnt/work//bad",
            "/home/user/disk/a",
            "/mnt/work/ok:13",
            "/mnt/work/.ft-stage-private/a",
            "/mnt/work/.ssh/config",
            "/mnt/work/id_rsa",
            "/mnt/work/x\u{202e}txt",
            "./a",
        ] {
            assert!(ProjectUpload::new(&root, path).is_err(), "{path}");
        }
    }

    #[test]
    fn hardlink_needs_a_supported_server_advertisement() {
        for version in *b"012" {
            let mut reply = vec![2, 0, 0, 0, 3];
            packet::put(&mut reply, packet::HARDLINK);
            packet::put(&mut reply, &[version]);
            assert_eq!(packet::negotiate(&reply).unwrap(), version == b'1');
        }
    }
}
