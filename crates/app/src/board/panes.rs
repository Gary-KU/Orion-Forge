//! A project bookmark is a permutation of already-open tabs. It cannot
//! create a shell, fetch a file or reassign ownership of an editor.
use super::{BAD, Digest, Sha256, Weak};
use crate::{Content, Origin, Tab, tiles::Tree};

// Persist only a type and a project-scoped fingerprint. Length prefixes keep
// fields unambiguous, including filenames containing spaces or punctuation.
fn fingerprint(project: &str, role: &str, fields: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for field in [project.as_bytes(), role.as_bytes()]
        .into_iter()
        .chain(fields.iter().copied())
    {
        h.update((field.len() as u64).to_le_bytes());
        h.update(field);
    }
    format!("{role}:{:x}", h.finalize())
}

fn label(key: &str) -> Option<&'static str> {
    Some(match key.split_once(':')?.0 {
        "desk" | "ssh" => "SSH 会话",
        "sftp" => "SFTP 会话",
        "serial" => "串口（含波特率）",
        "shell" => "本地终端或 Telnet 会话",
        "local" => "本地文件",
        "linked" => "本 SSH 会话关联的代码文件",
        "remote" => "远程文件",
        "linked-log" | "log" => "远程日志",
        _ => return None,
    })
}

pub(super) fn keys(tabs: &[Tab], owner: &Weak<()>, project: &str) -> Vec<Option<String>> {
    let key = |role: &str, fields: &[&[u8]]| Some(fingerprint(project, role, fields));
    tabs.iter()
        .map(|tab| match &tab.content {
            Content::Graph(_) => None,
            Content::Shell(sh) if sh.term.exited() => None,
            Content::Shell(sh) => {
                if let Some(d) = sh.desk.as_ref() {
                    if d.owner().ptr_eq(owner) {
                        key("desk", &[])
                    } else {
                        let root = d.scope.as_ref().map_or("", |scope| scope.root());
                        key("ssh", &[d.host.as_bytes(), root.as_bytes()])
                    }
                } else if sh.term.serial_log().is_some() {
                    let port = tab.name.split_whitespace().collect::<Vec<_>>().join(" ");
                    key("serial", &[port.to_ascii_uppercase().as_bytes()])
                } else if let Some(conn) = &sh.reconnect {
                    key("sftp", &[conn.destination.as_bytes()])
                } else {
                    key("shell", &[tab.name.as_bytes()])
                }
            }
            Content::Code(e) => match &e.origin {
                Origin::Local(path) => key(
                    "local",
                    &[crate::layout::local_key(path)
                        .as_os_str()
                        .as_encoded_bytes()],
                ),
                Origin::Remote { file, .. } | Origin::Log { file, .. } => {
                    let linked = e.origin.peer().is_some_and(|(_, id)| id.ptr_eq(owner));
                    let role = match (linked, matches!(e.origin, Origin::Log { .. })) {
                        (true, false) => "linked",
                        (false, false) => "remote",
                        (true, true) => "linked-log",
                        (false, true) => "log",
                    };
                    key(role, &[file.host.as_bytes(), file.path.as_bytes()])
                }
            },
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct Slot {
    key: String,
    ordinal: usize,
    total: usize,
}

impl Slot {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.rsplitn(3, ':');
        let total = parts.next()?.parse().ok()?;
        let ordinal = parts.next()?.parse().ok()?;
        let key = parts.next()?;
        label(key)?;
        let hash = key.split_once(':')?.1;
        (ordinal < total
            && hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .then(|| Self {
            key: key.into(),
            ordinal,
            total,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Placement {
    pub tree: Tree,
    pub active: usize,
    pub maximized: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Plan {
    // Tree indexes are slot ordinals in traversal order, never tab indexes.
    layout: Placement,
    slots: Vec<Slot>,
}

impl Plan {
    pub fn capture(
        tabs: &[Option<String>],
        split: Option<&Tree>,
        active: usize,
        maximized: bool,
    ) -> Result<Self, String> {
        let single = Tree::Leaf(active);
        let shape = split.unwrap_or(&single);
        let leaves = shape.leaves();
        let mut slots = Vec::new();
        for i in leaves.into_iter().flatten() {
            let key = tabs
                .get(i)
                .and_then(Option::as_ref)
                .ok_or("有会话已断开，请重新连接后再保存布局")?;
            let matches = |s: &&Option<String>| s.as_ref() == Some(key);
            slots.push(Slot {
                key: key.clone(),
                ordinal: tabs[..i].iter().filter(matches).count(),
                total: tabs.iter().filter(matches).count(),
            });
        }
        let index = |i| leaves.iter().position(|leaf| *leaf == Some(i));
        let layout = Placement {
            tree: shape.remap(&index).ok_or(BAD)?,
            active: index(active).ok_or(BAD)?,
            maximized,
        };
        Ok(Self { layout, slots })
    }

    pub fn encode(&self) -> String {
        let mut text = format!(
            "{} {} {}",
            self.layout.active,
            u8::from(self.layout.maximized),
            self.layout.tree.encode()
        );
        for slot in &self.slots {
            use std::fmt::Write;
            write!(text, " {}:{}:{}", slot.key, slot.ordinal, slot.total).unwrap();
        }
        text
    }

    pub fn parse(text: &str, percent: u8) -> Option<Self> {
        let mut words = text.split(' ');
        let active = words.next()?.parse().ok()?;
        let maximized = match words.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        let tree = match words.next()? {
            "0" if !maximized => Tree::Leaf(0),
            shape => Tree::decode(shape)?,
        };
        if matches!(&tree,Tree::Cut{pct,..} if *pct != percent) {
            return None;
        }
        let mut slots: Vec<Slot> = Vec::new();
        for (i, leaf) in tree.leaves().into_iter().flatten().enumerate() {
            let slot = Slot::parse(words.next()?)?;
            if i != leaf
                || slots.iter().any(|s| {
                    s.key == slot.key && (s.ordinal == slot.ordinal || s.total != slot.total)
                })
            {
                return None;
            }
            slots.push(slot);
        }
        (words.next().is_none() && active < slots.len()).then_some(Self {
            layout: Placement {
                tree,
                active,
                maximized,
            },
            slots,
        })
    }

    pub fn resolve(&self, tabs: &[Option<String>]) -> Result<Placement, String> {
        // Duplicate sessions are ordered within their identity only. If one
        // has disappeared, never silently give its place to another session.
        let mut ids = Vec::new();
        for slot in &self.slots {
            let mut matches = tabs
                .iter()
                .enumerate()
                .filter_map(|(i, key)| (key.as_ref() == Some(&slot.key)).then_some(i));
            let total = matches.clone().count();
            if total != slot.total {
                let kind = label(&slot.key).ok_or(BAD)?;
                return Err(format!(
                    "未改动布局 · 请核对{kind}，需 {} 个匹配标签，已打开 {total} 个",
                    slot.total
                ));
            }
            ids.push(matches.nth(slot.ordinal).ok_or(BAD)?);
        }
        Ok(Placement {
            tree: self
                .layout
                .tree
                .remap(&|i| ids.get(i).copied())
                .ok_or(BAD)?,
            active: *ids.get(self.layout.active).ok_or(BAD)?,
            maximized: self.layout.maximized,
        })
    }
}

#[cfg(test)]
mod tests;
