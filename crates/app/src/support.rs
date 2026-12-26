//! Release checks and feedback are opt-in. No diagnostic bundle or terminal
//! data leaves the desktop, and opening a feedback draft never sends it.
use super::*;
use crate::updates::Release;
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
#[cfg(windows)]
use updates::github;
fn verified(r: &Release, path: &std::path::Path, cli: bool) -> Result<fs::File, String> {
    #[cfg(windows)]
    if cli {
        return github::verified(r, path);
    }
    let _ = cli;
    updates::verified_for_launch(r, path)
}

const ISSUES: &str = "https://github.com/Gary-KU/Orion-Forge/issues/new";
pub(crate) const MAIL: &str = "1123892928@qq.com";
const FILE: &str = "updates-v1";
#[derive(Clone, Copy, Default, Eq, PartialEq, Debug)]
pub(crate) struct Preferences {
    pub auto: bool,
    pub cli: bool,
}

impl Preferences {
    fn bytes(self) -> Vec<u8> {
        format!("v1 {} {}\n", self.auto as u8, self.cli as u8).into_bytes()
    }
    fn decode(bytes: Option<&[u8]>) -> Result<Self, String> {
        let Some(bytes) = bytes else {
            return Ok(Self::default());
        };
        for auto in [true, false] {
            for cli in [true, false] {
                let p = Self { auto, cli };
                if bytes == p.bytes() {
                    return Ok(p);
                }
            }
        }
        Err("更新配置已损坏，已保留原文件并禁用自动检查".into())
    }
    pub(crate) fn load() -> Result<Self, String> {
        let dir = layout::config_directory()?;
        layout::check_config_path(&dir)?;
        if !dir.try_exists().map_err(|e| e.to_string())? {
            return Ok(Self::default());
        }
        let _lock = layout::lock(&dir, false)?;
        Self::decode(layout::read_bytes(&dir.join(FILE))?.as_deref())
    }
    pub(crate) fn save(self, old: Self) -> Result<(), String> {
        let dir = layout::config_directory()?;
        let _lock = layout::lock(&dir, true)?;
        let before = layout::read_bytes(&dir.join(FILE))?;
        if Self::decode(before.as_deref())? != old {
            return Err("更新偏好已被其他窗口更改，请重新打开程序".into());
        }
        layout::commit(&dir, FILE, before.as_deref(), &self.bytes())
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Command {
    Automatic,
    Cli,
    Check,
    Download,
    Install,
    Reveal,
    Website,
    Email,
    CopyMail,
    Diagnostics,
    Issue,
}
#[derive(Default)]
pub(crate) struct Center {
    pub prefs: Preferences,
    pub message: String,
    pub checking: bool,
    pub error: bool,
    pub release: Option<Release>,
    pub source_cli: bool,
    pub file: Option<PathBuf>,
    pub signed: bool,
    progress: Option<Arc<AtomicU64>>,
}
impl Center {
    pub fn downloading(&self) -> bool {
        self.progress.is_some()
    }
    pub fn busy(&self) -> bool {
        self.checking || self.downloading()
    }
    pub fn label(&self) -> String {
        if let Some(progress) = &self.progress
            && let Some(r) = &self.release
        {
            return format!(
                "正在下载 {}    {}%",
                r.version,
                progress.load(Ordering::Relaxed).saturating_mul(100) / r.size.max(1)
            );
        }
        if self.message.is_empty() {
            "仅在需要时检查稳定版".into()
        } else {
            self.message.clone()
        }
    }
}
fn email() -> String {
    format!(
        "mailto:{MAIL}?subject=ForgeTerm%20{}%20feedback",
        env!("CARGO_PKG_VERSION")
    )
}
fn check(cli: bool) -> Result<Option<Release>, String> {
    if cli {
        #[cfg(windows)]
        {
            github::check()
        }
        #[cfg(not(windows))]
        {
            Err("当前平台未启用私有发布检查".into())
        }
    } else {
        updates::check()
    }
}
fn export_diagnostics(path: &std::path::Path) -> Result<(), String> {
    use std::io::Write;
    let path = serial_log::output::local_path(path)?;
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        return Err("请使用 .json 文件名".into());
    }
    layout::inspect(path, true, true)?;
    let parent = path.parent().ok_or("请选择本地目录")?;
    let report = forge_remote::diagnostics::snapshot().map_err(|_| "诊断生成失败")?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| "无法创建诊断文件")?;
    file.write_all(&report)
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "无法写入诊断文件")?;
    file.persist_noclobber(path)
        .map_err(|_| "请使用新的文件名并检查目录权限")?;
    Ok(())
}

#[cfg(test)]
mod export_tests {
    use super::{export_diagnostics, fs};
    #[test]
    fn export_only_creates_new_local_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        export_diagnostics(&path).unwrap();
        let saved = fs::read(&path).unwrap();
        let report: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(report["schema"], 1);
        assert!(report["events"].is_array());
        assert!(export_diagnostics(&path).is_err());
        assert_eq!(saved, fs::read(&path).unwrap());
        assert!(export_diagnostics(&dir.path().join("other.exe")).is_err());
    }
}
fn download(
    release: &Release,
    cli: bool,
    progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    if cli {
        #[cfg(windows)]
        {
            github::download(release, progress)
        }
        #[cfg(not(windows))]
        {
            Err("当前平台未启用私有下载".into())
        }
    } else {
        updates::download(release, true, progress)
    }
}
impl Workspace {
    pub(crate) fn start_updates(&mut self, cx: &mut Context<Self>) {
        match Preferences::load() {
            Ok(p) => {
                self.support.prefs = p;
                if p.auto {
                    self.check_latest(p.cli, true, cx);
                }
            }
            Err(error) => {
                self.support.error = true;
                self.support.message = error;
            }
        }
    }
    pub(crate) fn support_action(&mut self, action: Command, cx: &mut Context<Self>) {
        match action {
            Command::Automatic => self.appearance.updates.auto ^= true,
            Command::Cli => self.appearance.updates.cli ^= true,
            Command::Email => cx.open_url(&email()),
            Command::Issue => cx.open_url(ISSUES),
            Command::Diagnostics => {
                let chosen = cx.prompt_for_new_path(&self.cwd, Some("ForgeTerm-diagnostics.json"));
                cx.spawn(async move |this, cx| {
                    let result = match chosen.await {
                        Ok(Ok(Some(path))) => {
                            cx.background_executor()
                                .spawn(async move { export_diagnostics(&path) })
                                .await
                        }
                        Ok(Ok(None)) => return,
                        _ => Err("无法选择诊断文件".into()),
                    };
                    let _ = this.update(cx, |s, cx| {
                        let message = result
                            .err()
                            .unwrap_or_else(|| "脱敏诊断已保存到本地".into());
                        if s.appearance_open() {
                            s.appearance.notice = message;
                        } else {
                            s.status = message;
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Command::CopyMail => {
                cx.write_to_clipboard(ClipboardItem::new_string(MAIL.into()));
                self.appearance.notice = "反馈邮箱已复制".into();
            }
            Command::Website => cx.open_url(updates::RELEASES),
            Command::Check => self.check_latest(self.appearance.updates.cli, false, cx),
            Command::Download => self.fetch_release(cx),
            Command::Reveal => {
                if let Some(path) = self.support.file.as_ref().and_then(|p| p.parent()) {
                    cx.open_with_system(path);
                }
            }
            Command::Install => self.install_verified(cx),
        }
    }
    fn check_latest(&mut self, cli: bool, automatic: bool, cx: &mut Context<Self>) {
        if self.support.busy() {
            return;
        }
        self.support.checking = true;
        self.support.source_cli = cli;
        self.support.file = None;
        self.support.release = None;
        self.support.signed = false;
        self.support.message = "正在检查 GitHub 稳定版…".into();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { check(cli) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.support.checking = false;
                s.support.message = match result {
                    Err(e) => e,
                    Ok(None) => "已是最新稳定版".into(),
                    Ok(Some(r)) => {
                        let msg = format!(
                            "发现 {}  ·  {}",
                            r.version,
                            r.reason()
                                .map(str::to_owned)
                                .unwrap_or_else(|| format!("{:.1} MiB", r.size as f64 / 1048576.))
                        );
                        if automatic && s.status.is_empty() {
                            s.status = format!("发现新版本 {} · 设置 → 关于", r.version);
                        }
                        s.support.release = Some(r);
                        msg
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn fetch_release(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.support.release.clone() else {
            return;
        };
        let cli = self.support.source_cli;
        if self.support.busy()
            || !r.available()
            || self.support.file.is_some()
            || self.appearance.updates.cli != cli
        {
            return;
        }
        let progress = Arc::new(AtomicU64::new(0));
        self.support.progress = Some(progress.clone());
        cx.spawn(async move |this, cx| {
            let (tx, rx) = async_channel::bounded(1);
            let task = cx.background_executor().spawn(async move {
                let path = download(&r, cli, |done, _| {
                    progress.store(done, Ordering::Relaxed);
                    let _ = tx.try_send(());
                })?;
                let signed = verified(&r, &path, cli).map(drop);
                Ok::<_, String>((path, signed))
            });
            while rx.recv().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
            }
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.support.progress = None;
                s.support.message = match result {
                    Err(e) => e,
                    Ok((path, signed)) => {
                        s.support.file = Some(path);
                        s.support.signed = signed.is_ok();
                        match signed {
                            Ok(()) => "签名与 SHA-256 已核对，保存工作后即可安装".into(),
                            Err(e) => format!("已核对 SHA-256 · {e}"),
                        }
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn install_verified(&mut self, cx: &mut Context<Self>) {
        let cli = self.support.source_cli;
        if !self.support.signed || self.support.busy() {
            return;
        }
        let (Some(release), Some(path)) = (self.support.release.clone(), self.support.file.clone())
        else {
            return;
        };
        if self.tabs.iter().any(|t| t.dirty() || t.writing_log())
            || self.jobs.transfers.pending() != 0
            || self.jobs.copying
            || self.jobs.preparing_upload
        {
            self.support.message = "请先完成保存、日志写入与文件传输".into();
            return;
        }
        self.support.checking = true;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _pinned: fs::File = verified(&release, &path, cli)?;
                    let mut cmd = std::process::Command::new(&path);
                    cmd.current_dir(path.parent().ok_or("安装包路径无效")?)
                        .spawn()
                        .map_err(|_| "无法启动安装向导")?;
                    Ok::<_, String>(())
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.support.checking = false;
                s.support.message = match result {
                    Ok(()) => "已打开安装向导，请退出 ForgeTerm 后继续".into(),
                    Err(e) => e,
                };
                cx.notify();
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    use super::{ISSUES, MAIL, Preferences, email};
    #[test]
    fn update_opt_in_roundtrips_without_enabling_on_errors() {
        assert_eq!(Preferences::decode(None).unwrap(), Preferences::default());
        assert!(Preferences::decode(Some(b"v1 1 1\nbad")).is_err());
        for auto in [true, false] {
            for cli in [true, false] {
                let p = Preferences { auto, cli };
                assert_eq!(Preferences::decode(Some(&p.bytes())), Ok(p));
            }
        }
    }
    #[test]
    fn feedback_is_user_submitted_without_session_or_file_contents() {
        let link = email();
        assert!(link.starts_with(&format!("mailto:{MAIL}?subject=ForgeTerm")));
        assert!(!link.contains("body="));
        assert!(!link.contains('&'));
        assert_eq!(ISSUES, "https://github.com/Gary-KU/Orion-Forge/issues/new");
    }
}
