use ignore::WalkBuilder;
use memchr::memmem::Finder;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub mod css;
pub mod lanes;
pub mod tree;

#[derive(Debug, Clone)]
pub struct Hit {
    pub path: PathBuf,
    pub row: usize,
    pub preview: String,
    pub matched: Option<LineMatch>,
}

/// Keep the scanner's exact byte offset, independently of the clipped preview.
/// A fingerprint avoids retaining up to 100 full (possibly 2 MiB) source lines.
#[derive(Debug, Clone)]
pub struct LineMatch {
    offset: usize,
    query: Arc<str>,
    fingerprint: u64,
}

fn fingerprint(line: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    line.hash(&mut hasher);
    hasher.finish()
}

impl LineMatch {
    /// Convert to editor scalar coordinates only after checking the current
    /// line. Never wrap or silently select another occurrence after an edit.
    pub fn checked_range(&self, line: &str) -> Option<Range<usize>> {
        if line.get(self.offset..self.offset + self.query.len())? != self.query.as_ref()
            || fingerprint(line) != self.fingerprint
        {
            return None;
        }
        let start = line[..self.offset].chars().count();
        Some(start..start + self.query.chars().count())
    }
}

const LIMIT: usize = 100;
const MAX_BYTES: u64 = 2 * 1024 * 1024;

fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        // Directory junctions are reparse points, but not always symlinks.
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}
fn include(entry: &ignore::DirEntry) -> bool {
    if entry.depth() == 0 {
        return true;
    }
    if entry.file_type().is_none_or(|t| t.is_symlink()) {
        return false;
    }
    #[cfg(windows)]
    if entry.metadata().map_or(true, |m| is_link(&m)) {
        return false;
    }
    public_name(&entry.file_name().to_string_lossy())
}

pub fn public_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !matches!(
        name.as_str(),
        ".git"
            | ".ssh"
            | ".gnupg"
            | ".aws"
            | ".env"
            | "credentials"
            | "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ed25519"
            | "identity"
            | "id_ed25519_sk"
            | "id_ecdsa_sk"
            | "credentials.json"
            | "secrets.json"
            | "onekeys.json"
    ) && !name.starts_with(".env.")
        && ![
            ".pem",
            ".key",
            ".p12",
            ".pfx",
            ".ppk",
            ".jks",
            ".kdbx",
            ".der",
            ".pub",
            ".gpg",
            ".keystore",
            ".crt",
            ".csr",
        ]
        .iter()
        .any(|s| name.ends_with(s))
}

pub fn binary_or_private(buffer: &[u8]) -> bool {
    buffer.contains(&0)
        || memchr::memmem::find(buffer, b"PRIVATE KEY-----").is_some()
        || memchr::memmem::find(buffer, b"BEGIN PGP PRIVATE KEY").is_some()
}

fn searchable_text(buffer: &[u8]) -> Option<&str> {
    if binary_or_private(buffer) {
        return None;
    }
    std::str::from_utf8(buffer).ok()
}

pub fn search(root: &Path, query: &str, cancel: &AtomicBool) -> Result<Vec<Hit>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    let metadata = root.symlink_metadata().map_err(|e| e.to_string())?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err("Expected a project directory, not a symbolic link".to_owned());
    }
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    let mut hits = Vec::new();
    let mut buffer = Vec::new();
    let query: Arc<str> = Arc::from(query);
    let finder = Finder::new(query.as_ref());
    let walker = WalkBuilder::new(&root)
        .require_git(false)
        .follow_links(false)
        .max_filesize(Some(MAX_BYTES))
        .filter_entry(include)
        .sort_by_file_name(|a, b| a.cmp(b))
        .build();
    for result in walker {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let entry = match result {
            Ok(entry) => entry,
            Err(e) if e.depth() == Some(0) => return Err(e.to_string()),
            Err(_) => continue,
        };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        let Ok(file) = std::fs::File::open(path) else {
            continue;
        };
        buffer.clear();
        if file.take(MAX_BYTES + 1).read_to_end(&mut buffer).is_err()
            || buffer.len() as u64 > MAX_BYTES
        {
            continue;
        }
        let Some(text) = searchable_text(&buffer) else {
            continue;
        };
        if query.is_empty() {
            let relative = path.strip_prefix(&root).unwrap_or(path);
            hits.push(Hit {
                path: path.to_owned(),
                row: 0,
                preview: relative.to_string_lossy().into_owned(),
                matched: None,
            });
        } else {
            // Document::open strips the initial UTF-8 BOM before computing columns.
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            for (row, line) in text.lines().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(Vec::new());
                }
                if let Some(column) = finder.find(line.as_bytes()) {
                    let start = line[..column]
                        .char_indices()
                        .rev()
                        .nth(40)
                        .map_or(0, |(i, _)| i);
                    let preview = line[start..].chars().take(180).collect();
                    hits.push(Hit {
                        path: path.to_owned(),
                        row,
                        preview,
                        matched: Some(LineMatch {
                            offset: column,
                            query: query.clone(),
                            fingerprint: fingerprint(line),
                        }),
                    });
                    if hits.len() == LIMIT {
                        break;
                    }
                }
            }
        }
        if hits.len() == LIMIT {
            break;
        }
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn lists_absolute_files_and_respects_gitignore_without_git_directory() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(".gitignore"), "*.tmp\ncache/\n").unwrap();
        fs::write(root.join("ignored.tmp"), "needle").unwrap();
        fs::create_dir(root.join("cache")).unwrap();
        fs::write(root.join("cache/part.txt"), "needle").unwrap();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/demo.rs"), "first\r\nneedle").unwrap();
        let cancel = AtomicBool::new(false);
        let files = search(root, "", &cancel).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].path.is_absolute());
        assert_eq!(files[0].path, root.join("src/demo.rs"));
        assert_eq!(files[0].row, 0);
        assert!(files[0].matched.is_none());
        let found = search(root, "needle", &cancel).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].row, 1);
    }

    #[test]
    fn match_range_is_exact_even_with_bom_crlf_and_truncated_unicode_preview() {
        let dir = tempdir().unwrap();
        let query = "查找🌲".repeat(80);
        let line = format!("\t中e\u{301}{query}!");
        std::fs::write(dir.path().join("source.txt"), format!("\u{feff}{line}\r\n")).unwrap();
        let found = search(dir.path(), &query, &AtomicBool::new(false)).unwrap();
        assert_eq!(found.len(), 1);
        assert!(!found[0].preview.contains(&query));
        let hit = found[0].matched.as_ref().unwrap();
        assert_eq!(hit.checked_range(&line), Some(4..4 + query.chars().count()));
        assert_eq!(hit.checked_range(&line.replace('!', "?")), None);
        assert_eq!(hit.checked_range(&format!("先{line}")), None);
        assert_eq!(hit.checked_range("short"), None);
    }

    #[test]
    fn skips_binary_private_files_and_oversize_entries() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join(".git")).unwrap();
        for name in [
            ".git/config",
            "id_ed25519",
            "server.PEM",
            "a.key",
            "credentials.json",
            ".env.prod",
        ] {
            fs::write(root.join(name), "needle").unwrap();
        }
        fs::write(
            root.join("fake.txt"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nneedle",
        )
        .unwrap();
        fs::write(root.join("binary"), b"needle\0").unwrap();
        fs::write(root.join("invalid"), b"needle\xff").unwrap();
        let large = root.join("large");
        fs::write(&large, "needle").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(large)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        for query in ["needle", ""] {
            assert!(
                search(root, query, &AtomicBool::new(false))
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn clips_unicode_previews_and_always_obeys_cap() {
        let dir = tempdir().unwrap();
        let text = format!("{}🎯目标{}\n", "中".repeat(100), "尾".repeat(200)).repeat(103);
        fs::write(dir.path().join("数据.txt"), text).unwrap();
        let found = search(dir.path(), "🎯目标", &AtomicBool::new(false)).unwrap();
        assert_eq!(found.len(), LIMIT);
        assert!(found[99].preview.contains("🎯目标"));
        assert!(found[99].preview.chars().count() <= 180);
        assert_eq!(found[99].row, 99);
    }

    #[test]
    fn cancelled_search_returns_no_partial_results() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sample");
        fs::write(&path, "needle").unwrap();
        assert!(
            search(dir.path(), "needle", &AtomicBool::new(true))
                .unwrap()
                .is_empty()
        );
        assert!(search(&path, "needle", &AtomicBool::new(false)).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn never_follows_file_or_directory_links() {
        use std::os::unix::fs::symlink;
        let dir = tempdir().unwrap();
        let external = tempdir().unwrap();
        let file = external.path().join("other.txt");
        fs::write(&file, "needle").unwrap();
        symlink(&file, dir.path().join("alias")).unwrap();
        symlink(external.path(), dir.path().join("linked_dir")).unwrap();
        assert!(
            search(dir.path(), "needle", &AtomicBool::new(false))
                .unwrap()
                .is_empty()
        );
    }
}
