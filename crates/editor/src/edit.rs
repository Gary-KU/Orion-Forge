//! All coordinates are Unicode scalar offsets. Only the active end moves
//! while extending. The anchor travels with the snapshot through undo/redo.
use super::Document;
use ropey::RopeBuilder;
use std::ops::Range;
use std::path::Path;
use unicode_width::UnicodeWidthChar;

type Position = (usize, usize);

/// Cells from a zero-based visual column to the next tab stop. A tab
/// typed exactly on a stop advances by a full interval.
pub fn tab_advance(column: usize, width: usize) -> usize {
    let width = if width == 0 { 4 } else { width };
    width - column % width
}

fn kernel_build_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("Makefile") || name.eq_ignore_ascii_case("Kconfig")
        })
}

/// Recommended (tab width, insert spaces) for a local path or remote leaf.
/// Unknown files keep the user's setting. Never inspect the filesystem.
pub fn indent_for_path(path: &Path) -> Option<(usize, bool)> {
    if kernel_build_file(path) {
        return Some((8, false));
    }
    let ext = path.extension()?.to_str()?;
    let any = |names: &[&str]| names.iter().any(|name| ext.eq_ignore_ascii_case(name));
    if any(&["c", "h", "dts", "dtsi"]) {
        Some((8, false))
    } else if any(&["py", "toml"]) {
        Some((4, true))
    } else if any(&["yaml", "yml", "json"]) {
        Some((2, true))
    } else {
        None
    }
}

impl Document {
    /// Byte offsets are relative to one verified document snapshot, not LSP
    /// UTF-16 positions. Validate the complete set before one undo checkpoint.
    pub fn apply_identifier_rename(
        &mut self,
        old: &str,
        new: &str,
        offsets: &[usize],
    ) -> Result<(), String> {
        const STALE: &str = "重命名目标已变化，未修改";
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        if !(1..=512).contains(&offsets.len())
            || old == new
            || [old, new].iter().any(|name| {
                !(1..=256).contains(&name.len())
                    || !name.chars().all(word)
                    || name.starts_with(|c: char| c.is_numeric())
            })
        {
            return Err(STALE.into());
        }
        let text = self.completion_text()?;
        if text.len() + new.len().saturating_sub(old.len()) * offsets.len() > 1024 * 1024 {
            return Err("重命名后将超过 1 MiB".into());
        }
        let mut previous = 0;
        let mut spans = Vec::with_capacity(offsets.len());
        for &start in offsets {
            let end = start.checked_add(old.len()).ok_or(STALE)?;
            if start < previous
                || text.get(start..end) != Some(old)
                || text[..start].ends_with(word)
                || text[end..].starts_with(word)
            {
                return Err(STALE.into());
            }
            spans.push(self.state.text.byte_to_char(start)..self.state.text.byte_to_char(end));
            previous = end;
        }
        let mut cursor = self.offset();
        let width = new.chars().count();
        self.checkpoint();
        for span in spans.into_iter().rev() {
            if cursor >= span.end {
                cursor = cursor - span.len() + width;
            } else if cursor > span.start {
                cursor = span.start + width;
            }
            self.state.text.remove(span.clone());
            self.state.text.insert(span.start, new);
        }
        self.seek(cursor);
        Ok(())
    }

    pub fn selection(&self) -> Option<(Position, Position)> {
        let a = self.state.anchor?;
        let b = self.cursor();
        (a != b).then_some((a.min(b), a.max(b)))
    }

    pub fn clear_selection(&mut self) {
        self.typing = None;
        self.state.anchor = None;
        self.state.secondary.clear();
    }

    pub(super) fn selection_offsets(&self) -> Option<Range<usize>> {
        let (a, b) = self.selection()?;
        let index = |(r, c)| self.state.text.line_to_char(r) + c;
        Some(index(a)..index(b))
    }

    pub fn selected_text(&self) -> Option<String> {
        Some(self.state.text.slice(self.selection_offsets()?).to_string())
    }

    pub fn extend_cursor(&mut self, row: usize, col: usize) {
        let anchor = self.state.anchor.unwrap_or(self.cursor());
        self.set_cursor(row, col);
        self.state.anchor = Some(anchor);
    }

    pub fn extend_by(&mut self, dx: i32, dy: i32) {
        let anchor = self.state.anchor.take().unwrap_or(self.cursor());
        self.move_by(dx, dy);
        self.state.anchor = Some(anchor);
    }

    pub fn select_all(&mut self) {
        self.set_cursor(0, 0);
        self.extend_cursor(self.line_count() - 1, usize::MAX);
    }

    pub fn select_line(&mut self, row: usize) {
        self.set_cursor(row, 0);
        let row = self.cursor().0;
        if row + 1 < self.line_count() {
            self.extend_cursor(row + 1, 0);
        } else {
            self.extend_cursor(row, usize::MAX);
        }
    }

    pub fn select_word(&mut self, row: usize, col: usize) {
        self.set_cursor(row, col);
        let (row, col) = self.cursor();
        let width = self.width(row);
        if width == 0 {
            return;
        }
        let line = self.state.text.line(row).slice(..width);
        let col = col.min(width - 1);
        let word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let first = line.char(col);
        let same =
            |c: char| (word(first) && word(c)) || (first.is_whitespace() && c.is_whitespace());
        let mut start = col;
        let mut left = line.chars_at(col);
        while left.prev().is_some_and(same) {
            start -= 1;
        }
        let end = col + 1 + line.chars_at(col + 1).take_while(|&c| same(c)).count();
        let text = &self.state.text;
        let base = text.line_to_char(row);
        let start = crate::graphemes::erase_span(text, base + start, 1).start - base;
        let end = crate::graphemes::erase_span(text, base + end, -1).end - base;
        self.set_cursor(row, start);
        self.extend_cursor(row, end);
    }

    /// Move (or extend selection) by one word, matching standard desktop
    /// editor `Ctrl+Left` / `Ctrl+Right` / `Ctrl+Shift+Left` / `Ctrl+Shift+Right`.
    pub fn move_word(&mut self, forward: bool, extend: bool) {
        let anchor = if extend {
            Some(self.state.anchor.unwrap_or(self.cursor()))
        } else {
            None
        };
        let (mut row, mut col) = self.cursor();
        let word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let lines = self.line_count();
        if forward {
            let width = self.width(row);
            if col >= width {
                if row + 1 < lines {
                    row += 1;
                    col = 0;
                }
            } else {
                let line = self.state.text.line(row).slice(..width);
                while col < width && line.char(col).is_whitespace() {
                    col += 1;
                }
                if col < width {
                    let is_w = word(line.char(col));
                    col += 1;
                    while col < width
                        && !line.char(col).is_whitespace()
                        && word(line.char(col)) == is_w
                    {
                        col += 1;
                    }
                }
            }
        } else if col == 0 {
            if row > 0 {
                row -= 1;
                col = self.width(row);
            }
        } else {
            let width = self.width(row);
            let line = self.state.text.line(row).slice(..width);
            col = col.min(width);
            while col > 0 && line.char(col - 1).is_whitespace() {
                col -= 1;
            }
            if col > 0 {
                let is_w = word(line.char(col - 1));
                col -= 1;
                while col > 0
                    && !line.char(col - 1).is_whitespace()
                    && word(line.char(col - 1)) == is_w
                {
                    col -= 1;
                }
            }
        }
        self.set_cursor(row, col);
        if let Some(a) = anchor {
            self.state.anchor = Some(a);
        }
    }

    /// Delete the active selection, or erase one word backwards (`Ctrl+Backspace`).
    pub fn delete_word_backward(&mut self) {
        if self.selection().is_some() {
            self.backspace();
            return;
        }
        let end = self.cursor();
        self.move_word(false, true);
        if self.cursor() != end {
            self.backspace();
        }
    }

    /// The UI takes one-based line[:column]. Invalid input leaves the old selection intact.
    pub fn goto_position(&mut self, value: &str) -> bool {
        fn index(text: &str) -> Option<usize> {
            let text = text.trim();
            if !text.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            text.parse::<usize>().ok()?.checked_sub(1)
        }
        let (row, col) = value.split_once(':').unwrap_or((value, "1"));
        let (Some(row), Some(col)) = (index(row), index(col)) else {
            return false;
        };
        if row >= self.line_count() {
            return false;
        }
        self.set_cursor(row, col);
        true
    }

    pub fn newline(&mut self) {
        if self.page.is_some() {
            return;
        }
        let (row, col) = self.selection().map_or(self.cursor(), |s| s.0);
        let mut text = String::from("\n");
        text.extend(
            self.line_chars(row)
                .take(col)
                .take_while(|c| matches!(c, ' ' | '\t')),
        );
        self.insert(&text);
    }

    fn selected_rows(&self) -> Range<usize> {
        match self.selection() {
            // Ending exactly at the next line start does not select its text.
            Some(((start, _), (end, col))) => start..end + usize::from(col != 0),
            None => self.state.row..self.state.row + 1,
        }
    }

    /// Rewrite only the affected lines in one pass. Return the prefix edit
    /// point and its signed width change to keep both ends on their text.
    fn rewrite_lines(&mut self, mut edit: impl FnMut(&mut String) -> Option<(usize, isize)>) {
        let rows = self.selected_rows();
        let mut anchor = self.state.anchor;
        let mut cursor = self.cursor();
        let mut lines = self.state.text.lines_at(rows.start);
        let mut rebuilt = RopeBuilder::new();
        let mut line = String::new();
        let mut changed = false;
        for row in rows.clone() {
            let source = lines.next().unwrap();
            line.clear();
            for chunk in source.chunks() {
                line.push_str(chunk);
            }
            let newline = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            line.truncate(line.len() - newline.len());
            if let Some((at, delta)) = edit(&mut line) {
                changed = true;
                for pos in anchor.iter_mut().chain(std::iter::once(&mut cursor)) {
                    if pos.0 == row && pos.1 >= at && !(pos.1 == 0 && self.selection().is_some()) {
                        pos.1 = pos
                            .1
                            .saturating_add_signed(delta)
                            .max(at)
                            .min(line.chars().count());
                    }
                }
            }
            rebuilt.append(&line);
            rebuilt.append(newline);
        }
        if !changed {
            return;
        }
        let start = self.state.text.line_to_char(rows.start);
        let end = self.state.text.line_to_char(rows.end);
        self.checkpoint();
        let tail = self.state.text.split_off(end);
        self.state.text.remove(start..);
        self.state.text.append(rebuilt.finish());
        self.state.text.append(tail);
        self.set_cursor(cursor.0, cursor.1);
        self.state.anchor = anchor;
    }

    pub fn indent(&mut self, backward: bool, width: usize, spaces: bool) {
        if self.page.is_some() {
            return;
        }
        let width = match width {
            2 | 4 | 8 => width,
            _ => 4,
        };
        const SPACES: &str = "        ";
        if !backward && self.selection().is_none() {
            if !spaces {
                self.insert("\t");
                return;
            }
            // A previous tab always ended on a stop. Only the display cells
            // after it affect this advance, even on very long lines.
            let cells = self
                .state
                .text
                .chars_at(self.offset())
                .reversed()
                .take_while(|&ch| ch != '\t' && ch != '\n')
                .map(|ch| ch.width().unwrap_or(0))
                .sum();
            self.insert(&SPACES[..tab_advance(cells, width)]);
            return;
        }
        let prefix = if spaces { &SPACES[..width] } else { "\t" };
        self.rewrite_lines(|line| {
            if !backward {
                line.insert_str(0, prefix);
                return Some((0, prefix.len() as isize));
            }
            let n = if line.starts_with('\t') {
                1
            } else {
                line.bytes().take(width).take_while(|&b| b == b' ').count()
            };
            if n == 0 {
                return None;
            }
            line.drain(..n);
            Some((0, -(n as isize)))
        });
    }

    /// Kernel build files have no extension. Preserve recipe indentation by
    /// adding the comment marker after the leading tab.
    pub fn toggle_comment_for_path(&mut self, path: &Path) {
        let kind = if kernel_build_file(path) {
            path.file_name()
        } else {
            path.extension()
        };
        if let Some(kind) = kind.and_then(|s| s.to_str()) {
            self.toggle_comment(kind);
        }
    }

    /// Skip blank lines in a block. For languages without a line comment
    /// token, wrap each line separately. Strict JSON has no valid comments.
    pub fn toggle_comment(&mut self, ext: &str) {
        if self.page.is_some() {
            return;
        }
        let (prefix, suffix) = match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "py" | "pyi" | "sh" | "bash" | "zsh" | "toml" | "yml" | "yaml" | "makefile"
            | "kconfig" => ("#", ""),
            "css" => ("/*", "*/"),
            "md" | "markdown" => ("<!--", "-->"),
            "rs" | "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "jsonc" | "dts"
            | "dtsi" => ("//", ""),
            _ => return,
        };
        let mut rows = self.selected_rows();
        let uncomment = rows.all(|r| {
            let text = self.line(r);
            let body = text.trim_start_matches([' ', '\t']);
            body.is_empty()
                || body
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.ends_with(suffix))
        });
        self.rewrite_lines(|line| {
            let at = line
                .bytes()
                .take_while(|&b| matches!(b, b' ' | b'\t'))
                .count();
            if at == line.len() {
                return None;
            }
            if uncomment {
                if !suffix.is_empty() {
                    line.truncate(line.len() - suffix.len());
                    if line.ends_with(' ') {
                        line.pop();
                    }
                }
                let n = prefix.len() + usize::from(line[at + prefix.len()..].starts_with(' '));
                line.drain(at..at + n);
                Some((at, -(n as isize)))
            } else {
                line.insert(at, ' ');
                line.insert_str(at, prefix);
                if !suffix.is_empty() {
                    line.push(' ');
                    line.push_str(suffix);
                }
                Some((at, (prefix.len() + 1) as isize))
            }
        });
    }
}

#[cfg(test)]
mod tests;
