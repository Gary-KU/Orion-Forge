//! Recovery is independent of layout persistence and of SSH authorization.
//! Only a user action can attach a recovered draft to a clean document.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, rc::Weak, sync::Arc, time::Duration};
mod protect;
mod recover;
mod store;

const LIMIT: usize = 1024 * 1024;
const MAX_FILES: usize = 32;
const UNSAFE: &str = "敏感文件、二进制文件或异常路径不暂存";
const LARGE: &str = "暂存仅支持不超过 1 MiB 的完整文本";
type Hash = [u8; 32];
fn digest(data: &[u8]) -> Hash {
    Sha256::digest(data).into()
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Identity {
    Local(PathBuf),
    Remote(RemoteFile),
}

#[derive(Debug, PartialEq, Eq)]
struct Body {
    id: Identity,
    base: Hash,
    cursor: (usize, usize),
    text: String,
}

impl Body {
    fn validate(&self) -> Result<(), String> {
        let safe = |s: &str| {
            !s.chars().any(|c| c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        };
        let path = match &self.id {
            Identity::Local(path) => {
                if path.file_name().is_none() {
                    return Err(UNSAFE.into());
                }
                layout::ordinary(path)?
            }
            Identity::Remote(file) => {
                if file.host.is_empty() || file.host.len() > 512 || !safe(&file.host) {
                    return Err(UNSAFE.into());
                }
                if file.path.starts_with('/') {
                    // A mounted file must be below a possible project root.
                    // This lexical check does not grant access to the mount.
                    let (parent, _) = file.path.rsplit_once('/').ok_or(UNSAFE)?;
                    if !remote::browser::valid_project_directory(parent)
                        || !remote::browser::valid_project_target(&file.path)
                    {
                        return Err(UNSAFE.into());
                    }
                } else {
                    remote::browser::validate_hint_file(&file.path)?;
                }
                file.path.as_str()
            }
        };
        if self.text.len() > LIMIT || self.cursor.0 > LIMIT || self.cursor.1 > LIMIT {
            return Err(LARGE.into());
        }
        if !safe(path)
            || !path.split(['/', '\\']).all(forge_project::public_name)
            || forge_project::binary_or_private(self.text.as_bytes())
        {
            return Err(UNSAFE.into());
        }
        Ok(())
    }
}

// Weak references keep the ID allocations unique while a worker owns a snapshot.
// A successful remote save can advance the baseline even during newer edits.
struct Stamp {
    id: Weak<()>,
    revision: u64,
    remote: Option<Arc<str>>,
}

impl Stamp {
    fn new(e: &Editor) -> Self {
        Self {
            id: Rc::downgrade(&e.read_id),
            revision: e.doc.stamp().0,
            remote: match &e.origin {
                Origin::Remote { original, .. } => Some(original.clone()),
                _ => None,
            },
        }
    }
    fn matches(&self, e: &Editor) -> bool {
        self.id.as_ptr() == Rc::as_ptr(&e.read_id)
            && self.revision == e.doc.stamp().0
            && match (&self.remote, &e.origin) {
                (None, Origin::Local(_)) => true,
                (Some(base), Origin::Remote { original, .. }) => Arc::ptr_eq(base, original),
                _ => false,
            }
    }
    fn key(&self) -> usize {
        self.id.as_ptr() as usize
    }
}

type Capture = Box<dyn FnOnce() -> Result<Body, String> + Send>;
fn capture(e: &Editor) -> Capture {
    let snapshot = e.doc.draft_snapshot();
    let cursor = e.doc.cursor();
    let remote = match &e.origin {
        Origin::Remote { file, original, .. } => Some((file.clone(), original.clone())),
        _ => None,
    };
    Box::new(move || {
        let snapshot = snapshot.ok_or(LARGE)?();
        let (id, base) = match (remote, snapshot.local) {
            (Some((file, original)), None) => (Identity::Remote(file), original),
            (None, Some((path, base))) => {
                // A deleted source still deserves an independently recoverable copy.
                layout::inspect(&path, true, true)?;
                (
                    Identity::Local(layout::ordinary(&path)?.into()),
                    Arc::<str>::from(base),
                )
            }
            _ => return Err(UNSAFE.into()),
        };
        if base.len() > LIMIT || forge_project::binary_or_private(base.as_bytes()) {
            return Err(UNSAFE.into());
        }
        let body = Body {
            id,
            base: digest(base.as_bytes()),
            cursor,
            text: snapshot.text,
        };
        body.validate()?;
        Ok(body)
    })
}

type Slots = HashMap<usize, store::Slot>;
#[derive(Default)]
pub(crate) struct Drafts {
    enabled: bool,
    busy: bool,
    scheduled: bool,
    asking: bool,
    stamps: Vec<Stamp>,
    slots: Slots,
    pending: Vec<recover::Pending>,
}

fn editors(tabs: &[Tab]) -> impl Iterator<Item = &Editor> {
    tabs.iter().filter_map(|t| match &t.content {
        Content::Code(e) if e.doc.dirty() => Some(e.as_ref()),
        _ => None,
    })
}

fn flush(mut slots: Slots, batch: Vec<(usize, Option<Capture>)>) -> (Slots, Option<String>) {
    let mut warning = None;
    let mut next = Slots::new();
    for (key, capture) in batch {
        let mut slot = slots.remove(&key);
        if let Some(capture) = capture {
            let save = || -> Result<(), String> {
                let body = capture()?;
                if slot.is_none() {
                    let dir = store::directory(&layout::config_directory()?)?;
                    slot = Some(store::Slot::new(&dir)?);
                }
                slot.as_mut().ok_or(UNSAFE)?.save(&body)
            };
            if let Err(error) = save() {
                warning = Some(error);
            }
        }
        if let Some(slot) = slot {
            next.insert(key, slot);
        }
    }
    for slot in slots.into_values() {
        if let Err(error) = slot.clear() {
            warning = Some(error);
        }
    }
    (next, warning)
}

impl Workspace {
    pub(crate) fn start_drafts(&mut self, cx: &mut Context<Self>) {
        self.drafts.enabled = true;
        self.drafts.busy = true;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async {
                    let config = layout::config_directory()?;
                    layout::check_config_path(&config)?;
                    let dir = config.join("drafts-v1");
                    if !dir.try_exists().map_err(|e| e.to_string())? {
                        return Ok((Vec::new(), 0));
                    }
                    store::scan(&dir)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.drafts.busy = false;
                match result {
                    Ok((entries, skipped)) => {
                        s.drafts.pending =
                            entries.into_iter().map(recover::Pending::from).collect();
                        if skipped > 0 {
                            s.status = format!("有 {skipped} 份暂存无法载入，已保留原文件");
                        }
                    }
                    Err(error) => s.status = format!("无法读取暂存草稿。{error}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn sync_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.drafts.enabled || self.drafts.busy || self.drafts.asking {
            return;
        }
        if !self.drafts.pending.is_empty() && self.offer_recovery(window, cx) {
            return;
        }
        if self.drafts.scheduled {
            return;
        }
        let mut stamps = self.drafts.stamps.iter();
        if editors(&self.tabs).all(|e| stamps.next().is_some_and(|v| v.matches(e)))
            && stamps.next().is_none()
        {
            return;
        }
        // One timer per burst, no idle polling. Sustained typing still produces
        // periodic snapshots. Materialization, hashing, protection and fsync run off UI.
        self.drafts.scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(850))
                .await;
            let _ = this.update(cx, |s, cx| {
                s.drafts.scheduled = false;
                if !s.drafts.asking && !s.drafts.busy {
                    s.flush_drafts(cx);
                }
            });
        })
        .detach();
    }

    fn flush_drafts(&mut self, cx: &mut Context<Self>) {
        let mut stamps = Vec::new();
        let mut batch = Vec::new();
        // Reserve all existing dirty slots first. Reordering tabs can never
        // evict a recoverable snapshot to make room for a newer document.
        let retained = editors(&self.tabs)
            .filter(|e| {
                self.drafts
                    .slots
                    .contains_key(&(Rc::as_ptr(&e.read_id) as usize))
            })
            .count();
        let mut space = MAX_FILES.saturating_sub(retained);
        for e in editors(&self.tabs) {
            let stamp = Stamp::new(e);
            let had = self.drafts.slots.contains_key(&stamp.key());
            if had {
                let changed = !self.drafts.stamps.iter().any(|v| v.matches(e));
                batch.push((stamp.key(), changed.then(|| capture(e))));
            } else if space > 0 {
                space -= 1;
                batch.push((stamp.key(), Some(capture(e))));
            } else {
                self.status = "同时暂存上限为 32 个文件，其他修改请及时保存".into();
            }
            stamps.push(stamp);
        }
        self.drafts.stamps = stamps;
        let slots = std::mem::take(&mut self.drafts.slots);
        self.drafts.busy = true;
        cx.spawn(async move |this, cx| {
            let (slots, warning) = cx
                .background_executor()
                .spawn(async move { flush(slots, batch) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.drafts.busy = false;
                s.drafts.slots = slots;
                if let Some(error) = warning {
                    s.status = format!("部分草稿未同步，编辑内容仍保留。{error}");
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Called only after the regular unsaved-document close guard.
    pub(crate) fn close_drafts(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.drafts.enabled {
            return true;
        }
        if !self.drafts.busy && !self.drafts.asking && !self.drafts.slots.is_empty() {
            self.flush_drafts(cx);
        }
        if self.drafts.busy || self.drafts.asking {
            self.status = "正在处理暂存草稿，请稍后再关闭".into();
            cx.notify();
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests;
