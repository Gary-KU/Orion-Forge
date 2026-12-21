//! Publish by adding a new directory entry for a private, complete file.
//! No command ever opens the destination or the original for writing.
use super::{
    Client, Staging, client, execute, listing, read_retry, remote_path, run, validate_local,
};
use std::{
    fs,
    hash::{BuildHasher, RandomState},
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const LIMIT: u64 = 1024 * 1024;
const SIZE_ERROR: &str = "文本文件不能超过 1 MiB";
const SHORT: Duration = Duration::from_secs(30);

fn parts(remote: &str) -> Result<(&str, &str), String> {
    remote_path(remote)?;
    let (dir, name) = remote.rsplit_once('/').unwrap_or((".", remote));
    if matches!(name, "" | "." | "..") {
        return Err("请指定远端文件名".into());
    }
    remote_path(name)?;
    Ok((if dir.is_empty() { "/" } else { dir }, name))
}

fn check_text(text: &str) -> Result<(), String> {
    if text.len() > LIMIT as usize {
        return Err(SIZE_ERROR.into());
    }
    if text.contains('\0') {
        return Err("文件中含有二进制内容".into());
    }
    Ok(())
}

fn read(open: &Client<'_>, remote: &str) -> Result<String, String> {
    let (dir, name) = parts(remote)?;
    let entry = listing(open, dir)?
        .into_iter()
        .find(|e| e.name == name && !e.is_dir)
        .ok_or("找不到远端普通文件")?;
    if entry.size > LIMIT {
        return Err(SIZE_ERROR.into());
    }
    let batch = format!("@get {} payload\n", remote_path(remote)?);
    let stage = read_retry(|| {
        // Never resume from the previous attempt's partial local file.
        let stage = Staging::new()?;
        let mut cmd = open()?;
        cmd.current_dir(&stage.0);
        execute(cmd, &batch, SHORT, Some((&stage.0.join("payload"), LIMIT)))?;
        Ok(stage)
    })?;
    let payload = stage.0.join("payload");
    if !payload
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err(SIZE_ERROR.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&payload)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| "无法读取临时文件")?;
    if bytes.len() > LIMIT as usize {
        return Err(SIZE_ERROR.into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "只支持 UTF-8 文本")?;
    check_text(&text)?;
    Ok(text)
}

pub fn read_text(destination: &str, remote: &str) -> Result<String, String> {
    read(&|| client(destination), remote)
}

pub(super) fn nonce() -> String {
    let random = RandomState::new();
    format!("{:016x}{:016x}", random.hash_one(0), random.hash_one(1))
}

fn revision_name(remote: &str) -> Result<String, String> {
    let (_, name) = parts(remote)?;
    const MARKER: &str = ".ft-rev-";
    let previous = name.rsplit_once(MARKER).and_then(|(base, tail)| {
        let id = tail.split('.').next()?;
        let ext = &tail[id.len()..];
        (!base.is_empty()
            && id.len() == 32
            && id.bytes().all(|c| c.is_ascii_hexdigit())
            && ext.matches('.').count() <= 1)
            .then_some((base, ext))
    });
    let (stem, ext) = previous.unwrap_or_else(|| {
        let split = name.rfind('.').filter(|&n| n > 0).unwrap_or(name.len());
        name.split_at(split)
    });
    let prefix = &remote[..remote.len() - name.len()];
    let path = format!("{prefix}{stem}{MARKER}{}{ext}", nonce());
    remote_path(&path)?;
    Ok(path)
}

fn install(
    open: &Client<'_>,
    target: &str,
    local: &Staging,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let (dir, name) = parts(target)?;
    let cd = format!("@cd {}\n", remote_path(dir)?);
    let name = remote_path(name)?;
    let tmp = format!(".ft-stage-{}", nonce());
    let item = format!("{tmp}/payload");

    // A failed mkdir never grants us permission to remove an existing path.
    run(open()?, format!("{cd}@mkdir {tmp}\n"), SHORT)?;
    let result = (|| {
        let mut put = open()?;
        put.current_dir(&local.0);
        run(
            put,
            format!("{cd}@chmod 700 {tmp}\n@put payload {item}\n@chmod 600 {item}\n"),
            Duration::from_secs(300),
        )?;
        check()?;
        // OpenSSH ln without -s requires hardlink@openssh.com. The server
        // must create a fresh directory entry. Never fall back to rename.
        run(open()?, format!("{cd}@ln {item} {name}\n"), SHORT)
            .map_err(|e| format!("{e}。未确认发布成功，请检查目标是否已存在、硬链接支持及权限"))?;
        Ok(())
    })();
    // One independent cleanup batch, even after a failed put or collision.
    let cleanup =
        open().and_then(|cmd| run(cmd, format!("{cd}@-rm {item}\n@rmdir {tmp}\n"), SHORT));
    if cleanup.is_err() {
        let status = result.err().unwrap_or_else(|| format!("已创建 {target}"));
        return Err(format!("{status}，请检查未清理的远端暂存目录 {dir}/{tmp}"));
    }
    result
}

fn revision(
    open: &Client<'_>,
    remote: &str,
    original: &str,
    edited: &str,
) -> Result<String, String> {
    check_text(original)?;
    check_text(edited)?;
    let target = revision_name(remote)?;
    let unchanged = || {
        if read(open, remote)? != original {
            return Err("远端原文已变更，请重新读取后再发布".to_owned());
        }
        Ok(())
    };
    // Check before sending any edited bytes, then again before linking.
    unchanged()?;
    let local = Staging::new()?;
    fs::File::create_new(local.0.join("payload"))
        .and_then(|mut f| f.write_all(edited.as_bytes()))
        .map_err(|_| "无法暂存修订内容")?;
    install(open, &target, &local, unchanged)?;
    Ok(target)
}

/// Compare immediately before linking the new revision. SFTP provides no
/// transaction spanning the comparison and link. The original remains untouched.
pub fn publish(
    destination: &str,
    remote: &str,
    original: &str,
    edited: &str,
) -> Result<String, String> {
    revision(&|| client(destination), remote, original, edited)
}

fn signature(meta: std::io::Result<fs::Metadata>) -> Result<(u64, std::time::SystemTime), String> {
    let meta = meta.map_err(|_| "无法读取本地文件信息")?;
    if !meta.is_file() {
        return Err("只能上传本地普通文件".into());
    }
    Ok((
        meta.len(),
        meta.modified().map_err(|_| "无法读取文件修改时间")?,
    ))
}

// Bound even a concurrently growing input to one byte beyond its initial size.
// Check both the open handle and the name in case the file was replaced.
fn copy_stable(source: &Path, mut output: impl Write) -> Result<(), String> {
    const CHANGED: &str = "暂存期间本地文件已变化，未上传";
    let before = signature(source.symlink_metadata())?;
    let input = fs::File::open(source).map_err(|_| "无法读取本地文件")?;
    if signature(input.metadata())? != before {
        return Err(CHANGED.into());
    }
    let mut bounded = (&input).take(before.0.saturating_add(1));
    let count = std::io::copy(&mut bounded, &mut output).map_err(|_| "本地文件暂存失败")?;
    if count != before.0
        || signature(input.metadata())? != before
        || signature(source.symlink_metadata())? != before
    {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// A private copy made before confirmation. The queue owns this object and
/// never reopens the source path. Dropping the job releases its local staging.
pub struct UploadSnapshot {
    // Release the Windows write/delete guard before Staging::drop unlinks payload.
    #[cfg(windows)]
    _guard: fs::File,
    local: Staging,
    size: u64,
}

impl UploadSnapshot {
    pub fn prepare(source: &Path) -> Result<Self, String> {
        validate_local(source)?;
        let local = Staging::new()?;
        let path = local.0.join("payload");
        let mut payload = fs::File::create_new(&path).map_err(|_| "无法创建暂存文件")?;
        copy_stable(source, &mut payload)?;
        payload.sync_all().map_err(|_| "上传快照同步失败")?;
        let size = payload
            .metadata()
            .map_err(|_| "无法获取上传快照大小")?
            .len();
        drop(payload);
        #[cfg(windows)]
        let _guard = {
            use std::os::windows::fs::OpenOptionsExt;
            const SHARE_READ: u32 = 1;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(SHARE_READ)
                .open(&path)
                .map_err(|_| "无法保护上传快照")?
        };
        Ok(Self {
            #[cfg(windows)]
            _guard,
            local,
            size,
        })
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub(super) fn open_payload(&self) -> Result<fs::File, String> {
        fs::File::open(self.local.0.join("payload")).map_err(|_| "无法读取本地上传快照".into())
    }

    fn send(&self, open: &Client<'_>, remote: &str) -> Result<(), String> {
        install(open, remote, &self.local, || Ok(()))
    }

    pub fn upload(&self, destination: &str, remote: &str) -> Result<(), String> {
        self.send(&|| client(destination), remote)
    }
}

pub fn upload_new(destination: &str, remote: &str, source: &Path) -> Result<(), String> {
    parts(remote)?;
    UploadSnapshot::prepare(source)?.upload(destination, remote)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::process::Command;
    #[test]
    fn path_and_content_constraints() {
        for path in [".", "../", "dir/..", "d/\ncmd", "a/*", "x/\"", "/dir/"] {
            assert!(parts(path).is_err());
        }
        let name = revision_name("./dir/原文.txt").unwrap();
        assert!(name.starts_with("./dir/原文.ft-rev-") && name.ends_with(".txt"));
        assert_ne!(name, revision_name("./dir/原文.txt").unwrap());
        assert!(check_text(&"a".repeat(LIMIT as usize)).is_ok());
        assert!(check_text(&"a".repeat(1 + LIMIT as usize)).is_err());
        assert!(check_text("plain\0binary").is_err());
    }

    #[test]
    fn repeated_revisions_replace_only_a_valid_suffix() {
        for path in [
            "./doc",
            "./.env",
            "src/file.tar.gz",
            "文档/说明.md",
            "dir.ft-rev-123/notes.txt",
        ] {
            let first = revision_name(path).unwrap();
            let second = revision_name(&first).unwrap();
            assert_eq!(first.len(), second.len());
            assert_ne!(first, second);
        }
        assert!(
            revision_name("a.ft-rev-custom.txt")
                .unwrap()
                .starts_with("a.ft-rev-custom.ft-rev-")
        );
    }

    #[test]
    fn rejects_length_or_time_changes_while_staging() {
        struct Mutate<'a>(&'a Path, bool);
        impl Write for Mutate<'_> {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                let file = fs::OpenOptions::new().write(true).open(self.0)?;
                if self.1 {
                    file.set_len(0)?;
                } else {
                    file.set_modified(std::time::SystemTime::UNIX_EPOCH)?;
                }
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let local = Staging::new().unwrap();
        let src = local.0.join("payload");
        for shrink in [false, true] {
            fs::write(&src, b"original").unwrap();
            let error = copy_stable(&src, Mutate(&src, shrink)).unwrap_err();
            assert!(error.contains("已变化"), "{error}");
        }
    }

    #[test]
    fn cancelled_snapshot_releases_guard_and_private_copy() {
        let folder = Staging::new().unwrap();
        let source = folder.0.join("payload");
        fs::write(&source, b"data").unwrap();
        let snapshot = UploadSnapshot::prepare(&source).unwrap();
        assert_eq!(snapshot.size(), 4);
        let private = snapshot.local.0.clone();
        #[cfg(windows)]
        assert!(fs::write(private.join("payload"), b"fake").is_err());
        drop(snapshot);
        assert!(!private.exists());
        assert_eq!(fs::read(&source).unwrap(), b"data");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires FORGETERM_TEST_SFTP_SERVER (local OpenSSH sftp-server)"]
    fn local_revision_conflict_and_exclusive_upload() {
        let server = std::env::var("FORGETERM_TEST_SFTP_SERVER").unwrap();
        assert!(Path::new(&server).is_file());
        let open = || {
            let mut cmd = Command::new(crate::openssh("sftp"));
            cmd.args(["-b", "-", "-N", "-D", &server]);
            Ok(cmd)
        };
        let temp = Staging::new().unwrap();
        let p = temp.0.to_str().unwrap().replace('\\', "/");
        let dir = format!("/{}{}", p[..1].to_lowercase(), &p[2..]);
        let path = format!("{dir}/a b.txt");
        let src = Staging::new().unwrap();
        let input = src.0.join("payload");
        let original = "\u{feff}文件\r\ninitial\n";
        fs::write(&input, original).unwrap();
        let no_link = || {
            let mut cmd = Command::new(crate::openssh("sftp"));
            cmd.args(["-b", "-", "-N", "-D", &format!("{server} -P hardlink")]);
            Ok(cmd)
        };
        let prepared = UploadSnapshot::prepare(&input).unwrap();
        assert_eq!(prepared.size(), original.len() as u64);
        let old = signature(input.metadata()).unwrap();
        fs::remove_file(&input).unwrap();
        fs::write(&input, vec![b'Z'; original.len()]).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&input)
            .unwrap()
            .set_modified(old.1)
            .unwrap();
        assert_eq!(old, signature(input.metadata()).unwrap());
        assert!(
            prepared
                .send(&no_link, &path)
                .unwrap_err()
                .contains("硬链接")
        );
        assert_eq!(temp.0.read_dir().unwrap().count(), 0);
        prepared.send(&open, &path).unwrap();
        let private = prepared.local.0.clone();
        drop(prepared);
        assert!(!private.exists());
        assert_eq!(read(&open, &path).unwrap(), original);
        fs::write(&input, b"changed\0").unwrap();
        assert!(
            UploadSnapshot::prepare(&input)
                .unwrap()
                .send(&open, &path)
                .is_err()
        );
        assert_eq!(
            fs::read(temp.0.join("a b.txt")).unwrap(),
            original.as_bytes()
        );
        // Even a read-only server must return the conflict before any mkdir.
        let read_only = || {
            let mut cmd = Command::new(crate::openssh("sftp"));
            cmd.args(["-b", "-", "-N", "-D", &format!("{server} -R")]);
            Ok(cmd)
        };
        assert!(
            revision(&read_only, &path, "stale", "replacement")
                .unwrap_err()
                .contains("原文已变更")
        );
        assert_eq!(temp.0.read_dir().unwrap().count(), 1);
        // Replace the original immediately after put finishes. The final
        // comparison must reject this change and remove the private file.
        let changed = std::cell::Cell::new(false);
        let mutate_after_put = || {
            if !changed.get()
                && temp
                    .0
                    .read_dir()
                    .unwrap()
                    .flatten()
                    .any(|e| e.path().join("payload").is_file())
            {
                fs::write(temp.0.join("a b.txt"), b"concurrent change").unwrap();
                changed.set(true);
            }
            open()
        };
        assert!(
            revision(&mutate_after_put, &path, original, "replacement")
                .unwrap_err()
                .contains("原文已变更")
        );
        assert!(changed.get());
        assert_eq!(temp.0.read_dir().unwrap().count(), 1);
        assert_eq!(
            fs::read(temp.0.join("a b.txt")).unwrap(),
            b"concurrent change"
        );
        fs::write(temp.0.join("a b.txt"), original).unwrap();
        let new = revision(&open, &path, original, "replacement").unwrap();
        assert_eq!(read(&open, &new).unwrap(), "replacement");
        assert_eq!(read(&open, &path).unwrap(), original);
        assert_eq!(temp.0.read_dir().unwrap().count(), 2);
        let file = temp.0.join("a b.txt");
        fs::write(&file, vec![b'x'; LIMIT as usize + 1]).unwrap();
        assert!(read(&open, &path).unwrap_err().contains("1 MiB"));
        fs::write(&file, [0xff]).unwrap();
        assert!(read(&open, &path).is_err());
        fs::remove_file(file).unwrap();
        fs::remove_file(temp.0.join(parts(&new).unwrap().1)).unwrap();
    }
}
