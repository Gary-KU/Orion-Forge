//! On-demand system Git over the existing SSH connection. No installer, daemon,
//! index RPC, terminal input or per-user files. One exec channel per invocation.
use super::{BAD, FAILED, ISOLATION, LARGE, PERMISSION, Reader, UNSAFE};
use crate::git::{DIFF, External, ProjectRoot, Query, Reply, Target, path_valid};
use forge_remote::{browser::valid_project_binding, native_ssh};
use forge_tools::transport::ToolProcess;
use std::{
    cell::OnceCell,
    io,
    process::Command,
    time::{Duration, Instant},
};

const CLOSED: &str = "SSH Git 读取通道已关闭，请检查连接和远端 Linux 的 Bash 与 Git";
const TIMEOUT: &str = "Git 查询超时，请缩小查询范围";
const CHANGED: &str = "仓库位置已变化，请重新打开 Git Graph";
const CANCEL: &str = "Git 查询已取消";

fn open(host: &str) -> Result<ToolProcess, String> {
    let spec = forge_remote::git_read(host)?;
    if let Some(channel) =
        native_ssh::open_exec_tool(host, spec.args.last().ok_or(BAD)?, Duration::from_secs(8))
    {
        // Never retry an exec refusal on a different connection.
        return channel;
    }
    let mut command = Command::new(spec.program);
    command.args(spec.args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    ToolProcess::spawn(&mut command).map_err(|_| CLOSED.into())
}

fn failure(code: &str) -> &'static str {
    match code {
        "outside" => "Git 元数据超出项目授权。可单独核对此仓库的 Git 目录。",
        "missing" => "当前目录在授权范围内没有 Git 仓库，请确认仓库根目录",
        "changed" => CHANGED,
        "denied" => PERMISSION,
        "git" => "找不到系统 Git，请检查 /usr/bin/git",
        "unsafe" => UNSAFE,
        "worktree" => "Git worktree 的公共目录或反向指针不匹配，请检查工作树",
        "isolation" => ISOLATION,
        "large" => LARGE,
        "timeout" => TIMEOUT,
        "failed" => FAILED,
        "login" => "SSH 登录目录或项目物理路径已变化，请重新确认项目",
        _ => BAD,
    }
}

struct Read<'a> {
    project: &'a ProjectRoot,
    target: &'a Target,
    expected: OnceCell<String>,
    metadata: &'a str,
    literal: String,
    cancelled: &'a dyn Fn() -> bool,
    end: Instant,
}

impl<'a> Read<'a> {
    fn new(
        project: &'a ProjectRoot,
        target: &'a Target,
        grant: Option<&'a External>,
        cancelled: &'a dyn Fn() -> bool,
    ) -> Result<Self, String> {
        if !target.valid()
            || project.login() == "/"
            || !valid_project_binding(project.physical(), project.login())
        {
            return Err(BAD.into());
        }
        let mut expected = target.expected.clone();
        let mut metadata = "";
        let mut literal = String::new();
        if let Some(grant) = grant {
            let mut pinned = grant.clone();
            if !pinned.take_host(project.host())
                || !pinned.bound_to(project.physical(), project.login())
                || !pinned.valid_for(target)
            {
                return Err(CHANGED.into());
            }
            literal = pinned.literal(target).ok_or(CHANGED)?;
            metadata = &grant.metadata;
            expected = Some(grant.repo.clone());
        }
        Ok(Self {
            project,
            target,
            expected: expected.map(OnceCell::from).unwrap_or_default(),
            metadata,
            literal,
            cancelled,
            end: Instant::now() + Duration::from_secs(18),
        })
    }

    fn check(&self) -> Result<(), String> {
        if (self.cancelled)() {
            return Err(CANCEL.into());
        }
        if Instant::now() >= self.end {
            return Err(TIMEOUT.into());
        }
        Ok(())
    }

    // A newline is forbidden even in file names. No values enter shell source;
    // all input is data on stdin. '/' cannot name a relative repo ('' can).
    fn request(&self, op: &str, args: &[&str]) -> Result<String, String> {
        self.check()?;
        let fields = [
            self.project.login(),
            self.project.physical(),
            &self.target.cwd,
            self.expected.get().map_or("/", String::as_str),
            self.metadata,
            &self.literal,
            op,
        ];
        let mut request = String::new();
        for field in fields.iter().chain(args) {
            if field.contains(['\n', '\r', '\0']) {
                return Err(BAD.into());
            }
            request.push_str(field);
            request.push('\n');
        }
        if request.len() > 16 * 1024 {
            return Err(BAD.into());
        }
        let tool = open(self.project.host())?;
        self.check()?;
        tool.send(request.into_bytes()).map_err(|_| CLOSED)?;
        let body = loop {
            self.check()?;
            match tool.recv(Duration::from_millis(25)) {
                Ok(bytes) => break bytes,
                Err(e) if e.kind() == io::ErrorKind::TimedOut => continue,
                Err(_) => return Err(CLOSED.into()),
            }
        };
        self.check()?;
        let text = String::from_utf8(body).map_err(|_| BAD)?;
        if let Some(code) = text.strip_prefix("error ") {
            return Err(failure(code).into());
        }
        Ok(text)
    }

    fn exchange(&self, op: &str, args: &[&str], limit: usize) -> Result<String, String> {
        let text = self.request(op, args)?;
        let mut split = text.splitn(3, '\n');
        let kind = split.next().ok_or(BAD)?;
        let dir = split.next().ok_or(BAD)?;
        let data = split.next().ok_or(BAD)?;
        if kind != op
            || !self.target.accepts(dir)
            || self.expected.get_or_init(|| dir.into()) != dir
        {
            return Err(CHANGED.into());
        }
        if data.len() > limit {
            return Err(LARGE.into());
        }
        Ok(data.into())
    }
}

impl Reader for Read<'_> {
    fn tracked_only(&self) -> bool {
        self.target.tracked_only
    }
    fn check_path(&self, path: &str, _: bool, _: bool) -> Result<(), String> {
        // Physical checks run on the SSH host, immediately before Git.
        path_valid(path).then_some(()).ok_or_else(|| BAD.into())
    }
    fn output(&self, args: &[&str], limit: usize, no_index: bool) -> Result<String, String> {
        let op = if no_index {
            "add"
        } else if limit == DIFF {
            "diff"
        } else {
            "read"
        };
        self.exchange(op, args, limit)
    }
}

/// Find the nearest repository marker at or above the authorized project
/// root. Only a physical ancestor path is returned; no repository data is
/// provided and the desktop must ask for fresh consent before using it.
pub fn ssh_discover(
    project: &ProjectRoot,
    cancel: impl Fn() -> bool,
) -> Result<Option<String>, String> {
    let target = Target::default();
    let reader = Read::new(project, &target, None, &cancel)?;
    let text = reader.request("discover", &[])?;
    if text == "none\n" {
        return Ok(None);
    }
    let mut split = text.splitn(3, '\n');
    if split.next() != Some("discover") {
        return Err(BAD.into());
    }
    let path = split.next().ok_or(BAD)?;
    if !split.next().is_some_and(str::is_empty)
        || path.len() > 1024
        || !path.starts_with('/')
        || path == "/"
        || !path.bytes().all(|b| (0x20..=0x7e).contains(&b))
        || path
            .split('/')
            .skip(1)
            .any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(BAD.into());
    }
    let physical = project.physical();
    if !(physical == path
        || physical
            .strip_prefix(path)
            .is_some_and(|p| p.starts_with('/')))
    {
        return Err(BAD.into());
    }
    if physical == path {
        return Ok(None);
    }
    Ok(Some(path.to_owned()))
}

pub fn ssh_inspect(
    project: &ProjectRoot,
    cwd: &str,
    cancel: impl Fn() -> bool,
) -> Result<External, String> {
    let target = Target {
        cwd: cwd.into(),
        ..Default::default()
    };
    let reader = Read::new(project, &target, None, &cancel)?;
    let raw = reader.exchange("link", &[], 4096)?;
    let mut link = External::from_literal(
        project.physical(),
        project.login(),
        &target,
        reader.expected.get().ok_or(BAD)?,
        &raw,
    )
    .ok_or(UNSAFE)?;
    link.pin_host(project.host());
    Ok(link)
}

pub fn ssh_at(
    project: &ProjectRoot,
    target: &Target,
    query: &Query,
    grant: Option<&External>,
    cancel: impl Fn() -> bool,
) -> Result<(String, Reply), String> {
    if !query.valid() {
        return Err(BAD.into());
    }
    let reader = Read::new(project, target, grant, &cancel)?;
    let result = reader.query(query)?;
    reader.check()?;
    if !result.valid_for(query) {
        return Err(BAD.into());
    }
    Ok((reader.expected.into_inner().ok_or(BAD)?, result))
}
