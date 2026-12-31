//! In-place remote directory refresh and ancestor branch planning.
use super::*;

fn normalize_remote_dir(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed == "/" {
        "/".to_owned()
    } else {
        let stripped = trimmed.trim_end_matches('/');
        if stripped.is_empty() && trimmed.starts_with('/') {
            "/".to_owned()
        } else {
            stripped.to_owned()
        }
    }
}

fn bridge_ancestor_plan(
    root: Option<&str>,
    dir: &str,
    mut has_child: impl FnMut(&str, &str) -> bool,
    mut is_cached: impl FnMut(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    let Some(root) = root else {
        return (Vec::new(), Vec::new());
    };
    let Some(between) = explorer_reveal::remote_ancestors(root, dir) else {
        return (Vec::new(), Vec::new());
    };
    let dir_norm = normalize_remote_dir(dir);
    let mut chain = Vec::with_capacity(between.len() + 1);
    chain.push(normalize_remote_dir(root));
    chain.extend(between.iter().cloned());
    let mut to_fetch = Vec::new();
    for (idx, anc) in chain.iter().enumerate() {
        let next_path = chain
            .get(idx + 1)
            .map_or(dir_norm.as_str(), String::as_str);
        let next_name = next_path.rsplit('/').next().unwrap_or("");
        if !is_cached(anc) || (!next_name.is_empty() && !has_child(anc, next_name)) {
            to_fetch.push(anc.clone());
        }
    }
    (to_fetch, between)
}

impl Desk {
    fn listing_at_normalized(&self, path: &str) -> Option<&Rc<Folder>> {
        if let Some(folder) = self.folder.as_ref()
            && normalize_remote_dir(&folder.path) == path
        {
            return Some(folder);
        }
        self.listing_at(path)
    }

    fn apply_refreshed_listing(&mut self, path: &str, folder: Folder) {
        if let Some(root_path) = self
            .folder
            .as_ref()
            .filter(|f| normalize_remote_dir(&f.path) == path)
            .map(|f| f.path.clone())
        {
            if let Some(slot) = self.listing_at_mut(&root_path) {
                *slot = Rc::new(folder);
            }
            return;
        }
        let (_, ticket) = self.expand_tree_branch(path);
        if let Some(ticket) = ticket {
            let _ = self.finish_tree_branch(path, &ticket, Ok(folder));
        } else if let Some(slot) = self.listing_at_mut(path) {
            *slot = Rc::new(folder);
        }
    }
}

struct RefreshOutcome {
    ancestors: Vec<(String, Folder)>,
    target: Folder,
    nested: Vec<(String, Folder)>,
    partial_error: Option<(String, String)>,
}

impl Workspace {
    pub(crate) fn refresh_remote_dir(
        &mut self,
        dir: String,
        open_after: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let dir = normalize_remote_dir(&dir);
        if dir.is_empty() {
            self.status = "刷新远程目录失败 · 目录路径为空".into();
            return;
        }
        let open_after = open_after.filter(|p| !p.trim().is_empty());
        let Some(shell) = self.desk_index() else {
            return;
        };
        let Some(desk) = self.tabs.get(shell).and_then(Tab::desk) else {
            return;
        };
        let host = desk.host.clone();
        let owner = desk.owner();
        let binding = desk.bound_project().cloned();
        let root_pair = desk
            .folder
            .as_ref()
            .map(|f| (normalize_remote_dir(&f.path), f.path.clone()));
        let is_root = root_pair.as_ref().is_some_and(|(norm, _)| norm == &dir);
        let (fetch_ancestors, expand_ancestors) = bridge_ancestor_plan(
            root_pair.as_ref().map(|(norm, _)| norm.as_str()),
            &dir,
            |parent, child_name| {
                desk.listing_at_normalized(parent).is_some_and(|f| {
                    f.entries.iter().any(|e| e.is_dir && e.name == child_name)
                })
            },
            |path| desk.listing_at_normalized(path).is_some(),
        );
        let nested_dirs = open_after
            .as_deref()
            .and_then(|file_path| explorer_reveal::remote_ancestors(&dir, file_path))
            .unwrap_or_default();

        const REFRESH_STATUS: &str = "正在刷新远程目录…";
        let preserved_status = self.status.clone();
        let dest = host.clone();
        let target = dir.clone();
        let scope = binding.clone();
        let root_pair_bg = root_pair.clone();
        self.file_request_with_context(
            Request::Read,
            REFRESH_STATUS,
            move |session| {
                let list_dir = |session: &mut forge_remote::browser::ReadSession,
                                path: &str,
                                store_path: String|
                 -> Result<Folder, String> {
                    let entries = match scope
                        .as_ref()
                        .filter(|r| r.host() == dest && r.contains(path))
                    {
                        Some(r) => session.project_list(r, path)?,
                        None => session.list(&dest, path)?,
                    };
                    Ok(Folder::new(store_path, entries))
                };
                let mut partial_error = None;
                let mut ancestors = Vec::with_capacity(fetch_ancestors.len());
                for anc in fetch_ancestors {
                    let store_path = root_pair_bg
                        .as_ref()
                        .filter(|(norm, _)| norm == &anc)
                        .map_or_else(|| anc.clone(), |(_, raw)| raw.clone());
                    match list_dir(session, &anc, store_path) {
                        Ok(folder) => ancestors.push((anc, folder)),
                        Err(err) => {
                            if partial_error.is_none() {
                                partial_error = Some((anc, err));
                            }
                            break;
                        }
                    }
                }
                let target_store = if is_root {
                    root_pair_bg
                        .as_ref()
                        .map_or_else(|| target.clone(), |(_, raw)| raw.clone())
                } else {
                    target.clone()
                };
                let target_folder = list_dir(session, &target, target_store)?;
                let mut nested = Vec::with_capacity(nested_dirs.len());
                for sub in nested_dirs {
                    match list_dir(session, &sub, sub.clone()) {
                        Ok(folder) => nested.push((sub, folder)),
                        Err(err) => {
                            if partial_error.is_none() {
                                partial_error = Some((sub, err));
                            }
                            break;
                        }
                    }
                }
                Ok(RefreshOutcome {
                    ancestors,
                    target: target_folder,
                    nested,
                    partial_error,
                })
            },
            move |s, result, cx| {
                let clear_status = |s: &mut Workspace| {
                    if s.status == REFRESH_STATUS {
                        s.status.clear();
                    }
                };
                let Some(shell) = s.desk_index() else {
                    clear_status(s);
                    return;
                };
                let Some(d) = s.tabs.get_mut(shell).and_then(Tab::desk_mut) else {
                    clear_status(s);
                    return;
                };
                if !owner.ptr_eq(&d.owner())
                    || d.host != host
                    || d.bound_project() != binding.as_ref()
                {
                    clear_status(s);
                    return;
                }
                match result {
                    Err(err) => {
                        s.status = format!("刷新远程目录失败 · {err}");
                    }
                    Ok(outcome) => {
                        let count = outcome.target.entries.len();
                        let current_root_matches = root_pair
                            .as_ref()
                            .zip(d.folder.as_ref())
                            .is_some_and(|((expected, _), cur)| {
                                *expected == normalize_remote_dir(&cur.path)
                            });
                        let mut scroll_idx = None;
                        if current_root_matches {
                            for (anc, folder) in outcome.ancestors {
                                d.apply_refreshed_listing(&anc, folder);
                            }
                            for anc in expand_ancestors {
                                if d.listing_at_normalized(&anc).is_some() {
                                    let _ = d.expand_tree_branch(&anc);
                                }
                            }
                            d.apply_refreshed_listing(&dir, outcome.target);
                            for (sub, folder) in outcome.nested {
                                d.apply_refreshed_listing(&sub, folder);
                            }
                            let scroll_target = open_after.as_deref().unwrap_or(&dir);
                            let scroll_norm = normalize_remote_dir(scroll_target);
                            scroll_idx = d.tree_rows().and_then(|rows| {
                                rows.iter()
                                    .position(|r| normalize_remote_dir(&r.path()) == scroll_norm)
                            });
                        }
                        let file_size = open_after.as_deref().map_or(0, |path| {
                            let parent = normalize_remote_dir(
                                explorer_reveal::remote_parent(path)
                                    .as_deref()
                                    .unwrap_or(&dir),
                            );
                            let name = path.rsplit('/').next().unwrap_or("");
                            d.listing_at_normalized(&parent)
                                .and_then(|f| f.entries.iter().find(|e| e.name == name))
                                .map_or(0, |e| e.size)
                        });
                        let _ = d;
                        if let Some(idx) = scroll_idx {
                            s.panels
                                .keyboard
                                .remote
                                .scroll_to_item(idx, ScrollStrategy::Center);
                        }
                        s.reveal_section(Section::Remote);
                        if let Some((failed_dir, err)) = outcome.partial_error {
                            s.status = format!("刷新远程目录部分失败 ({failed_dir}) · {err}");
                            return;
                        }
                        if s.status == REFRESH_STATUS {
                            if !preserved_status.is_empty() {
                                s.status = preserved_status;
                            } else {
                                s.status = format!("已刷新远程目录  ·  {count} 项");
                            }
                        }
                        if let Some(file_path) = open_after {
                            s.open_listed_file(
                                RemoteFile {
                                    host,
                                    path: file_path,
                                },
                                file_size,
                                owner,
                                (false, Some(true)),
                                cx,
                            );
                        }
                    }
                }
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Desk, Entry, Folder, bridge_ancestor_plan, normalize_remote_dir};

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            is_dir,
            size: 0,
        }
    }

    #[test]
    fn refresh_preserves_siblings_and_expands_nested_branches() {
        let mut desk = Desk::new("dev".into());
        desk.install_folder(Some(Folder::new(
            "/a".into(),
            vec![entry("sibling", true), entry("b", true)],
        )));
        desk.apply_refreshed_listing("/a/sibling", Folder::new("/a/sibling".into(), vec![entry("keep.rs", false)]));
        desk.apply_refreshed_listing("/a/b", Folder::new("/a/b".into(), vec![entry("c", true)]));
        desk.apply_refreshed_listing("/a/b/c", Folder::new("/a/b/c".into(), vec![entry("d", true)]));
        desk.apply_refreshed_listing("/a/b/c/d", Folder::new("/a/b/c/d".into(), vec![entry("new.rs", false)]));

        // Refreshing root in place must keep sibling and nested branches expanded.
        desk.apply_refreshed_listing(
            "/a",
            Folder::new("/a".into(), vec![entry("sibling", true), entry("b", true), entry("extra.rs", false)]),
        );
        let paths: Vec<String> = desk
            .tree_rows()
            .unwrap()
            .iter()
            .map(|r| r.path())
            .collect();
        assert!(paths.contains(&"/a/sibling/keep.rs".to_owned()));
        assert!(paths.contains(&"/a/b/c/d/new.rs".to_owned()));
        assert!(paths.contains(&"/a/extra.rs".to_owned()));
    }

    #[test]
    fn bridge_ancestor_plan_refreshes_uncached_or_stale_intermediates() {
        assert_eq!(normalize_remote_dir("/a/b/"), "/a/b");
        assert_eq!(normalize_remote_dir("/"), "/");
        let (fetch, expand) = bridge_ancestor_plan(
            Some("/a"),
            "/a/b/c",
            |parent, child| parent == "/a" && child == "b",
            |path| path == "/a",
        );
        assert_eq!(fetch, vec!["/a/b".to_owned()]);
        assert_eq!(expand, vec!["/a/b".to_owned()]);

        let (fetch_stale, expand_stale) = bridge_ancestor_plan(
            Some("/a"),
            "/a/b/c",
            |_parent, _child| false,
            |path| path == "/a" || path == "/a/b",
        );
        assert_eq!(fetch_stale, vec!["/a".to_owned(), "/a/b".to_owned()]);
        assert_eq!(expand_stale, vec!["/a/b".to_owned()]);

        let (fetch_outside, expand_outside) = bridge_ancestor_plan(
            Some("/a"),
            "/other/x",
            |_parent, _child| false,
            |_path| false,
        );
        assert!(fetch_outside.is_empty());
        assert!(expand_outside.is_empty());
    }
}
