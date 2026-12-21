//! Memory-only documents and editor coordinates at external service boundaries.
use super::Document;

pub(super) const EXPORT_LIMIT: usize = 1024 * 1024;
const BOM: char = '\u{feff}';

impl Document {
    /// The transport owns the remote identifier. No local path or staging file
    /// is created, even for an unmodified remote document.
    pub fn from_remote(text: &str) -> Result<Self, String> {
        if text.len() > EXPORT_LIMIT {
            return Err("远程文本不能超过 1 MiB".into());
        }
        if text.contains('\0') {
            return Err("远程文件含空字节，不能作为文本编辑".into());
        }
        Ok(Self::from_text(text, None, None))
    }

    /// Export the complete UTF-8 payload, including any original byte order mark.
    /// The byte budget is checked before allocating or copying the document.
    pub fn export_text(&self) -> Result<String, String> {
        if self.page.is_some() {
            return Err("不能将单页作为完整文件发布".into());
        }
        let bytes = self.state.text.len_bytes() + if self.bom { BOM.len_utf8() } else { 0 };
        if bytes > EXPORT_LIMIT {
            return Err("发布内容不能超过 1 MiB".into());
        }
        let mut result = String::with_capacity(bytes);
        if self.bom {
            result.push(BOM);
        }
        for chunk in self.state.text.chunks() {
            if chunk.contains('\0') {
                return Err("发布内容含空字节".into());
            }
            result.push_str(chunk);
        }
        Ok(result)
    }

    /// Acknowledge a successful upload with the revision captured at export.
    /// The caller serializes uploads and checks the document identity. Undo
    /// may legitimately publish an older revision, so ordering by ID is wrong.
    pub fn mark_published(&mut self, revision: u64) {
        if self.local.is_none() && revision < self.next_revision {
            self.saved_revision = revision;
            if self.state.revision == revision {
                self.explicit_newline |= self.line_count() > 1;
            }
        }
    }

    /// Map a zero-based LSP position in the BOM-free completion text to a rope
    /// offset. CRLF, LF and lone CR all advance one LSP line. No intermediate
    /// cursor movement is visible on invalid ranges or split surrogate pairs.
    pub fn jump_utf16(&mut self, row: usize, col: usize) -> Result<(), String> {
        if self.page.is_some() {
            return Err("分页文档不支持定义跳转".into());
        }
        if self.has_lone_cr {
            return self.jump_mixed_breaks(row, col);
        }
        if row >= self.line_count() {
            return Err("定义行超出文档".into());
        }
        let line = self.state.text.line(row).slice(..self.width(row));
        if col > line.len_utf16_cu() {
            return Err("定义位置超出行尾".into());
        }
        let scalar = line.utf16_cu_to_char(col);
        // Ropey rounds a split pair down. Reject that position instead.
        if line.char_to_utf16_cu(scalar) != col {
            return Err("定义位置位于 UTF-16 代理对中间".into());
        }
        self.set_cursor(row, scalar);
        Ok(())
    }

    fn jump_mixed_breaks(&mut self, row: usize, col: usize) -> Result<(), String> {
        let mut line = 0;
        let mut units = 0;
        let mut previous_cr = false;
        for (offset, ch) in self.state.text.chars().enumerate() {
            if previous_cr && ch == '\n' {
                previous_cr = false;
                continue;
            }
            if line == row {
                if units == col {
                    self.seek(offset);
                    return Ok(());
                }
                if units > col || ch == '\r' || ch == '\n' {
                    return Err("定义位置超出行尾或位于 UTF-16 代理对中间".into());
                }
                units += ch.len_utf16();
            }
            previous_cr = ch == '\r';
            if previous_cr || ch == '\n' {
                line += 1;
            }
        }
        if line == row && units == col {
            self.seek(self.state.text.len_chars());
            return Ok(());
        }
        Err("定义位置超出文档或不在字符边界".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_roundtrip_preserves_bom_and_mixed_line_endings() {
        let original = "\u{feff}你好\r\nb\nc\r\n";
        let mut doc = Document::from_remote(original).unwrap();
        assert!(doc.local.is_none());
        assert!(doc.save().is_err());
        assert_eq!(doc.line(0), "你好");
        assert_eq!(doc.export_text().unwrap(), original);
        assert_eq!(doc.completion_text().unwrap(), "你好\r\nb\nc\r\n");
        doc.set_cursor(1, 1);
        doc.insert("\n🙂");
        assert_eq!(doc.export_text().unwrap(), "\u{feff}你好\r\nb\r\n🙂\nc\r\n");
        assert!(doc.save().is_err());
        assert!(doc.dirty());
    }

    #[test]
    fn byte_limit_includes_bom_and_rejects_binary_content() {
        let exact = format!("{}{}", BOM, "a".repeat(EXPORT_LIMIT - BOM.len_utf8()));
        let mut doc = Document::from_remote(&exact).unwrap();
        assert_eq!(doc.export_text().unwrap(), exact);
        doc.insert("x");
        assert!(doc.export_text().is_err());
        assert!(Document::from_remote(&(exact + "x")).is_err());
        assert!(Document::from_remote("x\0").is_err());
        let mut small = Document::from_remote("").unwrap();
        small.insert("\0");
        assert!(small.export_text().is_err());
    }

    #[test]
    fn publication_acknowledges_sent_content_even_if_typing_continues() {
        let mut doc = Document::from_remote("base").unwrap();
        doc.insert("first");
        let sent = doc.stamp().0;
        doc.insert("second");
        let latest = doc.stamp().0;
        doc.mark_published(sent);
        assert!(doc.dirty());
        doc.undo();
        assert!(!doc.dirty());
        doc.redo();
        assert!(doc.dirty());
        doc.mark_published(latest);
        assert!(!doc.dirty());
        doc.mark_published(u64::MAX);
        assert!(!doc.dirty());
        doc.undo();
        doc.mark_published(sent);
        assert!(!doc.dirty());
        doc.insert("branch");
        assert!(doc.dirty());
    }

    #[test]
    fn jump_converts_unicode_and_refuses_invalid_positions_without_moving() {
        let mut doc = Document::from_remote("\u{feff}中🌳e\u{301}\r\n文🙂\n").unwrap();
        for (row, col, expected) in [
            (0, 0, 0),
            (0, 1, 1),
            (0, 3, 2),
            (0, 5, 4),
            (1, 0, 0),
            (1, 3, 2),
            (2, 0, 0),
        ] {
            doc.jump_utf16(row, col).unwrap();
            assert_eq!(doc.cursor(), (row, expected));
        }
        for (row, col) in [(0, 2), (0, 6), (1, 2), (1, 4), (2, 1), (usize::MAX, 0)] {
            assert!(doc.jump_utf16(row, col).is_err());
            assert_eq!(doc.cursor(), (2, 0));
        }
        assert!(!doc.dirty());
    }

    #[test]
    fn utf16_index_handles_wide_lines_across_rope_chunks() {
        let mut doc = Document::from_remote(&("🎯中".repeat(1000) + "\r\n")).unwrap();
        doc.jump_utf16(0, 2999).unwrap();
        assert_eq!(doc.cursor(), (0, 1999));
        assert!(doc.jump_utf16(0, 2998).is_err());
        assert_eq!(doc.cursor(), (0, 1999));
        doc.jump_utf16(1, 0).unwrap();
        assert_eq!(doc.cursor(), (1, 0));
    }

    #[test]
    fn lone_cr_and_rope_chunk_boundaries_map_to_scalar_offsets() {
        let mut doc = Document::from_remote(&("中".repeat(1200) + "\ra🙂b")).unwrap();
        doc.jump_utf16(1, 3).unwrap();
        assert_eq!(doc.cursor(), (0, 1203));
        doc.insert("!");
        assert!(doc.export_text().unwrap().ends_with("a🙂!b"));
        doc.jump_utf16(1, 5).unwrap();
        assert!(doc.jump_utf16(1, 6).is_err());
    }

    #[test]
    fn publication_never_marks_local_changes_saved_or_exports_a_page() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), "🎈abc").unwrap();
        let mut local = Document::open(tmp.path()).unwrap();
        local.jump_utf16(0, 2).unwrap();
        local.insert("x");
        local.mark_published(local.stamp().0);
        assert!(local.dirty());
        let mut page = Document::load_page(tmp.path().to_owned(), 0).unwrap();
        assert!(page.export_text().is_err());
        assert!(page.jump_utf16(0, 0).is_err());
    }
}
