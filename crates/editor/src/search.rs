//! Literal KMP on rope chunks. Searches use Unicode scalar coordinates and
//! treat CRLF as one line break, including at a match boundary.
use super::{Document, pages};
use ropey::{Rope, RopeBuilder};
use std::{collections::VecDeque, ops::Range};
mod occurrences;

pub(super) struct Pattern {
    needle: Vec<char>,
    prefix: Vec<usize>,
    sensitive: bool,
}

fn folded(ch: char, sensitive: bool) -> char {
    // Simple lowercase mapping keeps one scalar per input position.
    if sensitive {
        ch
    } else if ch.is_ascii() {
        ch.to_ascii_lowercase()
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

impl Pattern {
    pub(super) fn new(query: &str, sensitive: bool) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        let needle: Vec<_> = query
            .replace("\r\n", "\n")
            .chars()
            .map(|c| folded(c, sensitive))
            .collect();
        let mut prefix = vec![0; needle.len()];
        for i in 1..needle.len() {
            let mut j = prefix[i - 1];
            while j > 0 && needle[i] != needle[j] {
                j = prefix[j - 1];
            }
            prefix[i] = j + usize::from(needle[i] == needle[j]);
        }
        Some(Self {
            needle,
            prefix,
            sensitive,
        })
    }

    pub(super) fn matches<'a>(
        &'a self,
        text: &'a Rope,
        start: usize,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        let mut input = text.chars_at(start).peekable();
        let mut pos = start;
        let mut j = 0;
        let mut starts = VecDeque::new();
        let multiline = self.needle.contains(&'\n');
        std::iter::from_fn(move || {
            loop {
                let mut ch = input.next()?;
                if multiline {
                    if starts.len() == self.needle.len() {
                        starts.pop_front();
                    }
                    starts.push_back(pos);
                }
                pos += 1;
                if ch == '\r' && input.peek() == Some(&'\n') {
                    input.next();
                    pos += 1;
                    ch = '\n';
                }
                let ch = folded(ch, self.sensitive);
                while j > 0 && ch != self.needle[j] {
                    j = self.prefix[j - 1];
                }
                if ch == self.needle[j] {
                    j += 1;
                    if j == self.needle.len() {
                        let begin = if multiline { starts[0] } else { pos - j };
                        j = self.prefix[j - 1];
                        return Some(begin..pos);
                    }
                }
            }
        })
    }

    fn locate(&self, text: &Rope, from: usize, backward: bool) -> Option<Range<usize>> {
        if backward {
            return self
                .matches(text, 0)
                .take_while(|hit| hit.start < from)
                .last()
                .or_else(|| self.matches(text, 0).last());
        }
        let from = from.min(text.len_chars());
        let from = if from > 0 && text.get_char(from) == Some('\n') && text.char(from - 1) == '\r' {
            from + 1
        } else {
            from
        };
        self.matches(text, from).next().or_else(|| {
            if from == 0 {
                return None;
            }
            self.matches(text, 0).next()
        })
    }
}

impl Document {
    /// Legacy find leaves the cursor at the start, one scalar past the
    /// previous search origin. Keep overlaps and wrap to single matches.
    pub fn find_next(&mut self, query: &str) -> bool {
        let Some(hit) = Pattern::new(query, true)
            .and_then(|p| p.locate(&self.state.text, self.offset() + 1, false))
        else {
            return false;
        };
        self.seek(hit.start);
        true
    }

    pub fn search(&mut self, query: &str, backward: bool, case_sensitive: bool) -> bool {
        let Some(pattern) = Pattern::new(query, case_sensitive) else {
            return false;
        };
        let selected = self.selection_offsets();
        let from = selected.as_ref().map_or_else(|| self.offset(), |s| s.start);
        let Some(mut hit) = pattern.locate(&self.state.text, from, backward) else {
            return false;
        };
        // Skip only a currently selected match. A changed query can have a
        // different match starting at the same position. Keep overlaps.
        if !backward && selected.as_ref() == Some(&hit) {
            hit = pattern
                .locate(&self.state.text, hit.start + 1, false)
                .unwrap_or(hit);
        }
        self.seek(hit.start);
        let anchor = self.cursor();
        self.seek(hit.end);
        self.state.anchor = Some(anchor);
        true
    }

    /// One snapshot for the whole operation. Never search newly inserted
    /// text. Check output growth before appending, even for repeated matches.
    pub fn replace_query(
        &mut self,
        query: &str,
        replacement: &str,
        all: bool,
        case_sensitive: bool,
    ) -> Result<usize, String> {
        if self.page.is_some() {
            return Err("大文件以只读分页模式打开".into());
        }
        let pattern = Pattern::new(query, case_sensitive).ok_or("请输入查找内容")?;
        if replacement.contains('\0') {
            return Err("替换文本不能包含空字节".into());
        }
        let limit = if self.local.is_some() {
            pages::EDIT_LIMIT as usize
        } else {
            super::remote::EXPORT_LIMIT
        };
        let too_large = "替换结果超出可编辑文件大小限制";
        if replacement.len() > limit {
            return Err(too_large.into());
        }
        let replacement = self.normalize(replacement);
        let text = &self.state.text;
        if !all {
            let from = self
                .selection_offsets()
                .map_or_else(|| self.offset(), |s| s.start);
            let Some(hit) = pattern.locate(text, from, false) else {
                return Ok(0);
            };
            let original = text.slice(hit.clone());
            if self.byte_len() - original.len_bytes() + replacement.len() > limit {
                return Err(too_large.into());
            }
            self.replace_range(hit, &replacement);
            return Ok(1);
        }
        let mut output = RopeBuilder::new();
        let mut previous = 0;
        let mut bytes = self.byte_len() - text.len_bytes();
        let mut count = 0;
        for hit in pattern.matches(text, 0) {
            if hit.start < previous {
                continue;
            }
            if hit.start != previous {
                let gap = text.slice(previous..hit.start);
                bytes += gap.len_bytes();
                if bytes > limit {
                    return Err(too_large.into());
                }
                for chunk in gap.chunks() {
                    output.append(chunk);
                }
            }
            bytes += replacement.len();
            if bytes > limit {
                return Err(too_large.into());
            }
            output.append(&replacement);
            previous = hit.end;
            count += 1;
        }
        if count == 0 {
            return Ok(0);
        }
        let tail = text.slice(previous..);
        if bytes + tail.len_bytes() > limit {
            return Err(too_large.into());
        }
        let mut next = output.finish();
        let cursor = next.len_chars();
        next.append(tail.into());
        if next != self.state.text {
            self.checkpoint();
            self.state.text = next;
        }
        self.seek(cursor);
        Ok(count)
    }
}
