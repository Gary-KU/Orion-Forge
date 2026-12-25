//! Explicit management channel. Only an existing, pinned OpenSSH session
//! target may be used. No manifest string is placed in an SSH command.
pub use forge_remote::bundle::Bundle;
use forge_remote::{
    AgentOperation, agent_command,
    browser::{ReadSession, validate_directory},
    bundle::{self, Manifest},
    toolchain::{Hints, Report, Source},
};
use forge_tools::transport::ToolProcess;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Seek},
    path::Path,
    process::Command,
    time::Duration,
};

#[cfg(target_os = "linux")]
mod linux;
const UNAVAILABLE: &str = "无法连接工具管理代理，请检查主机密钥、公钥和 Linux 代理版本";
const UNKNOWN: &str = "工具操作结果未知，请重新检查远端工具状态，不要盲目重试";
const INVALID: &str = "工具管理请求或响应无效";
const PROBE_FAILED: &str =
    "账号工具探测失败，请核对非 root 登录目录及权限，旧代理请更新 ~/.local/bin/forge-remote-agent";
const MAX_ACCOUNT_REPLY: usize = 32 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Request {
    ProbeAccount {
        login: String,
    },
    Stage {
        login: String,
        manifest: Manifest,
    },
    Publish(String),
    Remove {
        login: String,
        tool: String,
        version: String,
    },
}

impl Request {
    fn tool(&self) -> Option<&str> {
        match self {
            Self::Stage { manifest, .. } => Some(&manifest.name),
            Self::Remove { tool, .. } => Some(tool),
            Self::ProbeAccount { .. } | Self::Publish(_) => None,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Reply {
    Account(Box<Report>),
    Ready { home: String, token: String },
    Complete,
    Failed(Fault),
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Fault {
    Restricted,
    Unsupported,
    Conflict,
    Changed,
    Arch,
    BadHash,
    Disk,
    Timeout,
    Glibc,
    NotUniversal,
    Version,
    Uncertain,
    Busy,
}
impl Fault {
    fn text(self, tool: Option<&str>) -> &'static str {
        match self {
            // Agents predating the Java kit report Arch for an unknown
            // Stage payload and Restricted for an unknown removal target.
            Self::Arch if tool == Some("jdtls") => {
                "Java 包架构不匹配或代理过旧，请核对架构并更新 ~/.local/bin/forge-remote-agent"
            }
            Self::Restricted if tool == Some("jdtls") => {
                "请核对非 root 账户及工具目录权限，旧代理需更新后才能管理 Java 包"
            }
            Self::Restricted => "仅支持本人拥有的安全托管路径及非 root Linux 登录账号",
            Self::Unsupported => "此操作需要支持工具管理的 Linux x86_64 或 aarch64 代理",
            Self::Conflict => "该版本已存在，不会覆盖，请先核对已托管版本",
            Self::Changed => "工具记录或目录内容已变化，已拒绝操作",
            Self::Arch => "执行格式错误或 Linux CPU 架构不匹配",
            Self::BadHash => "文件大小或 SHA-256 校验失败，工具未发布",
            Self::Disk => "无法完成工具暂存或原子发布，请检查空间和文件系统",
            Self::Timeout => "工具自检超时，请核对离线包",
            Self::Glibc => "服务器 glibc 版本不兼容，请更换静态或低 glibc 构建",
            Self::NotUniversal => "需要 Universal Ctags，请核对离线包",
            Self::Version => "工具版本自检未通过，请检查运行库和版本",
            Self::Uncertain => UNKNOWN,
            Self::Busy => "该账号正在进行工具管理，请稍后重试",
        }
    }
}
#[cfg(any(test, target_os = "linux"))]
fn classify(name: &str, version: &str, ok: bool, out: &str) -> Result<(), Fault> {
    let text = out.to_ascii_lowercase();
    if text.contains("glibc_") && text.contains("not found") {
        return Err(Fault::Glibc);
    }
    if text.contains("exec format error") {
        return Err(Fault::Arch);
    }
    if !ok {
        return Err(Fault::Version);
    }
    let banner = match name {
        "ctags" => text
            .lines()
            .find_map(|s| s.trim_start().strip_prefix("universal ctags "))
            .ok_or(Fault::NotUniversal)?,
        "clangd" => text.split_once("clangd version").ok_or(Fault::Version)?.1,
        "jdtls" => {
            let actual = text
                .split_once("version \"")
                .and_then(|(_, suffix)| suffix.split_once('"'))
                .map(|(v, _)| v)
                .ok_or(Fault::Version)?;
            return if actual == version && matches!(version.split('.').next(), Some("21" | "25")) {
                Ok(())
            } else {
                Err(Fault::Version)
            };
        }
        _ => return Err(Fault::Restricted),
    };
    // Permit distro packaging suffixes and shortened versions such as "20",
    // but never publish a 19.x executable under an LLVM 20 resource tree.
    let suffix = |c: char| !c.is_ascii_digit() && c != '.';
    let expected = version.split(suffix).next().ok_or(Fault::Version)?;
    let actual = banner
        .trim_start()
        .split(suffix)
        .next()
        .ok_or(Fault::Version)?;
    if expected.is_empty()
        || !(actual == expected
            || actual
                .strip_prefix(expected)
                .is_some_and(|rest| rest.starts_with('.')))
    {
        return Err(Fault::Version);
    }
    Ok(())
}
fn target(name: &str, version: &str) -> bool {
    bundle::supported(name) && bundle::version_ok(version)
}
pub fn available(config_dir: &Path, name: &str, arch: &str) -> Result<Option<Bundle>, String> {
    let exe = std::env::current_exe().map_err(|_| INVALID)?;
    Bundle::find(config_dir, exe.parent().ok_or(INVALID)?, name, arch)
}

fn connect(host: &str) -> Result<ToolProcess, String> {
    let spec = agent_command(host, AgentOperation::Install)?;
    if let Some(Ok(proc)) = forge_remote::native_ssh::open_exec_tool(
        host,
        spec.args.last().ok_or(INVALID)?,
        Duration::from_secs(8),
    ) {
        return Ok(proc);
    }
    let mut command = Command::new(spec.program);
    command.args(spec.args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    ToolProcess::spawn(&mut command).map_err(|_| UNAVAILABLE.into())
}

const MAGIC: &[u8] = b"FTI1";
fn encode(s: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut frame = MAGIC.to_vec();
    serde_json::to_writer(&mut frame, s)?;
    Ok(frame)
}
fn rpc(p: &ToolProcess, req: &Request) -> Result<Reply, String> {
    let failure = match req {
        Request::ProbeAccount { .. } => PROBE_FAILED,
        Request::Stage { .. } => UNAVAILABLE,
        Request::Publish(_) | Request::Remove { .. } => UNKNOWN,
    };
    p.send(encode(req).map_err(|_| INVALID)?)
        .map_err(|_| failure)?;
    let response = p.recv(Duration::from_secs(120)).map_err(|_| failure)?;
    decode(req, &response, failure)
}

fn decode(req: &Request, response: &[u8], failure: &str) -> Result<Reply, String> {
    let limit = if matches!(req, Request::ProbeAccount { .. }) {
        MAX_ACCOUNT_REPLY
    } else {
        8192
    };
    let bytes = response
        .strip_prefix(MAGIC)
        .filter(|s| s.len() <= limit)
        .ok_or(failure)?;
    let reply: Reply = serde_json::from_slice(bytes).map_err(|_| failure)?;
    match (req, &reply) {
        // Older FTI1 agents reject unknown request variants as Restricted.
        (Request::ProbeAccount { .. }, Reply::Failed(Fault::Restricted)) => {
            Err(PROBE_FAILED.into())
        }
        (_, Reply::Failed(err)) => Err(err.text(req.tool()).into()),
        (Request::ProbeAccount { login }, Reply::Account(report))
            if valid_account_report(login, report) =>
        {
            Ok(reply)
        }
        (Request::Stage { .. }, Reply::Ready { .. })
        | (Request::Publish(_) | Request::Remove { .. }, Reply::Complete) => Ok(reply),
        _ => Err(failure.into()),
    }
}

fn valid_account_report(login: &str, report: &Report) -> bool {
    let managed = format!("{login}/{}/", bundle::MANAGED);
    report.valid()
        && report.hints == Hints::default()
        && report.tools.iter().all(|status| match &status.found {
            Err(_) => true,
            Ok(found) => match found.source {
                Source::Managed => found.path.starts_with(&managed),
                Source::Path => found.path.starts_with("/usr/") || found.path.starts_with("/bin/"),
                Source::Custom | Source::Project => false,
            },
        })
}

fn check_login(login: &str) -> Result<(), String> {
    let parts = login.strip_prefix('/').ok_or(INVALID)?;
    if login.len() > 1024
        || matches!(
            parts.split('/').next(),
            Some("dev" | "proc" | "sys" | "etc")
        )
        || !parts.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 255
                && part.trim() == part
                && forge_project::public_name(part)
        })
        || validate_directory(&format!(".{login}")).is_err()
    {
        return Err(INVALID.into());
    }
    Ok(())
}

/// Use only the host and physical login directory from a fresh account check.
pub fn probe_account(host: &str, login: &str) -> Result<Box<Report>, String> {
    check_login(login)?;
    let reply = rpc(
        &connect(host)?,
        &Request::ProbeAccount {
            login: login.into(),
        },
    )?;
    let Reply::Account(report) = reply else {
        return Err(INVALID.into());
    };
    Ok(report)
}

/// Must run on the background executor only after a user confirms the displayed
/// version and destination. Never transfer a mutable source file directly.
pub fn deploy(project: &forge_remote::browser::ProjectRoot, bundle: &Bundle) -> Result<(), String> {
    deploy_account(project.host(), project.login(), bundle, |_| {})
}

/// Report acknowledged bytes only. Publication and self-test still follow
/// the final acknowledgement. Never derive the login from a display label.
pub fn deploy_account(
    host: &str,
    login: &str,
    bundle: &Bundle,
    progress: impl Fn(u64),
) -> Result<(), String> {
    check_login(login)?;
    let mut payload = tempfile::tempfile().map_err(|_| "无法创建私有工具快照")?;
    let manifest = bundle.snapshot(&mut payload)?;
    let size = manifest.validate()?;
    payload.rewind().map_err(|_| "无法读取工具快照")?;
    let proc = connect(host)?;
    let Reply::Ready { home, token } = rpc(
        &proc,
        &Request::Stage {
            login: login.into(),
            manifest,
        },
    )?
    else {
        return Err(INVALID.into());
    };
    if home != login {
        return Err("SSH 登录目录已变化，未上传工具".into());
    }
    ReadSession::default().upload_tool_stage_with_progress(
        host,
        &home,
        &token,
        &mut payload,
        size,
        progress,
    )?;
    rpc(&proc, &Request::Publish(token))?;
    Ok(())
}

pub fn uninstall(
    project: &forge_remote::browser::ProjectRoot,
    name: &str,
    version: &str,
) -> Result<(), String> {
    uninstall_account(project.host(), project.login(), name, version)
}

pub fn uninstall_account(host: &str, login: &str, name: &str, version: &str) -> Result<(), String> {
    check_login(login)?;
    if !target(name, version) {
        return Err(INVALID.into());
    }
    rpc(
        &connect(host)?,
        &Request::Remove {
            login: login.into(),
            tool: name.into(),
            version: version.into(),
        },
    )?;
    Ok(())
}

pub fn serve() -> io::Result<()> {
    use forge_tools::transport::write_frame;
    #[cfg(target_os = "linux")]
    let reply = linux::dispatch().unwrap_or_else(Reply::Failed);
    #[cfg(not(target_os = "linux"))]
    let reply = Reply::Failed(Fault::Unsupported);
    let frame = encode(&reply)?;
    if matches!(reply, Reply::Account(_)) && frame.len() > MAGIC.len() + MAX_ACCOUNT_REPLY {
        return write_frame(
            &mut io::stdout().lock(),
            &encode(&Reply::Failed(Fault::Changed))?,
        );
    }
    write_frame(&mut io::stdout().lock(), &frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_request_accepts_only_a_physical_login() {
        assert!(check_login("/home/dev").is_ok());
        for login in [
            "",
            "/",
            ".",
            "home/dev",
            "/proc/self",
            "/a/../b",
            "/a//b",
            "/a/.ssh",
            "/a\n",
        ] {
            assert!(check_login(login).is_err(), "{login:?}");
        }
        let extra = br#"{"ProbeAccount":{"login":"/home/dev","root":"/p"}}"#;
        assert!(serde_json::from_slice::<Request>(extra).is_err());
        let req = Request::ProbeAccount {
            login: "/home/dev".into(),
        };
        let old = encode(&Reply::Failed(Fault::Restricted)).unwrap();
        assert!(decode(&req, &old, INVALID).is_err_and(|e| e.contains("更新")));
        let complete = encode(&Reply::Complete).unwrap();
        assert!(decode(&req, &complete, INVALID).is_err());
        let publish = Request::Publish("token".into());
        assert_eq!(
            encode(&publish).unwrap().as_slice(),
            br#"FTI1{"Publish":"token"}"#
        );
        assert!(decode(&publish, &complete, UNKNOWN).is_ok());
    }

    #[test]
    fn account_reply_is_bounded_and_cannot_import_project_state() {
        use forge_remote::toolchain::{Found, Status};
        let req = Request::ProbeAccount {
            login: "/home/dev".into(),
        };
        let mut report = Report {
            arch: "aarch64".into(),
            tools: std::array::from_fn(|_| Status {
                found: Err("not installed".into()),
                managed: vec!["1".repeat(64); 32],
            }),
            hints: Hints::default(),
        };
        let frame = |r: &Report| encode(&Reply::Account(Box::new(r.clone()))).unwrap();
        let mut bytes = frame(&report);
        assert!(bytes.len() > 8192);
        assert!(decode(&req, &bytes, INVALID).is_ok());
        bytes.resize(MAGIC.len() + MAX_ACCOUNT_REPLY + 1, b' ');
        assert!(decode(&req, &bytes, INVALID).is_err());
        report.hints.java_project = Some(false);
        assert!(decode(&req, &frame(&report), INVALID).is_err());
        report.hints.java_project = None;
        report.tools[0].found = Ok(Found {
            source: Source::Project,
            path: "/p/clangd".into(),
            version: "19".into(),
        });
        assert!(report.valid());
        assert!(decode(&req, &frame(&report), INVALID).is_err());
        report.tools[0].found = Err("missing".into());
        report.arch = "unknown".into();
        assert!(decode(&req, &frame(&report), INVALID).is_err());
    }

    #[test]
    fn legacy_agent_rejecting_java_manifest_suggests_agent_upgrade() {
        assert!(
            Fault::Arch
                .text(Some("jdtls"))
                .contains("forge-remote-agent")
        );
        assert!(Fault::Restricted.text(Some("jdtls")).contains("旧代理"));
        assert!(!Fault::Arch.text(Some("clangd")).contains("代理"));
        assert!(!Fault::Arch.text(None).contains("代理"));
    }

    #[test]
    fn uninstall_requires_fixed_tool_name_and_version_only() {
        assert!(target("ctags", "6.1.0"));
        assert!(target("clangd", "19.1.7-1"));
        assert!(target("jdtls", "1.45.0"));
        for t in ["../ctags", "system", "java", "ctags/bin", ""] {
            assert!(!target(t, "1"));
        }
        for v in [
            "",
            ".",
            "..",
            "1/../../bin",
            "1\\x",
            "latest",
            "1..0",
            "2.",
            "1\n",
        ] {
            assert!(!target("ctags", v));
        }
    }
    #[test]
    fn classify_linux_self_test_diagnostics() {
        assert!(classify("jdtls", "21.0.1", true, "openjdk version \"21.0.1\"").is_ok());
        for actual in ["17.0.9", "21.0.10", "25.0.1"] {
            assert_eq!(
                classify(
                    "jdtls",
                    "21.0.1",
                    true,
                    &format!("openjdk version \"{actual}\"")
                ),
                Err(Fault::Version)
            );
        }
        assert_eq!(
            classify("ctags", "6.0", true, "not Universal Ctags 6.0"),
            Err(Fault::NotUniversal)
        );
        assert_eq!(
            classify("ctags", "6", false, "version 'GLIBC_2.38' not found"),
            Err(Fault::Glibc)
        );
        assert_eq!(
            classify("ctags", "5.8", true, "Exuberant Ctags 5.8"),
            Err(Fault::NotUniversal)
        );
        assert_eq!(
            classify("ctags", "6.0.0-1", true, "Universal Ctags 6.0.0"),
            Ok(())
        );
        assert_eq!(
            classify("clangd", "19", false, "Exec format error"),
            Err(Fault::Arch)
        );
        assert_eq!(
            classify("clangd", "19", true, "Ubuntu clangd version 19.1.1"),
            Ok(())
        );
        assert_eq!(
            classify("clangd", "19.1", true, "clangd version 19.10.1"),
            Err(Fault::Version)
        );
        assert_eq!(
            classify("clangd", "20", true, "clangd version 19.1.2"),
            Err(Fault::Version)
        );
    }
}
