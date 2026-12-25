//! Shared read-only Git Graph protocol. The wire carries typed requests and
//! bounded, validated data. A hostname, executable or argv can never be supplied
//! through the payload. Server-side execution requires the pinned project scope.
use crate::index::{self, relative};
use forge_remote::{
    browser::ProjectRoot,
    toolchain::{Paths, printable},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

mod command;
mod external;
mod parse;
pub(crate) use command::inspect;
pub use command::ssh::{ssh_at, ssh_discover, ssh_inspect};
pub use external::{External, inspect_link, remote_at_with_link};
#[cfg(test)]
mod tests;

const BAD: &str = "Git 请求或返回数据无效，请核对路径、版本和提交";
const LARGE: &str = "Git 数据超过安全上限，请限制目录或选择更小的提交";
const FILES: usize = 4096;
const DIFF: usize = 400 * 1024;
const MESSAGE: usize = 128 * 1024;
const MAX_FIELD: usize = 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Query {
    Status,
    Log {
        /// None includes all refs. HEAD follows the checked-out branch.
        reference: Option<String>,
        path: Option<String>,
        skip: usize,
        limit: usize,
    },
    /// Inspect a bounded page, applying the literal filter on the Git host.
    /// Continue at skip + scanned, even if the page contains no matches.
    Search {
        reference: Option<String>,
        path: Option<String>,
        skip: usize,
        limit: usize,
        search: String,
    },
    Detail {
        sha: String,
    },
    Diff {
        /// None compares the worktree to HEAD, including staged changes.
        sha: Option<String>,
        path: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Reply {
    Status(Status),
    Log(Vec<Commit>),
    Search {
        entries: Vec<Commit>,
        scanned: usize,
    },
    Detail(Detail),
    Diff(String),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub branch: String,
    pub head: Option<String>,
    pub files: Vec<Change>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub status: char,
    pub path: String,
    pub old_path: Option<String>,
    pub added: Option<u64>,
    pub deleted: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub sha: String,
    pub parents: Vec<String>,
    pub refs: Vec<String>,
    pub subject: String,
    pub author: String,
    /// Commit time in Unix seconds.
    pub time: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detail {
    pub commit: Commit,
    pub message: String,
    pub files: Vec<Change>,
}

fn sha_valid(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn oid(s: &str) -> bool {
    s.len() == 40 && sha_valid(s)
}
fn reference_valid(name: &str) -> bool {
    name.len() <= 255
        && !name.starts_with('-')
        && name != "@"
        && !name.contains("..")
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !part.ends_with(".lock")
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
        })
}

fn path_valid(path: &str) -> bool {
    relative(path)
        && path
            .split('/')
            .all(|s| s.len() <= 255 && !s.ends_with('.') && !device_name(s))
        && !path.starts_with('-')
        && !path.contains(['*', '?', '[', ']'])
}

fn device_name(part: &str) -> bool {
    // Keep the wire policy identical on Linux and Windows. Otherwise a single
    // such path would make the desktop reject an entire remote reply.
    let base = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(n, "¹" | "²" | "³") || (n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        })
}

impl Query {
    pub(crate) fn valid(&self) -> bool {
        if let Self::Search { search, .. } = self
            && (search.trim().is_empty() || search.len() > 256 || !printable(search))
        {
            return false;
        }
        match self {
            Self::Status => true,
            Self::Log {
                reference,
                path,
                skip,
                limit,
            }
            | Self::Search {
                reference,
                path,
                skip,
                limit,
                ..
            } => {
                (1..=300).contains(limit)
                    && *skip <= 10_000_000
                    && reference.as_deref().is_none_or(reference_valid)
                    && path.as_deref().is_none_or(path_valid)
            }
            Self::Detail { sha } => sha_valid(sha),
            Self::Diff { sha, path } => sha.as_deref().is_none_or(sha_valid) && path_valid(path),
        }
    }
}
fn field(s: &str) -> bool {
    s.len() <= MAX_FIELD && printable(s) && !forge_project::binary_or_private(s.as_bytes())
}
fn multiline(s: &str, limit: usize) -> bool {
    s.len() <= limit
        && !forge_project::binary_or_private(s.as_bytes())
        && s.split(['\n', '\t']).all(printable)
}
impl Commit {
    fn valid(&self) -> bool {
        oid(&self.sha)
            && self.parents.len() <= 128
            && self.parents.iter().all(|s| oid(s))
            && self.refs.len() <= 64
            && self.refs.iter().all(|s| field(s))
            && field(&self.subject)
            && field(&self.author)
            && (0..=253_402_300_799).contains(&self.time)
    }
}
fn valid_changes(files: &[Change]) -> bool {
    files.len() <= FILES
        && files.iter().all(|f| {
            matches!(f.status, 'A' | 'M' | 'D' | 'R' | 'U')
                && path_valid(&f.path)
                && f.old_path.as_deref().is_none_or(path_valid)
                && (f.status == 'R') == f.old_path.is_some()
                && f.added.is_some() == f.deleted.is_some()
                && [f.added, f.deleted]
                    .iter()
                    .flatten()
                    .all(|n| *n <= u32::MAX as u64)
        })
}

impl Reply {
    pub(crate) fn valid_for(&self, q: &Query) -> bool {
        q.valid()
            && match (q, self) {
                (Query::Status, Self::Status(status)) => {
                    field(&status.branch)
                        && !status.branch.is_empty()
                        && status.head.as_deref().is_none_or(oid)
                        && valid_changes(&status.files)
                }
                (Query::Log { limit, .. }, Self::Log(entries)) => {
                    entries.len() <= *limit && entries.iter().all(Commit::valid)
                }
                (Query::Search { limit, .. }, Self::Search { entries, scanned }) => {
                    scanned <= limit
                        && entries.len() <= *scanned
                        && entries.iter().all(Commit::valid)
                }
                (Query::Detail { sha }, Self::Detail(detail)) => {
                    detail.commit.valid()
                        && detail.commit.sha[..sha.len()].eq_ignore_ascii_case(sha)
                        && multiline(&detail.message, MESSAGE)
                        && valid_changes(&detail.files)
                }
                (Query::Diff { .. }, Self::Diff(body)) => multiline(body, DIFF),
                _ => false,
            }
    }
}

/// Empty paths denote the grant itself. Only descendants can be requested.
/// Once the first result arrives, pin that repository for details and paging.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub cwd: String,
    pub expected: Option<String>,
    pub tracked_only: bool,
}
impl Target {
    pub(crate) fn accepts(&self, repo: &str) -> bool {
        (repo.is_empty()
            || (path_valid(repo)
                && (self.cwd == repo
                    || self
                        .cwd
                        .strip_prefix(repo)
                        .is_some_and(|s| s.starts_with('/')))))
            && self.expected.as_deref().is_none_or(|v| v == repo)
    }
    pub(crate) fn valid(&self) -> bool {
        (self.cwd.is_empty() || path_valid(&self.cwd))
            && self.expected.as_deref().is_none_or(|v| self.accepts(v))
    }
}

pub fn local(root: &Path, query: &Query, cancel: impl Fn() -> bool) -> Result<Reply, String> {
    scoped(root, &Target::default(), query, cancel).map(|(_, data)| data)
}
pub(crate) fn scoped(
    root: &Path,
    target: &Target,
    query: &Query,
    cancel: impl Fn() -> bool,
) -> Result<(String, Reply), String> {
    run(root, target, query, None, cancel)
}

pub(crate) fn run(
    root: &Path,
    target: &Target,
    query: &Query,
    external: Option<&External>,
    cancel: impl Fn() -> bool,
) -> Result<(String, Reply), String> {
    if !query.valid() || !target.valid() {
        return Err(BAD.into());
    }
    let (dir, result) = command::execute(root, target, query, external, cancel)?;
    // A longer query may span a checkout switch. Never publish a stale
    // result under a replacement marker or a newly nested repository.
    if let Some(grant) = external
        && inspect(root, grant.login(), target)? != *grant
    {
        return Err("Git 元数据链接已变化，请重新确认工作树与元数据目录".into());
    }
    if !result.valid_for(query) {
        return Err(BAD.into());
    }
    // Leave space for the transport envelope, including JSON escaping overhead.
    if serde_json::to_vec(&result).map_err(|_| BAD)?.len() > 1000 * 1024 {
        return Err(LARGE.into());
    }
    Ok((dir, result))
}

pub fn remote_at(
    client: &mut index::Client,
    project: &ProjectRoot,
    target: Target,
    query: Query,
    cancel: impl Fn() -> bool,
) -> Result<(String, Reply), String> {
    match client.request(
        project,
        &Paths::default(),
        index::Action::GitAt { target, query },
        cancel,
    )? {
        index::ResultSet::GitAt { repo, reply } => Ok((repo, reply)),
        _ => Err(BAD.into()),
    }
}

/// Use a dedicated client. No compiler or language server path is accepted.
pub fn remote(
    client: &mut index::Client,
    project: &ProjectRoot,
    query: Query,
    cancel: impl Fn() -> bool,
) -> Result<Reply, String> {
    if !query.valid() {
        return Err(BAD.into());
    }
    match client.request(
        project,
        &Paths::default(),
        index::Action::Git(query),
        cancel,
    )? {
        index::ResultSet::Git(data) => Ok(data),
        _ => Err(BAD.into()),
    }
}
