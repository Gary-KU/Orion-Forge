//! User-selected text logs only. FSTAT binds size to the handle used for
//! every 64-bit READ. Background follow never connects or retries SSH.
use super::super::{parent, validate};
use super::{Access, BAD, Channel, OUTSIDE, ProjectRoot, ReadSession, Result, ordinary, packet};
use std::ops::Range;

const LIMIT: u64 = 68 * 1024;
const CHANGED: &str = "日志已截断或轮转，请重新读取";
const PRIVATE: &str = "无法查看二进制文件或私钥";

impl ReadSession {
    pub fn log_window(
        &mut self,
        host: &str,
        root: Option<&ProjectRoot>,
        path: &str,
        connected_only: bool,
        range: impl FnOnce(u64) -> Range<u64>,
    ) -> std::result::Result<(u64, Vec<u8>), String> {
        if let Some(root) = root {
            if root.host() != host
                || !root.contains(path)
                || path == root.path()
                || path.contains(':')
            {
                return Err(OUTSIDE.into());
            }
        } else {
            validate(path, false)?;
            if !path[2..].split('/').all(ordinary) {
                return Err(OUTSIDE.into());
            }
        }
        let access = if connected_only {
            Access::ExistingOnly
        } else {
            Access::AllowConnect
        };
        self.dispatch(host, access, |wire| {
            if let Some(root) = root {
                root.verify(wire)?;
                root.verify_target(wire, path)?;
            }
            wire.check_directories(parent(path))?;
            if !wire.lstat(path)?.regular() {
                return Err("仅支持普通日志文件，不跟随软链接".into());
            }
            let h = wire.handle(packet::OPEN, path)?;
            let mut attrs = wire
                .request(packet::FSTAT, h.clone(), packet::ATTRS)?
                .ok_or(BAD)?;
            let info = attrs.attrs()?;
            attrs.end()?;
            if !info.regular() {
                return Err(CHANGED.into());
            }
            let size = info.size.ok_or("服务器未提供日志长度")?;
            let span = range(size);
            if span.start > span.end || span.end > size || span.end - span.start > LIMIT {
                return Err("日志分页范围无效".into());
            }
            if span.start > 0 {
                wire.log_slice(&h, 0..size.min(4096))?;
            }
            let data = wire.log_slice(&h, span)?;
            wire.close_handle(h)?;
            if let Some(root) = root {
                root.verify_target(wire, path)?;
            }
            Ok((size, data))
        })
        .map_err(|e| e.message())
    }
}

impl Channel {
    fn log_slice(&mut self, handle: &[u8], span: Range<u64>) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity((span.end - span.start) as usize);
        let mut pos = span.start;
        while pos < span.end {
            let want = (span.end - pos).min(32768) as u32;
            let mut body = handle.to_vec();
            body.extend_from_slice(&pos.to_be_bytes());
            body.extend_from_slice(&want.to_be_bytes());
            let mut reply = self
                .request(packet::READ, body, packet::DATA)?
                .ok_or(CHANGED)?;
            let bytes = reply.string()?;
            if bytes.is_empty() || bytes.len() > want as usize {
                return Err(BAD.into());
            }
            out.extend_from_slice(bytes);
            pos += bytes.len() as u64;
            reply.end()?;
        }
        if forge_project::binary_or_private(&out) {
            return Err(PRIVATE.into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn log_window_blocks_unsafe_paths_and_passive_reconnects() {
        let mut s = ReadSession::default();
        for path in [
            "/var/log/x",
            "./../x",
            "./.ssh/x",
            "./id_rsa",
            "./a/x:key",
            "./x.pem",
        ] {
            assert!(
                s.log_window("fixture", None, path, false, |_| panic!())
                    .is_err()
            );
        }
        assert!(
            s.log_window("fixture", None, "./x.log", true, |_| panic!())
                .is_err()
        );
        assert_eq!(s.connections(), 0);
    }

    #[test]
    #[ignore = "requires FORGETERM_TEST_SFTP_SERVER"]
    fn log_window_reads_ranges_tracks_growth_and_rechecks_project() {
        use std::{fs, path::PathBuf};
        let dir = crate::browser::Staging::new().unwrap();
        let home = dir.0.join("home");
        fs::create_dir(&home).unwrap();
        let folder = home.join("build");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("compile.log");
        let mut bytes = vec![b'x'; 2 * 1024 * 1024];
        bytes.extend_from_slice(b"last");
        fs::write(&path, &bytes).unwrap();
        let server = PathBuf::from(std::env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
        let mut s = ReadSession::local_fixture(&server, &home).unwrap();
        let root = s.resolve_project("fixture", "./build").unwrap();
        let name = "./build/compile.log";
        let (_, data) = s
            .log_window("fixture", Some(&root), name, true, |n| n - 65540..n)
            .unwrap();
        assert_eq!(data, bytes[bytes.len() - 65540..]);
        bytes.extend_from_slice(b"ERROR");
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            s.log_window("fixture", None, name, true, |n| n - 5..n)
                .unwrap()
                .1,
            b"ERROR"
        );
        assert!(
            s.log_window("fixture", Some(&root), "./other.log", false, |_| panic!())
                .is_err()
        );
        assert!(
            s.log_window("fixture", Some(&root), name, false, |n| 0..n)
                .is_err()
        );
        bytes[..16].copy_from_slice(b"PRIVATE KEY-----");
        fs::write(&path, bytes).unwrap();
        assert_eq!(
            s.log_window("fixture", None, name, false, |n| n - 5..n)
                .unwrap_err(),
            PRIVATE
        );
        s.reset();
        fs::remove_file(path).unwrap();
        fs::remove_dir(folder).unwrap();
        fs::remove_dir(home).unwrap();
    }
}
