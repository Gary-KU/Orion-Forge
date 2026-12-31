//! Noninteractive OpenSSH SFTP. Commands are generated here, never supplied
//! by the caller. Omit symlinks and special files from directory listings.
use std::{
    fs::{self, OpenOptions},
    hash::{BuildHasher, RandomState},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[cfg(all(test, windows))]
mod openssh_tests;
mod revision;
mod session;
mod transport;
use transport::{execute, read_retry, run};
type Client<'a> = dyn Fn() -> Result<Command, String> + 'a;
pub use revision::{UploadSnapshot, publish, read_text, upload_new};
pub use session::download::{DownloadReport, download, download_with_report};
pub use session::{
    ProjectRoot, ProjectUpload, ReadSession, directory_path, valid_project_binding,
    valid_project_directory, valid_project_target, validate_directory, validate_hint_file,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 10000;
const FAILED: &str = "SFTP 操作失败，请检查已知主机指纹、密钥、路径和访问权限";

fn client(destination: &str) -> Result<Command, String> {
    let spec = super::connection(super::Protocol::BatchSftp, destination)?;
    let ssh = super::openssh("ssh");
    #[cfg(windows)]
    if !Path::new(&spec.program).is_absolute() || !Path::new(&ssh).is_absolute() {
        return Err("需要安装 Windows OpenSSH 客户端".into());
    }
    let mut cmd = Command::new(spec.program);
    // -N re-enables diagnostics in batch mode. Never display raw stderr.
    cmd.args(["-S", &ssh, "-b", "-", "-N"]);
    cmd.args(spec.args);
    Ok(cmd)
}

// The SFTP command language has separate quoting, option and glob parsers.
// Restrict inputs before quoting, including names returned by an untrusted peer.
fn remote_path(path: &str) -> Result<String, String> {
    validate_remote_path(path)?;
    let prefix = if path.starts_with('-') { "./" } else { "" };
    Ok(format!("\"{prefix}{path}\""))
}

fn validate_remote_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.len() > 1024
        || path.starts_with('~')
        || path.contains(['*', '?', '[', ']', '{', '}', '\\', '"', '\'', '\u{fffd}'])
        || path.chars().any(char::is_control)
    {
        return Err("远端路径为空、过长或含通配符、引号、反斜杠等不支持的字符".into());
    }
    Ok(())
}

fn parse(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    const INVALID: &str = "无法识别 SFTP 目录列表";
    let text = std::str::from_utf8(bytes).map_err(|_| "SFTP 文件名需要 UTF-8 编码")?;
    let mut files = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.trim_end() == "sftp>" {
            continue;
        }
        let mut tail = line;
        let mut size = 0;
        for index in 0..8 {
            let (field, rest) = tail
                .trim_start_matches(' ')
                .split_once(' ')
                .ok_or(INVALID)?;
            if index == 0 && field.len() != 10 {
                return Err(INVALID.into());
            }
            if index == 4 {
                size = field.parse::<u64>().map_err(|_| INVALID)?;
            }
            tail = rest;
        }
        let name = tail;
        if !line.starts_with(['-', 'd']) || matches!(name, "." | "..") {
            continue;
        }
        // A glob character in one filename must not block browsing its siblings.
        // Calls to cd or get will reject that path before starting a process.
        if name.is_empty() || name.contains(['/', '\\']) || name.chars().any(char::is_control) {
            return Err("目录含无法安全表示的文件名".into());
        }
        if files.len() >= MAX_ENTRIES {
            return Err("目录超过 10000 项，请选择更小的目录".into());
        }
        files.push(Entry {
            name: name.into(),
            is_dir: line.starts_with('d'),
            size,
        });
    }
    files.sort_unstable_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
    Ok(files)
}

fn listing(open: &Client<'_>, dir: &str) -> Result<Vec<Entry>, String> {
    let batch = format!("@cd {}\n@ls -lan\n", remote_path(dir)?);
    let result = read_retry(|| execute(open()?, &batch, Duration::from_secs(30), None))?;
    parse(&result)
}

pub fn list(destination: &str, dir: &str) -> Result<Vec<Entry>, String> {
    listing(&|| client(destination), dir)
}

// A fresh local working directory keeps paths supplied by the user out of the
// command language. Only publish after the transfer has successfully finished.
struct Staging(PathBuf);
impl Staging {
    fn new() -> Result<Self, String> {
        Self::under(&std::env::temp_dir())
    }

    fn under(parent: &Path) -> Result<Self, String> {
        let random = RandomState::new();
        let suffix = format!("{:016x}{:016x}", random.hash_one(0), random.hash_one(1));
        let path = parent.join(format!(".ft-sftp-{suffix}"));
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&path).map_err(|_| "无法创建本地临时目录")?;
        Ok(Self(path))
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("payload"));
        let _ = fs::remove_dir(&self.0);
    }
}

#[cfg(windows)]
fn unsafe_component(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    name.ends_with([' ', '.'])
        || name.contains([':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || matches!(
            stem.as_str(),
            "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|n| {
                n.chars().count() == 1
                    && n.starts_with([
                        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
                    ])
            })
        })
}

/// Splits a relative POSIX path (e.g. `drivers/panel/new_panel.c`) into
/// validated segments without allowing traversal, empty segments, or unsafe
/// separator/control characters.
pub fn validate_nested_relative_path(raw: &str) -> Result<Vec<String>, String> {
    if raw.trim().is_empty() {
        return Err("相对路径不能为空".into());
    }
    if raw.len() > 1024 {
        return Err("相对路径不能超过 1024 字节".into());
    }
    if raw.starts_with('/') || raw.ends_with('/') {
        return Err("相对路径不能以 / 开头或结尾".into());
    }
    if raw.contains(['\\', ':', '\0']) || raw.chars().any(char::is_control) {
        return Err("相对路径不能包含反斜杠、冒号、NUL 或控制字符".into());
    }
    let mut segments = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty() {
            return Err("相对路径不能包含空路径段".into());
        }
        if matches!(segment, "." | "..") {
            return Err("相对路径不能包含 . 或 .. 路径段".into());
        }
        if segment.len() > 255 {
            return Err("单个路径段不能超过 255 字节".into());
        }
        segments.push(segment.to_owned());
    }
    Ok(segments)
}

/// A suggestion for a native save dialog must be a single ordinary filename.
pub fn download_hint(name: &str) -> Option<&str> {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return None;
    }
    #[cfg(windows)]
    if unsafe_component(name.as_ref()) {
        return None;
    }
    Some(name)
}

fn validate_local(local: &Path) -> Result<(), String> {
    if !local.is_absolute() || local.file_name().is_none() {
        return Err("请指定绝对文件路径".into());
    }
    #[cfg(windows)]
    if !matches!(local.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        || local
            .components()
            .any(|c| matches!(c,std::path::Component::Normal(n) if unsafe_component(n)))
    {
        return Err("只支持本地盘的普通文件路径".into());
    }
    Ok(())
}

// Never unlink the requested destination. A concurrent writer may own it,
// even if our preliminary existence check saw no file.
fn publish_download(stage: &Staging, local: &Path) -> Result<(), String> {
    let path = stage.0.join("payload");
    if !path.symlink_metadata().is_ok_and(|s| s.is_file()) {
        return Err(FAILED.into());
    }
    OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|f| f.sync_all())
        .map_err(|_| "下载文件同步失败，未发布")?;
    fs::hard_link(&path, local).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => "本地目标已存在，未覆盖".to_owned(),
        _ => "无法创建下载文件，请检查本地写入权限和硬链接支持".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_and_literals() {
        for text in [
            "", "x\n!evil", "*.cfg", "abc?", "a\\b", "[2]", "\"", "~root", "a\0b", "'{a,b}'",
        ] {
            assert!(remote_path(text).is_err(), "{text:?}");
        }
        assert_eq!(remote_path("-a").unwrap(), "\"./-a\"");
        assert_eq!(remote_path("./folder/a b").unwrap(), "\"./folder/a b\"");
        assert!(client("-oProxyCommand=bad").is_err());
        let cmd = client("jack@server:2222").unwrap();
        let args = cmd
            .get_args()
            .map(|s| s.to_str().unwrap())
            .collect::<Vec<_>>();
        assert!(args.contains(&"StrictHostKeyChecking=yes"));
        assert!(!args.contains(&"StrictHostKeyChecking=ask"));
        assert!(args.contains(&"BatchMode=yes"));
        assert!(args.ends_with(&["-P", "2222", "--", "jack@server"]));
    }

    #[test]
    fn listing_preserves_spaces_and_omits_special_files() {
        let rows=b"-rw-r--r--    ? 10    101   22 Dec 18 12:34  a b  \r\ndrwxr-xr-x    ? 10   101   0 Dec 18  2025 docs\r\nlrwxr-xr-x    ? 10   101   1 Dec 18 12:34 link\r\n";
        let e = parse(rows).unwrap();
        assert_eq!(e.len(), 2);
        assert!(e[0].is_dir);
        assert_eq!(e[1].name, " a b  ");
        assert_eq!(e[1].size, 22);
        assert!(parse(b"unexpected").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_devices_and_alternate_streams() {
        for name in ["CON", "NUL.log", "Lpt1.txt", "com¹", "a:b", "file."] {
            assert!(unsafe_component(name.as_ref()));
        }
        assert!(!unsafe_component("report 1.txt".as_ref()));
    }

    #[test]
    fn late_arrival_survives_failed_download_publication() {
        let parent = Staging::new().unwrap();
        let target = parent.0.join("payload");
        let stage = Staging::under(&parent.0).unwrap();
        fs::write(stage.0.join("payload"), b"ours").unwrap();
        fs::write(&target, b"theirs").unwrap();
        assert!(publish_download(&stage, &target).is_err());
        drop(stage);
        assert_eq!(fs::read(&target).unwrap(), b"theirs");
        assert_eq!(parent.0.read_dir().unwrap().count(), 1);
    }

    #[test]
    fn nested_relative_path_validates_segments() {
        assert_eq!(
            validate_nested_relative_path("new_panel.c").unwrap(),
            vec!["new_panel.c"]
        );
        assert_eq!(
            validate_nested_relative_path("drivers/panel/new_panel.c").unwrap(),
            vec!["drivers", "panel", "new_panel.c"]
        );
        assert_eq!(
            validate_nested_relative_path("docs/my notes/驱动 文件.txt").unwrap(),
            vec!["docs", "my notes", "驱动 文件.txt"]
        );
        assert_eq!(
            validate_nested_relative_path(&"a".repeat(255)).unwrap(),
            vec!["a".repeat(255)]
        );
        let exact_1024 = format!(
            "{}/{}/{}/{}",
            "a".repeat(255),
            "b".repeat(255),
            "c".repeat(255),
            "d".repeat(255)
        );
        assert_eq!(exact_1024.len(), 1023);
        assert_eq!(validate_nested_relative_path(&exact_1024).unwrap().len(), 4);
        let exact_1024_full = format!(
            "{}/{}/{}/{}/{}",
            "a".repeat(200),
            "b".repeat(200),
            "c".repeat(200),
            "d".repeat(200),
            "e".repeat(220)
        );
        assert_eq!(exact_1024_full.len(), 1024);
        assert_eq!(
            validate_nested_relative_path(&exact_1024_full)
                .unwrap()
                .len(),
            5
        );

        let too_long_segment = "a".repeat(256);
        let too_long_nested_segment = format!("dir/{}", "b".repeat(256));
        let too_long_total = format!("{exact_1024_full}x");
        assert_eq!(too_long_total.len(), 1025);
        for bad in [
            "",
            " ",
            "\t\r\n",
            "/drivers/panel.c",
            "drivers/panel.c/",
            "/",
            "a//b",
            "a///b",
            ".",
            "..",
            "./a",
            "../a",
            "a/./b",
            "a/../b",
            "a/.",
            "a/..",
            "drivers\\panel.c",
            "a\0b",
            "a\nb",
            "a\tb",
            "a\x1fb",
            "a\x7fb",
            "C:foo",
            "dir/a:b",
            too_long_segment.as_str(),
            too_long_nested_segment.as_str(),
            too_long_total.as_str(),
        ] {
            assert!(
                validate_nested_relative_path(bad).is_err(),
                "expected error for {bad:?}"
            );
        }
        // Multibyte UTF-8 counts by bytes, not chars.
        let multibyte_256 = "中".repeat(85) + "a";
        assert_eq!(multibyte_256.len(), 256);
        assert!(validate_nested_relative_path(&multibyte_256).is_err());
    }

    #[test]
    fn save_dialog_does_not_offer_paths_or_devices() {
        for bad in ["", "/tmp/a", "..", "a:b", "a\\b", "a\nb"] {
            assert_eq!(download_hint(bad), None);
        }
        #[cfg(windows)]
        for bad in ["NUL.txt", "COM1", "PRN", "LPT².log"] {
            assert_eq!(download_hint(bad), None);
        }
        assert_eq!(download_hint("日志 3.log"), Some("日志 3.log"));
    }

    #[test]
    fn local_target_never_overwritten() {
        let temp = Staging::new().unwrap();
        #[cfg(windows)]
        let target = temp.0.join("payload");
        #[cfg(unix)]
        let target = temp.0.canonicalize().unwrap().join("payload");
        fs::write(&target, b"keep").unwrap();
        let failed = download("-invalid", "./report.txt", &target).unwrap_err();
        assert!(failed.contains("已存在"));
        assert_eq!(fs::read(target).unwrap(), b"keep");
    }

    // Set this to the Git for Windows sftp-server executable and add its
    // usr/bin to PATH. -D talks to a local subprocess, with no SSH or TCP.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires FORGETERM_TEST_SFTP_SERVER (local OpenSSH sftp-server)"]
    fn local_subsystem() {
        let server = std::env::var("FORGETERM_TEST_SFTP_SERVER").unwrap();
        assert!(Path::new(&server).is_file());
        let local = || {
            let mut cmd = Command::new(super::super::openssh("sftp"));
            cmd.args(["-b", "-", "-N", "-D", &server]);
            cmd
        };
        assert!(run(local(), "@pwd\n".to_owned(), Duration::ZERO).is_err());
        let source = Staging::new().unwrap();
        let dest = Staging::new().unwrap();
        let file = source.0.join("payload");
        fs::write(&file, b"test\0contents").unwrap();
        let e = listing(
            &|| {
                let mut cmd = local();
                cmd.current_dir(&source.0);
                Ok(cmd)
            },
            ".",
        )
        .unwrap();
        assert_eq!(
            e,
            vec![Entry {
                name: "payload".into(),
                size: 13,
                is_dir: false
            }]
        );
        let output = dest.0.join("payload");
        let fetch = || session::download::fixture(Path::new(&server), &source.0, &output);
        fetch().unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"test\0contents");
        assert!(fetch().is_err());
    }
}
