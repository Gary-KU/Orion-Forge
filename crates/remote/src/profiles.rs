//! ForgeTerm-only destinations. Passwords, keys and SSH options are never fields
//! in this format. The separate lock file remains stable across replacements.
use std::{
    collections::HashSet,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "profiles.tsv";
const LOCK: &str = "profiles.lock";
const LEGACY: &str = "ForgeTerm/1";
const MAGIC: &str = "ForgeTerm/2";
const MAX_SIZE: u64 = 512 * 1024;
const MAX_COUNT: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub destination: String,
    pub sftp: bool,
    /// A display hierarchy, never a local path or an argument to OpenSSH.
    pub group: Option<String>,
}

fn default_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join("AppData").join("Roaming")))
            .map(|base| base.join("ForgeTerm"))
    }
    #[cfg(target_os = "macos")]
    {
        env::home_dir().map(|home| home.join("Library/Application Support/ForgeTerm"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".config")))
            .map(|base| base.join("forgeterm"))
    }
}

fn directory() -> Result<PathBuf, String> {
    let dir = env::var_os("FORGETERM_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(default_dir)
        .ok_or("找不到 ForgeTerm 配置目录")?;
    check_config_path(&dir)?;
    // Check the nearest existing ancestor as well. A junction or symlink
    // in an override must not redirect us into the original profile.
    for ancestor in dir.ancestors() {
        match fs::canonicalize(ancestor) {
            Ok(existing) => {
                if existing.parent().is_some() || ancestor == dir {
                    check_config_path(&existing)?;
                }
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(dir)
}

fn check_config_path(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute()
        || dir.parent().is_none()
        || dir.components().any(|c| {
            matches!(c, std::path::Component::ParentDir)
                || matches!(
                    c.as_os_str()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .as_str(),
                    "windterm" | "windtermrebuild" | "windterm-qt" | "preview-profile"
                )
        })
    {
        return Err("请为 ForgeTerm 指定独立的绝对配置路径".into());
    }
    Ok(())
}

/// Shared display-name rules for SSH favorites and local device presets.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.trim() != name
        || name.chars().count() > 64
        || !name.chars().any(char::is_alphanumeric)
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-()（）".contains(c))
    {
        return Err(
            "收藏名称须含字母或数字，最多 64 个字符，可用中文、空格、点、括号、短横线和下划线"
                .into(),
        );
    }
    Ok(())
}

pub fn validate_group(group: &str) -> Result<(), String> {
    if group.chars().count() > 96
        || group.split('/').enumerate().any(|(i, part)| {
            i >= 3
                || part.chars().count() > 32
                || part.contains("..")
                || validate_name(part).is_err()
        })
    {
        return Err("分组用 / 分隔，最多三级，每级 1–32 个字符。须含文字或数字，不能有空段、首尾空格或连续的点".into());
    }
    Ok(())
}

fn validate(profile: &Profile) -> Result<(), String> {
    validate_name(&profile.name)?;
    if let Some(group) = &profile.group {
        validate_group(group)?;
    }
    if profile.destination.len() > 512 {
        return Err("目标过长".into());
    }
    let command = if profile.sftp {
        super::sftp
    } else {
        super::ssh
    };
    command(&profile.destination).map(|_| ())
}

fn parse(raw: &[u8]) -> Result<Vec<Profile>, String> {
    let invalid = "收藏文件不完整或格式错误，已保留原文件";
    let text = std::str::from_utf8(raw).map_err(|_| invalid)?;
    let mut lines = text.strip_suffix('\n').ok_or(invalid)?.split('\n');
    let (version, count) = lines
        .next()
        .and_then(|line| line.split_once('\t'))
        .ok_or(invalid)?;
    let count = count.parse::<usize>().map_err(|_| invalid)?;
    if !matches!(version, MAGIC | LEGACY) || count > MAX_COUNT {
        return Err(invalid.into());
    }
    let mut profiles = Vec::new();
    let mut names = HashSet::new();
    for line in lines {
        let mut fields = line.split('\t');
        let sftp = match fields.next() {
            Some("ssh") => false,
            Some("sftp") => true,
            _ => return Err(invalid.into()),
        };
        let profile = Profile {
            name: fields.next().ok_or(invalid)?.to_owned(),
            destination: fields.next().ok_or(invalid)?.to_owned(),
            sftp,
            group: if version == LEGACY {
                None
            } else {
                match fields.next().ok_or(invalid)? {
                    "" => None,
                    group => Some(group.to_owned()),
                }
            },
        };
        if fields.next().is_some()
            || profiles.len() >= count
            || !names.insert(profile.name.to_lowercase())
        {
            return Err(invalid.into());
        }
        validate(&profile).map_err(|_| invalid)?;
        profiles.push(profile);
    }
    if profiles.len() != count {
        return Err(invalid.into());
    }
    Ok(profiles)
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(m) if !m.is_file() => return Err("收藏路径不是普通文件".into()),
        Ok(_) => {}
    }
    let mut data = Vec::new();
    let file = File::open(path).map_err(|e| e.to_string())?;
    file.take(MAX_SIZE + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_SIZE {
        return Err("收藏文件超过 512 KiB".into());
    }
    Ok(Some(data))
}

fn load_at(dir: &Path) -> Result<Vec<Profile>, String> {
    let bytes = read_bytes(&dir.join(FILE))?;
    bytes.as_deref().map_or_else(|| Ok(Vec::new()), parse)
}

fn open_file(path: &Path, exclusive: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true)
        .read(true)
        .create(true)
        .truncate(false)
        .create_new(exclusive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

fn commit(dir: &Path, before: Option<&[u8]>, profiles: &[Profile]) -> Result<(), String> {
    let path = dir.join(FILE);
    // Reads never rewrite a v1 file. A successful mutation upgrades the
    // entire file to v2, which requires a fourth field, empty if ungrouped.
    let mut text = format!("{MAGIC}\t{}\n", profiles.len());
    for profile in profiles {
        let scheme = if profile.sftp { "sftp" } else { "ssh" };
        text.push_str(&format!(
            "{scheme}\t{}\t{}\t{}\n",
            profile.name,
            profile.destination,
            profile.group.as_deref().unwrap_or_default()
        ));
    }
    if text.len() as u64 > MAX_SIZE {
        return Err("收藏文件超过 512 KiB".into());
    }

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let tmp = dir.join(format!(".profiles-{}-{nonce}.tmp", std::process::id()));
    let mut output = open_file(&tmp, true).map_err(|e| e.to_string())?;
    let result = (|| {
        output
            .write_all(text.as_bytes())
            .map_err(|e| e.to_string())?;
        output.sync_all().map_err(|e| e.to_string())?;
        drop(output);
        if read_bytes(&path)?.as_deref() != before {
            return Err("收藏文件已被其他程序修改，请重新加载".into());
        }
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

enum Change<'a> {
    Add(Profile),
    Remove(&'a str),
    Regroup(&'a Profile, Option<&'a str>),
}

fn update(dir: &Path, change: Change<'_>) -> Result<Vec<Profile>, String> {
    let key = match &change {
        Change::Add(profile) => {
            validate(profile)?;
            profile.name.to_lowercase()
        }
        Change::Remove(name) => {
            validate_name(name)?;
            name.to_lowercase()
        }
        Change::Regroup(expected, group) => {
            if let Some(group) = group {
                validate_group(group)?;
            }
            validate_name(&expected.name)?;
            expected.name.to_lowercase()
        }
    };
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let lock_path = dir.join(LOCK);
    if fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
        return Err("收藏锁路径异常".into());
    }
    let guard = open_file(&lock_path, false).map_err(|e| e.to_string())?;
    guard
        .try_lock()
        .map_err(|e| format!("无法独占收藏文件，请稍后重试：{e}"))?;
    // Re-read under lock rather than writing a cached UI snapshot.
    let bytes = read_bytes(&dir.join(FILE))?;
    let mut profiles = bytes.as_deref().map_or_else(|| Ok(Vec::new()), parse)?;
    let index = profiles.iter().position(|p| p.name.to_lowercase() == key);
    match change {
        Change::Add(profile) => {
            if index.is_some() {
                return Err("已存在同名收藏".into());
            }
            if profiles.len() == MAX_COUNT {
                return Err("最多支持 512 条收藏".into());
            }
            profiles.push(profile);
        }
        Change::Remove(_) => {
            profiles.remove(index.ok_or("收藏不存在，请重新加载")?);
        }
        Change::Regroup(expected, group) => {
            // A row number (or even just the name) can address another connection
            // if a different window updated the file during the drag.
            let profile = &mut profiles[index.ok_or("收藏不存在，请重新加载")?];
            if profile != expected {
                return Err("收藏会话已更改，请重新加载后再移动".into());
            }
            if profile.group.as_deref() == group {
                return Ok(profiles);
            }
            profile.group = group.map(str::to_owned);
        }
    }
    commit(dir, bytes.as_deref(), &profiles)?;
    Ok(profiles)
}

pub fn load() -> Result<Vec<Profile>, String> {
    load_at(&directory()?)
}

pub fn add(profile: Profile) -> Result<Vec<Profile>, String> {
    update(&directory()?, Change::Add(profile))
}

pub fn remove(name: &str) -> Result<Vec<Profile>, String> {
    update(&directory()?, Change::Remove(name))
}

/// Move an existing favorite while keeping its position and connection fields intact.
pub fn regroup(expected: &Profile, group: Option<&str>) -> Result<Vec<Profile>, String> {
    update(&directory()?, Change::Regroup(expected, group))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let name = format!(
                "forge-profile-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = env::temp_dir().join(name);
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            for name in [FILE, LOCK] {
                let _ = fs::remove_file(self.0.join(name));
            }
            fs::remove_dir(&self.0).unwrap();
        }
    }

    fn demo(name: &str) -> Profile {
        Profile {
            name: name.into(),
            destination: "alice@dev:2222".into(),
            sftp: false,
            group: None,
        }
    }

    #[test]
    fn persists_unicode_and_ipv6_and_rejects_duplicates() {
        let tmp = TestDir::new();
        let dir = &tmp.0;
        assert!(load_at(dir).unwrap().is_empty());
        let first = demo("测试 机房-A");
        update(dir, Change::Add(first.clone())).unwrap();
        let second = Profile {
            name: "文件服务器".into(),
            destination: "admin@[::1]:2222".into(),
            sftp: true,
            group: None,
        };
        update(dir, Change::Add(second.clone())).unwrap();
        assert!(update(dir, Change::Add(demo("测试 机房-a"))).is_err());
        assert_eq!(load_at(dir).unwrap(), [first, second.clone()]);
        assert_eq!(
            update(dir, Change::Remove("测试 机房-a")).unwrap(),
            [second]
        );
        assert!(update(dir, Change::Remove("不存在")).is_err());
        assert!(
            update(dir, Change::Remove("文件服务器"))
                .unwrap()
                .is_empty()
        );
        assert!(load_at(dir).unwrap().is_empty());
    }

    #[test]
    fn invalid_names_and_credentials_never_reach_disk() {
        let tmp = TestDir::new();
        for name in [
            "",
            " leading",
            "end ",
            "A\tB",
            "A\nB",
            "../path",
            "dir\\name",
            "A\u{202e}B",
            &"字".repeat(65),
        ] {
            assert!(update(&tmp.0, Change::Add(demo(name))).is_err());
        }
        for name in [
            "user:pw@host",
            "user@host:p",
            "ssh://u@h",
            "-F",
            "x\ty",
            "u@host\n",
            "host:0",
        ] {
            let p = Profile {
                destination: name.into(),
                ..demo("node")
            };
            assert!(update(&tmp.0, Change::Add(p)).is_err());
        }
        assert!(!tmp.0.join(FILE).exists());
    }

    #[test]
    fn rejects_legacy_and_relative_configuration_paths() {
        let tmp = TestDir::new();
        assert!(check_config_path(&tmp.0).is_ok());
        for p in [
            "WindTerm",
            "windtermrebuild",
            "preview-profile",
            "WindTerm-Qt",
        ] {
            assert!(check_config_path(&tmp.0.join(p).join("nested")).is_err());
        }
        assert!(check_config_path(Path::new("relative")).is_err());
    }

    #[test]
    fn legacy_profiles_upgrade_only_on_successful_mutation() {
        let dir = TestDir::new();
        let path = dir.0.join(FILE);
        let legacy = "ForgeTerm/1\t2\nssh\t旧主机\talice@dev:2222\nsftp\t文件\tadmin@[::1]:2222\n";
        fs::write(&path, legacy).unwrap();
        let before = load_at(&dir.0).unwrap();
        assert_eq!(before[0], demo("旧主机"));
        assert!(before[1].group.is_none() && before[1].sftp);
        assert_eq!(before[1].destination, "admin@[::1]:2222");
        assert!(update(&dir.0, Change::Add(demo("旧主机"))).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
        let grouped = Profile {
            group: Some("实验室/RK3566/开发板".into()),
            ..demo("串口机")
        };
        let list = update(&dir.0, Change::Add(grouped.clone())).unwrap();
        assert_eq!(list[..2], before);
        assert_eq!(list[2], grouped);
        assert_eq!(load_at(&dir.0).unwrap(), list);
        let v2 = fs::read_to_string(path).unwrap();
        assert!(v2.starts_with("ForgeTerm/2\t3\n"));
        assert!(v2.lines().skip(1).all(|s| s.split('\t').count() == 4));
        update(&dir.0, Change::Remove("旧主机")).unwrap();
        assert_eq!(load_at(&dir.0).unwrap(), [before[1].clone(), grouped]);
    }

    #[test]
    fn regroup_moves_only_the_requested_row_upgrades_legacy_and_accepts_ungrouped() {
        let tmp = TestDir::new();
        let path = tmp.0.join(FILE);
        let legacy = "ForgeTerm/1\t2\nssh\t主机\tuser@node:2222\nsftp\t传输\tadmin@[::1]:2222\n";
        fs::write(&path, legacy).unwrap();
        let original = load_at(&tmp.0).unwrap();
        let file = &original[1];
        update(&tmp.0, Change::Regroup(file, None)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
        for group in ["", "A/B/../D", "-oProxyCommand=foo", "A\tB", "a/b/c/d"] {
            assert!(update(&tmp.0, Change::Regroup(file, Some(group))).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
        }
        let group = "实验室/RK3566/开发板";
        let moved = update(&tmp.0, Change::Regroup(file, Some(group))).unwrap();
        assert_eq!(moved[0], original[0]);
        assert_eq!(
            moved[1],
            Profile {
                group: Some(group.into()),
                ..file.clone()
            }
        );
        assert_eq!(load_at(&tmp.0).unwrap(), moved);
        assert_eq!(
            update(&tmp.0, Change::Regroup(&moved[1], None)).unwrap(),
            original
        );
        assert_eq!(load_at(&tmp.0).unwrap(), original);
    }

    #[test]
    fn regroup_rechecks_identity_and_preserves_unrelated_concurrent_edits() {
        let tmp = TestDir::new();
        let a = demo("ssh");
        let b = demo("other");
        update(&tmp.0, Change::Add(a.clone())).unwrap();
        update(&tmp.0, Change::Add(b.clone())).unwrap();
        let change = || Change::Regroup(&a, Some("开发板"));
        let lock = open_file(&tmp.0.join(LOCK), false).unwrap();
        lock.try_lock().unwrap();
        assert!(update(&tmp.0, change()).is_err());
        drop(lock);
        let moved = update(&tmp.0, change()).unwrap();
        assert_eq!(moved[1], b);
        assert!(update(&tmp.0, change()).is_err());
        update(&tmp.0, Change::Remove(&a.name)).unwrap();
        assert!(update(&tmp.0, change()).is_err());
        let replacement = Profile {
            destination: "other@node".into(),
            ..a.clone()
        };
        update(&tmp.0, Change::Add(replacement.clone())).unwrap();
        assert!(update(&tmp.0, change()).is_err());
        assert_eq!(load_at(&tmp.0).unwrap(), [b, replacement]);
    }

    #[test]
    fn group_rejects_traversal_options_and_hidden_segments() {
        let dir = TestDir::new();
        for group in [
            "",
            "/",
            "开发板/",
            "/开发板",
            "A//B",
            "A/../B",
            "A/./B",
            "A/ B",
            "A /B",
            "A/\t",
            "A\nB",
            "A\u{202e}B",
            "A\0B",
            "a/b/c/d",
            "A\\B",
            "-oProxyCommand=foo",
            &"字".repeat(33),
            &format!("{0}/{0}/{0}", "字".repeat(32)),
        ] {
            let profile = Profile {
                group: Some(group.into()),
                ..demo("group-test")
            };
            assert!(update(&dir.0, Change::Add(profile)).is_err(), "{group:?}");
        }
        assert!(!dir.0.join(FILE).exists());
        for group in ["编译服务器", "RK3566/开发板", "A/B/树莓派 5"] {
            assert!(validate_group(group).is_ok());
        }
    }

    #[test]
    fn malformed_file_is_preserved() {
        let tmp = TestDir::new();
        let path = tmp.0.join(FILE);
        for data in [
            "",
            "invalid",
            "ForgeTerm/1\t2\nssh\tA\thost\n",
            "ForgeTerm/1\t1\nssh\tA\thost\textra\n",
            "ForgeTerm/1\t2\nssh\tA\thost\nsftp\ta\thost\n",
            "ForgeTerm/1\t1\nssh\tA\tuser:pw@host\n",
            "ForgeTerm/2\t1\nssh\tA\thost\n",
            "ForgeTerm/2\t1\nssh\tA\thost\tB\tfoo\n",
            "ForgeTerm/2\t1\nssh\tA\thost\tB//C\n",
            "ForgeTerm/2\t1\nsftp\tA\tuser:pw@host\tB\n",
            "ForgeTerm/3\t1\nssh\tA\thost\tB\n",
        ] {
            fs::write(&path, data).unwrap();
            assert!(load_at(&tmp.0).is_err());
            assert!(update(&tmp.0, Change::Add(demo("another"))).is_err());
            assert!(update(&tmp.0, Change::Remove("A")).is_err());
            assert!(update(&tmp.0, Change::Regroup(&demo("A"), Some("新组"))).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), data);
        }
    }

    #[test]
    fn concurrent_lock_and_out_of_band_edit_prevent_overwrite() {
        let tmp = TestDir::new();
        let lock = open_file(&tmp.0.join(LOCK), true).unwrap();
        lock.try_lock().unwrap();
        assert!(update(&tmp.0, Change::Add(demo("first"))).is_err());
        drop(lock);
        update(&tmp.0, Change::Add(demo("second"))).unwrap();
        let stale = fs::read(tmp.0.join(FILE)).unwrap();
        update(&tmp.0, Change::Add(demo("third"))).unwrap();
        assert!(commit(&tmp.0, Some(&stale), &[]).is_err());
        assert_eq!(load_at(&tmp.0).unwrap(), [demo("second"), demo("third")]);
    }
}
