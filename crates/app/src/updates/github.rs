//! Optional, explicit access to the fixed private repository. GitHub CLI
//! owns login. Never read tokens from the editor, shell, repository or OSC.
use super::*;
use std::{
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
const CLIENT: &str = r"C:\Program Files\GitHub CLI\gh.exe";
const REPO: &str = "github.com/Gary-KU/Orion-Forge";
const ERROR: &str = "GitHub CLI 未能读取发布。请确认登录账号有仓库权限且已发布稳定版";
fn stream(
    args: &[&str],
    limit: u64,
    timeout: u64,
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let exe = Path::new(CLIENT);
    layout::check_existing(exe)
        .map_err(|_| "请先安装 Windows 版 GitHub CLI 到默认的 Program Files 目录并登录")?;
    let mut cmd = Command::new(exe);
    for name in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
        "GH_CONFIG_DIR",
        "GH_DEBUG",
        "GH_REPO",
        "GH_API_URL",
        "GIT_DIR",
        "GIT_WORK_TREE",
    ] {
        cmd.env_remove(name);
    }
    let mut child = cmd
        .args(args)
        .current_dir(exe.parent().ok_or(ERROR)?)
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "")
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| ERROR)?;
    let mut stdout = child.stdout.take().ok_or(ERROR)?;
    let (tx, rx) = std::sync::mpsc::sync_channel(3);
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let reader = std::thread::Builder::new()
        .name("gh-release".into())
        .spawn(move || {
            let mut buf = [0u8; 32768];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) => return true,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            return false;
                        }
                    }
                    Err(_) => return false,
                }
            }
        });
    let result = (|| {
        let reader = reader.map_err(|_| ERROR)?;
        let mut total = 0u64;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Err("GitHub CLI 检查超时".into());
            }
            match rx.recv_timeout(wait) {
                Ok(chunk) => {
                    total += chunk.len() as u64;
                    if total > limit {
                        return Err(BAD_SIZE.into());
                    }
                    sink(&chunk)?;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => return Err("GitHub CLI 响应超时".into()),
            }
        }
        if !reader.join().unwrap_or(false) {
            return Err(ERROR.into());
        }
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().map_err(|_| ERROR)? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(ERROR.into())
                };
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(ERROR.into())
    })();
    drop(rx);
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
pub(crate) fn check() -> Result<Option<Release>, String> {
    let mut bytes = Vec::new();
    stream(
        &[
            "api",
            "--hostname",
            "github.com",
            "repos/Gary-KU/Orion-Forge/releases/latest",
        ],
        META_LIMIT as u64,
        20,
        |chunk| {
            bytes.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    parse_release(&bytes)
}
fn asset(r: &Release, name: &str, max: u64, sink: &mut Sink<'_>) -> Result<(), String> {
    stream(
        &[
            "release",
            "download",
            r.tag(),
            "--repo",
            REPO,
            "--pattern",
            name,
            "--output",
            "-",
        ],
        max,
        180,
        sink,
    )
}
pub(crate) fn download(r: &Release, progress: impl FnMut(u64, u64)) -> Result<PathBuf, String> {
    if !r.available() {
        return Err(INVALID.into());
    }
    let config = layout::config_directory()?;
    let dir = config.join("updates");
    {
        let _guard = layout::lock(&config, true)?;
        layout::inspect(&dir, false, true)?;
        fs::create_dir_all(&dir).map_err(|_| BAD_FILE)?;
    }
    receive(r, &dir, progress, |sink| {
        asset(r, &r.installer_name(), r.size, sink)
    })
}
pub(crate) fn verified(r: &Release, path: &Path) -> Result<File, String> {
    super::anchor(super::TRUSTED_ED25519)?;
    let proof = r.signature.as_ref().ok_or(BAD_SIGNATURE)?;
    let mut bytes = Vec::with_capacity(64);
    asset(
        r,
        &format!("{}.sig", r.installer_name()),
        proof.size,
        &mut |chunk| {
            bytes.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    verify_bytes(r, path, &bytes)
}
