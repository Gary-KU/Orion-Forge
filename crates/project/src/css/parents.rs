//! Windows batch checks for sibling stylesheets. An ordinary path cache would
//! miss a directory swapped for a junction between two file reads.
use super::{MAX_FILE, is_link, location, safe_path};
use std::{
    fs::{File, Metadata},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const HIDDEN: u32 = 2;
const BATCH: usize = 32;
const MAX_DEPTH: usize = 64;

pub(super) fn visible(meta: &Metadata) -> bool {
    !is_link(meta) && meta.file_attributes() & HIDDEN == 0
}

struct Directory {
    handle: File,
    below_root: bool,
}

impl Directory {
    fn check(&self) -> bool {
        self.handle.metadata().is_ok_and(|meta| {
            meta.is_dir()
                && !is_link(&meta)
                && (!self.below_root || meta.file_attributes() & HIDDEN == 0)
        })
    }
}

fn pin(root: &Path, parent: &Path) -> Option<Vec<Directory>> {
    let paths = parent.ancestors().take(MAX_DEPTH + 1).collect::<Vec<_>>();
    if paths.len() > MAX_DEPTH {
        return None;
    }
    let mut dirs = Vec::with_capacity(paths.len());
    for ancestor in paths.into_iter().rev() {
        // Open each component without following its own reparse point. An
        // actual read handle (not just READ_ATTRIBUTES) without SHARE_DELETE
        // excludes rename/deletion of this directory. Its children remain
        // independently writable, replaceable and deletable.
        let handle = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(ancestor)
            .ok()?;
        let dir = Directory {
            handle,
            below_root: ancestor != root && ancestor.starts_with(root),
        };
        if !dir.check() {
            return None;
        }
        dirs.push(dir);
    }
    Some(dirs)
}

#[derive(Default)]
pub(super) struct Batch {
    parent: PathBuf,
    dirs: Option<Vec<Directory>>,
    left: usize,
}

impl Batch {
    pub(super) fn open(&mut self, root: &Path, path: &Path) -> Option<File> {
        if !super::stylesheet(path) {
            return None;
        }
        let (root, path) = location(root, path)?;
        let parent = path.parent()?;
        if self.left == 0 || parent != self.parent {
            self.dirs = None;
            self.dirs = pin(root, parent);
            self.parent = parent.to_owned();
            self.left = BATCH;
        }
        self.left -= 1;
        if let Some(dirs) = &self.dirs {
            // Hidden and reparse attributes can change even on pinned paths.
            if !dirs.iter().all(Directory::check) {
                return None;
            }
            let meta = path.symlink_metadata().ok()?;
            if !visible(&meta) || !meta.is_file() || meta.len() > MAX_FILE as u64 {
                return None;
            }
        } else if !safe_path(root, path) {
            // Deep paths, inaccessible ancestors or incompatible share modes.
            return None;
        }
        File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Read};

    #[test]
    fn pin_excludes_directory_swap_but_allows_child_saves() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let parent = root.join("styles");
        fs::create_dir(&parent).unwrap();
        let path = parent.join("a.css");
        fs::write(&path, "before").unwrap();
        let mut batch = Batch::default();
        drop(batch.open(&root, &path).unwrap());
        let other = root.join("renamed");
        // ACLs on a non-listable drive root may select the conservative fallback.
        if batch.dirs.is_some() {
            assert!(fs::rename(&parent, &other).is_err());
        }
        fs::write(&path, "changed").unwrap();
        let replacement = parent.join("new.css");
        fs::write(&replacement, "saved").unwrap();
        fs::rename(replacement, &path).unwrap();
        let mut text = String::new();
        batch
            .open(&root, &path)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "saved");
        drop(batch);
        fs::rename(parent, other).unwrap();
    }

    #[test]
    fn batch_and_fallback_recheck_hidden_and_oversize_siblings() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let mut batch = Batch::default();
        let regular = root.join("a.css");
        let hidden = root.join("private.css");
        let big = root.join("big.css");
        File::create(&regular).unwrap();
        File::options()
            .write(true)
            .create_new(true)
            .attributes(HIDDEN)
            .open(&hidden)
            .unwrap();
        File::create(&big)
            .unwrap()
            .set_len(MAX_FILE as u64 + 1)
            .unwrap();
        drop(batch.open(&root, &regular).unwrap());
        for _ in 0..2 {
            assert!(batch.open(&root, &hidden).is_none());
            assert!(batch.open(&root, &big).is_none());
            assert!(batch.open(&root, &regular).is_some());
            batch.dirs = None;
        }
    }
}
