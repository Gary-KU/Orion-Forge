//! ForgeTerm-only destinations and bounded presets. No password, key or
//! arbitrary SSH option fields. The lock file remains stable across replacements.
mod settings;
pub use settings::{SshSettings, validate_description};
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
const WITH_SETTINGS: &str = "ForgeTerm/3";
const MAX_SIZE: u64 = 512 * 1024;
const MAX_COUNT: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub destination: String,
    pub sftp: bool,
    /// A display hierarchy, never a local path or an argument to OpenSSH.
    pub group: Option<String>,
    pub settings: SshSettings,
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
    profile.settings.validate()?;
    if profile.sftp && !profile.settings.default_connection() {
        return Err("SFTP 收藏不支持 SSH 终端参数".into());
    }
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

fn preset_number(s: &str) -> Option<u8> {
    if !matches!(s.len(), 1 | 2)
        || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() == 2 && s.starts_with('0'))
    {
        return None;
    }
    s.parse().ok()
}

fn parse(raw: &[u8]) -> Result<Vec<Profile>, String> {
    let invalid = "收藏文件不完整或格式错误，已保留原文件";
    let text = std::str::from_utf8(raw).map_err(|_| invalid)?;
    let mut lines = text.strip_suffix('\n').ok_or(invalid)?.split('\n');
    let (version, raw_count) = lines
        .next()
        .and_then(|line| line.split_once('\t'))
        .ok_or(invalid)?;
    let count = raw_count.parse::<usize>().map_err(|_| invalid)?;
    if !matches!(version, WITH_SETTINGS | MAGIC | LEGACY)
        || count > MAX_COUNT
        || version == WITH_SETTINGS && raw_count != count.to_string()
    {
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
            settings: if version == WITH_SETTINGS {
                SshSettings {
                    description: fields.next().ok_or(invalid)?.to_owned(),
                    terminal: fields.next().ok_or(invalid)?.to_owned(),
                    timeout: fields.next().and_then(preset_number).ok_or(invalid)?,
                    keepalive: fields.next().and_then(preset_number).ok_or(invalid)?,
                }
            } else {
                SshSettings::default()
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
    // Keep the v2 layout until a preset needs v3. An existing v3 file stays
    // v3 even if the last customized row is removed. Reads never migrate data.
    let extended = before.is_some_and(|raw| raw.starts_with(WITH_SETTINGS.as_bytes()))
        || profiles
            .iter()
            .any(|p| !p.settings.description.is_empty() || !p.settings.default_connection());
    let version = if extended { WITH_SETTINGS } else { MAGIC };
    let mut text = format!("{version}\t{}\n", profiles.len());
    for profile in profiles {
        let scheme = if profile.sftp { "sftp" } else { "ssh" };
        text.push_str(&format!(
            "{scheme}\t{}\t{}\t{}",
            profile.name,
            profile.destination,
            profile.group.as_deref().unwrap_or_default()
        ));
        if extended {
            let settings = &profile.settings;
            text.push_str(&format!(
                "\t{}\t{}\t{}\t{}",
                settings.description, settings.terminal, settings.timeout, settings.keepalive
            ));
        }
        text.push('\n');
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
    Replace(&'a Profile, Profile),
    Remove(&'a str),
    Regroup(&'a Profile, Option<&'a str>),
}

fn update(dir: &Path, change: Change<'_>) -> Result<Vec<Profile>, String> {
    let key = match &change {
        Change::Add(profile) => {
            validate(profile)?;
            profile.name.to_lowercase()
        }
        Change::Replace(expected, updated) => {
            validate_name(&expected.name)?;
            validate(updated)?;
            expected.name.to_lowercase()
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
        Change::Replace(expected, updated) => {
            let index = index.ok_or("收藏不存在，请重新加载")?;
            if &profiles[index] != expected {
                return Err("收藏会话已更改，请重新加载后再编辑".into());
            }
            if expected == &updated {
                return Ok(profiles);
            }
            let new_key = updated.name.to_lowercase();
            if new_key != key && profiles.iter().any(|p| p.name.to_lowercase() == new_key) {
                return Err("已存在同名收藏".into());
            }
            profiles[index] = updated;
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

/// Replace a snapshot only when the complete old row still matches under lock.
pub fn replace(expected: &Profile, updated: Profile) -> Result<Vec<Profile>, String> {
    update(&directory()?, Change::Replace(expected, updated))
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
            settings: SshSettings::default(),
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
            settings: SshSettings::default(),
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
    fn presets_upgrade_only_on_customization_and_never_downgrade_v3() {
        let dir = TestDir::new();
        let path = dir.0.join(FILE);
        let default = demo("build");
        let sftp = Profile {
            sftp: true,
            ..demo("files")
        };
        update(&dir.0, Change::Add(default.clone())).unwrap();
        update(&dir.0, Change::Add(sftp.clone())).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "ForgeTerm/2\t2\nssh\tbuild\talice@dev:2222\t\nsftp\tfiles\talice@dev:2222\t\n"
        );
        let custom = Profile {
            settings: SshSettings {
                description: "内核构建 · 第 1 台".into(),
                terminal: "vt100".into(),
                timeout: 30,
                keepalive: 0,
            },
            group: Some("研发/编译".into()),
            ..default.clone()
        };
        let expected = update(&dir.0, Change::Replace(&default, custom.clone())).unwrap();
        assert_eq!(expected, [custom.clone(), sftp.clone()]);
        assert_eq!(load_at(&dir.0).unwrap(), expected);
        let v3 = fs::read_to_string(&path).unwrap();
        assert!(v3.starts_with("ForgeTerm/3\t2\n"));
        assert!(v3.lines().skip(1).all(|row| row.split('\t').count() == 8));
        assert!(v3.contains("\t内核构建 · 第 1 台\tvt100\t30\t0\n"));
        assert!(v3.ends_with("sftp\tfiles\talice@dev:2222\t\t\txterm-256color\t10\t15\n"));
        let moved = update(&dir.0, Change::Regroup(&custom, None)).unwrap();
        assert_eq!(moved[0].settings, custom.settings);
        update(&dir.0, Change::Replace(&moved[0], default.clone())).unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with("ForgeTerm/3\t2\n")
        );
        update(&dir.0, Change::Remove(&default.name)).unwrap();
        update(&dir.0, Change::Remove(&sftp.name)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "ForgeTerm/3\t0\n");
    }

    #[test]
    fn replace_checks_the_snapshot_and_preserves_unrelated_rows_under_lock() {
        let dir = TestDir::new();
        let path = dir.0.join(FILE);
        let old = demo("Dev");
        let other = demo("Other");
        let legacy = "ForgeTerm/1\t1\nssh\tDev\talice@dev:2222\n";
        fs::write(&path, legacy).unwrap();
        update(&dir.0, Change::Replace(&old, old.clone())).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
        update(&dir.0, Change::Add(other.clone())).unwrap();
        let before = fs::read(&path).unwrap();
        let lock = open_file(&dir.0.join(LOCK), false).unwrap();
        lock.try_lock().unwrap();
        assert!(update(&dir.0, Change::Replace(&old, demo("renamed"))).is_err());
        drop(lock);
        assert!(update(&dir.0, Change::Replace(&old, demo("OTHER"))).is_err());
        let mut invalid = old.clone();
        invalid.settings.timeout = 12;
        assert!(update(&dir.0, Change::Replace(&old, invalid)).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        let mut updated = old.clone();
        updated.settings.description = "机架 A".into();
        update(&dir.0, Change::Replace(&old, updated.clone())).unwrap();
        assert!(update(&dir.0, Change::Replace(&old, demo("stale"))).is_err());
        assert!(update(&dir.0, Change::Regroup(&old, Some("stale"))).is_err());
        let renamed = Profile {
            name: "dev".into(),
            destination: "alice@[::1]:2222".into(),
            ..updated.clone()
        };
        update(&dir.0, Change::Replace(&updated, renamed.clone())).unwrap();
        assert_eq!(load_at(&dir.0).unwrap(), [renamed, other]);
    }

    #[test]
    fn rejected_settings_leave_no_credentials_or_partial_files() {
        let dir = TestDir::new();
        let path = dir.0.join(FILE);
        for text in ["", "RK3566 / A · 1.5M", &"字".repeat(128), &"a".repeat(128)] {
            assert!(validate_description(text).is_ok());
        }
        for text in [
            "control\t",
            "line\n",
            "nul\0",
            "\u{061c}",
            "\u{200f}",
            "\u{202e}",
            "\u{2067}",
            "密码：示例",
            "authorization: Bearer example",
            "pAssWord: example",
            "PRIVATE KEY",
            "ssh -i /path",
            "~/.ssh/id_ed25519",
            "node.PEM",
            "user:pw@host",
            "IdentityFile /tmp/x",
            "-oProxyCommand=anything",
            "node -F /tmp/config",
            "StrictHostKeyChecking no",
            "ProxyJump jump",
            &"字".repeat(129),
        ] {
            let mut item = demo("node");
            item.settings.description = text.into();
            assert!(validate_description(text).is_err());
            assert!(item.settings.command("host").is_err());
            assert!(update(&dir.0, Change::Add(item)).is_err());
        }
        assert!(!path.exists() && !dir.0.join(LOCK).exists());
    }

    #[test]
    fn preset_commands_can_change_only_two_existing_options() {
        for target in ["host", "alice@dev:2222", "alice@[::1]:22"] {
            let baseline = super::super::ssh(target).unwrap();
            assert_eq!(SshSettings::default().command(target).unwrap(), baseline);
            for (timeout, keepalive, terminal) in [
                (5, 0, "xterm"),
                (30, 30, "vt100"),
                (60, 60, "xterm-256color"),
            ] {
                let settings = SshSettings {
                    description: "display only".into(),
                    terminal: terminal.into(),
                    timeout,
                    keepalive,
                };
                let command = settings.command(target).unwrap();
                let mut expected = baseline.clone();
                for arg in &mut expected.args {
                    match arg.as_str() {
                        "ConnectTimeout=10" => *arg = format!("ConnectTimeout={timeout}"),
                        "ServerAliveInterval=15" => {
                            *arg = format!("ServerAliveInterval={keepalive}")
                        }
                        _ => {}
                    }
                }
                assert_eq!(command, expected);
            }
        }
        assert!(
            SshSettings::default()
                .command("-oStrictHostKeyChecking=no")
                .is_err()
        );
        for invalid in [
            SshSettings {
                terminal: "xterm -oX".into(),
                ..Default::default()
            },
            SshSettings {
                timeout: 0,
                ..Default::default()
            },
            SshSettings {
                keepalive: 1,
                ..Default::default()
            },
        ] {
            assert!(invalid.command("host").is_err());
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
            "ForgeTerm/3\t1\nssh\tA\thost\tB\ttext\txterm\t10\t15\textra\n",
            "ForgeTerm/3\t1\nssh\tA\thost\tB\ttext\txterm\t10\n",
            "ForgeTerm/3\t1\nssh\tA\thost\tB\ttext\tunknown\t10\t15\n",
            "ForgeTerm/3\t1\nssh\tA\thost\tB\ttext\txterm\t05\t15\n",
            "ForgeTerm/3\t1\nssh\tA\thost\tB\ttext\txterm\t10\t+0\n",
            "ForgeTerm/3\t1\nssh\tA\thost\tB\ttext\txterm\t10\t10\n",
            "ForgeTerm/3\t1\nssh\tA\thost\tB\tpwd=example\txterm\t10\t15\n",
            "ForgeTerm/3\t1\nsftp\tA\thost\tB\ttext\tvt100\t10\t15\n",
            "ForgeTerm/3\t+1\nssh\tA\thost\tB\ttext\txterm\t10\t15\n",
            "ForgeTerm/4\t1\nssh\tA\thost\tB\ttext\txterm\t10\t15\n",
        ] {
            fs::write(&path, data).unwrap();
            assert!(load_at(&tmp.0).is_err());
            assert!(update(&tmp.0, Change::Add(demo("another"))).is_err());
            assert!(update(&tmp.0, Change::Remove("A")).is_err());
            assert!(update(&tmp.0, Change::Replace(&demo("A"), demo("new"))).is_err());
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
