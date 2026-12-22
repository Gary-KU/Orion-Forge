//! Home shortcuts are data only. Never serialize a destination, command,
//! credential, remote path, or project grant. Resolve host IDs at activation.
use crate::{
    backdrop,
    hosts::{self, HostEntry},
    layout,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX: usize = 5;
const FILE: &str = "recents-v1";
const HEADER: &[u8] = b"ForgeTerm/Recents/1\n";
const INVALID: &str = "最近记录无效，已保留原文件";

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum Entry {
    Host(String),
    Project(PathBuf),
    File(PathBuf),
}

#[derive(Default)]
pub(crate) struct Recents {
    pub(crate) items: Vec<Entry>,
    // Only merge actions from this window, never its stale startup list.
    touched: Vec<Entry>,
    initial: Vec<Entry>,
    cleared: bool,
}

fn local_path(path: &Path) -> Option<&Path> {
    let path = Path::new(layout::ordinary(path).ok()?);
    if path.components().any(|c| {
        let name = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        matches!(
            name.as_str(),
            ".ssh" | ".gnupg" | ".aws" | ".env" | ".netrc"
        ) || name.starts_with(".env.")
            || matches!(
                name.as_str(),
                "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519"
            )
            || [".key", ".pem", ".p12", ".pfx", ".ppk"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
    }) {
        return None;
    }
    Some(path)
}

impl Entry {
    fn valid(&self) -> bool {
        match self {
            Self::Host(id) => hosts::valid_id(id),
            Self::Project(path) | Self::File(path) => local_path(path) == Some(path.as_path()),
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) | (Self::Project(a), Self::Project(b)) => {
                layout::local_key(a) == layout::local_key(b)
            }
            _ => self == other,
        }
    }

    pub(crate) fn host<'a>(&self, hosts: &'a [HostEntry]) -> Option<&'a HostEntry> {
        let Self::Host(id) = self else { return None };
        hosts.iter().find(|e| !e.hidden && e.id == *id)
    }
}

fn touch(list: &mut Vec<Entry>, item: Entry) {
    list.retain(|e| !e.same(&item));
    list.insert(0, item);
    list.truncate(MAX);
}

type Snapshot = (Vec<Entry>, Option<Vec<u8>>);

fn read(dir: &Path) -> Result<Snapshot, String> {
    let path = dir.join(FILE);
    layout::inspect(&path, true, true)?;
    let Some(bytes) = layout::read_limited(&path, 48 * 1024)? else {
        return Ok((Vec::new(), None));
    };
    let items: Vec<Entry> =
        serde_json::from_slice(bytes.strip_prefix(HEADER).ok_or(INVALID)?).map_err(|_| INVALID)?;
    if items.len() > MAX
        || items
            .iter()
            .enumerate()
            .any(|(i, item)| !item.valid() || items[..i].iter().any(|entry| item.same(entry)))
    {
        return Err(INVALID.into());
    }
    Ok((items, Some(bytes)))
}

impl Recents {
    pub(crate) fn load() -> Result<Self, String> {
        let (items, _) = read(&layout::config_directory()?)?;
        Ok(Self {
            initial: items.clone(),
            items,
            ..Self::default()
        })
    }

    pub(crate) fn ssh_id(&self) -> Option<&str> {
        self.items.iter().find_map(|e| match e {
            Entry::Host(id) => Some(id.as_str()),
            _ => None,
        })
    }

    fn add(&mut self, item: Entry) {
        touch(&mut self.items, item.clone());
        touch(&mut self.touched, item);
    }

    pub(crate) fn host(&mut self, entries: &[HostEntry], name: &str, destination: &str) {
        if let Some(host) = entries.iter().find(|h| {
            !h.hidden && h.label == name && h.destination == destination && hosts::valid_id(&h.id)
        }) {
            self.add(Entry::Host(host.id.clone()));
        }
    }

    pub(crate) fn file(&mut self, path: &Path) {
        if let Some(path) = local_path(path)
            && backdrop::local(path).is_ok()
        {
            self.add(Entry::File(path.to_owned()));
        }
    }

    pub(crate) fn project(&mut self, path: &Path) {
        if let Some(path) = local_path(path)
            && backdrop::local(path).is_ok()
        {
            self.add(Entry::Project(path.to_owned()));
        }
    }

    pub(crate) fn clear(&mut self) {
        self.cleared = true;
        self.items.clear();
        self.touched.clear();
    }

    pub(crate) fn save(&self) -> Result<(), String> {
        self.save_at(&layout::config_directory()?)
    }

    fn save_at(&self, dir: &Path) -> Result<(), String> {
        if self.touched.is_empty() && !self.cleared {
            return Ok(());
        }
        let _guard = layout::lock(dir, true)?;
        let (mut items, before) = read(dir)?;
        if self.cleared {
            items.retain(|e| !self.initial.iter().any(|f| f.same(e)));
        }
        for item in self.touched.iter().rev() {
            touch(&mut items, item.clone());
        }
        let mut bytes = HEADER.to_vec();
        serde_json::to_writer(&mut bytes, &items).map_err(|_| INVALID)?;
        if before.as_deref() == Some(&bytes) || (before.is_none() && items.is_empty()) {
            return Ok(());
        }
        layout::commit(dir, FILE, before.as_deref(), &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, FILE, HEADER, HostEntry, MAX, Recents, read};
    use std::fs;

    #[test]
    fn shortcuts_follow_current_host_book_without_saving_destinations() {
        let mut host = HostEntry {
            id: "alias:board".into(),
            imported: true,
            hidden: false,
            modified: false,
            label: "board".into(),
            destination: "dev@board:2244".into(),
        };
        let mut state = Recents::default();
        state.host(&[], "board", &host.destination);
        assert!(state.items.is_empty());
        state.host(std::slice::from_ref(&host), "board", &host.destination);
        assert_eq!(state.ssh_id(), Some("alias:board"));
        let dir = tempfile::tempdir().unwrap();
        state.save_at(dir.path()).unwrap();
        assert!(
            !fs::read_to_string(dir.path().join(FILE))
                .unwrap()
                .contains("dev@")
        );
        host.hidden = true;
        assert!(state.items[0].host(&[host]).is_none());
        assert!(state.items[0].host(&[]).is_none());
    }

    #[test]
    fn shortcuts_merge_under_lock_without_clobbering_other_windows_or_invalid_data() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut state = Recents::default();
        for i in 0..10 {
            state.file(&root.join(format!("main{i}.rs")));
        }
        state.file(&root.join("main7.rs"));
        assert_eq!(state.items.len(), MAX);
        assert_eq!(state.items[0], Entry::File(root.join("main7.rs")));
        state.save_at(root).unwrap();
        state.initial = read(root).unwrap().0;
        let mut other = Recents::default();
        other.project(root);
        other.save_at(root).unwrap();
        state.clear();
        state.save_at(root).unwrap();
        assert_eq!(read(root).unwrap().0, [Entry::Project(root.to_owned())]);
        let path = root.join(FILE);
        fs::write(&path, "damaged").unwrap();
        assert!(other.save_at(root).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "damaged");
    }

    #[test]
    fn shortcuts_exclude_sensitive_and_unsafe_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = Recents::default();
        for path in [
            ".ssh/config",
            "id_rsa",
            ".env.local",
            "secret.PEM",
            "../outside",
        ] {
            state.file(&dir.path().join(path));
        }
        assert!(state.items.is_empty());
    }

    #[test]
    fn shortcuts_reject_raw_destinations_duplicates_and_relative_paths_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        for json in [
            r#"[{"Host":"user@board:2222"}]"#,
            r#"[{"Host":"alias:board -oProxyCommand=other"}]"#,
            r#"[{"Host":"alias:board"},{"Host":"alias:board"}]"#,
            r#"[{"Project":"../wrong-root"}]"#,
        ] {
            fs::write(dir.path().join(FILE), [HEADER, json.as_bytes()].concat()).unwrap();
            assert!(read(dir.path()).is_err());
        }
    }
}
