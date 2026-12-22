//! Only an explicit project selection may traverse a symlink. Keep the
//! original spelling solely for revalidation; all actual I/O uses the
//! resolved path, with the same LSTAT/FSTAT checks as the ordinary browser.
mod log;

use super::{
    Access, BAD, Channel, Entry, PATH_ERROR, ReadSession, Result, directory, packet, read_retry,
    valid_component, validate_hint_file,
};

const OUTSIDE: &str = "请选择具体项目目录，不能使用根目录、登录目录、其上级或敏感路径";
const CHANGED: &str = "SFTP 登录目录或项目实际路径已变化，请重新确认项目";
const LIMIT: usize = 1024;
const DEPTH: usize = 48;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectRoot {
    host: String,
    login: String,
    selected: String,
    physical: String,
    path: String,
}

fn public(part: &str) -> bool {
    part.len() <= 255
        && part.trim() == part
        && forge_project::public_name(part)
        && !matches!(
            part.to_ascii_lowercase().as_str(),
            ".netrc"
                | ".git-credentials"
                | ".docker"
                | ".kube"
                | ".azure"
                | ".password-store"
                | ".bash_history"
                | ".zsh_history"
        )
}

fn ordinary(part: &str) -> bool {
    public(part) && valid_component(part)
}

fn directory_path(path: &str) -> bool {
    let Some(parts) = path.strip_prefix('/').or_else(|| path.strip_prefix("./")) else {
        return false;
    };
    path.len() <= LIMIT
        && !(path.starts_with('/')
            && matches!(
                parts.split('/').next(),
                Some("dev" | "proc" | "sys" | "etc")
            ))
        && parts
            .split('/')
            .enumerate()
            .all(|(n, part)| n < DEPTH && ordinary(part))
}

fn selection(hint: &str) -> std::result::Result<String, String> {
    if hint.is_empty() || hint.len() > LIMIT || hint.contains("//") {
        return Err(PATH_ERROR.into());
    }
    let hint = hint.strip_suffix('/').unwrap_or(hint);
    let normalized = if hint.starts_with('/') {
        hint.to_owned()
    } else {
        let rest = hint
            .strip_prefix("~/")
            .or_else(|| hint.strip_prefix("./"))
            .unwrap_or(hint);
        format!("./{rest}")
    };
    if !directory_path(&normalized) {
        return Err(PATH_ERROR.into());
    }
    Ok(normalized)
}

fn child<'a>(parent: &str, path: &'a str) -> Option<&'a str> {
    path.strip_prefix(parent.trim_end_matches('/'))?
        .strip_prefix('/')
}

/// Lexical filters for untrusted hints and persisted grants. They cannot
/// construct a capability without a fresh server-side resolution.
pub fn valid_project_directory(path: &str) -> bool {
    path.strip_prefix('/')
        .is_some_and(|tail| tail.contains('/'))
        && directory_path(path)
}

pub fn valid_project_binding(physical: &str, login: &str) -> bool {
    valid_project_directory(physical)
        && (login == "/" || (login.starts_with('/') && directory_path(login)))
        && physical != login
        && child(physical, login).is_none()
        && (login != "/" || physical.len() < LIMIT)
}

fn valid_leaf(leaf: &str) -> bool {
    if !leaf.contains(':') {
        return ordinary(leaf);
    }
    leaf.len() <= 255
        && leaf.split(':').all(public)
        && validate_hint_file(&format!("./{leaf}")).is_ok()
}

pub fn valid_project_target(path: &str) -> bool {
    if !path.contains(':') {
        return valid_project_directory(path);
    }
    path.len() <= LIMIT
        && path.matches('/').count() <= DEPTH
        && path
            .rsplit_once('/')
            .is_some_and(|(dir, leaf)| valid_project_directory(dir) && valid_leaf(leaf))
}

impl ProjectRoot {
    fn bind(host: &str, login: String, selected: &str, physical: String) -> Result<Self> {
        if !valid_project_binding(&physical, &login) {
            return Err(OUTSIDE.into());
        }
        let path = match child(&login, &physical) {
            Some(relative) => {
                let path = format!("./{relative}");
                super::validate(&path, false)?;
                path
            }
            None => physical.clone(),
        };
        Ok(Self {
            host: host.into(),
            login,
            selected: selected.into(),
            physical,
            path,
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn login(&self) -> &str {
        &self.login
    }
    pub fn physical(&self) -> &str {
        &self.physical
    }
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Only a lexical check. Network operations revalidate the binding.
    pub fn contains(&self, path: &str) -> bool {
        if path == self.path {
            return true;
        }
        let Some(tail) = child(&self.path, path) else {
            return false;
        };
        if path.len() > LIMIT
            || self.physical.len() + 1 + tail.len() > LIMIT
            || self.physical.matches('/').count() + tail.split('/').count() > DEPTH
        {
            return false;
        }
        let mut parts = tail.split('/');
        let leaf = parts.next_back().unwrap_or_default();
        parts.all(ordinary) && valid_leaf(leaf)
    }

    fn verify(&self, wire: &mut Channel) -> Result<()> {
        if wire.login_directory()? != self.login
            || wire.project_realpath(&self.selected)? != self.physical
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    // A second canonical check before releasing the result detects a changed
    // mapping during enumeration/read. SFTP v3 cannot offer atomic openat.
    fn verify_target(&self, wire: &mut Channel, path: &str) -> Result<()> {
        let suffix = path.strip_prefix(&self.path).ok_or(OUTSIDE)?;
        let actual = wire.project_realpath(path)?;
        if actual.strip_prefix(&self.physical) != Some(suffix) {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}

impl Channel {
    fn project_realpath(&mut self, path: &str) -> Result<String> {
        let mut body = Vec::new();
        packet::put(&mut body, path.as_bytes());
        let reply = self
            .request(packet::REALPATH, body, packet::NAME)?
            .ok_or(BAD)?;
        directory::realpath_name(reply).map(str::to_owned)
    }
}

impl ReadSession {
    /// Resolve an explicitly selected folder. The caller must present the
    /// physical identity for approval before using or restoring this scope.
    pub fn resolve_project(
        &mut self,
        host: &str,
        hint: &str,
    ) -> std::result::Result<ProjectRoot, String> {
        let selected = selection(hint)?;
        read_retry(|| {
            self.run(host, |wire| {
                let login = wire.login_directory()?;
                if selected == login || child(&selected, &login).is_some() {
                    return Err(OUTSIDE.into());
                }
                let physical = wire.project_realpath(&selected)?;
                let root = ProjectRoot::bind(host, login, &selected, physical)?;
                wire.check_directories(root.path())?;
                Ok(root)
            })
        })
    }

    pub fn project_list(
        &mut self,
        root: &ProjectRoot,
        path: &str,
    ) -> std::result::Result<Vec<Entry>, String> {
        read_retry(|| self.project_list_once(root, path, Access::AllowConnect))
    }

    /// A background refresh may reuse this host's live channel only. In
    /// particular a disconnect or an idle timeout must not start a new login.
    pub fn project_list_connected(
        &mut self,
        root: &ProjectRoot,
        path: &str,
    ) -> std::result::Result<Vec<Entry>, String> {
        self.project_list_once(root, path, Access::ExistingOnly)
            .map_err(|e| e.message())
    }

    fn project_list_once(
        &mut self,
        root: &ProjectRoot,
        path: &str,
        access: Access,
    ) -> Result<Vec<Entry>> {
        if !root.contains(path) || path.contains(':') {
            return Err(OUTSIDE.into());
        }
        self.dispatch(root.host(), access, |wire| {
            root.verify(wire)?;
            let mut entries = wire.list(path)?;
            root.verify_target(wire, path)?;
            let used = (root.physical.len() + path.len() - root.path.len()).max(path.len());
            let depth =
                root.physical.matches('/').count() + path[root.path.len()..].matches('/').count();
            entries.retain(|entry| {
                depth < DEPTH && used + 1 + entry.name.len() <= LIMIT && public(&entry.name)
            });
            Ok(entries)
        })
    }

    pub fn project_read(
        &mut self,
        root: &ProjectRoot,
        path: &str,
    ) -> std::result::Result<String, String> {
        if !root.contains(path) || path == root.path() {
            return Err(OUTSIDE.into());
        }
        read_retry(|| {
            self.run(root.host(), |wire| {
                root.verify(wire)?;
                let text = wire.read_literal(path)?;
                root.verify_target(wire, path)?;
                if forge_project::binary_or_private(text.as_bytes()) {
                    return Err("不能读取二进制文件或私钥".into());
                }
                Ok(text)
            })
        })
    }
}

mod upload;
pub use upload::ProjectUpload;

#[cfg(test)]
mod tests;
