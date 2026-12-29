//! The executable sees a bounded, private snapshot. It never gets the
//! original repository as a working directory or an untrusted option file.
use super::{Budget, LIMIT, MAX_INDEX, MAX_SOURCE, UNSAFE, cache::link, relative};
use std::{
    fs::{self, File},
    io::{self, Read, Seek},
    path::Path,
    process::{Command, Stdio},
};

const ENTRIES: usize = 100_000;
const CONTENT: u64 = 512 * 1024 * 1024;
const MAX_STDERR: u64 = 4096;
const MAX_STDERR_MSG: usize = 384;
const TOO_LARGE: &str = "所选模块超出 10 万项或 512 MiB 的源码预算，请选择更小的子目录";
const IO: &str = "无法读取模块或创建私有索引快照，请检查目录权限与剩余空间";
const TOOL: &str = "Universal Ctags 运行失败，请检查工具版本、执行权限和正则解析支持";

fn checked(root: &Path, name: &str, folder: bool) -> Result<(), String> {
    if !relative(name) || !root.is_absolute() || root.parent().is_none() {
        return Err(UNSAFE.into());
    }
    let mut path = root.to_owned();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let m = path.symlink_metadata().map_err(|_| UNSAFE)?;
        if link(&m) {
            return Err(UNSAFE.into());
        }
        if parts.peek().is_some() || folder {
            if !m.is_dir() {
                return Err(UNSAFE.into());
            }
        } else {
            if !m.is_file() || m.len() > MAX_SOURCE {
                return Err(UNSAFE.into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(UNSAFE.into());
                }
            }
        }
    }
    Ok(())
}
pub(super) fn check_module(root: &Path, module: &str) -> Result<(), String> {
    if root.canonicalize().as_deref().ok() != Some(root) {
        return Err(UNSAFE.into());
    }
    checked(root, module, true)?;
    if aosp_root(&root.join(module)) {
        return Err("不能索引整个 AOSP 根，请选择 frameworks/base/services/core 等子模块".into());
    }
    Ok(())
}

fn aosp_root(path: &Path) -> bool {
    let regular_dir = |name: &str| {
        path.join(name)
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !link(&m))
    };
    path.join(".repo").symlink_metadata().is_ok()
        || (regular_dir("build")
            && regular_dir("frameworks")
            && path.join("build/envsetup.sh").symlink_metadata().is_ok())
}
pub(super) fn regular_source(root: &Path, name: &str) -> Result<(), String> {
    checked(root, name, false)
}

fn supported(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "makefile" | "gnumakefile" | "android.bp" | "defconfig"
    ) || lower.starts_with("kconfig")
        || lower.ends_with("_defconfig")
        || lower.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "h" | "hh"
                    | "hpp"
                    | "hxx"
                    | "c"
                    | "cc"
                    | "cpp"
                    | "cxx"
                    | "inc"
                    | "inl"
                    | "s"
                    | "asm"
                    | "java"
                    | "kt"
                    | "kts"
                    | "dts"
                    | "dtsi"
                    | "mk"
                    | "mak"
                    | "py"
                    | "sh"
                    | "bash"
                    | "zsh"
                    | "go"
                    | "rs"
                    | "js"
                    | "ts"
                    | "xml"
                    | "aidl"
            )
        })
}

#[cfg(target_os = "linux")]
fn project(root: &Path) -> Result<File, String> {
    use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
    openat2(
        CWD,
        root,
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .map(File::from)
    .map_err(|_| "无法安全打开项目根目录，请检查路径及 Linux openat2 支持".into())
}

#[cfg(target_os = "linux")]
fn beneath(root: &File, name: &str, folder: bool) -> Result<File, String> {
    use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
    let mut flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    if folder {
        flags |= OFlags::DIRECTORY;
    }
    Ok(File::from(
        openat2(
            root,
            name,
            flags,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )
        .map_err(|_| "无法安全读取源码，请检查链接、挂载点及 Linux openat2 支持")?,
    ))
}

#[cfg(target_os = "linux")]
fn source(root: &File, name: &str) -> Result<File, String> {
    use std::os::unix::fs::MetadataExt;
    let file = beneath(root, name, false)?;
    let m = file.metadata().map_err(|_| IO)?;
    if !m.is_file() || m.nlink() != 1 || m.len() > MAX_SOURCE {
        return Err(UNSAFE.into());
    }
    Ok(file)
}
#[cfg(not(target_os = "linux"))]
fn source(root: &Path, name: &str) -> Result<File, String> {
    regular_source(root, name)?;
    File::open(root.join(name)).map_err(|_| IO.into())
}

pub(super) fn snapshot(
    root: &Path,
    module: &str,
    stage: &Path,
    budget: &Budget<'_>,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let project = project(root)?;
    let mut pending = vec![module.to_owned()];
    let mut left = ENTRIES;
    let mut bytes = CONTENT;
    let mut buffer = Vec::new();
    let mut files = 0;
    while let Some(dir) = pending.pop() {
        budget.check()?;
        // Hold the root and directory descriptors until enumeration finishes.
        // A concurrent rename must not redirect the scanner through a symlink.
        #[cfg(target_os = "linux")]
        let folder = beneath(&project, &dir, true)?;
        #[cfg(target_os = "linux")]
        let path = {
            use std::os::fd::AsRawFd;
            std::path::PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd()))
        };
        #[cfg(not(target_os = "linux"))]
        let path = {
            checked(root, &dir, true)?;
            root.join(&dir)
        };
        if aosp_root(&path) {
            if dir == module {
                return Err("不能索引整个 AOSP 根，请选择具体模块".into());
            }
            continue;
        }
        let mut staged = false;
        for entry in fs::read_dir(path).map_err(|_| IO)? {
            budget.check()?;
            left = left.checked_sub(1).ok_or(TOO_LARGE)?;
            let entry = entry.map_err(|_| IO)?;
            let filename = entry.file_name();
            let Some(leaf) = filename.to_str() else {
                continue;
            };
            let name = format!("{dir}/{leaf}");
            if !relative(&name) {
                continue;
            }
            let meta = entry.path().symlink_metadata().map_err(|_| IO)?;
            if link(&meta) {
                continue;
            }
            if meta.is_dir() {
                pending.push(name);
                continue;
            }
            if !supported(leaf) || !meta.is_file() || meta.len() > MAX_SOURCE {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    continue;
                }
            }
            buffer.clear();
            #[cfg(target_os = "linux")]
            let src = source(&project, &name)?;
            #[cfg(not(target_os = "linux"))]
            let src = source(root, &name)?;
            src.take(MAX_SOURCE + 1)
                .read_to_end(&mut buffer)
                .map_err(|_| IO)?;
            if buffer.len() as u64 != meta.len() {
                return Err("源码在索引期间变动，请重试".into());
            }
            bytes = bytes.checked_sub(meta.len()).ok_or(TOO_LARGE)?;
            if forge_project::binary_or_private(&buffer) || std::str::from_utf8(&buffer).is_err() {
                continue;
            }
            if !staged {
                fs::create_dir_all(stage.join(&dir)).map_err(|_| IO)?;
                staged = true;
            }
            fs::write(stage.join(name), &buffer).map_err(|_| IO)?;
            files += 1;
        }
    }
    if files == 0 {
        return Err("此模块内没有合规源码，单个文件不得超过 1 MiB".into());
    }
    Ok(())
}

fn command(program: &Path, stage: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(stage)
        .env_clear()
        .env("LC_ALL", "C")
        .env("HOME", stage)
        .env("TMPDIR", stage)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("--options=NONE");
    cmd
}

fn format_tool_error(stderr: &str) -> String {
    let mut cleaned = String::with_capacity(stderr.len().min(MAX_STDERR as usize));
    let mut buf = [0u8; 4];
    for ch in stderr.chars() {
        let mapped = if ch.is_control() { ' ' } else { ch };
        let encoded = mapped.encode_utf8(&mut buf);
        if forge_remote::toolchain::printable(encoded) {
            cleaned.push(mapped);
        }
    }
    let trimmed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        return TOOL.into();
    }
    let mut brief = String::new();
    for ch in trimmed.chars() {
        if brief.len() + ch.len_utf8() > MAX_STDERR_MSG {
            break;
        }
        brief.push(ch);
    }
    format!("{TOOL}：{brief}")
}

// Pipe through a limited stream rather than allowing ctags to pick files
// or allocate an unbounded stdout buffer. Never publish partial results.
fn capture(cmd: &mut Command, dir: &Path, limit: u64, budget: &Budget<'_>) -> Result<File, String> {
    budget.check()?;
    let mut dst = tempfile::tempfile_in(dir).map_err(|_| IO)?;
    let mut child = cmd.spawn().map_err(|e| format_tool_error(&e.to_string()))?;
    let stderr_handle = child.stderr.take().and_then(|mut err_pipe| {
        std::thread::Builder::new()
            .name("ctags-stderr".into())
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = err_pipe.by_ref().take(MAX_STDERR).read_to_end(&mut buf);
                // Keep draining any remaining stderr so the child cannot block
                // on a full pipe before closing stdout or exiting.
                let _ = io::copy(&mut err_pipe, &mut io::sink());
                String::from_utf8_lossy(&buf).into_owned()
            })
            .ok()
    });
    let (file, status) = crate::capture::run(
        child,
        TOOL,
        budget.deadline,
        || budget.check(),
        move |pipe| {
            let size = io::copy(&mut pipe.take(limit + 1), &mut dst).map_err(|_| IO)?;
            if size > limit {
                return Err(LIMIT.into());
            }
            dst.rewind().map_err(|_| IO)?;
            Ok(dst)
        },
    )?;
    if !status.success() {
        let stderr = stderr_handle
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        return Err(format_tool_error(&stderr));
    }
    Ok(file)
}

fn mappings(cmd: &mut Command, languages: &str) {
    let has = |s: &str| {
        languages
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case(s))
    };
    // Prefer richer native parsers when present. Only static, bundled
    // POSIX patterns are supplied for builds missing these languages.
    if !has("DTS") && !has("DeviceTree") {
        cmd.args(["--langdef=FtDts","--langmap=FtDts:.dts.dtsi",
            r"--regex-FtDts=/^[[:space:]]*([[:alpha:]_][[:alnum:]_]*)[[:space:]]*:/\1/l,label/",
            r"--regex-FtDts=/^[[:space:]]*([[:alnum:]_.,+-]+)(@[[:xdigit:],]+)?[[:space:]]*[{]/\1/n,node/",
            r"--regex-FtDts=/^[[:space:]]*#define[[:space:]]+([[:alnum:]_]+)/\1/d,define/"]);
    }
    if !has("Kconfig") {
        cmd.args(["--langdef=FtKconfig","--langmap=FtKconfig:(Kconfig*)(*_defconfig)(defconfig)",
            r"--regex-FtKconfig=/^[[:space:]]*(menu)?config[[:space:]]+([[:alnum:]_]+)/\2/c,config/",
            r"--regex-FtKconfig=/^(CONFIG_[[:alnum:]_]+)=/\1/c,config/"]);
    }
    if !has("Kotlin") {
        cmd.args(["--langdef=FtKotlin","--langmap=FtKotlin:.kt.kts",
            r"--regex-FtKotlin=/^[[:space:]]*([[:alnum:]_]+[[:space:]]+)*(fun|val|var|class|interface|object|typealias)[[:space:]]+([[:alnum:]_]+)/\3/s,symbol/"]);
    }
}

pub(super) fn index(
    root: &Path,
    module: &str,
    ctags: &Path,
    dir: &Path,
    budget: &Budget<'_>,
) -> Result<File, String> {
    if !ctags.is_absolute() || !ctags.is_file() {
        return Err(TOOL.into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".snapshot-")
        .tempdir_in(dir)
        .map_err(|_| IO)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o700)).map_err(|_| IO)?;
    }
    let mut languages = String::new();
    capture(
        command(ctags, stage.path()).arg("--list-languages"),
        dir,
        64 * 1024,
        budget,
    )?
    .read_to_string(&mut languages)
    .map_err(|_| TOOL)?;
    snapshot(root, module, stage.path(), budget)?;
    let mut cmd = command(ctags, stage.path());
    mappings(&mut cmd, &languages);
    cmd.args([
        "--links=no",
        "--sort=no",
        "--fields=+nS",
        "--excmd=number",
        "--tag-relative=no",
        "-f",
        "-",
        "-R",
    ])
    .arg(format!("./{module}"));
    capture(&mut cmd, dir, MAX_INDEX, budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subprocess_output_is_bounded_and_nonzero_status_is_not_published() {
        // Exercise the pipe, child reaping and size guard without requiring a
        // real ctags binary. --list never runs tests recursively.
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let command = |arg| {
            let mut cmd = Command::new(&exe);
            cmd.current_dir(dir.path())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .arg(arg);
            cmd
        };
        let budget = Budget::new(15, &|| false);
        let mut output = capture(&mut command("--list"), dir.path(), 1024 * 1024, &budget).unwrap();
        let mut text = String::new();
        output.read_to_string(&mut text).unwrap();
        assert!(text.contains("subprocess_output_is_bounded"));
        assert_eq!(
            capture(&mut command("--list"), dir.path(), 1, &budget).unwrap_err(),
            LIMIT
        );
        assert_eq!(
            capture(
                &mut command("--unknown-test-flag"),
                dir.path(),
                1024,
                &budget
            )
            .unwrap_err(),
            TOOL
        );
    }

    #[test]
    fn only_languages_missing_from_ctags_get_fallback_regexes() {
        let mut cmd = Command::new("fake-ctags");
        mappings(&mut cmd, "DTS\nKconfig\nKotlin\n");
        assert_eq!(cmd.get_args().count(), 0);
        mappings(&mut cmd, "C\nC++\nJava\n");
        let args: Vec<_> = cmd.get_args().map(|v| v.to_str().unwrap()).collect();
        for lang in ["FtDts", "FtKconfig", "FtKotlin"] {
            assert!(
                args.iter()
                    .any(|arg| arg.starts_with(&format!("--regex-{lang}=")))
            );
        }
    }

    #[test]
    fn stderr_capture_surfaces_loader_errors_and_sanitizes_output() {
        assert_eq!(format_tool_error("  \n\t "), TOOL);
        let msg = format_tool_error("ctags: /lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.38' not found\n");
        assert!(msg.starts_with(TOOL));
        assert!(msg.contains("GLIBC_2.38"));
        assert!(forge_remote::toolchain::printable(&msg));

        let long = format_tool_error(&"G".repeat(1024));
        assert!(long.len() <= TOOL.len() + "：".len() + MAX_STDERR_MSG);
        assert!(forge_remote::toolchain::printable(&long));
    }
}
