//! Local hints for restoring explicitly confirmed read-only SFTP projects.
//! A hit does not authorize I/O. Re-resolve both roots on the live, strict
//! SFTP connection and compare them byte-for-byte before using the scope.
use crate::{backdrop, layout, links};
use forge_remote::browser::{valid_project_binding, valid_project_directory, valid_project_target};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const FILE: &str = "project-grants-v1";
const HEADER: &[u8] = b"ForgeTerm/ProjectGrants/1\n";
const LIMIT: usize = 256 * 1024;
const MAX_TOTAL: usize = 64;
const MAX_PER_HOST: usize = 16;
const INVALID: &str = "项目授权记录损坏或版本不兼容，已保留原文件，请重新确认项目";
const UNSAFE: &str = "项目授权记录的路径、链接或权限不安全，已停用自动恢复";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    pub host_id: String,
    pub physical: String,
    pub login: String,
}

fn host_id(host: &str) -> Result<String, String> {
    // Only parse the original destination. Never resolve aliases, read
    // credentials, run OpenSSH or use a mutable tab label as an identity.
    if host.len() > 512 {
        return Err("SSH 目标过长".into());
    }
    forge_remote::ssh(host)?;
    Ok(format!("{:x}", Sha256::digest(host.as_bytes())))
}

// Remote names are POSIX strings, including on a Windows client.
fn within(root: &str, path: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|tail| tail.starts_with('/'))
}

fn encode(grants: &[Grant]) -> Result<Vec<u8>, String> {
    let data = serde_json::to_vec(grants).map_err(|_| INVALID)?;
    let mut out = HEADER.to_vec();
    // Detect accidental corruption, including syntactically valid JSON changes.
    out.extend_from_slice(&Sha256::digest(&data));
    out.extend_from_slice(&data);
    Ok(out)
}

fn decode(bytes: &[u8]) -> Result<Vec<Grant>, String> {
    let (checksum, data) = bytes
        .strip_prefix(HEADER)
        .and_then(|b| b.split_at_checked(32))
        .ok_or(INVALID)?;
    if checksum != &Sha256::digest(data)[..] {
        return Err(INVALID.into());
    }
    let grants: Vec<Grant> = serde_json::from_slice(data).map_err(|_| INVALID)?;
    if grants.len() > MAX_TOTAL {
        return Err(INVALID.into());
    }
    for (i, g) in grants.iter().enumerate() {
        let mut peers = grants[..i].iter().filter(|p| p.host_id == g.host_id);
        if g.host_id.len() != 64
            || !g
                .host_id
                .bytes()
                .all(|b| matches!(b,b'0'..=b'9' | b'a'..=b'f'))
            || !valid_project_binding(&g.physical, &g.login)
            || peers.clone().count() >= MAX_PER_HOST
            || peers.any(|p| p.physical == g.physical)
        {
            return Err(INVALID.into());
        }
    }
    Ok(grants)
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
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
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !links::single_link(&file) {
        return Err(UNSAFE.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().map_err(|_| UNSAFE)?;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o7777 != 0o600 {
            return Err(UNSAFE.into());
        }
    }
    layout::read_limited(path, LIMIT)
}

struct Store<'a>(&'a Path);

impl Store<'_> {
    fn access<T>(
        &self,
        create: bool,
        op: impl FnOnce(&mut Vec<Grant>) -> Result<(T, bool), String>,
    ) -> Result<T, String> {
        let dir = self.0;
        backdrop::local(Path::new(layout::ordinary(dir)?)).map_err(|_| UNSAFE)?;
        layout::check_config_path(dir)?;
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        if !create && !path.try_exists().map_err(|_| UNSAFE)? {
            return op(&mut Vec::new()).map(|(value, _)| value);
        }
        let _lock = layout::lock(dir, create)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = dir.metadata().map_err(|_| UNSAFE)?;
            if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o022 != 0 {
                return Err(UNSAFE.into());
            }
        }
        layout::inspect(&path, true, true)?;
        let before = read(&path)?;
        let mut grants = before
            .as_deref()
            .map(decode)
            .transpose()?
            .unwrap_or_default();
        let (value, changed) = op(&mut grants)?;
        if changed {
            layout::commit_limited(dir, FILE, before.as_deref(), &encode(&grants)?, LIMIT)?;
        }
        Ok(value)
    }

    fn find(&self, host: &str, cwd: &str, target: &str) -> Result<Option<Grant>, String> {
        let id = host_id(host)?;
        if !valid_project_directory(cwd) || !valid_project_target(target) {
            return Ok(None);
        }
        self.access(false, |grants| {
            let found = grants
                .iter()
                .filter(|g| {
                    g.host_id == id && within(&g.physical, cwd) && within(&g.physical, target)
                })
                .max_by_key(|g| g.physical.len())
                .cloned();
            Ok((found, false))
        })
    }

    fn remember(&self, host: &str, physical: &str, login: &str) -> Result<(), String> {
        let id = host_id(host)?;
        if !valid_project_binding(physical, login) {
            return Err("请确认具体的远程项目目录，不能记住登录目录、上级目录或敏感路径".into());
        }
        self.access(true, |grants| {
            // Explicit re-confirmation replaces this one login binding only.
            if let Some(g) = grants
                .iter_mut()
                .find(|g| g.host_id == id && g.physical == physical)
            {
                if g.login == login {
                    return Ok(((), false));
                }
                g.login = login.to_owned();
            } else {
                if grants.len() >= MAX_TOTAL
                    || grants.iter().filter(|g| g.host_id == id).count() >= MAX_PER_HOST
                {
                    return Err("项目授权已满，请先清除不再使用的主机授权".into());
                }
                grants.push(Grant {
                    host_id: id,
                    physical: physical.into(),
                    login: login.into(),
                });
            }
            Ok(((), true))
        })
    }

    fn forget(&self, host: &str) -> Result<(), String> {
        let id = host_id(host)?;
        self.access(false, |grants| {
            let count = grants.len();
            grants.retain(|g| g.host_id != id);
            Ok(((), grants.len() != count))
        })
    }
}

pub(crate) fn find(host: &str, cwd: &str, target: &str) -> Result<Option<Grant>, String> {
    Store(&layout::config_directory()?).find(host, cwd, target)
}

pub(crate) fn remember(host: &str, physical: &str, login: &str) -> Result<(), String> {
    Store(&layout::config_directory()?).remember(host, physical, login)
}

pub(crate) fn forget(host: &str) -> Result<(), String> {
    Store(&layout::config_directory()?).forget(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "tester@fixture.invalid:2222";
    const LOGIN: &str = "/home/tester";
    const ROOT: &str = "/mnt/build";
    const CHILD: &str = "/mnt/build/内核";
    const SOURCE: &str = "/mnt/build/内核/src/main.c";

    fn profile(test: impl FnOnce(Store<'_>)) {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        test(Store(&dir));
    }

    #[test]
    fn both_paths_must_belong_to_the_same_case_sensitive_subtree() {
        profile(|store| {
            assert_eq!(store.find(HOST, CHILD, SOURCE).unwrap(), None);
            assert!(!store.0.join(FILE).exists());
            store.remember(HOST, CHILD, LOGIN).unwrap();
            store.remember(HOST, ROOT, LOGIN).unwrap();
            store.remember(HOST, "/mnt/other", LOGIN).unwrap();
            let hit = store.find(HOST, CHILD, SOURCE).unwrap().unwrap();
            assert_eq!(hit.physical, CHILD);
            assert_eq!(hit.login, LOGIN);
            assert_eq!(
                store.find(HOST, ROOT, SOURCE).unwrap().unwrap().physical,
                ROOT
            );
            for outside in [
                "/mnt/other",
                "/mnt/Build",
                "/mnt/build-old",
                "/mnt/build/../build",
                "/mnt/build/.ssh/config",
                "/mnt/build/.env",
                "/mnt/build//a",
                "/mnt/build/\u{202e}a",
                "./src",
            ] {
                assert_eq!(store.find(HOST, outside, SOURCE).unwrap(), None);
                assert_eq!(store.find(HOST, CHILD, outside).unwrap(), None);
            }
        });
    }

    #[test]
    fn forget_and_reconfirmation_are_bound_to_the_exact_destination() {
        profile(|store| {
            store.remember(HOST, ROOT, LOGIN).unwrap();
            store.remember(HOST, CHILD, LOGIN).unwrap();
            store.remember(HOST, CHILD, "/new/login").unwrap();
            assert_eq!(
                store.find(HOST, CHILD, SOURCE).unwrap().unwrap().login,
                "/new/login"
            );
            assert_eq!(
                store.find(HOST, ROOT, SOURCE).unwrap().unwrap().login,
                LOGIN
            );
            let hosts = [
                "tester@fixture.invalid",
                "tester@Fixture.invalid:2222",
                "other@fixture.invalid:2222",
            ];
            for other in hosts {
                assert_eq!(store.find(other, ROOT, SOURCE).unwrap(), None);
                store.remember(other, ROOT, LOGIN).unwrap();
            }
            let bytes = fs::read(store.0.join(FILE)).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("fixture.invalid"));
            store.forget(HOST).unwrap();
            assert_eq!(store.find(HOST, CHILD, SOURCE).unwrap(), None);
            for other in hosts {
                assert!(store.find(other, CHILD, SOURCE).unwrap().is_some());
            }
        });
    }

    #[test]
    fn rejects_broad_roots_bad_logins_and_limit_overflow_without_eviction() {
        profile(|store| {
            for root in [
                "/",
                "/mnt",
                LOGIN,
                "/mnt/.git",
                "/etc/ssh",
                "/mnt/../tmp",
                "./project",
            ] {
                assert!(store.remember(HOST, root, LOGIN).is_err());
            }
            assert!(store.remember(HOST, ROOT, CHILD).is_err());
            assert!(store.remember(HOST, ROOT, "relative").is_err());
            assert!(store.remember("user:secret@fixture", ROOT, LOGIN).is_err());
            assert!(!store.0.join(FILE).exists());
            for i in 0..MAX_PER_HOST {
                store.remember(HOST, &format!("/mnt/p{i}"), "/").unwrap();
            }
            store.remember(HOST, "/mnt/p0", "/").unwrap();
            let before = fs::read(store.0.join(FILE)).unwrap();
            assert!(store.remember(HOST, ROOT, LOGIN).is_err());
            assert_eq!(fs::read(store.0.join(FILE)).unwrap(), before);
        });
    }

    #[test]
    fn refuses_busy_linked_or_corrupt_state_without_overwriting_it() {
        profile(|store| {
            store.remember(HOST, ROOT, LOGIN).unwrap();
            let path = store.0.join(FILE);
            let lock = layout::lock(store.0, false).unwrap();
            assert!(store.forget(HOST).is_err());
            drop(lock);
            let link = store.0.join("linked");
            fs::hard_link(&path, &link).unwrap();
            assert!(store.find(HOST, ROOT, SOURCE).is_err());
            fs::remove_file(link).unwrap();
            let mut bytes = fs::read(&path).unwrap();
            let records = decode(&bytes).unwrap();
            assert!(decode(&encode(&[records[0].clone(), records[0].clone()]).unwrap()).is_err());
            bytes[HEADER.len()] ^= 1;
            fs::write(&path, &bytes).unwrap();
            assert!(store.find(HOST, ROOT, SOURCE).is_err());
            assert!(store.remember(HOST, CHILD, LOGIN).is_err());
            assert!(store.forget(HOST).is_err());
            assert_eq!(fs::read(path).unwrap(), bytes);
        });
    }
}
