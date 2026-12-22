//! Only user-saved session profiles live here. OpenSSH aliases and live tabs
//! keep their own identity and never inherit a group as a connection option.
use super::*;
use forge_remote::profiles::{self, Profile};
use std::collections::{BTreeMap, BTreeSet, HashSet};

mod panel;

#[derive(Default)]
pub(crate) struct Tree {
    items: Vec<Profile>,
    paths: Vec<String>,
    rows: Vec<Row>,
    matches: usize,
    folded: bool,
    collapsed: HashSet<String>,
    filtered_collapsed: HashSet<String>,
    applied: String,
    query: String,
    pub(crate) target: Option<String>,
    loaded: bool,
    failed: bool,
    moving: bool,
    revision: u64,
}

enum Row {
    Group {
        path: String,
        count: usize,
        closed: bool,
    },
    Item(usize),
}

#[derive(Default)]
struct Branch {
    items: Vec<usize>,
    children: BTreeMap<String, Branch>,
    count: usize,
}

fn prefixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(|(i, _)| &path[..i])
        .chain(std::iter::once(path))
}

impl Branch {
    fn flatten(&self, closed: &HashSet<String>, rows: &mut Vec<Row>) {
        rows.extend(self.items.iter().copied().map(Row::Item));
        for (path, sub) in &self.children {
            let hidden = closed.contains(path);
            rows.push(Row::Group {
                path: path.clone(),
                count: sub.count,
                closed: hidden,
            });
            if !hidden {
                sub.flatten(closed, rows);
            }
        }
    }
}

impl Tree {
    pub(crate) fn groups(&self) -> &[String] {
        &self.paths
    }

    pub(crate) fn install(&mut self, items: Vec<Profile>) {
        self.revision += 1;
        self.loaded = true;
        self.failed = false;
        let paths: BTreeSet<_> = items
            .iter()
            .filter_map(|p| p.group.as_deref())
            .flat_map(prefixes)
            .collect();
        self.collapsed
            .retain(|path| path.is_empty() || paths.contains(path.as_str()));
        self.filtered_collapsed.clear();
        self.paths = paths.into_iter().map(str::to_owned).collect();
        self.items = items;
        self.rebuild();
    }

    fn can_move(&self, item: &Profile, group: Option<&str>) -> bool {
        !self.moving
            && item.group.as_deref() != group
            && self.items.contains(item)
            && group.is_none_or(|path| {
                self.paths
                    .binary_search_by(|p| p.as_str().cmp(path))
                    .is_ok()
            })
    }

    fn apply_move(
        &mut self,
        revision: u64,
        item: &Profile,
        group: Option<&str>,
        mut items: Vec<Profile>,
    ) {
        if self.revision != revision {
            // A newer refresh/add/delete reached this window while the worker
            // was committing. Never replace it with an older full snapshot.
            let Some(entry) = self.items.iter_mut().find(|p| *p == item) else {
                return;
            };
            entry.group = group.map(str::to_owned);
            items = std::mem::take(&mut self.items);
        }
        for path in prefixes(group.unwrap_or_default()) {
            self.collapsed.remove(path);
        }
        self.install(items);
    }

    // Keep a flat vector for the GPUI viewport. Never sort or lowercase the
    // session collection from a paint callback or mutate the order on disk.
    fn rebuild(&mut self) {
        let lower = self.query.to_lowercase();
        let words: Vec<_> = lower.split_whitespace().collect();
        let mut root = Branch::default();
        // Keep a drop target for moving the last grouped profile back to the root.
        if words.is_empty() && !self.items.is_empty() {
            root.children.entry(String::new()).or_default();
        }
        self.matches = 0;
        for (i, item) in self.items.iter().enumerate() {
            if !words.is_empty() {
                let protocol = if item.sftp { "sftp" } else { "ssh" };
                let path = item.group.as_deref().unwrap_or("未分组");
                let text = format!(
                    "{path} {} {} {protocol} {}",
                    item.name, item.destination, item.settings.description
                )
                .to_lowercase();
                if !words.iter().all(|word| text.contains(word)) {
                    continue;
                }
            }
            let mut branch = &mut root;
            for path in prefixes(item.group.as_deref().unwrap_or_default()) {
                branch = branch.children.entry(path.to_owned()).or_default();
                branch.count += 1;
            }
            branch.items.push(i);
            self.matches += 1;
        }
        self.rows.clear();
        let closed = if self.query.is_empty() {
            &self.collapsed
        } else {
            &self.filtered_collapsed
        };
        root.flatten(closed, &mut self.rows);
    }

    pub(crate) fn toggle(&mut self, path: &str) {
        let closed = if self.query.is_empty() {
            &mut self.collapsed
        } else {
            &mut self.filtered_collapsed
        };
        if !closed.remove(path) {
            closed.insert(path.to_owned());
        }
        self.rebuild();
    }

    fn preview(&mut self, text: Option<&str>) {
        let next = text.unwrap_or(&self.applied).trim();
        if self.query != next {
            self.query = next.into();
            self.filtered_collapsed.clear();
            self.rebuild();
        }
    }

    pub(crate) fn set_filter(&mut self, value: String) {
        self.applied = value;
        self.preview(None);
    }
}

impl Workspace {
    pub(super) fn move_profile(
        &mut self,
        item: &Profile,
        group: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() || self.picker.is_some() || !self.saved.can_move(item, group) {
            return;
        }
        let revision = self.saved.revision;
        self.saved.moving = true;
        let source = item.clone();
        let group = group.map(str::to_owned);
        cx.spawn(async move |this, cx| {
            let (source, group, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = profiles::regroup(&source, group.as_deref());
                    (source, group, result)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.saved.moving = false;
                match result {
                    Ok(items) => {
                        let target = group.as_deref();
                        s.saved.apply_move(revision, &source, target, items);
                        s.status =
                            format!("{} 已移至「{}」", source.name, target.unwrap_or("未分组"));
                    }
                    Err(e) => s.status = format!("未移动收藏会话 · {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_profiles(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async { profiles::load() })
                .await;
            let _ = this.update(cx, |s, cx| {
                // An explicit refresh/add/remove may have won the race.
                if s.saved.loaded {
                    return;
                }
                match list {
                    Ok(items) => s.saved.install(items),
                    Err(e) => {
                        s.saved.failed = true;
                        s.status = e;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn sync_profile_query(&mut self) {
        let draft = self
            .prompt
            .as_ref()
            .and_then(|p| matches!(p.mode, Mode::FilterProfiles).then_some(p.value.as_str()))
            .or_else(|| self.hub.active_drawer_query());
        self.saved.preview(draft);
        self.devices.filter(self.hub.active_drawer_query());
    }

    pub(crate) fn begin_sftp_profile(&mut self, group: Option<String>) {
        self.saved.target = group;
        self.ask(Mode::AddSftp);
    }
}

#[cfg(test)]
mod tests {
    use super::{Profile, Row, Tree, prefixes};

    fn sessions() -> Tree {
        let mut tree = Tree::default();
        tree.install(
            [
                (None, "本地", "localhost", false),
                (Some("RK3566/开发板/A"), "板端", "root@dev:2222", false),
                (Some("RK3566/开发板"), "文件", "root@dev", true),
                (Some("RK3566/编译"), "Build", "user@builder", false),
                (Some("RK35660"), "其他", "server", false),
            ]
            .into_iter()
            .map(|(group, name, host, sftp)| Profile {
                settings: Default::default(),
                name: name.into(),
                destination: host.into(),
                sftp,
                group: group.map(str::to_owned),
            })
            .collect(),
        );
        tree
    }

    fn visible(tree: &Tree) -> Vec<usize> {
        tree.rows
            .iter()
            .filter_map(|r| match r {
                Row::Item(i) => Some(*i),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn moves_reveal_nested_target_and_keep_empty_ungrouped_drop_target() {
        let mut t = sessions();
        let source = t.items[0].clone();
        let target = Some("RK3566/开发板/A");
        assert!(!t.can_move(&source, None));
        assert!(!t.can_move(&source, Some("RK3566/不存在")));
        assert!(t.can_move(&source, Some("RK3566")));
        t.toggle("RK3566/开发板");
        t.toggle("RK3566");
        t.toggle("RK35660");
        assert!(t.can_move(&source, target));
        let mut next = t.items.clone();
        next[0].group = target.map(str::to_owned);
        t.apply_move(t.revision, &source, target, next);
        assert!(!t.can_move(&source, None));
        assert!(t.can_move(&t.items[0], None));
        assert!(!t.can_move(&t.items[0], target));
        assert!(visible(&t).contains(&0));
        assert!(!visible(&t).contains(&4));
        assert!(matches!(t.rows.first(), Some(Row::Group {path,count:0,..}) if path.is_empty()));
        t.moving = true;
        assert!(!t.can_move(&t.items[0], None));
    }

    #[test]
    fn move_completion_cannot_undo_a_newer_edit_or_reset_the_filter() {
        let mut t = sessions();
        let revision = t.revision;
        let source = t.items[1].clone();
        let mut stale = t.items.clone();
        stale[1].group = None;
        let mut newer = t.items.clone();
        newer.pop();
        t.install(newer);
        t.set_filter("未分组".into());
        t.apply_move(revision, &source, None, stale.clone());
        assert_eq!(visible(&t), [0, 1]);
        assert_eq!(t.items.len(), 4);
        t.items[1].destination = "updated".into();
        t.apply_move(revision, &source, None, stale);
        assert_eq!(t.items[1].destination, "updated");
    }

    #[test]
    fn nested_collapse_preserves_children_and_exact_group_identity() {
        assert_eq!(
            prefixes("soc/bench/a").collect::<Vec<_>>(),
            ["soc", "soc/bench", "soc/bench/a"]
        );
        let mut t = sessions();
        assert_eq!(t.matches, 5);
        assert!(
            t.rows
                .iter()
                .any(|r| matches!(r, Row::Group {path,count:3,..} if path=="RK3566"))
        );
        t.toggle("RK3566/开发板");
        assert_eq!(visible(&t), [0, 3, 4]);
        t.toggle("RK3566");
        assert_eq!(visible(&t), [0, 4]);
        t.toggle("RK3566");
        assert_eq!(visible(&t), [0, 3, 4]);
        t.toggle("");
        assert_eq!(visible(&t), [3, 4]);
    }

    #[test]
    fn live_filter_reveals_nested_hits_and_cancel_restores_previous_filter() {
        let mut t = sessions();
        t.toggle("RK3566");
        t.set_filter("rk3566 开发板 SSH DEV:2222".into());
        assert_eq!(visible(&t), [1]);
        t.preview(Some("sftp  文件"));
        assert_eq!(visible(&t), [2]);
        t.preview(Some("missing"));
        assert!(t.rows.is_empty());
        t.preview(None);
        assert_eq!(visible(&t), [1]);
        t.set_filter("未分组".into());
        assert_eq!(visible(&t), [0]);
        t.set_filter(String::new());
        assert_eq!(visible(&t), [0, 4]);
        t.install(vec![]);
        assert!(t.rows.is_empty() && t.paths.is_empty() && t.collapsed.is_empty());
    }
}
