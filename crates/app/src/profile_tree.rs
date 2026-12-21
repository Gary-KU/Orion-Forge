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
    pub(crate) fn install(&mut self, items: Vec<Profile>) {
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

    // Keep a flat vector for the GPUI viewport. Never sort or lowercase the
    // session collection from a paint callback or mutate the order on disk.
    fn rebuild(&mut self) {
        let lower = self.query.to_lowercase();
        let words: Vec<_> = lower.split_whitespace().collect();
        let mut root = Branch::default();
        self.matches = 0;
        for (i, item) in self.items.iter().enumerate() {
            if !words.is_empty() {
                let protocol = if item.sftp { "sftp" } else { "ssh" };
                let path = item.group.as_deref().unwrap_or("未分组");
                let text =
                    format!("{path} {} {} {protocol}", item.name, item.destination).to_lowercase();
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
            .and_then(|p| matches!(p.mode, Mode::FilterProfiles).then_some(p.value.as_str()));
        self.saved.preview(draft);
    }

    pub(crate) fn begin_profile(&mut self, sftp: bool, group: Option<String>) {
        self.saved.target = group;
        self.ask(if sftp { Mode::AddSftp } else { Mode::AddSsh });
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
