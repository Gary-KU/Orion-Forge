use super::{INVALID, Key, ProjectMeta, Session, clang};
#[cfg(target_os = "linux")]
use crate::intel::java::jvm_tune::parse_meminfo_total_mb;
use crate::intel::java::jvm_tune::{JavaProjectScale, recommend_jvm_plan};
use forge_tools::lsp::LspClient;
use serde_json::{Value, json};
#[cfg(target_os = "linux")]
use std::fs::File;
use std::{
    env,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use url::Url;

fn scratch(root: &Path) -> Result<tempfile::TempDir, String> {
    let base = clang::canonical(&env::temp_dir())
        .filter(|p| clang::absolute(p) && !p.starts_with(root))
        .ok_or("语言服务的临时目录必须位于工程外")?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("forge-lsp-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .tempdir_in(base)
        .map_err(|_| "无法创建语言服务私有临时目录")?;
    if clang::canonical(dir.path()).as_deref() != Some(dir.path()) {
        return Err("语言服务临时目录路径异常".into());
    }
    Ok(dir)
}

pub(super) fn start(
    key: Key,
    file: &Path,
    args: Option<&[String]>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Session, String> {
    let dir = scratch(&key.root)?;
    let tmp = dir.path();
    let mut cmd = Command::new(&key.server);
    cmd.current_dir(tmp).env_clear();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let parent = std::process::id();
        // SAFETY: only signal-safe operations between fork and exec. Check
        // for agent death between fork and setting the parent-death signal.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0
                    || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() as u32 != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
    }
    for name in [
        "HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "TMPDIR",
        "TEMP",
        "TMP",
    ] {
        cmd.env(name, tmp);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = env::var_os(name) {
                cmd.env(name, value);
            }
        }
    }
    let (settings, timeout, scope) = if let Some(home) = key.java_home.as_deref() {
        let settings = java(&mut cmd, home, tmp)?;
        (settings, Duration::from_secs(24), None)
    } else {
        let active_args = args.ok_or(INVALID)?;
        let out_db = tmp.join("compile_commands.json");
        let scope = match &key.metadata {
            ProjectMeta::File(db, ..) => {
                // Stream the project database through the strict allowlist into a
                // private temp file (module-scoped automatically for huge Soong DBs)
                // so optional `clangd --background-index=true` can resolve real
                // cross-file `.c`/`.cpp` definitions and references safely without
                // loading a gigabyte file.
                let scope = clang::database::auto_scope(db, &key.root, file);
                clang::database::write_sanitized_db_scoped(
                    db,
                    &key.root,
                    file,
                    active_args,
                    scope.as_deref(),
                    &out_db,
                    cancelled,
                )
                .map_err(|_| {
                    if cancelled() {
                        super::CANCELLED.to_owned()
                    } else {
                        "无法生成安全清洗的编译索引库".to_owned()
                    }
                })?;
                scope
            }
            ProjectMeta::Synthetic(scope) => {
                // Synthesize a bounded, module-scoped compile database in the
                // private scratch dir when no real compile_commands.json exists.
                clang::database::write_synthetic_db(
                    &key.root,
                    file,
                    active_args,
                    Some(scope.as_path()),
                    &out_db,
                    cancelled,
                )
                .map_err(|_| {
                    if cancelled() {
                        super::CANCELLED.to_owned()
                    } else {
                        "无法生成临时编译索引库".to_owned()
                    }
                })?;
                Some(scope.clone())
            }
        };
        let is_synthetic = matches!(key.metadata, ProjectMeta::Synthetic(_));
        cmd.args([
            "--enable-config=false",
            "--clang-tidy=false",
            "--header-insertion=never",
            "--limit-results=50",
            "--pch-storage=disk",
            "--log=error",
            "-j=2",
        ]);
        cmd.args(clangd_index_args(is_synthetic, false));
        cmd.arg(format!(
            "--compile-commands-dir={}",
            tmp.to_str().ok_or(INVALID)?
        ));
        (Value::Null, Duration::from_secs(12), scope)
    };
    let uri = Url::from_file_path(&key.root).map_err(|_| INVALID)?;
    let client = LspClient::start_isolated(&mut cmd, uri.as_str(), timeout, settings, cancelled)
        .map_err(|e| key.error(e))?;
    Ok(Session {
        client,
        _scratch: dir,
        key,
        scope,
        commands: Default::default(),
        last: Instant::now(),
    })
}

/// Returns background-indexing CLI flags for `clangd`.
///
/// Synthetic databases must never enable background indexing, and real
/// (`ProjectMeta::File`) databases stay disabled until explicitly opted in.
pub(super) fn clangd_index_args(is_synthetic: bool, allow_bg_index: bool) -> Vec<&'static str> {
    if is_synthetic || !allow_bg_index {
        vec!["--background-index=false"]
    } else {
        vec!["--background-index=true", "--background-index-priority=low"]
    }
}

fn java(cmd: &mut Command, home: &Path, tmp: &Path) -> Result<Value, String> {
    let paths = [home.join("bin"), "/usr/bin".into(), "/bin".into()];
    cmd.env("JAVA_HOME", home)
        .env("PATH", env::join_paths(paths).map_err(|_| INVALID)?)
        .env("GRADLE_USER_HOME", tmp.join("gradle"));
    #[cfg(target_os = "linux")]
    let total_ram_mb = read_bounded("/proc/meminfo", 4096)
        .as_deref()
        .and_then(parse_meminfo_total_mb);
    #[cfg(not(target_os = "linux"))]
    let total_ram_mb: Option<u32> = None;
    let total_cpus = std::thread::available_parallelism()
        .ok()
        .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX));
    let plan = recommend_jvm_plan(total_ram_mb, total_cpus, JavaProjectScale::AospModule, None);
    let mut jvm = plan.args;
    jvm.push(format!("-Duser.home={}", tmp.display()));
    jvm.push(format!("-Djava.io.tmpdir={}", tmp.display()));
    if let Some(kit) = forge_remote::bundle::java_launcher(Path::new(cmd.get_program()))? {
        if cmd.get_program() != home.join("bin/java").as_os_str() {
            return Err("托管 JDT LS 请使用配套 JDK，请清空自定义 JAVA_HOME 后重试".into());
        }
        // Run the bundled VM directly. Eclipse derives private state from
        // the immutable shared configuration in this process's scratch dir.
        cmd.args(jvm)
            .args([
                "-Declipse.application=org.eclipse.jdt.ls.core.id1",
                "-Dosgi.bundles.defaultStartLevel=4",
                "-Declipse.product=org.eclipse.jdt.ls.core.product",
                "-Dosgi.checkConfiguration=true",
                "-Dosgi.sharedConfiguration.area.readOnly=true",
                "-Dosgi.configuration.cascaded=true",
                "--add-modules=ALL-SYSTEM",
                "--add-opens=java.base/java.util=ALL-UNNAMED",
                "--add-opens=java.base/java.lang=ALL-UNNAMED",
            ])
            .arg(format!(
                "-Dosgi.sharedConfiguration.area={}",
                kit.config.display()
            ))
            .arg("-jar")
            .arg(kit.jar);
    } else {
        cmd.env("PYTHONDONTWRITEBYTECODE", "1")
            .args(jvm.into_iter().map(|arg| format!("--jvm-arg={arg}")));
    }
    cmd.arg("-data")
        .arg(tmp.join("workspace"))
        .arg("-configuration")
        .arg(tmp.join("configuration"));
    #[cfg(target_os = "linux")]
    restrict_writes(cmd, tmp).map_err(|_| landlock_fallback_message())?;
    Ok(json!({"settings":{"java":{
        "autobuild":{"enabled":false},
        "configuration":{"updateBuildConfiguration":"disabled"},
        "import":{"generatesMetadataFilesAtProjectRoot":false,
            "gradle":{"offline":{"enabled":true},"wrapper":{"enabled":false},
            "annotationProcessing":{"enabled":false},
            "arguments":["--offline","--no-daemon","--project-cache-dir",tmp.join("gradle-cache")]},
            "maven":{"offline":{"enabled":true}}},
        "maven":{"downloadSources":false}
    }}}))
}

#[cfg(target_os = "linux")]
fn read_bounded(path: &str, limit: u64) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(limit)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

#[cfg(target_os = "linux")]
fn landlock_fallback_message() -> String {
    use forge_remote::landlock_probe::{LandlockStatus, evaluate_kernel_for_jdtls, user_guidance};
    let release = read_bounded("/proc/sys/kernel/osrelease", 256).unwrap_or_default();
    let status = evaluate_kernel_for_jdtls(&release, None);
    match status {
        LandlockStatus::TooOld { major, minor } => {
            format!("{}（内核 {major}.{minor}）", user_guidance(status))
        }
        LandlockStatus::Unknown => user_guidance(status).to_owned(),
        LandlockStatus::LikelySupported { major, minor } => {
            format!(
                "未能启用 JDT LS 所需的 Landlock ABI 3 沙箱（内核 {major}.{minor}，可能被容器或安全策略禁用），已自动回退到零配置 Java 快速跳转 / Ctags。"
            )
        }
        LandlockStatus::Supported { abi } => {
            format!(
                "未能启用 JDT LS 所需的 Landlock ABI 3 沙箱（ABI {abi}，可能被容器或安全策略禁用），已自动回退到零配置 Java 快速跳转 / Ctags。"
            )
        }
    }
}

// Eclipse importers and build tools may ignore preferences. Constrain file
// creation, write, removal, rename and truncation in the child and descendants.
// Landlock ABI 3 is the minimum with TRUNCATE; never silently drop that bit.
#[cfg(target_os = "linux")]
fn restrict_writes(cmd: &mut Command, tmp: &Path) -> std::io::Result<()> {
    use std::{
        io,
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::process::CommandExt,
        },
    };
    const WRITE: u64 = 1 << 1;
    const MUTATIONS: u64 = WRITE | ((1 << 15) - (1 << 4));
    #[repr(C, packed)]
    struct PathRule {
        access: u64,
        parent: i32,
    }
    // SAFETY: a single u64 is the Linux v1 ruleset_attr prefix; the kernel
    // rejects unsupported access bits. All pointers live through the syscall.
    let raw = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &MUTATIONS as *const u64,
            8usize,
            0u32,
        )
    };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful create call supplied a fresh, owned descriptor.
    let rules = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    for (path, access) in [(tmp, MUTATIONS), (Path::new("/dev/null"), WRITE)] {
        let parent = File::open(path)?;
        let rule = PathRule {
            access,
            parent: parent.as_raw_fd(),
        };
        // SAFETY: LANDLOCK_RULE_PATH_BENEATH=1 expects exactly this packed
        // structure and the parent descriptor stays live until the call returns.
        if unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                rules.as_raw_fd(),
                1u32,
                &rule as *const PathRule,
                0u32,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: no allocation or shared state after fork. The closure owns the
    // descriptor until exec. No restrictions are applied to the agent itself.
    unsafe {
        cmd.pre_exec(move || {
            if libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::clangd_index_args;

    #[test]
    fn clangd_index_args_disables_synthetic_even_when_opted_in() {
        assert_eq!(clangd_index_args(true, false), ["--background-index=false"]);
        assert_eq!(clangd_index_args(true, true), ["--background-index=false"]);
    }

    #[test]
    fn clangd_index_args_defaults_to_disabled_for_real_db() {
        assert_eq!(
            clangd_index_args(false, false),
            ["--background-index=false"]
        );
    }

    #[test]
    fn clangd_index_args_enables_low_priority_only_for_real_db_opt_in() {
        assert_eq!(
            clangd_index_args(false, true),
            ["--background-index=true", "--background-index-priority=low"]
        );
    }
}
