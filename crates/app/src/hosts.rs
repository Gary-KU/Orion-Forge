//! ForgeTerm's local SSH sidebar. Imported names come from the caller only.
//! Store explicit overrides, order and hidden flags, never a copy of OpenSSH config.
use crate::layout;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    hash::{BuildHasher, RandomState},
    path::Path,
    sync::Arc,
};

const FILE: &str = "ssh-hosts-v1";
const MAGIC: &str = "ForgeTerm/Hosts/1";
const INVALID: &str = "SSH 主机列表损坏或版本不兼容，已保留原文件";
const STALE: &str = "找不到这台 SSH 主机，请刷新列表";
const DUPLICATE: &str = "主机名称已使用，请换一个名称";
const MAX_ROWS: usize = 2048;
const MAX_ORDER: usize = 8192;
const MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostEntry {
    pub id: String,
    pub label: String,
    pub destination: String,
    pub imported: bool,
    pub hidden: bool,
    pub modified: bool,
}

#[derive(Clone, Debug)]
struct Record {
    hidden: bool,
    // None means a hidden alias that follows its original casing and target.
    edit: Option<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HostBook {
    records: BTreeMap<String, Record>,
    order: Vec<String>,
    // Clones share the immutable bytes but advance their snapshots separately.
    snapshot: RefCell<Option<Arc<[u8]>>>,
}

// Same grammar as forge_remote::aliases. Do not probe ssh.exe on every render.
fn alias_name(name: &str) -> bool {
    name.len() <= 253
        && name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn alias_id(id: &str) -> bool {
    id.strip_prefix("alias:")
        .is_some_and(|s| alias_name(s) && !s.bytes().any(|b| b.is_ascii_uppercase()))
}

pub(crate) fn valid_id(id: &str) -> bool {
    alias_id(id)
        || id.strip_prefix("local:").is_some_and(|s| {
            s.len() == 32
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

fn validate(label: &str, destination: &str) -> Result<(), String> {
    if label.trim() != label
        || label.len() > 320
        || !label.chars().any(char::is_alphanumeric)
        || label.chars().any(|c| {
            c.is_control()
                || matches!(c,
            '|' | '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' |
            '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fffd}')
        })
    {
        return Err("名称应含文字或数字，最多 320 字节，不能有首尾空格、竖线或控制字符".into());
    }
    if destination.len() > 512 {
        return Err("SSH 目标过长".into());
    }
    forge_remote::ssh(destination).map(|_| ())
}

impl HostBook {
    pub(crate) fn entries(&self, aliases: &[String]) -> Vec<HostEntry> {
        let mut result = Vec::new();
        let mut names = HashSet::new();
        let unique = |base: &str, names: &mut HashSet<String>| {
            let mut display = base.to_owned();
            let mut n = 1;
            while !names.insert(display.to_lowercase()) {
                display = format!("{base} (SSH {n})");
                n += 1;
            }
            display
        };
        // Local rows own their chosen labels first. A hidden imported row
        // may carry the same old label; when restored it is displayed with a
        // suffix instead of blocking reuse after the user deleted a host.
        for (id, record) in &self.records {
            if id.starts_with("local:")
                && let Some((label, destination)) = &record.edit
            {
                let label = unique(label, &mut names);
                result.push(HostEntry {
                    id: id.clone(),
                    label,
                    destination: destination.clone(),
                    imported: false,
                    hidden: false,
                    modified: false,
                });
            }
        }
        let mut seen = HashSet::new();
        for alias in aliases.iter().filter(|s| alias_name(s)) {
            let id = format!("alias:{}", alias.to_ascii_lowercase());
            if !seen.insert(id.clone()) {
                continue;
            }
            let record = self.records.get(&id);
            let edit = record.and_then(|r| r.edit.as_ref());
            let (base, destination) = match edit {
                Some(pair) => (pair.0.clone(), pair.1.clone()),
                None => (alias.clone(), alias.clone()),
            };
            let label = unique(&base, &mut names);
            result.push(HostEntry {
                id,
                label,
                destination,
                imported: true,
                hidden: record.is_some_and(|r| r.hidden),
                modified: edit.is_some(),
            });
        }
        let rank: HashMap<_, _> = self
            .order
            .iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        result.sort_by_cached_key(|e| match rank.get(&e.id) {
            Some(&i) => (i, String::new()),
            None => (usize::MAX, e.label.to_lowercase()),
        });
        result
    }

    /// The caller provides exactly the visible rows. Preserve the slots of
    /// hidden or temporarily absent aliases, including their overrides.
    pub(crate) fn reorder(
        &mut self,
        ordered_ids: &[String],
        aliases: &[String],
    ) -> Result<(), String> {
        let entries = self.entries(aliases);
        let visible: HashSet<_> = entries
            .iter()
            .filter(|e| !e.hidden)
            .map(|e| &e.id)
            .collect();
        let requested: HashSet<_> = ordered_ids.iter().collect();
        if requested != visible || ordered_ids.len() != visible.len() {
            return Err("主机列表已变化，请重新排序".into());
        }
        let known: HashSet<_> = self.order.iter().collect();
        let slots = self.order.iter().chain(
            entries
                .iter()
                .map(|e| &e.id)
                .filter(|id| !known.contains(id)),
        );
        let mut next = ordered_ids.iter();
        let order: Vec<String> = slots
            .map(|id| {
                if visible.contains(id) {
                    next.next()
                        .expect("each visible id occupies exactly one slot")
                        .clone()
                } else {
                    id.clone()
                }
            })
            .collect();
        if order.len() > MAX_ORDER {
            return Err("主机数量过多，无法保存排序".into());
        }
        self.order = order;
        Ok(())
    }

    fn imported<'a>(id: &str, aliases: &'a [String]) -> Result<&'a str, String> {
        if !alias_id(id) {
            return Err(STALE.into());
        }
        let name = id.strip_prefix("alias:").ok_or(STALE)?;
        aliases
            .iter()
            .find(|s| alias_name(s) && s.eq_ignore_ascii_case(name))
            .map(String::as_str)
            .ok_or_else(|| STALE.into())
    }

    fn put(&mut self, id: String, record: Record) -> Result<(), String> {
        if !record.hidden && record.edit.is_none() {
            self.records.remove(&id);
            return Ok(());
        }
        if self.records.len() >= MAX_ROWS && !self.records.contains_key(&id) {
            return Err("SSH 主机配置已满，请先删除不需要的自建主机".into());
        }
        self.records.insert(id, record);
        Ok(())
    }

    pub(crate) fn upsert(
        &mut self,
        id: Option<&str>,
        label: &str,
        destination: &str,
        aliases: &[String],
    ) -> Result<(), String> {
        validate(label, destination)?;
        let entries = self.entries(aliases);
        let key = label.to_lowercase();
        if entries
            .iter()
            .any(|e| !e.hidden && Some(e.id.as_str()) != id && e.label.to_lowercase() == key)
        {
            return Err(DUPLICATE.into());
        }
        let (id, hidden, original) = if let Some(id) = id {
            let entry = entries.iter().find(|e| e.id == id).ok_or(STALE)?;
            let original = if entry.imported {
                let alias = Self::imported(id, aliases)?;
                alias == label && alias == destination
            } else {
                false
            };
            (id.to_owned(), entry.hidden, original)
        } else {
            let state = RandomState::new();
            let id = format!("local:{:016x}{:016x}", state.hash_one(0), state.hash_one(1));
            if self.records.contains_key(&id) {
                return Err("主机编号冲突，请重试".into());
            }
            (id, false, false)
        };
        self.put(
            id,
            Record {
                hidden,
                edit: (!original).then(|| (label.to_owned(), destination.to_owned())),
            },
        )
    }

    pub(crate) fn remove(&mut self, id: &str, aliases: &[String]) -> Result<(), String> {
        if id.starts_with("local:") {
            self.records.remove(id).ok_or(STALE)?;
            self.order.retain(|item| item != id);
            return Ok(());
        }
        Self::imported(id, aliases)?;
        let edit = self.records.get(id).and_then(|r| r.edit.clone());
        self.put(id.into(), Record { hidden: true, edit })
    }

    pub(crate) fn restore(&mut self, id: &str, aliases: &[String]) -> Result<(), String> {
        Self::imported(id, aliases)?;
        let row = self
            .records
            .get(id)
            .filter(|r| r.hidden)
            .ok_or("此主机未隐藏")?;
        self.put(
            id.into(),
            Record {
                hidden: false,
                edit: row.edit.clone(),
            },
        )
    }

    pub(crate) fn reset(&mut self, id: &str, aliases: &[String]) -> Result<(), String> {
        let alias = Self::imported(id, aliases)?;
        self.upsert(Some(id), alias, alias, aliases)
    }

    fn encode(&self) -> Result<Vec<u8>, String> {
        use std::fmt::Write;
        let mut text = format!("{MAGIC}\t{}\t{}\n", self.records.len(), self.order.len());
        for (id, row) in &self.records {
            let (label, target) = row
                .edit
                .as_ref()
                .map_or(("", ""), |(l, d)| (l.as_str(), d.as_str()));
            writeln!(text, "{id}\t{}\t{label}\t{target}", u8::from(row.hidden)).unwrap();
            if text.len() > MAX_BYTES {
                return Err("SSH 主机配置超过 512 KiB".into());
            }
        }
        for id in &self.order {
            writeln!(text, "{id}").unwrap();
            if text.len() > MAX_BYTES {
                return Err("SSH 主机配置超过 512 KiB".into());
            }
        }
        Ok(text.into_bytes())
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut book = Self::default();
        let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        let mut lines = text.strip_suffix('\n').ok_or(INVALID)?.split('\n');
        let (magic, count) = lines
            .next()
            .and_then(|s| s.split_once('\t'))
            .ok_or(INVALID)?;
        let (count, order_count) = count.split_once('\t').ok_or(INVALID)?;
        let count = count.parse::<usize>().map_err(|_| INVALID)?;
        let order_count = order_count.parse::<usize>().map_err(|_| INVALID)?;
        if magic != MAGIC || count > MAX_ROWS || order_count > MAX_ORDER {
            return Err(INVALID.into());
        }
        for line in lines.by_ref().take(count) {
            let mut fields = line.split('\t');
            let id = fields.next().ok_or(INVALID)?;
            let hidden = match fields.next() {
                Some("0") => false,
                Some("1") => true,
                _ => return Err(INVALID.into()),
            };
            let label = fields.next().ok_or(INVALID)?;
            let target = fields.next().ok_or(INVALID)?;
            if fields.next().is_some()
                || book.records.len() >= count
                || book.records.contains_key(id)
            {
                return Err(INVALID.into());
            }
            if !valid_id(id) || (hidden && !alias_id(id)) {
                return Err(INVALID.into());
            }
            let edit = if hidden && label.is_empty() && target.is_empty() {
                None
            } else {
                validate(label, target).map_err(|_| INVALID)?;
                Some((label.to_owned(), target.to_owned()))
            };
            book.put(id.into(), Record { hidden, edit })?;
        }
        let mut ordered = HashSet::new();
        for id in lines {
            if book.order.len() >= order_count
                || !ordered.insert(id)
                || (!alias_id(id) && !book.records.contains_key(id))
            {
                return Err(INVALID.into());
            }
            book.order.push(id.to_owned());
        }
        if book.records.len() != count || book.order.len() != order_count {
            return Err(INVALID.into());
        }
        Ok(book)
    }

    fn load_at(dir: &Path) -> Result<Self, String> {
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        let Some(bytes) = layout::read_bytes(&path)? else {
            return Ok(Self::default());
        };
        let book = Self::decode(&bytes)?;
        book.snapshot.replace(Some(bytes.into()));
        Ok(book)
    }

    pub(crate) fn load() -> Result<Self, String> {
        Self::load_at(&layout::config_directory()?)
    }

    fn save_at(&self, dir: &Path) -> Result<(), String> {
        let _guard = layout::lock(dir, true)?;
        let current = layout::read_bytes(&dir.join(FILE))?;
        if current.as_deref() != self.snapshot.borrow().as_deref() {
            return Err("SSH 主机列表已在其他窗口修改，请重新加载后再试".into());
        }
        let next = self.encode()?;
        if current.as_deref() != Some(next.as_slice()) {
            layout::commit(dir, FILE, current.as_deref(), &next)?;
            self.snapshot.replace(Some(next.into()));
        }
        Ok(())
    }

    pub(crate) fn save(&self) -> Result<(), String> {
        self.save_at(&layout::config_directory()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn labels(book: &HostBook, aliases: &[String]) -> Vec<String> {
        book.entries(aliases)
            .into_iter()
            .map(|entry| entry.label)
            .collect()
    }

    #[test]
    fn alias_edits_are_local_reversible_and_survive_hidden_state() {
        let mut book = HostBook::default();
        let aliases = ["Build", "build", "*", "-oBad"].map(String::from);
        assert_eq!(labels(&book, &aliases), ["Build"]);
        let id = book.entries(&aliases)[0].id.clone();
        book.upsert(Some(&id), "编译机", "user@[::1]:2222", &aliases)
            .unwrap();
        book.remove(&id, &aliases).unwrap();
        let mut book = HostBook::decode(&book.encode().unwrap()).unwrap();
        let entries = book.entries(&aliases);
        assert!(entries[0].modified && entries[0].imported && entries[0].hidden);
        assert!(book.entries(&[]).is_empty());
        assert!(book.restore(&id, &[]).is_err());
        let aliases = ["BUILD".to_owned()];
        book.restore(&id, &aliases).unwrap();
        let restored = book.entries(&aliases).remove(0);
        assert_eq!(restored.id, id);
        assert!(!restored.hidden);
        assert_eq!(restored.label, "编译机");
        assert_eq!(restored.destination, "user@[::1]:2222");
        book.reset(&id, &aliases).unwrap();
        let default = book.entries(&aliases).remove(0);
        assert_eq!(default.label, "BUILD");
        assert_eq!(default.destination, "BUILD");
        assert!(!default.modified);
        assert!(book.records.is_empty());
    }

    #[test]
    fn invalid_names_targets_and_duplicate_labels_leave_entries_unchanged() {
        let mut book = HostBook::default();
        let aliases = ["Build".to_owned()];
        book.remove("alias:build", &aliases).unwrap();
        let original = book.entries(&aliases);
        for bad in ["", "  ", " x", "a|b", "a\tb", "a\nb", "a\u{202e}b"] {
            assert!(book.upsert(None, bad, "host", &aliases).is_err(), "{bad:?}");
        }
        // A hidden imported alias must not reserve its old label forever.
        book.upsert(None, "BUILD", "host", &aliases).unwrap();
        let after_reuse = book.entries(&aliases);
        let local_id = after_reuse.iter().find(|e| !e.imported).unwrap().id.clone();
        assert_eq!(
            after_reuse
                .iter()
                .filter(|e| !e.hidden)
                .map(|e| e.label.to_lowercase())
                .collect::<HashSet<_>>(),
            HashSet::from(["build".to_owned()])
        );
        book.restore("alias:build", &aliases).unwrap();
        let restored = book.entries(&aliases);
        let visible: Vec<_> = restored.iter().filter(|e| !e.hidden).collect();
        assert_eq!(visible.len(), 2);
        assert_ne!(visible[0].label, visible[1].label);
        book.remove("alias:build", &aliases).unwrap();
        book.remove(&local_id, &aliases).unwrap();
        for bad in ["host;run", "-oX", "user@host:65536", "user@host\n"] {
            assert!(book.upsert(None, "test", bad, &aliases).is_err());
        }
        assert!(book.remove("alias:BUILD", &aliases).is_err());
        assert_eq!(book.entries(&aliases), original);
        book.upsert(None, "Future", "local", &aliases).unwrap();
        let with_new_alias = book.entries(&["Future".into()]);
        assert_eq!(with_new_alias.len(), 2);
        assert_ne!(with_new_alias[0].label, with_new_alias[1].label);
        assert_eq!(with_new_alias[1].destination, "Future");
    }

    #[test]
    fn ordering_survives_rename_hidden_and_absent_aliases_then_new_rows_sort_last() {
        let aliases = ["a", "b", "c"].map(String::from);
        let mut book = HostBook::default();
        book.upsert(None, "d", "host", &aliases).unwrap();
        assert_eq!(labels(&book, &aliases), ["a", "b", "c", "d"]);
        let id = book.entries(&aliases)[3].id.clone();
        let ids = [
            id.clone(),
            "alias:b".into(),
            "alias:a".into(),
            "alias:c".into(),
        ];
        assert!(book.reorder(&ids[..3], &aliases).is_err());
        assert!(
            book.reorder(
                &[id.clone(), id.clone(), "alias:a".into(), "alias:c".into()],
                &aliases
            )
            .is_err()
        );
        book.reorder(&ids, &aliases).unwrap();
        book.upsert(Some(&id), "z", "new", &aliases).unwrap();
        assert_eq!(labels(&book, &aliases), ["z", "b", "a", "c"]);
        book.remove("alias:b", &aliases).unwrap();
        assert!(book.reorder(&ids, &aliases).is_err());
        book.reorder(&["alias:c".into(), id.clone()], &aliases[1..])
            .unwrap();
        let mut book = HostBook::decode(&book.encode().unwrap()).unwrap();
        book.restore("alias:b", &aliases).unwrap();
        assert_eq!(labels(&book, &aliases), ["c", "b", "a", "z"]);
        book.remove(&id, &aliases).unwrap();
        assert!(book.remove(&id, &aliases).is_err());
        let aliases = ["a", "b", "c", "ad", "aa"].map(String::from);
        let reloaded = HostBook::decode(&book.encode().unwrap()).unwrap();
        assert_eq!(labels(&reloaded, &aliases), ["c", "b", "a", "aa", "ad"]);
    }

    #[test]
    fn rejects_truncated_duplicate_and_invalid_storage() {
        for data in [
            "1\t0\n",
            "1\t0\nalias:x\t0\tX\t-oX\n",
            "1\t0\nalias:X\t1\t\t\n",
            "2\t0\nalias:a\t1\t\t\nalias:a\t1\t\t\n",
            "2\t0\nalias:a\t0\tQ\t-oBad\nalias:b\t0\tB\tb\n",
            "0\t2\nalias:a\nalias:a\n",
            "0\t1\nlocal:missing\n",
        ] {
            assert!(HostBook::decode(format!("{MAGIC}\t{data}").as_bytes()).is_err());
        }
    }

    #[test]
    fn repeated_saves_advance_only_the_author_snapshot_and_keep_bad_data() {
        let base = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let base = base.canonicalize().unwrap();
        let dir = base.join(format!(
            "ft-hosts-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        let mut book = HostBook::load_at(&dir).unwrap();
        assert!(!dir.exists());
        book.upsert(None, "d", "a", &[]).unwrap();
        book.save_at(&dir).unwrap();
        let old = book.clone();
        book.upsert(None, "two", "b", &[]).unwrap();
        book.save_at(&dir).unwrap();
        assert!(old.save_at(&dir).is_err());
        assert_eq!(
            HostBook::load_at(&dir).unwrap().entries(&[]),
            book.entries(&[])
        );
        let path = dir.join(FILE);
        fs::write(&path, b"broken").unwrap();
        assert!(HostBook::load_at(&dir).is_err());
        assert!(book.save_at(&dir).is_err());
        assert!(HostBook::default().save_at(&dir).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        fs::remove_file(path).unwrap();
        fs::remove_file(dir.join("workspace.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
