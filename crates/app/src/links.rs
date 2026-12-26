//! Resolve a visible diagnostic against its originating session. Hover never
//! touches the filesystem. Activation rechecks both the text and the authority.
use super::*;
use forge_terminal::{OpenKind, OpenTarget, Run};
use std::{fs, path::Path, rc::Weak};

const UNSAFE: &str = "终端链接仅能打开当前项目内的普通 UTF-8 文本";
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug)]
struct Owner(Weak<()>);
impl PartialEq for Owner {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for Owner {}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Destination {
    Local(PathBuf),
    Remote(Owner, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub row: usize,
    pub start: usize,
    pub end: usize,
    destination: Destination,
    line: Option<usize>,
    col: Option<usize>,
}

// Keep ANSI boundaries transparent. Columns are cells, never UTF-8 offsets.
fn token(runs: &[Run], col: usize) -> Option<(usize, String)> {
    let (mut x, mut start) = (0, 0);
    let mut word = String::new();
    let mut quote = None;
    for c in runs.iter().flat_map(|run| run.text.chars()) {
        let width = input::cell_width(c);
        if c == ' ' && quote.is_none() {
            if col < x {
                break;
            }
            word.clear();
            start = x + width;
        } else {
            if word.is_empty() && matches!(c, '"' | '\'' | '\x60') {
                quote = Some(c);
            } else if quote == Some(c) {
                quote = None;
            }
            if word.len() > 1100 {
                return None;
            }
            word.push(c);
        }
        x += width;
    }
    if quote.is_some() || !(start..x).contains(&col) {
        return None;
    }
    let text = word.strip_suffix([':', ',', ';']).unwrap_or(&word);
    let text = match (*text.as_bytes().first()?, *text.as_bytes().last()?) {
        (b'(', b')') | (b'[', b']') | (b'"', b'"') | (b'\'', b'\'') | (b'\x60', b'\x60')
            if text.len() > 1 =>
        {
            start += 1;
            &text[1..text.len() - 1]
        }
        // GNU make prints "[scripts/Makefile.build:257: driver.o]".
        (b'[', _) if text.len() > 1 && text.contains(':') => {
            start += 1;
            &text[1..]
        }
        _ => text,
    };
    let end = start + input::columns(text, usize::MAX);
    if !(start..end).contains(&col) {
        return None;
    }
    Some((start, text.to_owned()))
}

fn number(text: &str) -> Option<usize> {
    if text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = text.parse().ok()?;
    (1..=i32::MAX as usize).contains(&n).then_some(n)
}

type Position<'a> = (&'a str, Option<usize>, Option<usize>);

fn position(word: &str) -> Option<Position<'_>> {
    // MSVC's file.cpp(line,col) and GCC/Clang's file.cpp:line:col.
    if let Some((path, numbers)) = word
        .strip_suffix(')')
        .and_then(|word| word.rsplit_once('('))
    {
        return match numbers.split_once(',') {
            Some((line, col)) => Some((path, Some(number(line)?), Some(number(col)?))),
            None => Some((path, Some(number(numbers)?), None)),
        };
    }
    let Some((path, last)) = word.rsplit_once(':') else {
        return Some((word, None, None));
    };
    if last.contains(['/', '\\']) {
        return Some((word, None, None)); // Drive letter, checked below.
    }
    let last = number(last)?;
    if let Some((file, line)) = path.rsplit_once(':')
        && !line.contains(['/', '\\'])
    {
        return Some((file, Some(number(line)?), Some(last)));
    }
    Some((path, Some(last), None))
}

fn component(s: &str) -> bool {
    if s.is_empty()
        || s.len() > 255
        || s.starts_with(['.', ' '])
        || s.ends_with(['.', ' '])
        || !s
            .chars()
            .all(|c| c.is_alphanumeric() || " _-.+".contains(c))
        || !forge_project::public_name(s)
    {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_lowercase();
    !matches!(
        stem.as_str(),
        "con"
            | "nul"
            | "prn"
            | "aux"
            | "credentials"
            | "secrets"
            | "secret"
            | "password"
            | "passwords"
            | "token"
            | "tokens"
            | "known_hosts"
    ) && !stem.starts_with("id_rsa")
        && !stem.starts_with("id_ed25519")
        && !["com", "lpt"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                n.chars().count() == 1
                    && n.starts_with([
                        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
                    ])
            })
        })
}

fn source_path(path: &str) -> bool {
    if path.len() > 1024
        || !path
            .split('/')
            .enumerate()
            .all(|(i, s)| i < 48 && component(s))
    {
        return false;
    }
    let name = path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        name.as_str(),
        "makefile" | "kconfig" | "kbuild" | "dockerfile" | "readme" | "cargo.lock"
    ) || name.ends_with("_defconfig")
        || name.starts_with("kconfig.")
        || name.starts_with("makefile.")
        || name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "c" | "cc"
                    | "cpp"
                    | "cxx"
                    | "h"
                    | "hh"
                    | "hpp"
                    | "hxx"
                    | "inc"
                    | "inl"
                    | "s"
                    | "asm"
                    | "ld"
                    | "dts"
                    | "dtsi"
                    | "dtso"
                    | "rs"
                    | "go"
                    | "zig"
                    | "java"
                    | "kt"
                    | "cs"
                    | "lua"
                    | "py"
                    | "pyi"
                    | "rb"
                    | "sh"
                    | "bash"
                    | "zsh"
                    | "ps1"
                    | "bat"
                    | "cmd"
                    | "js"
                    | "jsx"
                    | "ts"
                    | "tsx"
                    | "html"
                    | "css"
                    | "vue"
                    | "sql"
                    | "xml"
                    | "json"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "md"
                    | "markdown"
                    | "txt"
                    | "log"
                    | "cmake"
                    | "mk"
                    | "gradle"
                    | "proto"
                    | "patch"
                    | "diff"
            )
        })
}

fn remote_path(raw: &str, cwd: Option<&str>) -> Option<String> {
    let name = raw
        .strip_prefix('/')
        .or_else(|| raw.strip_prefix("./"))
        .unwrap_or(raw);
    if !source_path(name) {
        return None;
    }
    let path = if raw.starts_with('/') {
        raw.to_owned()
    } else {
        let dir = cwd?.strip_prefix('/')?;
        if !dir.is_empty() && !dir.split('/').all(component) {
            return None;
        }
        format!("{}/{name}", cwd?.trim_end_matches('/'))
    };
    (path.len() <= 1024).then_some(path)
}

// A local directory hint can narrow the base, never grant access outside
// the launch root. Without a report use that root rather than parsing prompts.
fn local_target(root: &Path, raw: &str, cwd: Option<&str>) -> Option<PathBuf> {
    let Some(dir) = cwd else {
        return local_path(root, raw);
    };
    if Path::new(raw).is_absolute() {
        return local_path(root, raw);
    }
    #[cfg(windows)]
    let dir = {
        let folder = dir
            .strip_prefix("/mnt/")
            .or_else(|| dir.strip_prefix("/cygdrive/"))
            .or_else(|| dir.strip_prefix('/'))?;
        let (drive, relative) = folder.split_once('/')?;
        if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() {
            return None;
        }
        format!("{}:/{relative}", drive.to_ascii_uppercase())
    };
    let relative = raw.strip_prefix("./").unwrap_or(raw);
    if !source_path(&relative.replace('\\', "/")) {
        return None;
    }
    local_path(root, &format!("{}/{relative}", dir.trim_end_matches('/')))
}

fn local_path(root: &Path, raw: &str) -> Option<PathBuf> {
    if !root.is_absolute()
        || root.parent().is_none()
        || raw.starts_with("//")
        || raw.starts_with('\\')
    {
        return None;
    }
    #[cfg(windows)]
    let normalized = raw.replace('\\', "/");
    #[cfg(windows)]
    let raw = normalized.as_str();
    if raw.contains("//") || raw.contains("/./") {
        return None;
    }
    let path = Path::new(raw);
    let relative = if path.is_absolute() {
        let base = root.to_str()?;
        path.strip_prefix(base.strip_prefix(r"\\?\").unwrap_or(base))
            .ok()?
            .to_str()?
    } else {
        raw.strip_prefix("./").unwrap_or(raw)
    };
    source_path(relative).then(|| root.join(relative))
}

// Token positions in cells, not bytes. Only diagnostics are F8 targets.
// Each candidate still has to pass the regular Ctrl-click authority check.
fn error_column(line: &str) -> Option<usize> {
    let lower = line.to_ascii_lowercase();
    if !["error:", "error ", "错误", "fatal:", "*** ["]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return None;
    }
    let mut cells = 0;
    for word in line.split_inclusive(' ') {
        let text = word
            .trim_end()
            .trim_end_matches(':')
            .trim_matches(['[', ']', '\'', '"']);
        if let Some((_, Some(_), _)) = position(text) {
            return Some(cells + usize::from(word.starts_with(['[', '\'', '"'])));
        }
        cells += input::columns(word, usize::MAX);
    }
    None
}
impl Workspace {
    pub(crate) fn diagnostic(&mut self, backwards: bool, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        if self.jobs.operation.is_some() {
            return true;
        }
        let from = self.active;
        let local = |t: &Tab| matches!(&t.content,Content::Shell(sh) if sh.local_root.as_ref()==Some(&self.cwd)&&!sh.term.exited()&&!sh.frame.exited);
        let index = match &tab.content {
            Content::Graph(_) => return false,
            Content::Shell(_) => from,
            Content::Code(e) if matches!(e.origin, Origin::Remote { .. }) => {
                self.desk_index().unwrap_or(from)
            }
            Content::Code(_) => self
                .visible()
                .into_iter()
                .flatten()
                .find(|&i| self.tabs.get(i).is_some_and(local))
                .or_else(|| self.tabs.iter().rposition(local))
                .unwrap_or(from),
        };
        let Some(Tab {
            content: Content::Shell(sh),
            ..
        }) = self.tabs.get_mut(index)
        else {
            self.status = "请切到关联的编译终端".into();
            return true;
        };
        if sh.desk.is_none() && sh.local_root.is_none() {
            return false;
        }
        let lines = sh.term.recent_rows();
        let n = lines.len();
        let prev = sh
            .diagnostic
            .as_ref()
            .filter(|(row, old)| lines.get(*row) == Some(old))
            .map(|(row, _)| *row);
        let found = (0..n).find_map(|step| {
            let row = if backwards {
                (prev.unwrap_or(n) + n - 1 - step) % n
            } else {
                (prev.map_or(0, |p| p + 1) + step) % n
            };
            let col = error_column(&lines[row])?;
            let run = Run {
                text: lines[row].clone(),
                ..Default::default()
            };
            self.link_in(index, row, col, &[run])
                .filter(|link| link.line.is_some())
        });
        if let Some(link) = found {
            if let Content::Shell(sh) = &mut self.tabs[index].content {
                sh.diagnostic = Some((link.row, lines[link.row].clone()));
            }
            if from != index {
                self.remember_location();
                self.select(index);
            }
            self.dispatch_link(link, cx);
            true
        } else if index == from && self.tabs[index].desk().is_none() {
            false
        } else {
            self.status = "终端最近输出中没有可打开的错误 · 请检查项目授权和工作目录".into();
            true
        }
    }
    pub(crate) fn link_at(&self, row: usize, col: usize) -> Option<Link> {
        let Content::Shell(sh) = &self.tabs.get(self.active)?.content else {
            return None;
        };
        self.link_in(self.active, row, col, sh.frame.lines.get(row)?)
    }
    fn link_in(&self, index: usize, row: usize, col: usize, runs: &[Run]) -> Option<Link> {
        let Content::Shell(sh) = &self.tabs.get(index)?.content else {
            return None;
        };
        if sh.frame.exited
            || sh.term.exited()
            || self.prompt.is_some()
            || self.picker.is_some()
            || self.welcome.is_some()
        {
            return None;
        }
        let (start, text) = token(runs, col)?;
        let end = start + input::columns(&text, usize::MAX);
        let (path, line, col) = position(&text)?;
        let destination = match (&sh.desk, &sh.local_root) {
            (Some(desk), None) => {
                let path = remote_path(path, sh.term.working_directory().as_deref())?;
                let scoped = desk.scope.as_ref()?.resolve_ft(&path)?;
                if !scoped.split('/').skip(1).all(forge_project::public_name) {
                    return None;
                }
                Destination::Remote(Owner(desk.owner()), path)
            }
            (None, Some(root)) if root == &self.cwd => Destination::Local(local_target(
                root,
                path,
                sh.term.working_directory().as_deref(),
            )?),
            _ => return None,
        };
        Some(Link {
            row,
            start,
            end,
            destination,
            line,
            col,
        })
    }

    pub(crate) fn open_link(&mut self, link: Link, cx: &mut Context<Self>) {
        if self.jobs.operation.is_some()
            || self.link_at(link.row, link.start).as_ref() != Some(&link)
        {
            return;
        }
        self.dispatch_link(link, cx);
    }
    // Both sources are resolved synchronously in the originating tab.
    fn dispatch_link(&mut self, link: Link, cx: &mut Context<Self>) {
        match link.destination {
            Destination::Remote(_, path) => self.open_hint(
                OpenTarget {
                    path,
                    line: link.line,
                    col: link.col,
                    kind: OpenKind::File,
                },
                cx,
            ),
            Destination::Local(path) => self.open_local_position(path, link.line, link.col, cx),
        }
    }
}

// Keep a handle open until the validated bytes and the editor snapshot agree.
// Stable Rust does not expose the Windows link count through MetadataExt.
#[cfg(windows)]
pub(crate) fn single_link(file: &fs::File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed file outlives the call and info is writable.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    ok != 0 && info.nNumberOfLinks == 1 && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

#[cfg(unix)]
pub(crate) fn single_link(file: &fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    file.metadata().is_ok_and(|m| m.nlink() == 1)
}

pub(crate) fn load_local(root: &Path, path: &Path) -> Result<Document, String> {
    use std::io::Read;
    let relative = path
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .ok_or(UNSAFE)?;
    if !source_path(&relative.replace('\\', "/")) || root.parent().is_none() {
        return Err(UNSAFE.into());
    }
    layout::check_existing(path)?;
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
    let file = options.open(path).map_err(|_| UNSAFE)?;
    let meta = file.metadata().map_err(|_| UNSAFE)?;
    if !meta.is_file() || !single_link(&file) {
        return Err(UNSAFE.into());
    }
    if meta.len() > MAX_BYTES {
        return Err("终端链接仅支持 1 MiB 内的文本，请手动打开大文件".into());
    }
    forge_project::tree::check_file(root, path)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNSAFE)?;
    if bytes.len() as u64 > MAX_BYTES
        || forge_project::binary_or_private(&bytes)
        || bytes
            .iter()
            .any(|b| b.is_ascii_control() && !matches!(*b, b'\t' | b'\r' | b'\n'))
    {
        return Err(UNSAFE.into());
    }
    let doc = Document::open(path).map_err(|_| UNSAFE)?;
    layout::check_existing(path)?;
    if !single_link(&file) || doc.export_text()?.as_bytes() != bytes {
        return Err("文件已变化，请重新确认终端链接".into());
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn reported_local_directory_cannot_expand_the_root() {
        let root = if cfg!(windows) {
            Path::new("D:/work")
        } else {
            Path::new("/d/work")
        };
        for path in ["/d/work/src", "/d/work/src/"] {
            assert_eq!(
                local_target(root, "./main.c", Some(path)),
                Some(root.join("src/main.c"))
            );
        }
        for path in ["/d/work-other", "/d/secrets", "/d/work/../x"] {
            assert!(local_target(root, "main.c", Some(path)).is_none());
        }
    }

    fn row(parts: &[&str]) -> Vec<Run> {
        parts
            .iter()
            .enumerate()
            .map(|(i, part)| Run {
                fg: i as u32,
                text: (*part).into(),
                ..Run::default()
            })
            .collect()
    }

    #[test]
    fn cells_span_ansi_runs_and_exclude_the_diagnostic_separator() {
        let line = row(&["编译 src/", "文.c:12", ":7: error"]);
        for col in 5..18 {
            let (start, text) = token(&line, col).unwrap();
            assert_eq!(start, 5);
            assert_eq!(position(&text), Some(("src/文.c", Some(12), Some(7))));
            assert_eq!(start + input::columns(&text, usize::MAX), 18);
        }
        assert_eq!(token(&line, 4), None);
        assert_eq!(token(&line, 18), None);
        assert_eq!(token(&line, 19), None);
        let q = row(&["'src/a b.c:4' "]);
        assert_eq!(token(&q, 5), Some((1, "src/a b.c:4".into())));
        assert_eq!(token(&q, 0), None);
        assert_eq!(token(&q, 12), None);
    }

    #[test]
    fn compile_navigation_ignores_warnings_and_keeps_cell_columns() {
        assert_eq!(
            error_column("  drivers/gpu/drm/rockchip/foo.c:128:15: error: unknown"),
            Some(2)
        );
        assert_eq!(error_column("内核 a.c:2: fatal error: stop"), Some(5));
        assert_eq!(
            error_column("make: *** [scripts/Makefile.build:257: target] Error 1"),
            Some(11)
        );
        assert_eq!(error_column("main.c:1:2: warning: unused"), None);
    }

    #[test]
    fn kbuild_target_is_not_part_of_the_path() {
        let runs = row(&[
            "make: *** [scripts/Makefile.",
            "build:257: driver.o] Error 1",
        ]);
        let (start, word) = token(&runs, 17).unwrap();
        assert_eq!(start, 11);
        assert_eq!(
            position(&word),
            Some(("scripts/Makefile.build", Some(257), None))
        );
        for path in [
            "scripts/Makefile.build",
            "arch/arm64/configs/rk3566_defconfig",
            "drivers/Kconfig.debug",
            "rk.dtso",
        ] {
            assert_eq!(
                remote_path(path, Some("/linux")),
                Some(format!("/linux/{path}"))
            );
        }
        assert!(remote_path("../etc/Makefile.build", Some("/linux")).is_none());
    }

    #[test]
    fn diagnostics_accept_relative_names_and_preserve_windows_drive_colons() {
        assert_eq!(position("main.rs"), Some(("main.rs", None, None)));
        assert_eq!(
            position("src/main.c:16"),
            Some(("src/main.c", Some(16), None))
        );
        for word in [r"D:\src\file.cc:42:7", r"D:\src\file.cc(42,7)"] {
            assert_eq!(position(word), Some((r"D:\src\file.cc", Some(42), Some(7))));
        }
        for bad in ["a.c:0", "a.c:2:0", "a.c:+2", "a.c(2,-1)", "a.c:2147483648"] {
            assert_eq!(position(bad), None, "{bad}");
        }
    }

    #[test]
    fn untrusted_text_never_supplies_a_host_or_escapes_a_root() {
        assert_eq!(
            remote_path("src/main.c", Some("/p")).as_deref(),
            Some("/p/src/main.c")
        );
        assert_eq!(
            remote_path("./Makefile", Some("/")).as_deref(),
            Some("/Makefile")
        );
        assert_eq!(remote_path("/p/a.rs", None).as_deref(), Some("/p/a.rs"));
        assert_eq!(remote_path("a.rs", None), None);
        assert_eq!(remote_path("a.rs", Some("/p/../x")), None);
        let root = std::env::temp_dir().join("ft-link-root");
        assert_eq!(
            local_path(&root, "src/main.c").unwrap(),
            root.join("src/main.c")
        );
        let outside = root.with_file_name("ft-link-root-2").join("main.c");
        assert!(local_path(&root, outside.to_str().unwrap()).is_none());
        for bad in [
            "../main.c",
            "a/../main.c",
            "a//b.c",
            ".ssh/config",
            ".env.toml",
            "token.json",
            "credentials.json",
            "secret.toml",
            "id_rsa",
            "id_ed25519",
            "//server/a.c",
            r"\\?\D:\test.c",
            r"\\.\NUL",
            r"\\host\share\file.c",
            "https://host/a.c",
            "user@server:/a.c",
            "C:foo.c",
            "NUL.c",
            "COM1.txt",
            "a.rs:stream.c",
            "a\u{202e}b.rs",
            "a\nb.rs",
            "a.exe",
            "x.pem",
            "*.c",
        ] {
            assert!(local_path(&root, bad).is_none(), "{bad:?}");
            assert!(remote_path(bad, Some("/p")).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn project_reader_rejects_hard_links_binary_and_private_content_past_header() {
        use std::hash::{BuildHasher, RandomState};
        let dir =
            std::env::temp_dir().join(format!("ft-links-{:016x}", RandomState::new().hash_one(0)));
        fs::create_dir(&dir).unwrap();
        let root = dir.canonicalize().unwrap();
        let file = root.join("main.c");
        let other = root.join("other.c");
        fs::write(&file, "int main() {}\r\n").unwrap();
        let path = local_path(&root, "main.c").unwrap();
        assert_eq!(load_local(&root, &path).unwrap().line(0), "int main() {}");
        fs::hard_link(&file, &other).unwrap();
        assert!(load_local(&root, &file).is_err());
        fs::remove_file(&other).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&file, &other).unwrap();
            assert!(load_local(&root, &other).is_err());
            fs::remove_file(&other).unwrap();
        }
        for suffix in ["\0binary", "-----BEGIN PRIVATE KEY-----"] {
            fs::write(&file, format!("{}{suffix}", "x".repeat(8193))).unwrap();
            assert!(load_local(&root, &file).is_err());
        }
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
