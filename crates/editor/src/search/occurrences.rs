//! Ctrl+D adds non-overlapping, whole identifiers. Multiple carets are part
//! of the undo snapshot. All ranges here use absolute scalar offsets.
use super::{Document, Range};
use unicode_width::UnicodeWidthChar;

const MAX_SELECTIONS: usize = 256;
const MAX_WORD: usize = 512;
type Position = (usize, usize);

fn identifier(c: char) -> bool {
    if c.is_ascii() {
        c == '_' || c.is_ascii_alphanumeric()
    } else {
        c.is_alphanumeric() || c.width() == Some(0)
    }
}

impl Document {
    pub fn secondary_selections(&self) -> impl Iterator<Item = (Position, Position)> + '_ {
        let text = &self.state.text;
        self.state.secondary.iter().map(|s| {
            let row = text.char_to_line(s.start);
            let start = text.line_to_char(row);
            ((row, s.start - start), (row, s.end - start))
        })
    }

    /// First press selects the word at the caret. Subsequent presses add a
    /// match, wrapping once and never selecting the same occurrence twice.
    pub fn select_next_occurrence(&mut self) -> usize {
        let text = &self.state.text;
        let Some(current) = self.selection_offsets() else {
            let at = self.offset();
            let left = text
                .chars_at(at)
                .reversed()
                .take(MAX_WORD + 1)
                .take_while(|&c| identifier(c))
                .count();
            let right = text
                .chars_at(at)
                .take(MAX_WORD + 1)
                .take_while(|&c| identifier(c))
                .count();
            if left + right == 0 || left + right > MAX_WORD {
                return 0;
            }
            self.seek(at - left);
            let anchor = self.cursor();
            self.seek(at + right);
            self.state.anchor = Some(anchor);
            return 1;
        };
        let count = 1 + self.state.secondary.len();
        if count >= MAX_SELECTIONS {
            return count;
        }
        if current.len() > MAX_WORD
            || (current.start > 0 && identifier(text.char(current.start - 1)))
            || text.get_char(current.end).is_some_and(identifier)
        {
            return 0;
        }
        let word: Vec<_> = text.slice(current.clone()).chars().collect();
        if !word.iter().copied().all(identifier) {
            return 0;
        }
        // Stream whole identifiers instead of seeking into the Rope at every
        // substring hit. Carry the match across chunks, and flush at EOF.
        let find = |range: Range<usize>| {
            let base = range.start;
            let chars = text.slice(range).chunks().flat_map(str::chars);
            let (mut len, mut same) = (0, true);
            for (i, c) in chars.chain(std::iter::once(' ')).enumerate() {
                if identifier(c) {
                    same = same && word.get(len) == Some(&c);
                    len += 1;
                    continue;
                }
                if same && len == word.len() {
                    let end = base + i;
                    let start = end - len;
                    if self
                        .state
                        .secondary
                        .binary_search_by_key(&start, |p| p.start)
                        .is_err()
                    {
                        return Some(start..end);
                    }
                }
                len = 0;
                same = true;
            }
            None
        };
        let found = find(current.end..text.len_chars()).or_else(|| find(0..current.start));
        let Some(next) = found else { return count };
        let mut secondary = std::mem::take(&mut self.state.secondary);
        let index = secondary.partition_point(|r| r.start < current.start);
        secondary.insert(index, current);
        self.seek(next.start);
        let anchor = self.cursor();
        self.seek(next.end);
        self.state.anchor = Some(anchor);
        self.state.secondary = secondary;
        count + 1
    }

    /// Rewrite from right to left using pre-edit coordinates, then rebase all
    /// cursors once. A large paste is rejected before changing any content.
    pub(crate) fn replace_multiple(&mut self, input: &str, erase: i32) -> Result<(), String> {
        let at = self.offset();
        let primary = self.selection_offsets().unwrap_or(at..at);
        let mut edits = self.state.secondary.clone();
        let active = edits.partition_point(|r| r.start < primary.start);
        edits.insert(active, primary);
        let text = &self.state.text;
        let mut removed = 0;
        for r in &mut edits {
            if r.start == r.end {
                if erase < 0 && r.start > 0 {
                    r.start -= 1;
                    if r.start > 0 && text.char(r.start) == '\n' && text.char(r.start - 1) == '\r' {
                        r.start -= 1;
                    }
                } else if erase > 0 && r.end < text.len_chars() {
                    r.end += 1;
                    if text.char(r.end - 1) == '\r' && text.get_char(r.end) == Some('\n') {
                        r.end += 1;
                    }
                }
            }
            removed += text.slice(r.clone()).len_bytes();
        }
        let limit = if self.local.is_some() {
            crate::pages::EDIT_LIMIT as usize
        } else {
            crate::remote::EXPORT_LIMIT
        };
        let bytes = self.byte_len() - removed;
        if !input.is_empty() && input.len() > limit.saturating_sub(bytes) / edits.len() {
            return Err("多处替换会超出可编辑文件大小限制，未更改文档".into());
        }
        let inserted = input.chars().count();
        let mut skipped = 0;
        let mut positions = Vec::with_capacity(edits.len());
        for (i, r) in edits.iter().enumerate() {
            positions.push(r.start - skipped + (i + 1) * inserted);
            skipped += r.len();
        }
        if edits.iter().any(|r| text.slice(r.clone()) != input) {
            self.checkpoint();
            for r in edits.into_iter().rev() {
                let start = r.start;
                if !r.is_empty() {
                    self.state.text.remove(r);
                }
                if !input.is_empty() {
                    self.state.text.insert(start, input);
                }
            }
        }
        let head = positions[active];
        self.seek(head);
        positions.dedup();
        self.state.secondary = positions
            .into_iter()
            .filter(|&p| p != head)
            .map(|p| p..p)
            .collect();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_false_matches_cross_rope_chunks_before_the_real_word_at_eof() {
        let first = "a\r\n";
        let last = "\r\n_a a中 a\u{301} a1 a";
        let run = "a".repeat(crate::remote::EXPORT_LIMIT - first.len() - last.len());
        let mut d = Document::from_remote(&format!("{first}{run}{last}")).unwrap();
        assert_eq!(d.select_next_occurrence(), 1);
        assert_eq!(d.select_next_occurrence(), 2);
        assert_eq!(d.cursor(), (2, last[2..].chars().count()));
        assert_eq!(d.selected_text().as_deref(), Some("a"));
        assert_eq!(d.select_next_occurrence(), 2);
        assert_eq!(
            d.secondary_selections().collect::<Vec<_>>(),
            [((0, 0), (0, 1))]
        );
    }

    #[test]
    fn whole_names_wrap_and_replace_through_continued_typing() {
        let original = "gpio gpio2 GPIO\r\ngpio gpio";
        let mut d = Document::from_remote(original).unwrap();
        d.set_cursor(1, 2);
        for count in [1, 2, 3, 3] {
            assert_eq!(d.select_next_occurrence(), count);
        }
        assert_eq!(d.cursor(), (0, 4));
        d.insert("引脚");
        d.insert("_");
        assert_eq!(d.export_text().unwrap(), "引脚_ gpio2 GPIO\r\n引脚_ 引脚_");
        d.backspace();
        assert_eq!(d.export_text().unwrap(), "引脚 gpio2 GPIO\r\n引脚 引脚");
        for _ in 0..3 {
            d.undo();
        }
        assert_eq!(d.export_text().unwrap(), original);
        assert_eq!(d.secondary_selections().count(), 2);
        d.redo();
        d.clear_selection();
        d.insert("X");
        assert_eq!(d.export_text().unwrap(), "引脚X gpio2 GPIO\r\n引脚 引脚");
    }

    #[test]
    fn oversized_paste_is_atomic_and_deletion_keeps_crlf_whole() {
        let mut d = Document::from_remote("a\r\na\r\n").unwrap();
        d.select_next_occurrence();
        d.select_next_occurrence();
        assert!(d.insert_checked(&"x".repeat(524_289)).is_err());
        assert!(!d.dirty());
        d.delete();
        assert_eq!(d.export_text().unwrap(), "\r\n\r\n");
        d.delete();
        assert_eq!(d.export_text().unwrap(), "");
        assert_eq!(d.secondary_selections().count(), 0);
        d.undo();
        d.insert("新");
        assert_eq!(d.export_text().unwrap(), "新\r\n新\r\n");
    }
}
