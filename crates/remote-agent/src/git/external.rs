//! A candidate is only the literal destination of one worktree's .git link.
//! Use POSIX strings on both ends (the desktop may be running on Windows).
use super::{BAD, Paths, ProjectRoot, Query, Reply, Target, index, path_valid, printable};
use forge_remote::browser::valid_project_binding;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const STORE: &str = "/.allgitrepositories/";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct External {
    pub repo: String,
    pub metadata: String,
    root: String,
    login: String,
    // Desktop-only binding. Never send a hostname to the agent or accept
    // one from a response. The same paths on another host need new consent.
    #[serde(skip)]
    host_key: Option<[u8; 32]>,
}

impl External {
    pub(crate) fn pin_host(&mut self, host: &str) {
        self.host_key = Some(Sha256::digest(host.as_bytes()).into());
    }

    pub(crate) fn take_host(&mut self, host: &str) -> bool {
        self.host_key.take() == Some(Sha256::digest(host.as_bytes()).into())
    }

    pub(crate) fn bound_to(&self, root: &str, login: &str) -> bool {
        self.root == root && self.login == login
    }

    pub(crate) fn valid_for(&self, target: &Target) -> bool {
        let Some((ancestor, name)) = self.metadata.split_once(STORE) else {
            return false;
        };
        let Some(stem) = name.strip_suffix(".git") else {
            return false;
        };
        // A grant follows this exact worktree, not the subdirectory from
        // which it was approved. The agent verifies the nearest marker anew.
        target.valid()
            && target.accepts(&self.repo)
            && self.login != "/"
            && printable(&self.root)
            && printable(&self.login)
            && valid_project_binding(&self.root, &self.login)
            && (target.cwd.is_empty()
                || valid_project_binding(&format!("{}/{}", self.root, target.cwd), &self.login))
            && valid_project_binding(ancestor, &self.login)
            && self
                .root
                .strip_prefix(ancestor)
                .is_some_and(|p| p.starts_with('/'))
            && (ancestor
                .strip_prefix(&self.login)
                .is_some_and(|p| p.starts_with('/'))
                || !matches!(
                    ancestor.split('/').nth(1),
                    Some(
                        "root" | "boot" | "bin" | "sbin" | "lib" | "lib64" | "usr" | "run" | "var"
                    )
                ))
            && !self.root.split('/').any(|s| s == ".allgitrepositories")
            && self.metadata.len() <= 1024
            && name.len() <= 255
            && path_valid(stem)
            && !stem.contains("..")
            && stem
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
    }

    pub(super) fn from_literal(
        root: &str,
        login: &str,
        target: &Target,
        repo: &str,
        raw: &str,
    ) -> Option<Self> {
        // Do not normalize the raw link with Path::components: that would
        // silently accept './', repeated separators or a trailing slash.
        let tree = if repo.is_empty() {
            root.into()
        } else {
            format!("{root}/{repo}")
        };
        let mut ancestor = tree.as_str();
        let mut rest = raw.strip_prefix("../")?;
        loop {
            ancestor = ancestor.rsplit_once('/')?.0;
            let Some(next) = rest.strip_prefix("../") else {
                break;
            };
            rest = next;
        }
        let name = rest.strip_prefix(".allgitrepositories/")?;
        let candidate = Self {
            repo: repo.into(),
            metadata: format!("{ancestor}{STORE}{name}"),
            root: root.into(),
            login: login.into(),
            host_key: None,
        };
        candidate.valid_for(target).then_some(candidate)
    }

    /// Inverse of the strictly relative pointer accepted by from_literal.
    /// Reconstruct it from a previously pinned pair; never resolve it on disk.
    pub(super) fn literal(&self, target: &Target) -> Option<String> {
        let (ancestor, name) = self.metadata.split_once(STORE)?;
        let tree = if self.repo.is_empty() {
            self.root.clone()
        } else {
            format!("{}/{}", self.root, self.repo)
        };
        let depth = tree.strip_prefix(ancestor)?.matches('/').count();
        let raw = format!("{}.allgitrepositories/{name}", "../".repeat(depth));
        let pair = Self::from_literal(&self.root, &self.login, target, &self.repo, &raw)?;
        (pair == *self).then_some(raw)
    }

    pub(super) fn login(&self) -> &str {
        &self.login
    }
}

/// Inspect the marker without accessing the destination. The caller must
/// obtain explicit approval before passing the result to remote_at_with_link.
pub fn inspect_link(
    client: &mut index::Client,
    project: &ProjectRoot,
    cwd: &str,
    cancel: impl Fn() -> bool,
) -> Result<External, String> {
    match client.request(
        project,
        &Paths::default(),
        index::Action::GitInspect { cwd: cwd.into() },
        cancel,
    )? {
        index::ResultSet::GitLink(link) => Ok(link),
        _ => Err(BAD.into()),
    }
}

pub fn remote_at_with_link(
    client: &mut index::Client,
    project: &ProjectRoot,
    target: Target,
    query: Query,
    link: &External,
    cancel: impl Fn() -> bool,
) -> Result<(String, Reply), String> {
    match client.request(
        project,
        &Paths::default(),
        index::Action::GitWithLink {
            target,
            query,
            link: link.clone(),
        },
        cancel,
    )? {
        index::ResultSet::GitAt { repo, reply } => Ok((repo, reply)),
        _ => Err(BAD.into()),
    }
}
