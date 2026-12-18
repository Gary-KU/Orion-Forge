//! UTF-8 editing with Unicode scalar coordinates and persistent rope snapshots.
//! Keep the original bytes of existing line breaks, including mixed LF/CRLF.
mod copy;
mod highlight;
mod pages;
mod remote;
mod syntax;
pub use copy::FileCopy;
pub use highlight::highlight;
use ropey::Rope;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
pub use syntax::{Syntax, SyntaxInput, analyze};

const UNDO_LIMIT: usize = 512;

#[derive(Clone)]
struct Snapshot {
    text: Rope,
    row: usize,
    col: usize,
    revision: u64,
}

struct LocalFile {
    path: PathBuf,
    baseline: Rope,
}

/// Persist edits only to the file that was opened, never to a replacement path
/// supplied by a UI widget. Row and column are zero-based, in Unicode scalars.
pub struct Document {
    syntax_id: std::sync::Arc<()>,
    page: Option<(u64, u64)>,
    local: Option<LocalFile>,
    state: Snapshot,
    saved_revision: u64,
    next_revision: u64,
    preferred_col: usize,
    bom: bool,
    has_lone_cr: bool,
    newline: &'static str,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Document {
    pub fn open(path: &Path) -> Result<Self, String> {
        // Follow symlinks once, so saving keeps the symlink itself intact.
        let path = fs::canonicalize(path).map_err(|e| e.to_string())?;
        if !path.is_file() {
            return Err("Expected a regular file".into());
        }
        Self::load(path, 0, false)
    }
    pub fn page(&self) -> Option<(u64, u64)> {
        self.page
    }
    pub fn load_page(path: PathBuf, index: u64) -> Result<Self, String> {
        Self::load(path, index, true)
    }
    fn load(path: PathBuf, index: u64, readonly: bool) -> Result<Self, String> {
        let mut file = fs::File::open(&path).map_err(|e| e.to_string())?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let page =
            (len > pages::EDIT_LIMIT || readonly).then(|| (index, len.div_ceil(pages::CHUNK)));
        let input = if page.is_some() {
            pages::read_page(&mut file, index, len).map_err(|e| e.to_string())?
        } else {
            use std::io::Read;
            let mut input = String::new();
            file.take(pages::EDIT_LIMIT + 1)
                .read_to_string(&mut input)
                .map_err(|e| e.to_string())?;
            if input.len() as u64 > pages::EDIT_LIMIT {
                return Err("文件发生变化，请重新打开".into());
            }
            input
        };
        Ok(Self::from_text(&input, Some(path), page))
    }

    fn from_text(input: &str, path: Option<PathBuf>, page: Option<(u64, u64)>) -> Self {
        let bom = page.is_none_or(|(index, _)| index == 0) && input.starts_with('\u{feff}');
        let body = if bom {
            &input['\u{feff}'.len_utf8()..]
        } else {
            input
        };
        let newline = match body.split_once('\n') {
            Some((first, _)) if first.ends_with('\r') => "\r\n",
            _ => "\n",
        };
        let text = Rope::from_str(body);
        Self {
            syntax_id: std::sync::Arc::new(()),
            page,
            local: path.map(|path| LocalFile {
                path,
                baseline: text.clone(),
            }),
            state: Snapshot {
                text,
                row: 0,
                col: 0,
                revision: 0,
            },
            saved_revision: 0,
            next_revision: 1,
            preferred_col: 0,
            bom,
            // Ropey's LF-based index and LSP rows agree unless the input
            // contains a lone CR. Insertions normalize every new line break.
            has_lone_cr: body.split('\r').skip(1).any(|s| !s.starts_with('\n')),
            newline,
            undo: VecDeque::new(),
            redo: Vec::new(),
        }
    }

    pub fn dirty(&self) -> bool {
        self.state.revision != self.saved_revision
    }

    /// Write and flush a sibling file first, then check the original bytes
    /// immediately before atomic replacement. A conflict leaves edits intact.
    pub fn save(&mut self) -> Result<(), String> {
        if self.page.is_some() {
            return Err("大文件以只读分页模式打开".into());
        }
        let local = self
            .local
            .as_mut()
            .ok_or("远程文档请使用远程发布或另存副本")?;
        if self.saved_revision == self.state.revision {
            return Ok(());
        }
        Self::write_file(local, &self.state.text, self.bom).map_err(|e| e.to_string())?;
        local.baseline = self.state.text.clone();
        self.saved_revision = self.state.revision;
        Ok(())
    }

    fn write_file(local: &LocalFile, text: &Rope, bom: bool) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        let file = copy::stage(&local.path, text, bom)?;
        let permissions = fs::metadata(&local.path)?.permissions();
        if permissions.readonly() {
            return Err(Error::new(ErrorKind::PermissionDenied, "File is read-only"));
        }
        file.as_file().set_permissions(permissions)?;
        file.as_file().sync_all()?;
        let disk = fs::read_to_string(&local.path)?;
        let original = if bom {
            disk.strip_prefix('\u{feff}')
        } else {
            Some(disk.as_str())
        };
        if !original.is_some_and(|text| local.baseline == text) {
            return Err(Error::other("File changed on disk. Reload before saving."));
        }
        file.persist(&local.path).map_err(|e| e.error)?;
        Ok(())
    }

    /// UTF-8 storage needed for the current file, including a preserved BOM.
    pub fn byte_len(&self) -> usize {
        self.state.text.len_bytes() + if self.bom { 3 } else { 0 }
    }

    pub fn line_count(&self) -> usize {
        self.state.text.len_lines()
    }

    fn width(&self, row: usize) -> usize {
        let line = self.state.text.line(row);
        let n = line.len_chars();
        if n == 0 || line.char(n - 1) != '\n' {
            n
        } else if n > 1 && line.char(n - 2) == '\r' {
            n - 2
        } else {
            n - 1
        }
    }

    /// Iterate Unicode scalars without allocating a complete line. CRLF and
    /// LF terminators are excluded, matching line() and syntax line slices.
    pub fn line_chars(&self, row: usize) -> impl Iterator<Item = char> + '_ {
        self.state
            .text
            .get_line(row)
            .into_iter()
            .flat_map(move |line| line.chars().take(self.width(row)))
    }

    pub fn line(&self, row: usize) -> String {
        if row >= self.line_count() {
            return String::new();
        }
        self.state
            .text
            .line(row)
            .slice(..self.width(row))
            .to_string()
    }

    /// Version and position travel with the request, not with a mutable view.
    pub fn stamp(&self) -> (u64, usize, usize) {
        (self.state.revision, self.state.row, self.state.col)
    }

    pub fn completion_text(&self) -> Result<String, String> {
        if self.page.is_some() || self.state.text.len_bytes() > 1024 * 1024 {
            return Err("补全仅支持不超过 1 MiB 的完整文档".into());
        }
        Ok(self.state.text.to_string())
    }
    /// A prefix replacement is exactly one undo step. Ignore stale replies.
    pub fn complete(&mut self, stamp: (u64, usize, usize), prefix: usize, value: &str) -> bool {
        if self.page.is_some()
            || self.stamp() != stamp
            || prefix > self.state.col
            || value.is_empty()
            || value.contains(char::is_control)
        {
            return false;
        }
        let end = self.offset();
        self.checkpoint();
        self.state.text.remove(end - prefix..end);
        self.state.text.insert(end - prefix, value);
        self.seek(end - prefix + value.chars().count());
        true
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.state.row, self.state.col)
    }

    pub fn set_cursor(&mut self, row: usize, col: usize) {
        self.state.row = row.min(self.line_count() - 1);
        self.state.col = col.min(self.width(self.state.row));
        self.preferred_col = self.state.col;
    }

    fn offset(&self) -> usize {
        self.state.text.line_to_char(self.state.row) + self.state.col
    }

    fn seek(&mut self, offset: usize) {
        let row = self.state.text.char_to_line(offset);
        self.set_cursor(row, offset - self.state.text.line_to_char(row));
    }

    pub fn move_by(&mut self, dx: i32, dy: i32) {
        if dy != 0 {
            let row = self
                .state
                .row
                .saturating_add_signed(dy as isize)
                .min(self.line_count() - 1);
            self.state.row = row;
            self.state.col = self.preferred_col.min(self.width(row));
        }
        if dx == 0 {
            return;
        }
        let (mut row, mut col) = self.cursor();
        let mut distance = dx.unsigned_abs() as usize;
        if dx > 0 {
            while distance > self.width(row) - col && row + 1 < self.line_count() {
                distance -= self.width(row) - col + 1;
                row += 1;
                col = 0;
            }
            self.set_cursor(row, col.saturating_add(distance));
        } else {
            while distance > col && row > 0 {
                distance -= col + 1;
                row -= 1;
                col = self.width(row);
            }
            self.set_cursor(row, col.saturating_sub(distance));
        }
    }

    /// Case-sensitive literal search, starting one character after the cursor.
    /// Match across rope chunks without flattening the document. The second
    /// pass includes the cursor so a single occurrence remains selectable.
    pub fn find_next(&mut self, query: &str) -> bool {
        if query.is_empty() || query.len() > self.state.text.len_bytes() {
            return false;
        }
        let pattern: Vec<char> = query.chars().collect();
        let mut prefix = vec![0; pattern.len()];
        for i in 1..pattern.len() {
            let mut j = prefix[i - 1];
            while j > 0 && pattern[i] != pattern[j] {
                j = prefix[j - 1];
            }
            prefix[i] = j + usize::from(pattern[i] == pattern[j]);
        }
        let len = self.state.text.len_chars();
        let cursor = self.offset();
        let ranges = [
            (cursor.saturating_add(1).min(len), len),
            (0, (cursor + pattern.len()).min(len)),
        ];
        for (begin, end) in ranges {
            let mut j = 0;
            for (index, ch) in self.state.text.slice(begin..end).chars().enumerate() {
                while j > 0 && ch != pattern[j] {
                    j = prefix[j - 1];
                }
                if ch == pattern[j] {
                    j += 1;
                    if j == pattern.len() {
                        self.seek(begin + index + 1 - j);
                        return true;
                    }
                }
            }
        }
        false
    }
    fn checkpoint(&mut self) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(self.state.clone());
        self.redo.clear();
        self.state.revision = self.next_revision;
        self.next_revision += 1;
    }

    pub fn insert(&mut self, s: &str) {
        if self.page.is_some() || s.is_empty() {
            return;
        }
        let normalized;
        let input = if s.contains(['\r', '\n']) {
            let lf = s.replace("\r\n", "\n").replace('\r', "\n");
            normalized = if self.newline == "\n" {
                lf
            } else {
                lf.replace('\n', self.newline)
            };
            &normalized
        } else {
            s
        };
        let start = self.offset();
        self.checkpoint();
        self.state.text.insert(start, input);
        self.seek(start + input.chars().count());
    }

    /// A whole CRLF is one logical cursor step and one undo action.
    fn erase(&mut self, direction: i32) {
        if self.page.is_some() {
            return;
        }
        let start = self.offset();
        let original = self.cursor();
        self.move_by(direction, 0);
        let end = self.offset();
        self.set_cursor(original.0, original.1);
        if start != end {
            self.checkpoint();
            self.state.text.remove(start.min(end)..start.max(end));
            self.seek(start.min(end));
        }
    }

    pub fn backspace(&mut self) {
        self.erase(-1);
    }

    pub fn delete(&mut self) {
        self.erase(1);
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(&mut self.state, previous));
            self.preferred_col = self.state.col;
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo
                .push_back(std::mem::replace(&mut self.state, next));
            self.preferred_col = self.state.col;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_rejects_stale_results_and_undoes_in_one_step() {
        let (_dir, _path, mut d) = fixture("中🙂col");
        d.set_cursor(0, 5);
        let start = d.stamp();
        assert!(d.complete(start, 3, "color"));
        assert_eq!(d.line(0), "中🙂color");
        assert!(!d.complete(start, 3, "width"));
        d.undo();
        assert_eq!(d.line(0), "中🙂col");
        assert!(!d.dirty());
        d.move_by(-1, 0);
        assert!(!d.complete(start, 3, "width"));
        assert!(!d.complete(d.stamp(), 1, "x\n"));
    }

    #[test]
    fn forward_search_wraps_and_preserves_content_and_history() {
        let (_dir, _path, mut doc) = fixture("🙂a🙂\r\n测试🙂");
        assert!(doc.find_next("🙂"));
        assert_eq!(doc.cursor(), (0, 2));
        assert!(doc.find_next("🙂"));
        assert_eq!(doc.cursor(), (1, 2));
        assert!(doc.find_next("🙂"));
        assert_eq!(doc.cursor(), (0, 0));
        assert!(doc.find_next("试🙂"));
        assert_eq!(doc.cursor(), (1, 1));
        assert!(!doc.find_next(""));
        assert!(!doc.find_next("absent"));
        assert_eq!(doc.cursor(), (1, 1));
        assert!(!doc.dirty());
    }

    #[test]
    fn search_allows_overlapping_and_single_matches() {
        let (_dir, _path, mut doc) = fixture("aaaa\nβ");
        assert!(doc.find_next("aaa"));
        assert_eq!(doc.cursor(), (0, 1));
        assert!(doc.find_next("aaa"));
        assert_eq!(doc.cursor(), (0, 0));
        assert!(doc.find_next("a\nβ"));
        assert_eq!(doc.cursor(), (0, 3));
        assert!(doc.find_next("a\nβ"));
        assert_eq!(doc.cursor(), (0, 3));
    }
    fn fixture(input: &str) -> (tempfile::TempDir, PathBuf, Document) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("文档.txt");
        fs::write(&path, input).unwrap();
        let doc = Document::open(&path).unwrap();
        (dir, path, doc)
    }

    #[test]
    fn mixed_newlines_and_unicode_round_trip() {
        let (_dir, path, mut doc) = fixture("\u{feff}汉🙂\r\nline2\n");
        assert_eq!(doc.line_count(), 3);
        assert_eq!(doc.line(0), "汉🙂");
        assert_eq!(doc.line(2), "");
        assert_eq!(doc.line(10), "");
        doc.set_cursor(0, 100);
        assert_eq!(doc.cursor(), (0, 2));
        doc.insert("\n文😃");
        assert_eq!(doc.cursor(), (1, 2));
        doc.backspace();
        doc.save().unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "\u{feff}汉🙂\r\n文\r\nline2\n"
        );
        assert!(!doc.dirty());
    }

    #[test]
    fn crlf_acts_as_one_character_for_erasure_and_motion() {
        let (_dir, _path, mut doc) = fixture("aa\r\n🙂b");
        doc.move_by(3, 0);
        assert_eq!(doc.cursor(), (1, 0));
        doc.backspace();
        assert_eq!(doc.cursor(), (0, 2));
        assert_eq!(doc.line(0), "aa🙂b");
        doc.undo();
        assert_eq!(doc.cursor(), (1, 0));
        doc.move_by(-1, 0);
        assert_eq!(doc.cursor(), (0, 2));
        doc.delete();
        assert_eq!(doc.line(0), "aa🙂b");
        doc.undo();
        assert_eq!(doc.line_count(), 2);
        assert!(!doc.dirty());
    }

    #[test]
    fn undo_redo_tracks_save_and_branch() {
        let (_dir, path, mut doc) = fixture("");
        doc.delete();
        doc.backspace();
        doc.insert("");
        assert!(!doc.dirty());
        doc.insert("x");
        doc.save().unwrap();
        doc.undo();
        assert!(doc.dirty());
        doc.redo();
        assert!(!doc.dirty());
        doc.undo();
        doc.insert("y");
        doc.redo();
        assert!(doc.dirty());
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "y");
    }

    #[test]
    fn detects_external_edit_and_deletion_without_leaving_temporary_files() {
        let (dir, path, mut doc) = fixture("abc");
        doc.insert("!");
        fs::write(&path, "xyz").unwrap();
        assert!(doc.save().is_err());
        assert!(doc.dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "xyz");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        fs::remove_file(&path).unwrap();
        assert!(doc.save().is_err());
        assert!(!path.exists());
    }

    #[test]
    fn navigation_clamps_and_remembers_column() {
        let (_dir, _path, mut doc) = fixture("abcd\n\n1234");
        doc.set_cursor(0, 3);
        doc.move_by(0, 1);
        assert_eq!(doc.cursor(), (1, 0));
        doc.move_by(0, 1);
        assert_eq!(doc.cursor(), (2, 3));
        doc.move_by(i32::MIN, 0);
        assert_eq!(doc.cursor(), (0, 0));
        doc.move_by(i32::MAX, 0);
        assert_eq!(doc.cursor(), (2, 4));
    }
}
