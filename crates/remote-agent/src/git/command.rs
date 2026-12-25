//! One bounded Git process at a time. All argv is assembled here. Paths are
//! literal after --, transport/environment hooks and external converters are off.
use super::{BAD, DIFF, External, LARGE, Query, Reply, Target, parse};
#[cfg(target_os = "linux")]
mod landlock;
mod metadata;
pub(super) mod ssh;
use std::{
    fs::{self, File, Metadata},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const UNSAFE: &str = "不允许不安全或越界的仓库元数据，请检查 .git 链接、过滤器和外部配置";
const FAILED: &str = "Git 查询失败，请检查仓库读取权限、所有权、引用及 Git 版本";
const SYSTEM_GIT: &str = "/usr/bin/git";
const ISOLATION: &str =
    "外置 Git 元数据需要 Linux Landlock ABI ≥3 和 openat2，无法安全隔离 Git 查询";
const PERMISSION: &str = "无权读取 Git 仓库，请检查当前账号的目录访问权和元数据读权限";

fn access_error(err: std::io::Error) -> &'static str {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        PERMISSION
    } else {
        UNSAFE
    }
}

fn git_launch_error(err: std::io::Error) -> &'static str {
    match err.kind() {
        std::io::ErrorKind::NotFound => "找不到系统 Git，请检查 Git 安装和执行路径",
        std::io::ErrorKind::PermissionDenied => "无法启动 Git，请检查执行权限和仓库目录访问权",
        _ => "无法启动系统 Git，请检查安装",
    }
}

// Linux agents may see a checkout change while a query is being prepared.
// Recheck the opened file and never follow a substituted final link or block
// opening a pipe in place of a pointer/config file.
fn open_metadata(path: &Path) -> Result<File, String> {
    let mut options = File::options();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(access_error)?;
    if !file.metadata().map_err(access_error)?.is_file() {
        return Err(UNSAFE.into());
    }
    Ok(file)
}

const IO_LIMIT: usize = 2 * 1024 * 1024;
const CONFIG_LIMIT: usize = 256 * 1024;
const LOG: &str = "--format=%H%x00%P%x00%D%x00%s%x00%an%x00%ct";
const DETAIL: &str = "--format=%H%x00%P%x00%D%x00%s%x00%an%x00%ct%x00%B";
const SHOW: [&str; 6] = [
    "--first-parent",
    "--no-show-signature",
    "--no-textconv",
    "--no-ext-diff",
    "--ignore-submodules=all",
    "--find-renames",
];

fn link(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    m.is_symlink()
}

// Check each existing ancestor. Deleted paths are valid Git history filters.
fn checked(root: &Path, path: &str) -> Result<Option<Metadata>, String> {
    let mut location = root.to_owned();
    let mut last = None;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        location.push(part);
        match fs::symlink_metadata(&location) {
            Ok(m) if !link(&m) && (m.is_dir() || (parts.peek().is_none() && m.is_file())) => {
                last = Some(m)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(access_error(error).into()),
            _ => return Err(UNSAFE.into()),
        }
    }
    Ok(last)
}

fn config_allowed(text: &str) -> bool {
    // An arbitrary driver name can be selected in .gitattributes. Reject the
    // entire driver/include section, including deprecated [filter.name] syntax.
    text.trim_start_matches('\u{feff}').lines().all(|line| {
        let line = line.trim_start();
        if let Some(section) = line.strip_prefix('[') {
            let name = section
                .trim_start()
                .split(['.', ' ', '\t', ']', '"'])
                .next()
                .unwrap_or_default();
            !matches!(
                name.to_ascii_lowercase().as_str(),
                "filter" | "include" | "includeif"
            )
        } else {
            let key = line.split(['=', ' ', '\t']).next().unwrap_or_default();
            !matches!(
                key.to_ascii_lowercase().as_str(),
                "worktree"
                    | "alternaterefscommand"
                    | "partialclone"
                    | "promisor"
                    | "worktreeconfig"
                    | "objectformat"
                    | "refstorage"
            )
        }
    })
}

struct Repository {
    worktree: PathBuf,
    metadata: metadata::Dirs,
    relative: String,
}

fn nearest<'a>(root: &Path, target: &'a Target) -> Result<(PathBuf, &'a str, Metadata), String> {
    if !root.is_absolute() {
        return Err(UNSAFE.into());
    }
    let meta = root.symlink_metadata().map_err(access_error)?;
    if !meta.is_dir() || link(&meta) {
        return Err(UNSAFE.into());
    }
    let root = root.canonicalize().map_err(access_error)?;
    if !target.cwd.is_empty() && !checked(&root, &target.cwd)?.is_some_and(|m| m.is_dir()) {
        return Err("当前 SSH 目录不可用，请核对终端路径".into());
    }
    let mut relative = target.cwd.as_str();
    loop {
        let dir = root.join(relative);
        let git = dir.join(".git");
        match git.symlink_metadata() {
            Ok(m) => {
                if !target.accepts(relative) {
                    return Err("仓库位置已变化，请重新打开 Git Graph".into());
                }
                // An invalid nearer repository must never reveal the outer one.
                return Ok((root, relative, m));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if relative.is_empty() {
                    return Err("当前目录在授权范围内没有 Git 仓库，请确认仓库根目录".into());
                }
                relative = relative.rsplit_once('/').map_or("", |(p, _)| p);
            }
            Err(error) => return Err(access_error(error).into()),
        }
    }
}

pub(crate) fn inspect(root: &Path, login: &str, target: &Target) -> Result<External, String> {
    if !cfg!(target_os = "linux") {
        return Err(ISOLATION.into());
    }
    if !target.valid() {
        return Err(BAD.into());
    }
    let (physical, relative, marker) = nearest(root, target)?;
    if physical != root || !marker.is_symlink() {
        return Err(UNSAFE.into());
    }
    let raw = fs::read_link(physical.join(relative).join(".git")).map_err(access_error)?;
    External::from_literal(
        root.to_str().ok_or(UNSAFE)?,
        login,
        target,
        relative,
        raw.to_str().ok_or(UNSAFE)?,
    )
    .ok_or_else(|| UNSAFE.into())
}

fn repository(
    root: &Path,
    target: &Target,
    external: Option<&External>,
) -> Result<Repository, String> {
    let (worktree, relative, metadata) = if let Some(grant) = external {
        if inspect(root, grant.login(), target)? != *grant {
            return Err("Git 元数据链接已变化，请重新确认工作树与元数据目录".into());
        }
        let dirs = metadata::external(Path::new(&grant.metadata))?;
        (root.join(&grant.repo), grant.repo.as_str(), dirs)
    } else {
        let (root, relative, marker) = nearest(root, target)?;
        let dir = root.join(relative);
        let dirs = metadata::resolve(&root, &dir, &marker)?;
        (dir, relative, dirs)
    };
    validate_metadata(&metadata.private)?;
    if metadata.common != metadata.private {
        validate_metadata(&metadata.common)?;
    }
    Ok(Repository {
        worktree,
        metadata,
        relative: relative.into(),
    })
}

fn validate_metadata(metadata: &Path) -> Result<(), String> {
    for entry in [
        "config.worktree",
        "objects/info/alternates",
        "objects/info/http-alternates",
    ] {
        if checked(metadata, entry)?.is_some() {
            return Err(UNSAFE.into());
        }
    }
    for entry in [
        "HEAD",
        "index",
        "packed-refs",
        "shallow",
        "objects/pack",
        "info/attributes",
        "refs/heads",
        "refs/tags",
        "refs/remotes",
    ] {
        checked(metadata, entry)?;
    }
    if let Some(m) = checked(metadata, "config")? {
        if !m.is_file() || m.len() > CONFIG_LIMIT as u64 {
            return Err(UNSAFE.into());
        }
        let mut config = String::new();
        open_metadata(&metadata.join("config"))?
            .take(CONFIG_LIMIT as u64 + 1)
            .read_to_string(&mut config)
            .map_err(|_| UNSAFE)?;
        if config.len() > CONFIG_LIMIT || config.contains('\0') || !config_allowed(&config) {
            return Err(UNSAFE.into());
        }
    }
    Ok(())
}

fn command(root: &Path, metadata: &metadata::Dirs, external: bool) -> Result<Command, String> {
    let mut cmd = Command::new(if external { SYSTEM_GIT } else { "git" });
    cmd.current_dir(root)
        .env_clear()
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::{env, os::windows::process::CommandExt};
        // Keep Git for Windows discoverable while excluding the repository
        // and relative directories from executable lookup.
        let path = env::var_os("PATH").ok_or(FAILED)?;
        let dirs = env::split_paths(&path)
            .filter(|p| p.is_absolute() && !p.as_os_str().as_encoded_bytes().starts_with(br"\\"))
            .filter_map(|p| {
                p.canonicalize()
                    .ok()
                    .filter(|d| !d.starts_with(root) && d.is_dir())
            });
        cmd.env("PATH", env::join_paths(dirs).map_err(|_| FAILED)?);
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.creation_flags(0x08000000);
    }
    #[cfg(not(windows))]
    cmd.env("PATH", "/usr/bin:/bin");
    if external {
        #[cfg(not(target_os = "linux"))]
        return Err(ISOLATION.into());
        #[cfg(target_os = "linux")]
        {
            cmd.env("PATH", "/dev/null")
                .env("GIT_EXEC_PATH", "/dev/null")
                .env("GIT_ASKPASS", "/dev/null")
                .env("GIT_SSH_COMMAND", "/dev/null");
            landlock::restrict(&mut cmd, root, &metadata.private)?;
        }
    }
    cmd.args(["--no-optional-locks", "--no-pager", "--literal-pathspecs"]);
    let mut git_dir = std::ffi::OsString::from("--git-dir=");
    // Git for Windows cannot consume the verbatim prefix of a canonical path.
    if metadata.private == root.join(".git") {
        git_dir.push(".git");
    } else {
        git_dir.push(metadata::git_path(&metadata.private));
    }
    cmd.env("GIT_COMMON_DIR", metadata::git_path(&metadata.common));
    cmd.arg(git_dir).arg("--work-tree=.");
    for value in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "core.quotePath=false",
        "core.excludesFile=/dev/null",
        "core.attributesFile=/dev/null",
        "color.ui=false",
        "log.showSignature=false",
        "log.mailmap=false",
        "diff.orderFile=/dev/null",
        "diff.renameLimit=500",
        "submodule.recurse=false",
        "i18n.logOutputEncoding=UTF-8",
    ] {
        cmd.args(["-c", value]);
    }
    Ok(cmd)
}

struct Run<'a> {
    root: &'a Path,
    metadata: &'a metadata::Dirs,
    external: bool,
    tracked_only: bool,
    cancelled: &'a dyn Fn() -> bool,
    end: Instant,
}

impl Run<'_> {
    fn check(&self) -> Result<(), String> {
        if (self.cancelled)() {
            Err("Git 查询已取消".into())
        } else if Instant::now() >= self.end {
            Err("Git 查询超时，请缩小查询范围".into())
        } else {
            Ok(())
        }
    }
}

impl Reader for Run<'_> {
    fn tracked_only(&self) -> bool {
        self.tracked_only
    }
    fn check_path(&self, path: &str, file: bool, addition: bool) -> Result<(), String> {
        let m = checked(self.root, path)?;
        if file && m.as_ref().is_some_and(|m| !m.is_file()) {
            return Err(BAD.into());
        }
        if addition && !m.is_some_and(|m| m.is_file() && m.len() <= DIFF as u64) {
            return Err(LARGE.into());
        }
        Ok(())
    }
    fn output(&self, args: &[&str], limit: usize, no_index: bool) -> Result<String, String> {
        self.check()?;
        let mut child = command(self.root, self.metadata, self.external)?
            .args(args)
            .spawn()
            .map_err(|err| {
                #[cfg(target_os = "linux")]
                if self.external && err.raw_os_error() == Some(libc::EOPNOTSUPP) {
                    return ISOLATION;
                }
                git_launch_error(err)
            })?;
        let result = (|| {
            let pipe = child.stdout.take().ok_or(FAILED)?;
            let (sender, receiver) = mpsc::sync_channel(1);
            thread::Builder::new()
                .name("git-output".into())
                .spawn(move || {
                    let mut bytes = Vec::new();
                    let result = pipe
                        .take(limit as u64 + 1)
                        .read_to_end(&mut bytes)
                        .map(|_| bytes);
                    let _ = sender.send(result);
                })
                .map_err(|_| FAILED)?;
            let bytes = loop {
                self.check()?;
                match receiver.recv_timeout(Duration::from_millis(20)) {
                    Ok(Ok(data)) => break data,
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    _ => return Err(FAILED.into()),
                }
            };
            if bytes.len() > limit {
                return Err(LARGE.into());
            }
            loop {
                self.check()?;
                if let Some(status) = child.try_wait().map_err(|_| FAILED)? {
                    if self.external && status.code() == Some(127) {
                        return Err(
                            "隔离环境无法运行 /usr/bin/git，请检查系统 Git 及其动态库".into()
                        );
                    }
                    if !status.success() && !(no_index && status.code() == Some(1)) {
                        return Err(FAILED.into());
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            String::from_utf8(bytes).map_err(|_| BAD.into())
        })();
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }
}

// A local process and a one-shot SSH channel use the same argument builder,
// eligibility checks for a diff, output limits and NUL-delimited parsers.
trait Reader {
    fn tracked_only(&self) -> bool;
    fn check_path(&self, path: &str, file: bool, addition: bool) -> Result<(), String>;
    fn output(&self, args: &[&str], limit: usize, no_index: bool) -> Result<String, String>;

    fn status(&self) -> Result<super::Status, String> {
        let raw = self.output(
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "--no-ahead-behind",
                "--ignore-submodules=all",
                if self.tracked_only() {
                    "--untracked-files=no"
                } else {
                    "--untracked-files=all"
                },
                "--renames",
                "-z",
            ],
            IO_LIMIT,
            false,
        )?;
        parse::status(&raw)
    }

    fn detail(&self, sha: &str) -> Result<super::Detail, String> {
        let target = format!("{sha}^{{commit}}");
        let mut args = vec![
            "show",
            DETAIL,
            "--decorate=full",
            "-z",
            "--raw",
            "--numstat",
        ];
        args.extend(SHOW);
        args.extend([target.as_str(), "--"]);
        let result = parse::detail(&self.output(&args, IO_LIMIT, false)?)?;
        if !result
            .commit
            .sha
            .get(..sha.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(sha))
        {
            return Err(BAD.into());
        }
        Ok(result)
    }

    fn diff(&self, sha: Option<&str>, path: &str) -> Result<String, String> {
        self.check_path(path, true, false)?;
        let (files, baseline) = if let Some(sha) = sha {
            let detail = self.detail(sha)?;
            (detail.files, Some(detail.commit.sha))
        } else {
            let status = self.status()?;
            (status.files, status.head)
        };
        let change = files
            .iter()
            .find(|f| f.path == path)
            .ok_or("当前文件未列在变更中，请刷新 Git 状态")?;
        let mut args = if sha.is_some() {
            let mut args = vec!["show", "--format=", "--patch"];
            args.extend(SHOW);
            args
        } else {
            vec![
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=all",
                "--find-renames",
            ]
        };
        if let Some(oid) = baseline.as_deref() {
            // A remote status or detail reply is data, never an option for
            // the next Git invocation. Only a full verified object ID goes in.
            if !super::oid(oid) {
                return Err(BAD.into());
            }
            args.push(oid);
        }
        args.push("--");
        if let Some(old) = change.old_path.as_deref() {
            self.check_path(old, false, false)?;
            args.push(old);
        }
        args.push(path);
        let addition = sha.is_none() && (change.status == 'A' || baseline.is_none());
        let body = if addition {
            self.check_path(path, true, true)?;
            self.output(
                &[
                    "diff",
                    "--no-index",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--",
                    "/dev/null",
                    path,
                ],
                DIFF,
                true,
            )?
        } else {
            self.output(&args, DIFF, false)?
        };
        Ok(body.replace("\r\n", "\n"))
    }

    fn query(&self, query: &Query) -> Result<Reply, String> {
        match query {
            Query::Status => self.status().map(Reply::Status),
            Query::Detail { sha } => self.detail(sha).map(Reply::Detail),
            Query::Diff { sha, path } => self.diff(sha.as_deref(), path).map(Reply::Diff),
            Query::Log {
                reference,
                path,
                skip,
                limit,
            }
            | Query::Search {
                reference,
                path,
                skip,
                limit,
                ..
            } => {
                let search = match query {
                    Query::Search { search, .. } => Some(search.trim()),
                    _ => None,
                };
                let skip = format!("--skip={skip}");
                let count = format!("--max-count={limit}");
                let mut args = vec![
                    "log",
                    "--topo-order",
                    "--parents",
                    "--decorate=full",
                    "--ignore-submodules=all",
                    "--no-show-signature",
                    "--no-textconv",
                    "--no-ext-diff",
                    "-z",
                    if search.is_some() { DETAIL } else { LOG },
                    &skip,
                    &count,
                    reference.as_deref().unwrap_or("--all"),
                    "--",
                ];
                if let Some(path) = path {
                    self.check_path(path, false, false)?;
                    args.push(path);
                }
                parse::log(&self.output(&args, IO_LIMIT, false)?, *limit, search)
            }
        }
    }
}

pub(super) fn execute(
    root: &Path,
    target: &Target,
    query: &Query,
    external: Option<&External>,
    cancel: impl Fn() -> bool,
) -> Result<(String, Reply), String> {
    if cancel() {
        return Err("Git 查询已取消".into());
    }
    let repo = repository(root, target, external)?;
    let run = Run {
        root: &repo.worktree,
        metadata: &repo.metadata,
        external: external.is_some(),
        tracked_only: target.tracked_only,
        cancelled: &cancel,
        end: Instant::now() + Duration::from_secs(14),
    };
    Ok((repo.relative, run.query(query)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, ffi::OsStr};

    #[test]
    fn distinguish_missing_git_and_denied_launch_or_metadata() {
        use std::io::ErrorKind::{NotFound, PermissionDenied};
        assert!(git_launch_error(NotFound.into()).contains("找不到系统 Git"));
        assert!(git_launch_error(PermissionDenied.into()).contains("执行权限"));
        assert!(access_error(PermissionDenied.into()).contains("读权限"));
    }

    #[test]
    fn git_has_fixed_read_only_flags_no_user_configuration_or_network_transport() {
        let temp = tempfile::tempdir().unwrap();
        let metadata = metadata::Dirs {
            private: temp.path().join(".git"),
            common: temp.path().join(".git"),
        };
        let cmd = command(temp.path(), &metadata, false).unwrap();
        assert_eq!(cmd.get_program(), "git");
        let args: Vec<_> = cmd.get_args().collect();
        for arg in [
            "--literal-pathspecs",
            "--no-optional-locks",
            "--no-pager",
            "--git-dir=.git",
            "--work-tree=.",
            "core.hooksPath=/dev/null",
            "core.fsmonitor=false",
            "log.showSignature=false",
            "submodule.recurse=false",
            "core.attributesFile=/dev/null",
        ] {
            assert!(args.contains(&OsStr::new(arg)), "{arg}");
        }
        let env: BTreeMap<_, _> = cmd.get_envs().collect();
        for (name, value) in [
            ("GIT_ALLOW_PROTOCOL", ""),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_ATTR_NOSYSTEM", "1"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
        ] {
            assert_eq!(
                env.get(OsStr::new(name)),
                Some(&Some(OsStr::new(value))),
                "{name}"
            );
        }
    }
}
