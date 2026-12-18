//! Detach a full-document snapshot for writing on a background thread.
use super::Document;
use ropey::Rope;
use std::{
    io::{self, BufWriter, Write},
    path::Path,
};
use tempfile::NamedTempFile;

/// Sharing Rope nodes keeps capture cheap. A later edit forks the affected
/// nodes, leaving the bytes of this revision unchanged.
pub struct FileCopy {
    text: Rope,
    bom: bool,
}

impl Document {
    /// Capture without changing the source path, save point or undo history.
    pub fn copy_snapshot(&self) -> Result<FileCopy, String> {
        if self.page.is_some() {
            return Err("分页视图不是完整文档，无法另存副本".into());
        }
        Ok(FileCopy {
            text: self.state.text.clone(),
            bom: self.bom,
        })
    }
}

impl FileCopy {
    /// Create a new local copy with no network size limit. Never overwrite,
    /// including when another writer claims this name during staging.
    pub fn write_new(self, path: &Path) -> Result<(), String> {
        let file = stage(path, &self.text, self.bom).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist_noclobber(path).map_err(|e| {
            if e.error.kind() == io::ErrorKind::AlreadyExists {
                "目标文件已存在，请为副本选择新路径".to_owned()
            } else {
                format!("无法创建副本，未覆盖原文件。{}", e.error)
            }
        })?;
        Ok(())
    }
}

/// Both normal saves and independent copies serialize identically. The caller
/// chooses the publication policy after the sibling file has been flushed.
pub(super) fn stage(path: &Path, text: &Rope, bom: bool) -> io::Result<NamedTempFile> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("无效的目标路径"))?;
    let mut file = NamedTempFile::new_in(dir)?;
    {
        let mut writer = BufWriter::new(file.as_file_mut());
        if bom {
            writer.write_all(b"\xef\xbb\xbf")?;
        }
        text.write_to(&mut writer)?;
        writer.flush()?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread};

    #[test]
    fn detached_snapshot_preserves_bytes_during_further_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("副本.txt");
        let mut doc = Document::from_remote("\u{feff}甲\r\n🙂\n").unwrap();
        doc.insert("A");
        let snapshot = doc.copy_snapshot().unwrap();
        doc.insert("B");
        let target = path.clone();
        thread::spawn(move || snapshot.write_new(&target))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "\u{feff}A甲\r\n🙂\n");
        assert!(doc.dirty());
        assert!(doc.save().is_err());
        assert_eq!(doc.line(0), "AB甲");
        doc.undo();
        assert!(doc.dirty());
        doc.undo();
        assert!(!doc.dirty());
    }

    #[test]
    fn remote_edits_exceeding_transport_budget_can_be_rescued() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("rescue.txt");
        let mut doc = Document::from_remote("xyz").unwrap();
        doc.insert(&"a".repeat(1024 * 1024));
        assert!(doc.export_text().is_err());
        doc.copy_snapshot().unwrap().write_new(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 1024 * 1024 + 3);
        assert!(bytes.ends_with(b"xyz"));
        assert!(doc.dirty());
    }

    #[test]
    fn local_conflict_does_not_change_original_or_saved_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source");
        let target = tmp.path().join("copy");
        fs::write(&source, "original").unwrap();
        let mut doc = Document::open(&source).unwrap();
        doc.insert("my ");
        fs::write(&source, "external").unwrap();
        assert!(doc.save().is_err());
        assert!(doc.copy_snapshot().unwrap().write_new(&source).is_err());
        doc.copy_snapshot().unwrap().write_new(&target).unwrap();
        assert_eq!(fs::read_to_string(&source).unwrap(), "external");
        assert_eq!(fs::read_to_string(&target).unwrap(), "my original");
        assert!(doc.dirty());
        assert!(doc.save().is_err());
        assert_eq!(tmp.path().read_dir().unwrap().count(), 2);
    }

    #[test]
    fn competing_writers_cannot_clobber_each_other() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("one-name");
        let writers = ["a", "b"].map(|text| {
            let path = target.clone();
            let copy = Document::from_remote(text)
                .unwrap()
                .copy_snapshot()
                .unwrap();
            thread::spawn(move || copy.write_new(&path).map(|_| text))
        });
        let success: Vec<_> = writers
            .into_iter()
            .filter_map(|w| w.join().unwrap().ok())
            .collect();
        assert_eq!(success.len(), 1);
        assert_eq!(fs::read_to_string(target).unwrap(), success[0]);
        assert_eq!(tmp.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn reject_partial_pages_and_keep_unmodified_documents_clean() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("empty");
        let doc = Document::from_remote("").unwrap();
        doc.copy_snapshot().unwrap().write_new(&target).unwrap();
        assert!(!doc.dirty());
        assert_eq!(fs::metadata(&target).unwrap().len(), 0);
        fs::write(&target, "partial").unwrap();
        let page = Document::load_page(target, 0).unwrap();
        assert!(page.copy_snapshot().is_err());
    }
}
