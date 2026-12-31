//! Explorer drops stage local bytes only. Remote access starts on a separate
//! affirmative action and stays bound to the SSH desk present at drop time.
use super::*;
use std::{fs, rc::Weak};

const NOT_SSH: &str = "拖放上传仅支持在线 SSH 终端，请将单个文件拖到 SSH 标签或窗格";
const STALE: &str = "原 SSH 会话已关闭或变化，未上传";
const LOCAL: &str = "只接受本地普通文件，不支持目录、网络盘、设备或链接";

pub(crate) struct UploadOffer {
    owner: Weak<()>,
    host: String,
    upload: Upload,
    note: String,
    note_error: bool,
}
impl UploadOffer {
    pub(crate) fn authorizing(&self) -> bool {
        self.upload.project.is_some()
    }

    pub(crate) fn note(&self) -> &str {
        &self.note
    }

    pub(crate) fn note_is_error(&self) -> bool {
        self.note_error
    }

    pub(crate) fn summary(&self, value: &str) -> String {
        let name = self
            .upload
            .source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let size = format_bytes(self.upload.snapshot.size());
        if self.authorizing() {
            return format!("{}  ·  {}  ·  {}", self.host, size, name);
        }
        format!("{}  ·  {}  ·  {}\n目标   {}", self.host, size, name, value)
    }
    fn reopen(mut self: Box<Self>, value: String, reason: String, is_error: bool) -> Prompt {
        self.note = reason;
        self.note_error = is_error;
        Prompt {
            mode: Mode::DropUpload(self),
            value,
        }
    }
}

fn destination(cwd: Option<String>, folder: Option<&str>, name: &str) -> (String, String) {
    let (base, hint) = if let Some(ref value) = cwd {
        (value.as_str(), "终端报告的目录")
    } else if let Some(path) = folder {
        (path, "已打开的远程目录")
    } else {
        (".", "./ 为登录目录")
    };
    let path = format!("{}/{name}", base.trim_end_matches('/'));
    let note = format!("{hint}，重名不覆盖");
    (path, note)
}

fn prepare(path: PathBuf) -> Result<Upload, String> {
    let path = PathBuf::from(layout::ordinary(&path).map_err(|_| LOCAL)?);
    // Reject even mapped network drives before accessing any file metadata.
    backdrop::local(&path).map_err(|_| LOCAL)?;
    layout::check_existing(&path).map_err(|_| LOCAL)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    // Keep the Windows no-delete/no-write handle alive through snapshotting.
    let file = options
        .open(&path)
        .map_err(|_| "无法读取本地文件，请检查权限和占用情况")?;
    if !links::single_link(&file) || !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(LOCAL.into());
    }
    let upload = Upload::new(path)?;
    if !links::single_link(&file) {
        return Err(LOCAL.into());
    }
    Ok(upload)
}

fn remote_name(path: &str) -> Result<String, String> {
    if path.is_empty() || path.len() > 1024 || path.trim() != path {
        return Err("请输入完整的远程文件路径，最长 1024 字节".into());
    }
    let tail = path.strip_prefix("~/").or_else(|| path.strip_prefix("./"));
    let name = match tail {
        Some(relative) => format!("./{relative}"),
        None if path.starts_with('/') => path.to_owned(),
        None => format!("./{path}"),
    };
    if name.contains("//")
        || name
            .split('/')
            .skip(1)
            .any(|s| !forge_project::public_name(s))
    {
        return Err("请检查目录分隔符，不能写入受保护的路径".into());
    }
    Ok(name)
}

impl Workspace {
    pub(crate) fn upload_drop(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> impl Fn(&ExternalPaths, &mut Window, &mut App) + 'static + use<> {
        let owner = self
            .tabs
            .get(index)
            .and_then(Tab::desk)
            .map(bridge::Desk::owner);
        let view = cx.weak_entity();
        move |paths: &ExternalPaths, window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |s, cx| {
                window.focus(&s.focus);
                if let Err(e) = s.prepare_drop(index, owner.as_ref(), paths.paths(), cx) {
                    s.status = e;
                }
                cx.notify();
                cx.stop_propagation();
            });
        }
    }

    fn drop_desk(&self, index: usize, owner: &Weak<()>) -> Option<&bridge::Desk> {
        let Content::Shell(sh) = &self.tabs.get(index)?.content else {
            return None;
        };
        sh.desk
            .as_deref()
            .filter(|desk| owner.ptr_eq(&desk.owner()) && !sh.frame.exited && !sh.term.exited())
    }

    pub(crate) fn prepare_drop(
        &mut self,
        index: usize,
        owner: Option<&Weak<()>>,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let owner = owner.ok_or(NOT_SSH)?.clone();
        let [path] = paths else {
            return Err("每次请只拖入一个本地普通文件".into());
        };
        if self.prompt.is_some()
            || self.picker.is_some()
            || self.welcome.is_some()
            || self.jobs.operation.is_some()
            || self.jobs.preparing_upload
            || self.jobs.transfers.pending() >= CAPACITY
        {
            return Err("请先完成当前操作，或在传输队列有空位后重新拖入".into());
        }
        let desk = self.drop_desk(index, &owner).ok_or(STALE)?;
        let host = desk.host.clone();
        let Content::Shell(shell) = &self.tabs[index].content else {
            return Err(NOT_SSH.into());
        };
        let name = path.file_name().and_then(|v| v.to_str()).ok_or(LOCAL)?;
        let (value, note) = destination(
            shell.term.working_directory(),
            desk.folder.as_ref().map(|f| f.path.as_str()),
            name,
        );
        let path = path.clone();
        self.select(index);
        self.jobs.preparing_upload = true;
        let ticket = self.ticket("正在准备本地快照，确认前不会上传  ·  Esc 取消");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { prepare(path) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.jobs.preparing_upload = false;
                if ticket.upgrade().is_none() {
                    return;
                }
                s.jobs.operation = None;
                if s.prompt.is_some()
                    || s.picker.is_some()
                    || s.drop_desk(s.active, &owner).is_none()
                {
                    s.status = STALE.into();
                } else {
                    match result {
                        Err(error) => s.status = error,
                        Ok(upload) => {
                            s.status.clear();
                            s.prompt = Some(Prompt {
                                mode: Mode::DropUpload(Box::new(UploadOffer {
                                    owner,
                                    host,
                                    upload,
                                    note,
                                    note_error: false,
                                })),
                                value,
                            });
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    pub(crate) fn confirm_drop(
        &mut self,
        mut offer: Box<UploadOffer>,
        value: String,
        cx: &mut Context<Self>,
    ) {
        if self
            .drop_desk(self.active, &offer.owner)
            .is_none_or(|d| d.host != offer.host)
        {
            self.status = STALE.into();
            return;
        }
        if let Some(proposal) = &offer.upload.project {
            let file = RemoteFile {
                host: offer.host.clone(),
                path: proposal.target().to_owned(),
            };
            if file.path != value || self.project_for(&file).as_ref() != Some(proposal.root()) {
                self.status = "项目或目标已变化，未授权上传。请重新拖入文件".into();
                return;
            }
            if bridge_fixture() {
                self.status = "桥接测试禁止上传到真实主机".into();
                return;
            }
            self.upload(file, offer.upload, cx);
            return;
        }
        let target = match remote_name(&value) {
            Ok(target) => target,
            Err(e) => {
                self.prompt = Some(offer.reopen(value, e, true));
                return;
            }
        };
        let host = offer.host.clone();
        let project = self
            .project_for(&RemoteFile {
                host: host.clone(),
                path: target.clone(),
            })
            .filter(|root| root.path().starts_with('/'));
        self.file_request_with_context(
            files::Request::Read,
            "正在核对 SFTP 目录和同名文件…  Esc 取消",
            move |session| {
                if let Some(root) = project {
                    let proposal = session.check_project_upload(&root, &target)?;
                    Ok((target, Some(Box::new(proposal))))
                } else {
                    session
                        .check_upload_target(&host, &target)
                        .map(|path| (path, None))
                }
            },
            move |s, result, cx| {
                if s.prompt.is_some()
                    || s.picker.is_some()
                    || s.drop_desk(s.active, &offer.owner)
                        .is_none_or(|d| d.host != offer.host)
                {
                    s.status = STALE.into();
                    return;
                }
                match result {
                    Ok((path, Some(proposal))) => {
                        let file = RemoteFile {
                            host: offer.host.clone(),
                            path: path.clone(),
                        };
                        if s.project_for(&file).as_ref() != Some(proposal.root()) {
                            s.status = "已确认的挂载项目已变更，未上传".into();
                            return;
                        }
                        offer.upload.project = Some(proposal);
                        s.status.clear();
                        s.prompt = Some(offer.reopen(
                            path,
                            "仅本次新建此文件，不覆盖同名文件".into(),
                            false,
                        ));
                    }
                    Ok((path, None)) => {
                        // The local PTY fixture is allowed to probe its SFTP
                        // subsystem, never the system OpenSSH configuration.
                        if bridge_fixture() {
                            s.status = "桥接测试禁止上传到真实主机".into();
                            return;
                        }
                        let file = RemoteFile {
                            host: offer.host,
                            path,
                        };
                        s.upload(file, offer.upload, cx);
                    }
                    Err(reason) => {
                        s.status.clear();
                        let message = format!(
                            "SFTP 未上传 · {reason}。挂载目录请先用 ft 打开项目并确认实际路径。"
                        );
                        s.prompt = Some(offer.reopen(value, message, true));
                    }
                }
            },
            cx,
        );
    }
}

fn bridge_fixture() -> bool {
    std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-bridge"))
}

#[cfg(test)]
mod tests {
    use super::{destination, prepare, remote_name};
    use std::fs;

    #[test]
    fn cwd_precedes_browser_and_missing_directory_is_explicit() {
        for (cwd, folder, expected) in [
            (
                Some("/home/dev/build"),
                Some("./src"),
                "/home/dev/build/a.bin",
            ),
            (Some("/"), None, "/a.bin"),
            (None, Some("./src"), "./src/a.bin"),
            (None, None, "./a.bin"),
        ] {
            let (value, note) = destination(cwd.map(str::to_owned), folder, "a.bin");
            assert_eq!(value, expected);
            if cwd.is_none() && folder.is_none() {
                assert!(note.contains("登录目录"));
            }
        }
    }

    #[test]
    fn edited_paths_preserve_absolute_or_login_relative_meaning() {
        for (input, expected) in [
            ("~/工程/a b.bin", "./工程/a b.bin"),
            ("./new.bin", "./new.bin"),
            ("renamed.bin", "./renamed.bin"),
            ("/home/dev/work/new.bin", "/home/dev/work/new.bin"),
        ] {
            assert_eq!(remote_name(input).unwrap(), expected);
        }
        for path in [
            "",
            " ",
            "./.ssh/authorized_keys",
            "/home//a",
            "a.key",
            " .txt",
            "./.git/config",
        ] {
            assert!(remote_name(path).is_err(), "{path}");
        }
    }

    #[test]
    fn drop_prepares_one_regular_file_and_rejects_directories_and_links() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        assert!(prepare(dir.into()).is_err());
        let path = dir.join("固件 1.bin");
        fs::write(&path, b"\0\xffabc").unwrap();
        let upload = prepare(path.clone()).unwrap();
        assert_eq!(upload.snapshot.size(), 5);
        let offer = super::UploadOffer {
            owner: std::rc::Weak::new(),
            host: "dev".into(),
            upload,
            note: "ok".into(),
            note_error: false,
        };
        assert!(offer.summary("./a.bin").contains("5 B"));
        let large = dir.join("big.bin");
        fs::write(&large, vec![0u8; 2048]).unwrap();
        let big_offer = super::UploadOffer {
            owner: std::rc::Weak::new(),
            host: "dev".into(),
            upload: prepare(large).unwrap(),
            note: "ok".into(),
            note_error: false,
        };
        assert!(big_offer.summary("./big.bin").contains("2.0 KiB"));
        fs::hard_link(&path, dir.join("alias.bin")).unwrap();
        assert!(prepare(path.clone()).is_err());
        #[cfg(unix)]
        {
            let link = dir.join("symlink");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(prepare(link).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_devices_streams_and_network_names_are_refused_without_opening() {
        for path in [
            r"\\server\share\a.bin",
            r"\\.\PhysicalDrive0",
            r"C:\x\NUL.txt",
            r"C:\x\a.bin:secret",
        ] {
            assert!(prepare(path.into()).is_err());
        }
    }
}
