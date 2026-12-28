//! UTF-8 editing with Unicode scalar coordinates and persistent rope snapshots.
//! Keep the original bytes of existing line breaks, including mixed LF/CRLF.
mod brackets;
mod copy;
pub mod diff;
mod drafts;
mod edit;
pub mod folding;
mod graphemes;

/// Stable conflict message shared with clients of the string-based save API.
pub const LOCAL_SAVE_CONFLICT: &str = "File changed on disk. Reload before saving.";
mod highlight;
/// Stable lexer token IDs used by app palettes, minimaps and contrast checks.
pub mod token {
    pub use super::highlight::{
        COMMENT, FIELD, FUNCTION, KEYWORD, MACRO, NUMBER, STORAGE, STRING, TEXT, TYPE,
    };
}
pub mod pages;
mod remote;
mod search;
mod syntax;
pub use copy::FileCopy;
pub use edit::{indent_for_path, tab_advance};
pub use highlight::{COMMENT, highlight, highlight_for_path};
use ropey::Rope;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
pub use syntax::{Syntax, SyntaxInput, analyze};

const UNDO_LIMIT: usize = 512;
const TYPING_PAUSE: Duration = Duration::from_millis(750);

#[derive(Clone)]
struct Snapshot {
    text: Rope,
    row: usize,
    col: usize,
    anchor: Option<(usize, usize)>,
    // Sorted additional selections (or collapsed carets) in Rope scalars.
    // The primary cursor remains the target for navigation and reveal.
    secondary: Vec<std::ops::Range<usize>>,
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
    explicit_newline: bool,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    typing: Option<(Instant, usize)>,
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
        let first_line = body.split_once('\n');
        let newline = match first_line {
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
                anchor: None,
                secondary: Vec::new(),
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
            explicit_newline: first_line.is_some(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            typing: None,
        }
    }

    /// A default only affects future line breaks in a document with no prior
    /// convention. Never rewrite loaded bytes or create an undo checkpoint.
    pub fn set_default_crlf(&mut self, yes: bool) {
        if self.page.is_none()
            && !self.explicit_newline
            && !self.has_lone_cr
            && self.line_count() == 1
        {
            self.newline = if yes { "\r\n" } else { "\n" };
        }
    }

    /// Which ending the editor will use for an inserted line break.
    pub fn uses_crlf(&self) -> bool {
        self.newline == "\r\n"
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
        self.explicit_newline |= self.line_count() > 1;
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
            return Err(Error::other(LOCAL_SAVE_CONFLICT));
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

    /// Length in Unicode scalars, excluding LF/CRLF, without copying the line.
    pub fn width(&self, row: usize) -> usize {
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
        self.line_chars_from(row, 0)
    }

    /// Start directly at a scalar offset, without traversing the hidden
    /// prefix of long lines. Both out-of-range rows and columns are empty.
    pub fn line_chars_from(&self, row: usize, start: usize) -> impl Iterator<Item = char> + '_ {
        self.state
            .text
            .get_line(row)
            .into_iter()
            .flat_map(move |line| {
                let width = self.width(row);
                let start = start.min(width);
                line.chars_at(start).take(width - start)
            })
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
            || self.selection().is_some()
            || !self.state.secondary.is_empty()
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
        self.clear_selection();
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
        if dy == 0
            && matches!(dx, -1 | 1)
            && let Some((start, end)) = self.selection()
        {
            let (row, col) = if dx < 0 { start } else { end };
            self.set_cursor(row, col);
            return;
        }
        self.clear_selection();
        if dy != 0 {
            let row = self
                .state
                .row
                .saturating_add_signed(dy as isize)
                .min(self.line_count() - 1);
            self.state.row = row;
            self.state.col = self.preferred_col.min(self.width(row));
        }
        if dx != 0 {
            self.seek(graphemes::advance(&self.state.text, self.offset(), dx));
        }
    }

    fn checkpoint(&mut self) {
        self.typing = None;
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(self.state.clone());
        self.redo.clear();
        self.advance_revision();
    }

    fn advance_revision(&mut self) {
        self.state.revision = self.next_revision;
        self.next_revision += 1;
    }

    fn normalize<'a>(&self, s: &'a str) -> Cow<'a, str> {
        if !s.contains(['\r', '\n']) {
            return Cow::Borrowed(s);
        }
        let lf = s.replace("\r\n", "\n").replace('\r', "\n");
        Cow::Owned(if self.newline == "\n" {
            lf
        } else {
            lf.replace('\n', self.newline)
        })
    }

    fn replace_range(&mut self, range: std::ops::Range<usize>, input: &str) {
        // Pasting a selection back onto itself only collapses the selection.
        // Preserve the saved revision and any pending redo in that case.
        if !range.is_empty() && !input.is_empty() && self.state.text.slice(range.clone()) == input {
            self.seek(range.end);
            return;
        }
        self.checkpoint();
        if !range.is_empty() {
            self.state.text.remove(range.clone());
        }
        if !input.is_empty() {
            self.state.text.insert(range.start, input);
        }
        self.seek(range.start + input.chars().count());
    }

    pub fn insert(&mut self, s: &str) {
        let _ = self.insert_checked(s);
    }

    /// Keyboard/IME commits only. Pasting even a single character uses
    /// insert_checked so it always has an independent undo boundary.
    pub fn type_text(&mut self, s: &str) -> Result<(), String> {
        self.type_text_at(s, Instant::now())
    }

    fn type_text_at(&mut self, s: &str, now: Instant) -> Result<(), String> {
        let Some(ch) = s
            .chars()
            .next()
            .filter(|c| c.len_utf8() == s.len() && !c.is_control())
        else {
            return self.insert_checked(s);
        };
        if self.page.is_some() || self.selection().is_some() || !self.state.secondary.is_empty() {
            return self.insert_checked(s);
        }
        let at = self.offset();
        if self.dirty()
            && self
                .typing
                .is_some_and(|(last, end)| end == at && now.duration_since(last) < TYPING_PAUSE)
        {
            // Undo groups share a checkpoint, never a revision. Stale LSP
            // replies, diffs and save acknowledgments must still be rejected.
            self.advance_revision();
        } else {
            self.checkpoint();
        }
        self.state.text.insert_char(at, ch);
        self.seek(at + 1);
        self.typing = Some((now, at + 1));
        Ok(())
    }

    pub fn insert_checked(&mut self, s: &str) -> Result<(), String> {
        if s.is_empty() {
            return Ok(());
        }
        if self.page.is_some() {
            return Err("大文件以只读分页模式打开".into());
        }
        if !self.state.secondary.is_empty() {
            return self.replace_multiple(&self.normalize(s), 0);
        }
        let selected = self.selection_offsets().unwrap_or_else(|| {
            let at = self.offset();
            at..at
        });
        self.replace_range(selected, &self.normalize(s));
        Ok(())
    }

    /// One extended grapheme (including CRLF) is one undoable deletion.
    fn erase(&mut self, direction: i32) {
        if self.page.is_some() {
            return;
        }
        if !self.state.secondary.is_empty() {
            let _ = self.replace_multiple("", direction);
            return;
        }
        if let Some(range) = self.selection_offsets() {
            self.replace_range(range, "");
            return;
        }
        let range = graphemes::erase_span(&self.state.text, self.offset(), direction);
        if !range.is_empty() {
            self.replace_range(range, "");
        }
    }

    pub fn backspace(&mut self) {
        self.erase(-1);
    }

    pub fn delete(&mut self) {
        self.erase(1);
    }

    pub fn undo(&mut self) {
        self.typing = None;
        if let Some(previous) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(&mut self.state, previous));
            self.preferred_col = self.state.col;
        }
    }

    pub fn redo(&mut self) {
        self.typing = None;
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
    fn default_eol_is_only_a_hint_for_unmarked_documents() {
        for input in ["", "empty line", "\u{feff}中"] {
            let mut doc = Document::from_remote(input).unwrap();
            doc.set_default_crlf(true);
            assert!(doc.uses_crlf());
            assert!(!doc.dirty());
            assert_eq!(doc.export_text().unwrap(), input);
            doc.set_cursor(0, usize::MAX);
            doc.newline();
            doc.set_default_crlf(false);
            assert_eq!(doc.export_text().unwrap(), format!("{input}\r\n"));
            assert!(doc.uses_crlf());
        }
        for (input, crlf) in [("a\r\nb\n", true), ("a\nb\r\n", false), ("a\rb", false)] {
            let mut doc = Document::from_remote(input).unwrap();
            doc.set_default_crlf(!crlf);
            assert_eq!(doc.uses_crlf(), crlf);
            assert_eq!(doc.export_text().unwrap(), input);
            doc.select_all();
            doc.delete();
            doc.set_default_crlf(!crlf);
            assert_eq!(doc.uses_crlf(), crlf);
        }
    }

    #[test]
    fn line_suffix_is_scalar_indexed_and_never_includes_a_terminator() {
        let doc = Document::from_remote(&format!("{}中🙂\r\nabc\n", "x".repeat(10_000))).unwrap();
        assert_eq!(doc.line_chars_from(0, 10_000).collect::<String>(), "中🙂");
        assert_eq!(doc.line_chars_from(1, 2).collect::<String>(), "c");
        for (row, start) in [(0, 10_002), (1, usize::MAX), (2, 0), (usize::MAX, 1)] {
            assert_eq!(doc.line_chars_from(row, start).next(), None);
        }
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
