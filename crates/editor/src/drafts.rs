//! Capture shared rope nodes on the UI thread. Materialize only on a worker.
use super::{Document, PathBuf, Rope};

pub struct DraftText {
    pub local: Option<(PathBuf, String)>,
    pub text: String,
}

impl Document {
    pub fn draft_local_path(&self) -> Option<&std::path::Path> {
        self.local.as_ref().map(|file| file.path.as_path())
    }

    pub fn draft_snapshot(&self) -> Option<impl FnOnce() -> DraftText + Send + use<>> {
        if self.page.is_some()
            || self.byte_len() > super::remote::EXPORT_LIMIT
            || self
                .local
                .as_ref()
                .is_some_and(|l| l.baseline.len_bytes() > super::remote::EXPORT_LIMIT)
        {
            return None;
        }
        let local = self
            .local
            .as_ref()
            .map(|l| (l.path.clone(), l.baseline.clone()));
        let text = self.state.text.clone();
        let bom = self.bom;
        Some(move || {
            let bytes = |rope: Rope| {
                let mut value = String::with_capacity(rope.len_bytes() + 3);
                if bom {
                    value.push('\u{feff}');
                }
                for chunk in rope.chunks() {
                    value.push_str(chunk);
                }
                value
            };
            DraftText {
                local: local.map(|(path, base)| (path, bytes(base))),
                text: bytes(text),
            }
        })
    }

    /// Identity and baseline are checked by the caller. Never call save or
    /// normalize line breaks. Preserve the original undo checkpoint.
    pub fn restore_draft(&mut self, text: &str) -> Result<(), String> {
        if self.dirty()
            || self.page.is_some()
            || text.len() > super::remote::EXPORT_LIMIT
            || text.contains('\0')
        {
            return Err("文档已有修改或不支持恢复此草稿".into());
        }
        let body = if self.bom {
            text.strip_prefix('\u{feff}')
                .ok_or("草稿的字节顺序标记不匹配")?
        } else {
            text
        };
        if self.state.text == body {
            return Ok(());
        }
        self.checkpoint();
        self.state.text = Rope::from_str(body);
        self.has_lone_cr |= body.split('\r').skip(1).any(|part| !part.starts_with('\n'));
        self.set_cursor(0, 0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_preserves_baseline_bom_and_mixed_endings_in_one_undo_step() {
        let original = "\u{feff}hello\r\nthere\n";
        let edited = "\u{feff}新\r\nx\ry\n";
        let mut doc = Document::from_text(original, Some("demo.rs".into()), None);
        doc.restore_draft(edited).unwrap();
        assert!(doc.restore_draft("lost").is_err());
        let snapshot = doc.draft_snapshot().unwrap();
        doc.undo();
        assert!(!doc.dirty());
        assert_eq!(doc.export_text().unwrap(), original);
        let captured = snapshot();
        assert_eq!(captured.text, edited);
        assert_eq!(captured.local.unwrap().1, original);
        assert!(doc.restore_draft("missing-bom").is_err());
    }
}
