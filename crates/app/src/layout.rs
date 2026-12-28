//! Explicit workspace bookmarks. No session handles, commands or buffer contents.
//! This module performs filesystem I/O and belongs on a background worker.
use std::{
    collections::HashSet,
    env,
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const NAME: &str = "workspace.layout";
const SHELL: &str = "startup-v1";
const WINDOW: &str = "window-v1";
const WINDOW_MAGIC: &str = "ForgeTerm/Window/1";
const WINDOW_LIMIT: usize = 128;
const LOCK: &str = "workspace.lock";
use crate::tiles::Tree;
const MAGIC: &str = "ForgeTerm/Layout/2";
const LIMIT: usize = 512 * 1024;
const MAX_FILES: usize = 64;
const MAX_COORD: usize = 16 * 1024 * 1024;
const INVALID: &str = "工作区布局损坏或版本不兼容，已保留原文件";
const UNSAFE: &str = "只支持本机普通绝对路径，不能包含特殊设备、链接或路径穿越";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub cwd: PathBuf,
    pub files: Vec<Location>,
    pub active: usize,
    pub split: Option<Tree>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub row: usize,
    pub col: usize,
}

pub(super) fn config_directory() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("FORGETERM_CONFIG_DIR") {
        return Ok(path.into());
    }
    #[cfg(windows)]
    let path = env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join("AppData/Roaming")))
        .map(|p| p.join("ForgeTerm"));
    #[cfg(target_os = "macos")]
    let path = env::home_dir().map(|p| p.join("Library/Application Support/ForgeTerm"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let path = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .map(|p| p.join("forgeterm"));
    path.ok_or_else(|| "找不到 ForgeTerm 配置目录".into())
}

#[cfg(windows)]
fn bad_component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    name.ends_with([' ', '.'])
        || name.contains([':', '*', '?', '"', '<', '>', '|'])
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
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

// The Windows file picker and canonicalize can supply a verbatim drive path.
// Normalize that one prefix in memory. Never accept a device prefix from disk.
pub(super) fn ordinary(path: &Path) -> Result<&str, String> {
    let raw = path.to_str().ok_or(UNSAFE)?;
    #[cfg(windows)]
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if raw.len() > 4096
        || raw.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || !Path::new(raw).is_absolute()
    {
        return Err(UNSAFE.into());
    }
    #[cfg(windows)]
    {
        let bytes = raw.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || !matches!(bytes[2], b'\\' | b'/')
            || raw[3..].split(['\\', '/']).any(bad_component)
        {
            return Err(UNSAFE.into());
        }
    }
    #[cfg(not(windows))]
    if raw.starts_with("//") || raw.split('/').any(|s| matches!(s, "." | "..")) {
        return Err(UNSAFE.into());
    }
    Ok(raw)
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(UNSAFE.into());
        }
    }
    if meta.is_symlink() {
        return Err(UNSAFE.into());
    }
    Ok(Some(meta))
}

// Walk from the drive root down. Checking only the leaf follows parent junctions.
pub(super) fn inspect(path: &Path, file: bool, missing_ok: bool) -> Result<(), String> {
    let path = Path::new(ordinary(path)?);
    let ancestors: Vec<_> = path.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        let Some(meta) = metadata(ancestor)? else {
            if missing_ok {
                return Ok(());
            }
            return Err("工作区路径不存在".into());
        };
        let correct_type = if file && ancestor == path {
            meta.is_file()
        } else {
            meta.is_dir()
        };
        if !correct_type {
            return Err(UNSAFE.into());
        }
    }
    Ok(())
}

/// Recheck each saved path immediately before opening. A missing file may be skipped.
pub fn check_existing(path: &Path) -> Result<(), String> {
    inspect(path, true, false)
}

pub fn check_directory(path: &Path) -> Result<(), String> {
    inspect(path, false, false)
}

pub(super) fn check_config_path(dir: &Path) -> Result<(), String> {
    ordinary(dir)?;
    if dir.parent().is_none()
        || dir.components().any(|p| {
            matches!(
                p.as_os_str()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .as_str(),
                "windterm" | "windtermrebuild" | "windterm-qt" | "preview-profile"
            )
        })
    {
        return Err("请使用独立的 ForgeTerm 配置目录".into());
    }
    Ok(())
}

pub(super) fn lock(dir: &Path, create: bool) -> Result<File, String> {
    check_config_path(dir)?;
    if create {
        inspect(dir, false, true)?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    check_directory(dir)?;
    let path = dir.join(LOCK);
    if metadata(&path)?.is_some_and(|m| !m.is_file()) {
        return Err(UNSAFE.into());
    }
    let guard = open_private(&path, false).map_err(|e| e.to_string())?;
    for attempt in 0..=12 {
        match guard.try_lock() {
            Ok(()) => return Ok(guard),
            Err(fs::TryLockError::WouldBlock) if attempt < 12 => {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(_) => return Err("其他进程正在读写布局，请稍后重试".into()),
        }
    }
    Err("其他进程正在读写布局，请稍后重试".into())
}

pub(super) fn open_private(path: &Path, exclusive: bool) -> io::Result<File> {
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
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Keep a locked file from being unlinked or replaced by another process.
        opts.share_mode(3).custom_flags(0x0020_0000);
    }
    opts.open(path)
}

/// Match layout records and existing tabs by the same ordinary disk path.
pub fn local_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    if let Ok(p) = ordinary(path) {
        return PathBuf::from(p.replace('/', "\\").to_lowercase());
    }
    path.to_owned()
}

fn validate(layout: &Layout) -> Result<(), String> {
    let count = layout.files.len();
    if count > MAX_FILES {
        return Err("最多保存 64 个本地文件".into());
    }
    if layout.active >= count.max(1)
        || layout.split.as_ref().is_some_and(|t| {
            !t.valid(layout.active, count) || Tree::decode(&t.encode()).as_ref() != Some(t)
        })
    {
        return Err(INVALID.into());
    }
    ordinary(&layout.cwd)?;
    let mut seen = HashSet::new();
    for loc in &layout.files {
        let path = ordinary(&loc.path)?;
        #[cfg(windows)]
        let path = PathBuf::from(path.replace('/', "\\").to_lowercase());
        if loc.path.file_name().is_none()
            || loc.row > MAX_COORD
            || loc.col > MAX_COORD
            || !seen.insert(path)
        {
            return Err("布局含重复文件、无效路径或超出范围的光标".into());
        }
    }
    Ok(())
}

// CRC-32 detects accidental corruption, not malicious changes. Always validate paths.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn encode(layout: &Layout) -> Result<Vec<u8>, String> {
    validate(layout)?;
    let split = layout
        .split
        .as_ref()
        .map_or_else(|| "-".into(), Tree::encode);
    let mut body = format!(
        "{}\t{}\t{split}\n{}\n",
        layout.files.len(),
        layout.active,
        ordinary(&layout.cwd)?
    );
    for loc in &layout.files {
        body.push_str(&format!(
            "{}\t{}\t{}\n",
            loc.row,
            loc.col,
            ordinary(&loc.path)?
        ));
    }
    let bytes = format!("{MAGIC}\t{:08x}\n{body}", crc32(body.as_bytes())).into_bytes();
    if bytes.len() > LIMIT {
        return Err(INVALID.into());
    }
    Ok(bytes)
}

fn number(input: &str) -> Result<usize, String> {
    if input.len() > 1 && input.starts_with('0') || !input.bytes().all(|c| c.is_ascii_digit()) {
        return Err(INVALID.into());
    }
    input.parse().map_err(|_| INVALID.into())
}

fn fields(line: Option<&str>) -> Result<(&str, &str, &str), String> {
    let (a, tail) = line.and_then(|s| s.split_once('\t')).ok_or(INVALID)?;
    let (b, c) = tail.split_once('\t').ok_or(INVALID)?;
    Ok((a, b, c))
}

fn stored_path(value: &str) -> Result<PathBuf, String> {
    let path = Path::new(value);
    if ordinary(path)? != value {
        return Err(INVALID.into());
    }
    Ok(path.into())
}

fn decode(bytes: &[u8]) -> Result<Layout, String> {
    if bytes.len() > LIMIT {
        return Err(INVALID.into());
    }
    let (header, body) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.split_once('\n'))
        .ok_or(INVALID)?;
    let legacy = header == format!("ForgeTerm/Layout/1\t{:08x}", crc32(body.as_bytes()));
    if !legacy && header != format!("{MAGIC}\t{:08x}", crc32(body.as_bytes())) {
        return Err(INVALID.into());
    }
    let mut lines = body.strip_suffix('\n').ok_or(INVALID)?.split('\n');
    let (count, active, split) = fields(lines.next())?;
    let count = number(count)?;
    if count > MAX_FILES {
        return Err(INVALID.into());
    }
    let mut layout = Layout {
        active: number(active)?,
        split: if split == "-" {
            None
        } else {
            Some(if legacy {
                Tree::pair(number(active)?, number(split)?, false, 50)
            } else {
                Tree::decode(split).ok_or(INVALID)?
            })
        },
        cwd: stored_path(lines.next().ok_or(INVALID)?)?,
        files: Vec::with_capacity(count),
    };
    for _ in 0..count {
        let (row, col, path) = fields(lines.next())?;
        layout.files.push(Location {
            path: stored_path(path)?,
            row: number(row)?,
            col: number(col)?,
        });
    }
    if lines.next().is_some() {
        return Err(INVALID.into());
    }
    validate(&layout)?;
    Ok(layout)
}

pub(super) fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    read_limited(path, LIMIT)
}

pub(super) fn read_limited(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let Some(meta) = metadata(path)? else {
        return Ok(None);
    };
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(INVALID.into());
    }
    let mut buf = Vec::new();
    let file = File::open(path).map_err(|e| e.to_string())?;
    file.take(limit as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > limit {
        return Err(INVALID.into());
    }
    Ok(Some(buf))
}

pub(super) fn commit(
    dir: &Path,
    name: &str,
    before: Option<&[u8]>,
    bytes: &[u8],
) -> Result<(), String> {
    commit_limited(dir, name, before, bytes, LIMIT)
}

pub(super) fn commit_limited(
    dir: &Path,
    name: &str,
    before: Option<&[u8]>,
    bytes: &[u8],
    limit: usize,
) -> Result<(), String> {
    if bytes.len() > limit {
        return Err(INVALID.into());
    }
    let path = dir.join(name);
    let nonce = RandomState::new().hash_one(std::process::id());
    let temp = dir.join(format!(".workspace-{nonce:016x}.tmp"));
    let mut output = open_private(&temp, true).map_err(|e| e.to_string())?;
    let result = (|| {
        output
            .write_all(bytes)
            .and_then(|_| output.sync_all())
            .map_err(|e| e.to_string())?;
        drop(output);
        if read_limited(&path, limit)?.as_deref() != before {
            return Err("配置已被其他程序更改，请重试".into());
        }
        #[cfg(windows)]
        {
            let mut last = None;
            for attempt in 0..5 {
                match fs::rename(&temp, &path) {
                    Ok(()) => return Ok(()),
                    Err(e)
                        if attempt < 4
                            && (e.kind() == io::ErrorKind::PermissionDenied
                                || matches!(e.raw_os_error(), Some(5 | 32))) =>
                    {
                        last = Some(e);
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            Err(last
                .map(|e| e.to_string())
                .unwrap_or_else(|| "写入配置失败".into()))
        }
        #[cfg(not(windows))]
        fs::rename(&temp, &path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn save_at(dir: &Path, layout: &Layout) -> Result<(), String> {
    save_named(dir, NAME, layout)
}
fn save_named(dir: &Path, name: &str, layout: &Layout) -> Result<(), String> {
    let bytes = encode(layout)?;
    check_directory(&layout.cwd)?;
    for loc in &layout.files {
        check_existing(&loc.path)?;
    }
    let _guard = lock(dir, true)?;
    let before = read_bytes(&dir.join(name))?;
    if let Some(data) = &before {
        decode(data)?;
    }
    commit(dir, name, before.as_deref(), &bytes)
}

const RESUME: &str = "resume.layout";
pub(crate) fn save_resume(layout: &Layout) -> Result<(), String> {
    save_named(&config_directory()?, RESUME, layout)
}
pub(crate) fn load_resume() -> Result<Option<Layout>, String> {
    let dir = config_directory()?;
    if !dir.exists() {
        return Ok(None);
    }
    let _guard = lock(&dir, false)?;
    read_bytes(&dir.join(RESUME))?
        .as_deref()
        .map(decode)
        .transpose()
}
fn load_at(dir: &Path) -> Result<Layout, String> {
    let _guard = lock(dir, false)?;
    let bytes = read_bytes(&dir.join(NAME))?.ok_or("尚未保存工作区布局")?;
    decode(&bytes)
}

/// Called only on an explicit save. No implicit persistence or terminal state.
pub fn save(layout: &Layout) -> Result<(), String> {
    save_at(&config_directory()?, layout)
}

/// Return the validated snapshot without touching the paths it contains.
/// Before restoring, call check_directory and check_existing on the selected entries.
pub fn load() -> Result<Layout, String> {
    load_at(&config_directory()?)
}

// A startup choice is never an executable path or command line. Reading it must
// not create a directory or a lock, even when the user closes the wizard.
fn read_shell(dir: &Path) -> Result<Option<bool>, String> {
    let path = dir.join(SHELL);
    inspect(&path, true, true)?;
    match read_bytes(&path)?.as_deref() {
        None => Ok(None),
        Some(b"system") => Ok(Some(false)),
        Some(b"powershell") => Ok(Some(true)),
        _ => Err("启动配置无效，已保留原文件".into()),
    }
}

pub fn preferred_powershell() -> Option<bool> {
    read_shell(&config_directory().ok()?).ok().flatten()
}

fn save_shell_at(dir: &Path, powershell: bool) -> Result<(), String> {
    let _guard = lock(dir, true)?;
    let encode = |ps: bool| -> &'static [u8] { if ps { b"powershell" } else { b"system" } };
    let before = read_shell(dir)?;
    if before == Some(powershell) {
        return Ok(());
    }
    commit(dir, SHELL, before.map(encode), encode(powershell))
}

pub fn save_shell(powershell: bool) -> Result<(), String> {
    save_shell_at(&config_directory()?, powershell)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SavedWindow {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl SavedWindow {
    fn valid(self) -> bool {
        (660..=16384).contains(&self.width)
            && (420..=16384).contains(&self.height)
            && (-32768..=32768).contains(&self.x)
            && (-32768..=32768).contains(&self.y)
    }

    fn encode(self) -> Result<Vec<u8>, String> {
        if !self.valid() {
            return Err("窗口位置或尺寸超出范围".into());
        }
        let bytes = format!(
            "{WINDOW_MAGIC}\n{}\t{}\t{}\t{}\t{}\n",
            self.x,
            self.y,
            self.width,
            self.height,
            u8::from(self.maximized),
        )
        .into_bytes();
        if bytes.len() > WINDOW_LIMIT {
            return Err(INVALID.into());
        }
        Ok(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > WINDOW_LIMIT {
            return Err(INVALID.into());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        let (header, body) = text.split_once('\n').ok_or(INVALID)?;
        if header != WINDOW_MAGIC {
            return Err(INVALID.into());
        }
        let line = body.strip_suffix('\n').ok_or(INVALID)?;
        if line.contains('\n') {
            return Err(INVALID.into());
        }
        let mut parts = line.split('\t');
        let x: i32 = parts.next().ok_or(INVALID)?.parse().map_err(|_| INVALID)?;
        let y: i32 = parts.next().ok_or(INVALID)?.parse().map_err(|_| INVALID)?;
        let width: u32 = parts.next().ok_or(INVALID)?.parse().map_err(|_| INVALID)?;
        let height: u32 = parts.next().ok_or(INVALID)?.parse().map_err(|_| INVALID)?;
        let maximized = match parts.next().ok_or(INVALID)? {
            "0" => false,
            "1" => true,
            _ => return Err(INVALID.into()),
        };
        if parts.next().is_some() {
            return Err(INVALID.into());
        }
        let saved = Self {
            x,
            y,
            width,
            height,
            maximized,
        };
        if !saved.valid() || saved.encode()?.as_slice() != bytes {
            return Err(INVALID.into());
        }
        Ok(saved)
    }
}

fn read_window_bounds_at(dir: &Path) -> Result<Option<SavedWindow>, String> {
    let path = dir.join(WINDOW);
    inspect(&path, true, true)?;
    read_limited(&path, WINDOW_LIMIT)?
        .as_deref()
        .map(SavedWindow::decode)
        .transpose()
}

pub(crate) fn read_window_bounds() -> Option<SavedWindow> {
    read_window_bounds_at(&config_directory().ok()?)
        .ok()
        .flatten()
}

fn save_window_bounds_at(dir: &Path, w: SavedWindow) -> Result<(), String> {
    let bytes = w.encode()?;
    let _guard = lock(dir, true)?;
    let before = read_limited(&dir.join(WINDOW), WINDOW_LIMIT)?;
    if before.as_deref() == Some(bytes.as_slice()) {
        return Ok(());
    }
    commit_limited(dir, WINDOW, before.as_deref(), &bytes, WINDOW_LIMIT)
}

pub(crate) fn save_window_bounds(w: SavedWindow) -> Result<(), String> {
    save_window_bounds_at(&config_directory()?, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        dir: PathBuf,
        layout: Layout,
    }
    impl Fixture {
        fn new() -> Self {
            let base = env::temp_dir();
            #[cfg(target_os = "macos")]
            let base = base.canonicalize().unwrap();
            let dir = base.join(format!(
                "ft-layout-{}-{:016x}",
                std::process::id(),
                RandomState::new().hash_one(0)
            ));
            fs::create_dir(&dir).unwrap();
            let files = ["测试 A.txt", "style.css"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    let path = dir.join(name);
                    fs::write(&path, b"forbidden-content").unwrap();
                    Location {
                        path,
                        row: i,
                        col: i + 3,
                    }
                })
                .collect();
            let layout = Layout {
                cwd: dir.clone(),
                files,
                active: 1,
                split: Some(Tree::pair(1, 0, false, 50)),
            };
            Self { dir, layout }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in [NAME, LOCK, SHELL, WINDOW, "测试 A.txt", "style.css"] {
                let _ = fs::remove_file(self.dir.join(name));
            }
            fs::remove_dir(&self.dir).unwrap();
        }
    }

    #[test]
    fn window_bounds_round_trip_and_validate_limits() {
        let f = Fixture::new();
        assert_eq!(read_window_bounds_at(&f.dir).unwrap(), None);
        for saved in [
            SavedWindow {
                x: -1920,
                y: 48,
                width: 1440,
                height: 900,
                maximized: false,
            },
            SavedWindow {
                x: 0,
                y: 0,
                width: 660,
                height: 420,
                maximized: true,
            },
            SavedWindow {
                x: 32768,
                y: -32768,
                width: 16384,
                height: 16384,
                maximized: false,
            },
        ] {
            save_window_bounds_at(&f.dir, saved).unwrap();
            assert_eq!(read_window_bounds_at(&f.dir).unwrap(), Some(saved));
        }
        for invalid in [
            SavedWindow {
                x: 0,
                y: 0,
                width: 659,
                height: 420,
                maximized: false,
            },
            SavedWindow {
                x: 0,
                y: 0,
                width: 16385,
                height: 420,
                maximized: false,
            },
            SavedWindow {
                x: 0,
                y: 0,
                width: 660,
                height: 419,
                maximized: false,
            },
            SavedWindow {
                x: 0,
                y: 0,
                width: 660,
                height: 16385,
                maximized: false,
            },
            SavedWindow {
                x: 32769,
                y: 0,
                width: 800,
                height: 600,
                maximized: false,
            },
            SavedWindow {
                x: 0,
                y: -32769,
                width: 800,
                height: 600,
                maximized: false,
            },
            SavedWindow {
                x: i32::MIN,
                y: 0,
                width: 800,
                height: 600,
                maximized: false,
            },
        ] {
            assert!(save_window_bounds_at(&f.dir, invalid).is_err());
        }
        let path = f.dir.join(WINDOW);
        for bad in [
            b"ForgeTerm/Window/2\n0\t0\t800\t600\t0\n".as_slice(),
            b"ForgeTerm/Window/1\n0\t0\t800\t600\t2\n",
            b"ForgeTerm/Window/1\n0\t0\t659\t600\t0\n",
            b"ForgeTerm/Window/1\n+0\t0\t800\t600\t0\n",
            &[b' '; WINDOW_LIMIT + 1],
        ] {
            fs::write(&path, bad).unwrap();
            assert!(read_window_bounds_at(&f.dir).is_err());
        }
    }

    #[test]
    fn welcome_choice_is_independent_of_layout() {
        let f = Fixture::new();
        assert_eq!(read_shell(&f.dir).unwrap(), None);
        assert!(!f.dir.join(LOCK).exists());
        save_at(&f.dir, &f.layout).unwrap();
        for ps in [false, true, true, false] {
            save_shell_at(&f.dir, ps).unwrap();
            assert_eq!(read_shell(&f.dir).unwrap(), Some(ps));
            assert_eq!(load_at(&f.dir).unwrap(), f.layout);
        }
    }

    #[test]
    fn unknown_shell_config_is_never_run_or_replaced() {
        let f = Fixture::new();
        let path = f.dir.join(SHELL);
        fs::write(&path, b"custom --command").unwrap();
        assert!(read_shell(&f.dir).is_err());
        assert!(save_shell_at(&f.dir, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"custom --command");
    }

    #[test]
    fn round_trip_allows_missing_files_on_restore_only() {
        let f = Fixture::new();
        save_at(&f.dir, &f.layout).unwrap();
        let text = fs::read_to_string(f.dir.join(NAME)).unwrap();
        assert!(!text.contains("forbidden-content"));
        fs::remove_file(&f.layout.files[0].path).unwrap();
        let restored = load_at(&f.dir).unwrap();
        assert_eq!(restored, f.layout);
        assert!(check_existing(&restored.files[0].path).is_err());
        assert!(save_at(&f.dir, &restored).is_err());
        assert!(check_existing(&f.dir).is_err());
        assert!(check_directory(&restored.files[1].path).is_err());
    }

    #[test]
    fn directory_only_replaces_previous_layout() {
        let mut f = Fixture::new();
        save_at(&f.dir, &f.layout).unwrap();
        f.layout.files.clear();
        f.layout.active = 0;
        f.layout.split = None;
        save_at(&f.dir, &f.layout).unwrap();
        assert_eq!(load_at(&f.dir).unwrap(), f.layout);
        f.layout.active = 1;
        assert!(encode(&f.layout).is_err());
    }

    #[test]
    fn damaged_or_concurrently_changed_state_survives() {
        let f = Fixture::new();
        let path = f.dir.join(NAME);
        let bytes = encode(&f.layout).unwrap();
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        let mut flipped = bytes.clone();
        let end = flipped.len() - 2;
        flipped[end] ^= 1;
        for bad in [
            flipped,
            bytes[..end].to_vec(),
            vec![0xff],
            vec![0; LIMIT + 1],
        ] {
            fs::write(&path, &bad).unwrap();
            assert!(load_at(&f.dir).is_err());
            assert!(save_at(&f.dir, &f.layout).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
        }
        fs::write(&path, &bytes).unwrap();
        let guard = lock(&f.dir, false).unwrap();
        assert!(save_at(&f.dir, &f.layout).is_err());
        assert!(load_at(&f.dir).is_err());
        drop(guard);
        assert!(commit(&f.dir, NAME, None, b"replacement").is_err());
        assert_eq!(load_at(&f.dir).unwrap(), f.layout);
    }

    #[test]
    fn validates_indices_coordinates_duplicates_and_paths() {
        let f = Fixture::new();
        let mut layout = f.layout.clone();
        for split in [1, 2, usize::MAX] {
            layout.split = Some(Tree::pair(layout.active, split, false, 50));
            assert!(encode(&layout).is_err());
        }
        layout = f.layout.clone();
        layout.files[1].col = usize::MAX;
        assert!(encode(&layout).is_err());
        layout.files[1] = layout.files[0].clone();
        assert!(encode(&layout).is_err());
        layout.files = vec![layout.files[0].clone(); MAX_FILES + 1];
        assert!(encode(&layout).is_err());
        for invalid in ["../foo", "a\nb", "\t", "..", "x/../foo", "x\u{202e}txt.exe"] {
            assert!(ordinary(&f.dir.join(invalid)).is_err());
        }
        assert!(ordinary(&f.dir.join("a".repeat(4097))).is_err());
        assert!(lock(&f.dir.join("WindTerm"), true).is_err());
        assert!(!f.dir.join("WindTerm").exists());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_windows_network_devices_and_streams_before_io() {
        for path in [
            r"\\server\share",
            r"\\.\C:\file",
            r"\\?\UNC\server\share",
            r"\\?\C:\file",
            r"//server/share",
            r"C:relative",
            r"C:\bad.",
            r"C:\aux.txt",
            r"C:\foo\CON",
            r"C:\Lpt².log",
            r"C:\COM1 .dll",
            r"C:\dir\path:stream",
            r"C:\..\tmp",
            r"C:\.\x",
            r"C:\dir\x ",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\foo",
        ] {
            assert!(stored_path(path).is_err(), "{path}");
        }
        assert_eq!(
            ordinary(Path::new(r"\\?\C:\foo\bar")).unwrap(),
            r"C:\foo\bar"
        );
    }

    #[test]
    fn nested_layout_roundtrip_strict_and_legacy() {
        let mut f = Fixture::new();
        f.layout.files.push(Location {
            path: f.dir.join("three.rs"),
            row: 0,
            col: 0,
        });
        let mut t = Tree::pair(0, 1, false, 63);
        assert!(t.split(1, 2, true));
        f.layout.split = Some(t);
        let bytes = encode(&f.layout).unwrap();
        assert_eq!(decode(&bytes).unwrap(), f.layout);
        let text = std::str::from_utf8(&bytes).unwrap();
        let body = text.split_once('\n').unwrap().1;
        for bad in [
            "v90,0,1",
            "h50,0,0",
            "v55,0,7",
            "h50,0",
            "v50,v50,v50,v50,0,1,2,3,4",
            "h50,0,1,2",
        ] {
            let raw = body.replace("h63,0,v50,1,2", bad);
            let data = format!("{MAGIC}\t{:08x}\n{raw}", crc32(raw.as_bytes()));
            assert!(decode(data.as_bytes()).is_err());
        }
        let raw = body.replace("h63,0,v50,1,2", "0");
        let data = format!("ForgeTerm/Layout/1\t{:08x}\n{raw}", crc32(raw.as_bytes()));
        assert_eq!(
            decode(data.as_bytes()).unwrap().split,
            Some(Tree::pair(1, 0, false, 50))
        );
    }

    #[test]
    fn malformed_records_with_correct_checksum_are_rejected() {
        let f = Fixture::new();
        let cwd = f.dir.display();
        for bad in [
            format!("0\t0\t-\n{cwd}\ntrailing record\n"),
            format!("01\t0\t-\n{cwd}\n"),
            format!("65\t0\t-\n{cwd}\n"),
            format!("0\t0\t0\n{cwd}\n"),
            format!("1\t0\t-\n{cwd}\n0\t0\t../escape\n"),
            format!("1\t0\t-\n{cwd}\n-1\t0\t{cwd}\n"),
            format!("1\t0\t-\n{cwd}\n0\t100000000000000000000\t{cwd}\n"),
        ] {
            let input = format!("{MAGIC}\t{:08x}\n{bad}", crc32(bad.as_bytes()));
            assert!(decode(input.as_bytes()).is_err());
        }
    }

    #[test]
    #[ignore = "explicit disk timing only"]
    fn measure_layout() {
        let f = Fixture::new();
        save_at(&f.dir, &f.layout).unwrap();
        let mut times = [0u128; 25];
        for save in [true, false] {
            for value in &mut times {
                let start = std::time::Instant::now();
                if save {
                    save_at(&f.dir, &f.layout).unwrap();
                } else {
                    assert_eq!(load_at(&f.dir).unwrap(), f.layout);
                }
                *value = start.elapsed().as_micros();
            }
            times.sort_unstable();
            eprintln!(
                "layout 2 files {} n=25 p50={}us p95={}us",
                if save { "save" } else { "load" },
                times[12],
                times[23]
            );
        }
    }
}
